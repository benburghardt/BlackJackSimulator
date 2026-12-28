"""A Gymnasium environment for playing decisions, and bets. [FR-RUN-017] [FR-RUN-021] [FR-RUN-022]

    import gymnasium, bjsim.gym
    env = gymnasium.make("bjsim/Blackjack-v0", rules={"decks": 6})
    obs, info = env.reset(seed=1)
    action = env.action_space.sample(info["action_mask"])
    obs, reward, terminated, truncated, info = env.step(action)

With ``choose_bets=True`` the agent also bets, and an episode is a session.

Needs the ``gym`` extra: ``pip install -e "crates/bj-py[gym]"``, from the
repository root.
"""

from __future__ import annotations

import json
import operator
from typing import Any, Optional

import numpy as np

try:
    import gymnasium
    from gymnasium import spaces
except ImportError as e:
    raise ImportError(
        'bjsim.gym needs gymnasium. From the repository root: pip install -e "crates/bj-py[gym]"'
    ) from e

from . import _bjsim, _warn

#: What each value of the ``decision_kind`` observation stands for.
#: ``bet`` is only asked with ``choose_bets``.
DECISION_KINDS = ("play", "insurance", "even_money", "early_surrender", "bet")

#: Actions are the ``action`` codes of the decisions table (SPEC section 9.2).
#: Code 9 is never legal.
NUM_ACTIONS = 11

#: With ``choose_bets``, action ``BET + n`` bets n units. ``BET`` itself is the
#: last of the other actions, which declines an early surrender. At a bet it is a bet
#: of 0, legal only where seats may sit out. [FR-RUN-021] [FR-RUN-022]
BET = NUM_ACTIONS - 1

#: Stands for a missing value, such as the bankroll when there is none.
MISSING = -1.0

_KIND_INDEX = {kind: i for i, kind in enumerate(DECISION_KINDS)}
_MASK_BITS = np.arange(NUM_ACTIONS)
_MONEY = (MISSING, 2.0**32)
_FLAG = (0, 1)
#: Lowest and highest value of the features that are one number.
_NUMBERS = {
    "p_total": (0, 21),
    "p_soft": _FLAG,
    "p_pair": _FLAG,
    "p_num_cards": (0, 22),
    "is_split_hand": _FLAG,
    "split_depth": (0, 8),
    "num_hands": (0, 8),
    "dealer_up": (0, 10),
    "initial_bet": _MONEY,
    "bankroll_start": _MONEY,
    "extra_bets": _MONEY,
    "rc": (-160, 160),
    "tc": (-160 * 52, 160 * 52),
    "cards_remaining": (0, 8 * 52),
}
#: Length and highest value of the features that are lists, padded with 0.
_LISTS = {"p_cards": (22, 10), "remaining_by_rank": (10, 8 * 16)}
#: What an agent that bets sees besides, named as in the bets table. [FR-RUN-021]
_SESSION = {"min_bet": (0, 2.0**32), "max_bet": (0, 2.0**32), "rounds_left": (0, 2.0**32)}


def observation_space(max_bet: Optional[int] = None) -> spaces.Dict:
    """One entry per feature column of the decisions table, under its name.

    With the table's ``max_bet``, the space of an environment with ``choose_bets``.
    """
    bets = max_bet is not None
    kinds = len(DECISION_KINDS) if bets else _KIND_INDEX["bet"]
    numbers = {**_NUMBERS, **_SESSION} if bets else _NUMBERS
    return spaces.Dict(
        {
            "decision_kind": spaces.Discrete(kinds),
            "allowed_mask": spaces.Box(0, 1, (NUM_ACTIONS + (max_bet or 0),), np.int8),
            **{k: spaces.Box(low, high, (1,), np.float32) for k, (low, high) in numbers.items()},
            **{k: spaces.Box(0, high, (n,), np.float32) for k, (n, high) in _LISTS.items()},
        }
    )


def observations(rows) -> dict[str, np.ndarray]:
    """What the environment would show at each row of a decisions table.

    ``rows`` is a DataFrame. Each result has a row per row of it, so a model
    trained on recorded decisions can play here, and the other way round.
    """
    n = len(rows)
    out = {
        "decision_kind": rows["decision_kind"].map(_KIND_INDEX).to_numpy(np.int64),
        "allowed_mask": (rows["allowed_mask"].to_numpy(np.int64)[:, None] >> _MASK_BITS & 1).astype(np.int8),
    }
    for name in _NUMBERS:
        values = rows[name].astype(np.float64).fillna(MISSING)
        out[name] = values.to_numpy(np.float32).reshape(n, 1)
    for name, (length, _) in _LISTS.items():
        out[name] = np.zeros((n, length), np.float32)
        for padded, values in zip(out[name], rows[name]):
            values = values.split(",") if isinstance(values, str) else values  # from CSV
            padded[: len(values)] = values
    return out


