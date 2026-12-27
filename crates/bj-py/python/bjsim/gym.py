"""A Gymnasium environment for playing decisions. [FR-RUN-017]

    import gymnasium, bjsim.gym
    env = gymnasium.make("bjsim/Blackjack-v0", rules={"decks": 6})
    obs, info = env.reset(seed=1)
    action = env.action_space.sample(info["action_mask"])
    obs, reward, terminated, truncated, info = env.step(action)

Needs the ``gym`` extra: ``pip install -e "crates/bj-py[gym]"``, from the
repository root.
"""

from __future__ import annotations

import json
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
DECISION_KINDS = ("play", "insurance", "even_money", "early_surrender")

#: Actions are the ``action`` codes of the decisions table (SPEC section 9.2).
#: Code 9 is never legal.
NUM_ACTIONS = 11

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


def observation_space() -> spaces.Dict:
    """One entry per feature column of the decisions table, under its name."""
    return spaces.Dict(
        {
            "decision_kind": spaces.Discrete(len(DECISION_KINDS)),
            "allowed_mask": spaces.Box(0, 1, (NUM_ACTIONS,), np.int8),
            **{k: spaces.Box(low, high, (1,), np.float32) for k, (low, high) in _NUMBERS.items()},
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
    """One seat's plays and insurance answers; a round is an episode.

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
    """

    metadata: dict[str, Any] = {"render_modes": []}

    def __init__(
        self,
        rules: Optional[dict[str, Any]] = None,
        seats: Optional[list[dict[str, Any]]] = None,
        betting: Optional[dict[str, Any]] = None,
        bankroll: Optional[dict[str, Any]] = None,
    ):
        self._config = (
            json.dumps(rules or {}),
            json.dumps([{"strategy": "agent"}] if seats is None else seats),
            json.dumps({"betting": betting, "bankroll": bankroll}),
        )
        self.observation_space = observation_space()
        self.action_space = spaces.Discrete(NUM_ACTIONS)
        self._table: Optional[_bjsim.NativeEnv] = None
        self._initial_bet = 1.0
        _warn(self._new_table(0).warnings)

    def _new_table(self, seed: int) -> _bjsim.NativeEnv:
        return _bjsim.NativeEnv(*self._config, seed, asks_insurance=True)

    def reset(self, *, seed: Optional[int] = None, options: Optional[dict[str, Any]] = None):
        super().reset(seed=seed)
        if seed is not None:
            self._table = self._new_table(seed)
        elif self._table is None:
            self._table = self._new_table(int(self.np_random.integers(2**63)))
        table = self._table
        before = (table.skipped_rounds, table.skipped_net, table.skipped_return)
        raw = table.reset_features()
        self._initial_bet = raw["initial_bet"]
        obs = _observation(raw)
        return obs, {
            "action_mask": obs["allowed_mask"].copy(),
            "skipped_rounds": table.skipped_rounds - before[0],
            "skipped_net": table.skipped_net - before[1],
            "skipped_return": table.skipped_return - before[2],
        }

    def step(self, action):
        if self._table is None:
            raise gymnasium.error.ResetNeeded("call reset() before step()")
        action = int(action)
        if not 0 <= action < NUM_ACTIONS:
            raise ValueError(f"action {action} is not a code from 0 to {NUM_ACTIONS - 1}")
        raw, net, done, info = self._table.answer(action)
        if not done:
            obs = _observation(raw)
            return obs, 0.0, False, False, {"action_mask": obs["allowed_mask"].copy()}
        # No decision is left to show.
        obs = {
            name: np.int64(0) if isinstance(space, spaces.Discrete) else np.zeros(space.shape, space.dtype)
            for name, space in self.observation_space.items()
        }
        info.update(action_mask=obs["allowed_mask"].copy(), net=net, initial_bet=self._initial_bet)
        return obs, net / self._initial_bet, True, False, info


gymnasium.register(id="bjsim/Blackjack-v0", entry_point=BlackjackEnv)