def _observation(raw: dict[str, Any]) -> dict[str, Any]:
    obs = {
        "decision_kind": np.int64(_KIND_INDEX[raw["decision_kind"]]),
        "allowed_mask": (int(raw["allowed_mask"]) >> _MASK_BITS & 1).astype(np.int8),
    }
    for name in _NUMBERS:
        value = raw[name]
        obs[name] = np.array([MISSING if value is None else value], np.float32)
    for name, (length, _) in _LISTS.items():
        obs[name] = np.array(raw[name] + [0] * (length - len(raw[name])), np.float32)
    return obs


class BlackjackEnv(gymnasium.Env):
    """One seat's plays and insurance answers, and its bets if it is to choose them.
    A round is an episode, or with ``choose_bets`` a session.

    The observation has the feature columns of the decisions table (SPEC section
    9.2), and the actions are its action codes. ``decision_kind`` tells which
    question is asked: under early surrender the offer comes first, answered with
    4 or 10, and the hand's first play afterwards.

    ``info["action_mask"]`` marks the legal actions, in the form
    ``action_space.sample`` takes; the observation has the same as
    ``allowed_mask``. An illegal action raises ``ValueError`` and leaves the
    decision open.

    The reward is the round's net per initial bet, at the round's end and 0
    before, so the rewards from a round's first decision on add up to that row's
    ``out_return``. The seat's bettor makes the bets, not the agent. ``info`` then
    has the net in units and the cards.

    Rounds that end before the agent is asked anything are played out by
    ``reset``. Its ``info`` says how many there were since the last one and what
    they paid, which an average over rounds must include.

    ``rules``, ``seats``, ``betting`` and ``bankroll`` are those of `bjsim.Env`.
    ``reset(seed=s)`` starts a table that deals the rounds of chunk 0 of a run
    with that seed; ``reset()`` goes on at the same table.

    With ``choose_bets=True`` [FR-RUN-021]:

    - Each round begins with a decision of the kind ``bet``, which shows what a
      bettor may know (FR-BET-001). Action ``BET + n`` bets n units. The features of
      the hand are 0 there. Every observation also has ``min_bet``, ``max_bet`` and
      ``rounds_left``, this round included.
    - An episode is a session (FR-BET-006), with the default bankroll if none is
      given. It is ``terminated`` after its last round or when the bankroll does not
      cover the minimum bet, which ``info["ruined"]`` tells apart. It is never
      ``truncated``.
    - The reward is the round's net in units, at the step that ends the round, so an
      episode's rewards add up to what the session won. The observation is then the
      next bet's, and ``info`` has the finished round's cards. No round is skipped.
    - ``info["bankroll"]`` is what the seat had after its last finished round.
    - ``reset()`` in mid-session gives that session up and starts the next.

    With ``betting={"sit_out": True}`` a seat may sit rounds out, if another seat always
    plays [FR-RUN-022]:

    - With ``choose_bets``, action ``BET`` at a bet sits the round out. The others play
      it, the reward is 0, and it counts as one of the session's rounds. The mask leaves
      it out once every other seat that always plays is ruined.
    - Otherwise the seat's bettor may sit out, and ``info["sat_out_rounds"]`` of
      ``reset`` says how many rounds it did since the last one.
    """

    metadata: dict[str, Any] = {"render_modes": []}

    def __init__(
        self,
        rules: Optional[dict[str, Any]] = None,
        seats: Optional[list[dict[str, Any]]] = None,
        betting: Optional[dict[str, Any]] = None,
        bankroll: Optional[dict[str, Any]] = None,
        choose_bets: bool = False,
    ):
        if choose_bets and bankroll is None:
            bankroll = {}
        self._config = (
            json.dumps(rules or {}),
            json.dumps([{"strategy": "agent"}] if seats is None else seats),
            json.dumps({"betting": betting, "bankroll": bankroll}),
        )
        self._choose_bets = choose_bets
        table = self._new_table(0)
        min_bet, max_bet = table.limits
        self.observation_space = observation_space(max_bet if choose_bets else None)
        self.action_space = spaces.Discrete(NUM_ACTIONS + (max_bet if choose_bets else 0))
        self._table: Optional[_bjsim.NativeEnv] = None
        self._initial_bet = 1.0
        self._sit_out = table.allows_sitting_out
        self._bet_is_next = False
        #: The entries of `_SESSION`, the same for a whole round.
        self._session = {"min_bet": min_bet, "max_bet": max_bet}
        _warn(table.warnings)

    def _new_table(self, seed: int) -> _bjsim.NativeEnv:
        return _bjsim.NativeEnv(*self._config, seed, asks_insurance=True, asks_bets=self._choose_bets)

    def reset(self, *, seed: Optional[int] = None, options: Optional[dict[str, Any]] = None):
        super().reset(seed=seed)
        if seed is not None:
            self._table = self._new_table(seed)
        elif self._table is None:
            self._table = self._new_table(int(self.np_random.integers(2**63)))
        table = self._table
        if self._choose_bets:
            obs = self._bet_observation(table.start_session())
            return obs, self._bet_info(obs)
        before = (table.skipped_rounds, table.skipped_net, table.skipped_return)
        sat_out = table.sat_out_rounds
        raw = table.reset_features()
        self._initial_bet = raw["initial_bet"]
        obs = _observation(raw)
        info = {
            "action_mask": obs["allowed_mask"].copy(),
            "skipped_rounds": table.skipped_rounds - before[0],
            "skipped_net": table.skipped_net - before[1],
            "skipped_return": table.skipped_return - before[2],
        }
        if self._sit_out:
            info["sat_out_rounds"] = table.sat_out_rounds - sat_out
        return obs, info

    def step(self, action):
        if self._table is None:
            raise gymnasium.error.ResetNeeded("call reset() before step()")
        if self._choose_bets:
            return self._session_step(action)
        action = int(action)
        if not 0 <= action < NUM_ACTIONS:
            raise ValueError(f"action {action} is not a code from 0 to {NUM_ACTIONS - 1}")
        raw, net, done, info = self._table.answer(action)
        if not done:
            obs = _observation(raw)
            return obs, 0.0, False, False, {"action_mask": obs["allowed_mask"].copy()}
        obs = self._zeros()  # no decision is left to show
        info.update(action_mask=obs["allowed_mask"].copy(), net=net, initial_bet=self._initial_bet)
        return obs, net / self._initial_bet, True, False, info

    def _zeros(self) -> dict[str, Any]:
        return {
            name: np.int64(0) if isinstance(space, spaces.Discrete) else np.zeros(space.shape, space.dtype)
            for name, space in self.observation_space.items()
        }

    def _session_step(self, action):
        """[FR-RUN-021]"""
        try:
            action = operator.index(action)  # `int` would make a bet of 2.9 units one of 2
        except TypeError:
            raise TypeError(f"action {action!r} is not an integer") from None
        if not 0 <= action < self.action_space.n:
            raise ValueError(f"action {action} is not a code from 0 to {self.action_space.n - 1}")
        table = self._table
        if action > BET or (action == BET and self._bet_is_next and self._sit_out):
            raw, net, done, info = table.bet(action - BET)
            self._initial_bet = float(action - BET)
        else:
            raw, net, done, info = table.answer(action)
        if not done:
            self._bet_is_next = False
            obs = _observation(raw)
            obs["allowed_mask"] = np.pad(obs["allowed_mask"], (0, self._session["max_bet"]))
            self._add_session(obs)
            return obs, 0.0, False, False, self._bet_info(obs)
        offer = table.next_bet()
        obs = self._zeros() if offer is None else self._bet_observation(offer)
        info.update(self._bet_info(obs), net=net, initial_bet=self._initial_bet)
        if offer is None:
            info["ruined"] = table.bankroll < self._session["min_bet"]
        return obs, net, offer is None, False, info

    def _bet_observation(self, offer: dict[str, Any]) -> dict[str, Any]:
        self._session["rounds_left"] = offer.pop("rounds_left")
        highest = offer.pop("highest")
        obs = self._zeros()
        obs["decision_kind"] = np.int64(_KIND_INDEX["bet"])
        obs["allowed_mask"][BET] = offer.pop("may_sit_out")
        self._bet_is_next = True
        obs["allowed_mask"][BET + self._session["min_bet"] : BET + highest + 1] = 1
        for name, value in offer.items():
            obs[name][:] = value
        self._add_session(obs)
        return obs

    def _add_session(self, obs: dict[str, Any]) -> None:
        for name, value in self._session.items():
            obs[name] = np.array([value], np.float32)

    def _bet_info(self, obs: dict[str, Any]) -> dict[str, Any]:
        return {"action_mask": obs["allowed_mask"].copy(), "bankroll": self._table.bankroll}


gymnasium.register(id="bjsim/Blackjack-v0", entry_point=BlackjackEnv)
