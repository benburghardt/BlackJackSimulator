"""The Gymnasium environment. Skipped without the ``gym`` extra. [FR-RUN-017] [FR-RUN-021]"""

import contextlib
import hashlib
import importlib.util
import io
import math
import os
import re
import subprocess
import sys
import tempfile
import unittest
import warnings
from pathlib import Path

import numpy as np

import bjsim

HAS_GYM = importlib.util.find_spec("gymnasium") is not None
HAS_PARQUET = importlib.util.find_spec("pyarrow") is not None
EARLY = {"surrender": "early_all", "even_money_offered": True, "resplit_aces": True}

if HAS_GYM:
    import gymnasium
    from gymnasium.utils.env_checker import check_env

    import bjsim.gym

    class LegalActions(gymnasium.spaces.Discrete):
        """Samples a legal action for whoever samples without a mask."""

        def __init__(self, env, kwargs):
            super().__init__(env.action_space.n)
            self.env, self.kwargs = env, kwargs

        def seed(self, seed=None):
            # The checker's determinism test seeds this, samples one action, and
            # only then resets with the same seed: it must be legal after that.
            if seed is not None:
                _, info = bjsim.gym.BlackjackEnv(**self.kwargs).reset(seed=seed)
                self.env.mask = info["action_mask"]
            return super().seed(seed)

        def sample(self, mask=None, probability=None):
            return super().sample(self.env.mask if mask is None else mask, probability)

    class Checked(bjsim.gym.BlackjackEnv):
        def __init__(self, **kwargs):
            super().__init__(**kwargs)
            self.action_space = LegalActions(self, kwargs)

        def reset(self, **kwargs):
            obs, info = super().reset(**kwargs)
            self.mask = info["action_mask"]
            return obs, info

        def step(self, action):
            result = super().step(action)
            self.mask = result[4]["action_mask"]
            return result


class WithoutGymnasium(unittest.TestCase):
    def test_bjsim_works_and_the_module_says_what_is_missing(self):
        code = (
            "import sys; sys.modules['gymnasium'] = None\n"
            "import bjsim; bjsim.Env(seed=1).reset()\n"
            "try:\n    import bjsim.gym\n"
            "except ImportError as e: print(e)"
        )
        out = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, check=True)
        self.assertIn('pip install -e "crates/bj-py[gym]"', out.stdout)


@unittest.skipUnless(HAS_GYM, "needs the gym extra")
class GymTests(unittest.TestCase):
    def test_passes_gymnasiums_checker_with_legal_actions(self):
        gymnasium.register(id="bjsim-test/Checked-v0", entry_point=Checked)
        for kwargs in ({}, {"rules": EARLY, "bankroll": {"units": 20, "session_rounds": 50}}):
            env = gymnasium.make("bjsim-test/Checked-v0", **kwargs).unwrapped
            with warnings.catch_warnings():
                warnings.simplefilter("error")
                check_env(env)

    def test_stock_checker_ignores_the_mask(self):
        """Why the test above needs an action space of its own."""
        with self.assertRaisesRegex(ValueError, "not legal"):
            for _ in range(20):
                check_env(gymnasium.make("bjsim/Blackjack-v0").unwrapped)

    def test_made_env_plays_by_the_mask(self):
        env = gymnasium.make("bjsim/Blackjack-v0", rules=EARLY)
        env.action_space.seed(1)
        for i in range(300):
            obs, info = env.reset(seed=1 if i == 0 else None)
            done = False
            while not done:
                self.assertTrue((obs["allowed_mask"] == info["action_mask"]).all())
                self.assertGreaterEqual(info["action_mask"].sum(), 2)
                self.assertEqual(info["action_mask"][9], 0)
                obs, reward, done, truncated, info = env.step(env.action_space.sample(info["action_mask"]))
                self.assertFalse(truncated)
                if not done:
                    self.assertEqual(reward, 0)
                    self.assertEqual(list(info), ["action_mask"], "nothing about the cards before the end")
            self.assertEqual(reward, info["net"] / info["initial_bet"])
            self.assertEqual(info["net"], sum(h["net"] for h in info["hands"]) + info["insurance_net"])

    def test_illegal_actions_raise_and_leave_the_decision_open(self):
        env = bjsim.gym.BlackjackEnv()
        with self.assertRaises(gymnasium.error.ResetNeeded):
            env.step(1)
        _, info = env.reset(seed=5)
        for action in [-1, 11, *np.flatnonzero(info["action_mask"] == 0)]:
            with self.assertRaises(ValueError):
                env.step(action)
        env.step(np.flatnonzero(info["action_mask"])[0])

    def test_early_surrender_is_a_question_of_its_own(self):
        env = bjsim.gym.BlackjackEnv(rules={"surrender": "early_all"})
        plain = bjsim.Env(rules={"surrender": "early_all"})
        kinds = bjsim.gym.DECISION_KINDS
        offers = 0
        for i in range(100):
            obs, info = env.reset(seed=i)
            if kinds[obs["decision_kind"]] == "early_surrender":
                offers += 1
                self.assertEqual(list(np.flatnonzero(info["action_mask"])), [4, 10])
                obs, _, done, _, _ = env.step(10)
                self.assertTrue(done or kinds[obs["decision_kind"]] in ("play", "insurance"))
            asked = [plain.reset()["decision_kind"]]
            obs, _, done, _ = plain.step("S")
            while not done:
                asked.append(obs["decision_kind"])
                obs, _, done, _ = plain.step("S")
            self.assertEqual(asked, ["early_surrender", "play"][: len(asked)])
        self.assertGreater(offers, 50)

    def test_the_agent_does_not_bet_or_see_oracles(self):
        with self.assertRaisesRegex(ValueError, "hole card"):
            bjsim.gym.BlackjackEnv(seats=[{"strategy": "agent"}, {"strategy": "oracle_hole"}])
        env = bjsim.gym.BlackjackEnv(seats=[{"strategy": "agent", "bettor": {"type": "flat", "units": 5}}])
        obs, _ = env.reset(seed=1)
        self.assertEqual(obs["initial_bet"], 5)
        self.assertEqual(env.action_space.n, 11)

    @unittest.skipUnless(HAS_PARQUET, "needs the parquet extra")
    def test_shows_what_the_decisions_table_records(self):
        """The same seed and answers give the same observations and payouts."""
        import pandas as pd

        names = bjsim.columns("decisions", role="feature")
        self.assertEqual(sorted(bjsim.gym.observation_space()), sorted(names))
        text = (
            '[experiment]\nname = "t"\nrounds = 2000\nseed = 77\nchunk_rounds = 2000\n'
            '[rules]\nsurrender = "early_all"\neven_money_offered = true\nresplit_aces = true\n'
            '[bankroll]\nunits = 30\nsession_rounds = 50\n'
            '[[seats]]\nstrategy = "random"\nbettor = "spread"\n[[seats]]\nstrategy = "book_card"\n'
            '[output]\ndecisions = "both"\n'
        )
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "t.toml"
            path.write_text(text)
            out = Path(tmp) / "out"
            bjsim.run(path, out=str(out))
            rows = pd.read_parquet(out / "decisions")
            from_csv = bjsim.gym.observations(pd.read_csv(out / "decisions_csv/part-000000.csv"))
        expected = bjsim.gym.observations(rows)
        for name in names:
            np.testing.assert_array_equal(expected[name], from_csv[name], err_msg=name)

        mine = np.flatnonzero(rows["seat"] == 0)
        env = bjsim.gym.BlackjackEnv(
            rules=EARLY,
            seats=[{"strategy": "agent", "bettor": "spread"}, {"strategy": "book_card"}],
            bankroll={"units": 30, "session_rounds": 50},
        )
        obs, _ = env.reset(seed=77)
        for i in mine:
            for name in names:
                np.testing.assert_array_equal(obs[name], expected[name][i], err_msg=name)
            self.assertIn(obs, env.observation_space)
            row = rows.iloc[i]
            if row["decision_idx"] == 0:
                first = row
            obs, reward, done, _, info = env.step(row["action"])
            self.assertEqual(done, row["out_round_done"])
            if done:
                self.assertAlmostEqual(reward, first["out_return"], 5)
                if i != mine[-1]:
                    obs, _ = env.reset()
        self.assertEqual(rows["decision_kind"].iloc[mine].nunique(), 4)

    def test_random_legal_play_returns_what_the_random_strategy_does(self):
        env = bjsim.gym.BlackjackEnv()
        rng = np.random.default_rng(6)
        returns, rounds, skipped = [], 0, 0.0
        for i in range(40_000):
            _, info = env.reset(seed=6 if i == 0 else None)
            rounds += info["skipped_rounds"]
            skipped += info["skipped_return"]
            done = False
            while not done:
                legal = np.flatnonzero(info["action_mask"])
                _, reward, done, _, info = env.step(legal[rng.integers(len(legal))])
            returns.append(reward)
        rounds += len(returns)
        mean = (sum(returns) + skipped) / rounds
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "r.toml"
            path.write_text(
                '[experiment]\nname = "r"\nrounds = 2000000\nseed = 9\n[[seats]]\nstrategy = "random"\n'
            )
            run = bjsim.run(path).summary.iloc[0]
        error = run["std_dev"] / math.sqrt(rounds)
        self.assertLess(abs(mean - run["mean_net"]), 4 * error, f"{mean} and {run['mean_net']}")

    def test_without_choose_bets_nothing_changed(self):
        """The hashes are those of commit 75cfe0b, before agents could bet: spaces,
        observations, rewards and infos of 1,500 rounds each. [FR-RUN-021]"""
        spread = {
            "rules": EARLY,
            "seats": [{"strategy": "book_card"}, {"strategy": "agent", "bettor": "spread"}],
            "bankroll": {"units": 30, "session_rounds": 50},
        }
        for kwargs, expected in [
            ({}, "0dffa39f9116200f733f0c75548f1ce940b1dccabfe4c4c889cab021c443d12c"),
            (spread, "d9af1da5543809530e5a8bccb264df8d660940dc10ffb7d9f29adbebe3690636"),
        ]:
            self.assertEqual(self.digest(**kwargs), expected)
            self.assertEqual(self.digest(**kwargs, choose_bets=False), expected)

    @staticmethod
    def digest(**kwargs):
        env = gymnasium.make("bjsim/Blackjack-v0", **kwargs)
        seen = hashlib.sha256()
        for name, s in [*env.observation_space.items(), ("action", env.action_space)]:
            limits = (int(s.n),) if hasattr(s, "n") else (s.shape, str(s.dtype), float(s.low.min()), float(s.high.max()))
            seen.update(repr((name, limits)).encode())

        def add(obs, *numbers, info):
            for name in sorted(obs):
                seen.update(name.encode() + np.asarray(obs[name]).tobytes())
            info = {k: v.tolist() if isinstance(v, np.ndarray) else v for k, v in info.items()}
            seen.update(repr((numbers, sorted(info.items()))).encode())
            return np.flatnonzero(info["action_mask"])

        turn = 0
        for i in range(1500):
            obs, info = env.reset(seed=i if i % 500 == 0 else None)
            legal, done = add(obs, info=info), False
            while not done:
                turn = turn * 31 % 1009 + 1
                *result, info = env.step(int(legal[turn % len(legal)]))
                legal, done = add(*result, info=info), result[2]
        return seen.hexdigest()


@unittest.skipUnless(HAS_GYM, "needs the gym extra")
class ChooseBetsTests(unittest.TestCase):
    """[FR-RUN-021]"""

    BET_KIND = 4

    def is_bet(self, obs):
        return obs["decision_kind"] == self.BET_KIND

    def test_passes_gymnasiums_checker_with_legal_actions(self):
        gymnasium.register(id="bjsim-test/CheckedBets-v0", entry_point=Checked)
        for kwargs in ({}, {"rules": EARLY, "betting": {"min_bet": 2, "max_bet": 40}, "bankroll": {"units": 20}}):
            env = gymnasium.make("bjsim-test/CheckedBets-v0", choose_bets=True, **kwargs).unwrapped
            with warnings.catch_warnings():
                warnings.simplefilter("error")
                check_env(env)

    def test_random_sessions_add_up_and_end_as_they_should(self):
        env = gymnasium.make(
            "bjsim/Blackjack-v0", choose_bets=True, rules=EARLY, bankroll={"units": 40, "session_rounds": 60},
            seats=[{"strategy": "random", "bettor": "spread"}, {"strategy": "agent"}],
        )
        env.action_space.seed(1)
        ends = set()
        for i in range(100):
            obs, info = env.reset(seed=1 if i == 0 else None)
            self.assertTrue(self.is_bet(obs))
            self.assertEqual((obs["bankroll_start"][0], obs["rounds_left"][0], info["bankroll"]), (40, 60, 40))
            total, rounds, done = 0.0, 0, False
            while not done:
                self.assertIn(obs, env.observation_space)
                self.assertTrue((obs["allowed_mask"] == info["action_mask"]).all())
                self.assertEqual((obs["min_bet"][0], obs["max_bet"][0]), (1, 12))
                self.assertEqual(obs["rounds_left"][0], 60 - rounds)
                legal = np.flatnonzero(info["action_mask"])
                if self.is_bet(obs):
                    self.assertEqual(list(legal), list(range(11, 11 + min(12, int(info["bankroll"])))))
                else:
                    self.assertLess(legal[-1], 11)
                obs, reward, done, truncated, info = env.step(env.action_space.sample(info["action_mask"]))
                self.assertFalse(truncated)
                if "net" in info:
                    rounds += 1
                    total += reward
                    self.assertEqual(reward, info["net"])
                    self.assertAlmostEqual(info["bankroll"], 40 + total, 6)
                else:
                    self.assertEqual(reward, 0)
                    self.assertEqual(list(info), ["action_mask", "bankroll"], "nothing about the cards before the end")
            self.assertEqual(info["ruined"], info["bankroll"] < 1)
            self.assertTrue(info["ruined"] or rounds == 60)
            self.assertFalse(info["action_mask"].any())
            ends.add(info["ruined"])
            with self.assertRaises(ValueError):
                env.step(11)
        self.assertEqual(ends, {True, False})

    def test_illegal_actions_raise_and_leave_the_decision_open(self):
        env = bjsim.gym.BlackjackEnv(choose_bets=True, betting={"min_bet": 2}, bankroll={"units": 7})
        with self.assertRaises(gymnasium.error.ResetNeeded):
            env.step(12)
        _, info = env.reset(seed=5)
        kinds = set()
        for _ in range(3):
            self.assertEqual(len(info["action_mask"]), env.action_space.n)
            for action in [-1, env.action_space.n, *np.flatnonzero(info["action_mask"] == 0)]:
                with self.assertRaises(ValueError):
                    env.step(action)
            action = np.flatnonzero(info["action_mask"])[0]
            kinds.add(action > bjsim.gym.BET)
            _, _, _, _, info = env.step(action)
        self.assertEqual(kinds, {True, False})

    def test_an_action_must_be_an_integer(self):
        env = bjsim.gym.BlackjackEnv(choose_bets=True)
        env.reset(seed=1)
        for action in (12.9, 12.0, np.float64(12), "12", None, [12]):
            with self.assertRaisesRegex(TypeError, "not an integer"):
                env.step(action)
        for action in (12, np.int64(12), np.uint8(12)):
            env.reset(seed=1)
            obs, _, _, _, info = env.step(action)
            # In `info` if the round ended with the deal.
            self.assertEqual(info.get("initial_bet", obs["initial_bet"][0]), 2)

    def test_the_options_that_make_no_sense_are_refused(self):
        with self.assertRaisesRegex(ValueError, "bettor"):
            bjsim.gym.BlackjackEnv(choose_bets=True, seats=[{"strategy": "agent", "bettor": "spread"}])
        with self.assertRaisesRegex(ValueError, "hole card"):
            bjsim.gym.BlackjackEnv(choose_bets=True, seats=[{"strategy": "agent"}, {"strategy": "oracle_hole"}])

    def test_a_bet_is_asked_for_knowing_only_the_cards_shown(self):
        """At a table of its own the agent has seen every card that left the shoe, so
        each bet's observation can be worked out from those and the money alone."""
        env = bjsim.gym.BlackjackEnv(choose_bets=True, bankroll={"units": 100_000, "session_rounds": 400})
        full = np.array([24] * 9 + [96])
        rng = np.random.default_rng(3)
        firsts, shuffles = set(), 0
        for seed in range(10):
            obs, info = env.reset(seed=seed)
            firsts.add(b"".join(np.asarray(obs[name]).tobytes() for name in sorted(obs)))
            unseen, done, rounds, dealt = full.copy(), False, 0, 0
            while not done:
                if self.is_bet(obs):
                    if obs["cards_remaining"][0] > dealt and rounds:
                        unseen = full.copy()
                        shuffles += 1
                    dealt = obs["cards_remaining"][0]
                    high, low = unseen[[0, 9]].sum(), unseen[1:6].sum()
                    rc = int(high - low)
                    left = float(dealt)
                    expected = {
                        **env._zeros(),
                        "decision_kind": 4,
                        "bankroll_start": info["bankroll"],
                        "rc": rc,
                        "tc": np.float32(rc) / (np.float32(left) / np.float32(52)),
                        "cards_remaining": left,
                        "remaining_by_rank": unseen,
                        "min_bet": 1,
                        "max_bet": 12,
                        "rounds_left": 400 - rounds,
                    }
                    expected["allowed_mask"][11:] = 1
                    # The burned card is unseen too, so only the cards left tell of it.
                    self.assertEqual(unseen.sum() - left, 1)
                    for name, value in obs.items():
                        np.testing.assert_allclose(value.ravel(), np.ravel(expected[name]), 1e-6, err_msg=name)
                obs, _, done, _, info = env.step(rng.choice(np.flatnonzero(info["action_mask"])))
                if "net" in info:
                    rounds += 1
                    for card in [*info["dealer_cards"], *(c for h in info["hands"] for c in h["cards"])]:
                        unseen[card - 1] -= 1
        self.assertEqual(len(firsts), 1, "nothing tells one shuffled shoe from another")
        self.assertGreater(shuffles, 50)

    def test_reset_in_mid_session_starts_a_new_one(self):
        env = bjsim.gym.BlackjackEnv(choose_bets=True)
        env.reset(seed=1)
        for steps in range(8):
            _, info = env.reset()
            for _ in range(steps):
                _, _, _, _, info = env.step(np.flatnonzero(info["action_mask"])[-1])
            obs, info = env.reset()
            self.assertTrue(self.is_bet(obs))
            self.assertEqual((info["bankroll"], obs["rounds_left"][0], obs["remaining_by_rank"].sum()), (200, 500, 312))

    WATCHER = {"betting": {"sit_out": True}, "seats": [{"strategy": "agent"}, {"strategy": "basic_computed"}]}

    def test_a_bet_of_0_sits_a_round_out(self):
        """[FR-RUN-022]"""
        gymnasium.register(id="bjsim-test/CheckedSitOut-v0", entry_point=Checked)
        other = {"strategy": "random", "bettor": {"type": "flat", "units": 4}}
        kwargs = {**self.WATCHER, "seats": [{"strategy": "agent"}, other], "bankroll": {"units": 30, "session_rounds": 40}}
        env = gymnasium.make("bjsim-test/CheckedSitOut-v0", choose_bets=True, **kwargs).unwrapped
        with warnings.catch_warnings():
            warnings.simplefilter("error")
            check_env(env)
        plain = bjsim.gym.BlackjackEnv(choose_bets=True)
        self.assertEqual((env.action_space, env.observation_space), (plain.action_space, plain.observation_space))

        rng = np.random.default_rng(1)
        watched = played = forced = 0
        for seed in range(60):
            obs, info = env.reset(seed=seed)
            rounds, seen, done = 0, 0, False
            while not done:
                self.assertIn(obs, env.observation_space)
                legal = np.flatnonzero(info["action_mask"])
                asked = self.is_bet(obs)
                self.assertEqual(obs["rounds_left"][0], 40 - rounds)
                if asked and rounds and obs["remaining_by_rank"].sum() < 312:
                    self.assertLess(obs["remaining_by_rank"].sum(), seen, "cards were dealt to the others")
                if asked:
                    seen = obs["remaining_by_rank"].sum()
                sit_out = asked and bjsim.gym.BET in legal and rng.random() < 0.6
                forced += asked and bjsim.gym.BET not in legal
                before = info["bankroll"]
                obs, reward, done, _, info = env.step(bjsim.gym.BET if sit_out else rng.choice(legal[legal != 10] if asked else legal))
                if sit_out:
                    self.assertEqual((reward, info["net"], info["initial_bet"], info["hands"]), (0, 0, 0, []))
                    self.assertEqual(info["bankroll"], before)
                    watched += 1
                rounds += "net" in info
                played += "net" in info and not sit_out
            self.assertTrue(info["ruined"] or rounds == 40)
        self.assertGreater(min(watched, played), 300)
        self.assertGreater(forced, 0, "the other seat was ruined first")

    def test_an_agent_that_only_watches_reaches_the_end(self):
        """[FR-RUN-022]"""
        env = bjsim.gym.BlackjackEnv(choose_bets=True, **self.WATCHER)
        for seed in range(3):
            _, info = env.reset(seed=seed)
            total, rounds, done = 0.0, 0, False
            while not done:
                _, reward, done, _, info = env.step(bjsim.gym.BET)
                total, rounds = total + reward, rounds + 1
            self.assertEqual((total, rounds, info["bankroll"], info["ruined"]), (0, 500, 200, False))

    def test_sitting_out_needs_the_option_and_another_seat(self):
        """[FR-RUN-022] [FR-BET-015]"""
        with self.assertRaisesRegex(ValueError, "no other seat always plays.*Add a seat"):
            bjsim.gym.BlackjackEnv(choose_bets=True, betting={"sit_out": True})
        env = bjsim.gym.BlackjackEnv(choose_bets=True, seats=self.WATCHER["seats"])
        _, info = env.reset(seed=1)
        self.assertEqual(info["action_mask"][bjsim.gym.BET], 0)
        with self.assertRaises(ValueError):
            env.step(bjsim.gym.BET)

    def test_a_bettor_that_sits_out_plays_only_its_rounds(self):
        """[FR-RUN-022]"""
        agent = {"strategy": "agent", "bettor": {"type": "spread", "units": 0, "steps": [[1, 2]]}}
        env = bjsim.gym.BlackjackEnv(betting={"sit_out": True}, seats=[agent, {"strategy": "basic_computed"}])
        sat_out = 0
        for i in range(200):
            obs, info = env.reset(seed=1 if i == 0 else None)
            self.assertEqual(obs["initial_bet"], 2)
            sat_out += info["sat_out_rounds"]
            done = False
            while not done:
                _, _, done, _, info = env.step(np.flatnonzero(info["action_mask"])[0])
        self.assertGreater(sat_out, 200)

    def test_vector_environments_restart_sessions_on_their_own(self):
        kwargs = {"choose_bets": True, "bankroll": {"units": 12, "session_rounds": 10}}
        for mode in ("sync", "async"):
            envs = gymnasium.make_vec("bjsim/Blackjack-v0", 3, vectorization_mode=mode, **kwargs)
            self.addCleanup(envs.close)
            singles = [bjsim.gym.BlackjackEnv(**kwargs) for _ in range(3)]
            obs, _ = envs.reset(seed=7)
            for i, env in enumerate(singles):
                env.reset(seed=7 + i)
            over, ends = np.zeros(3, bool), 0
            for _ in range(200):
                # The step after an end only resets, whatever the action.
                actions = [np.flatnonzero(m)[-1] if m.any() else 0 for m in obs["allowed_mask"]]
                obs, rewards, terminated, truncated, _ = envs.step(np.array(actions))
                for i, env in enumerate(singles):
                    if over[i]:
                        (one, _), reward, done = env.reset(), 0, False
                    else:
                        one, reward, done, _, _ = env.step(actions[i])
                    self.assertEqual((rewards[i], terminated[i]), (reward, done))
                    for name in one:
                        np.testing.assert_array_equal(obs[name][i], one[name], err_msg=name)
                self.assertFalse(truncated.any())
                over = terminated
                ends += terminated.sum()
            self.assertGreater(ends, 10)

    @unittest.skipUnless(HAS_PARQUET, "needs the parquet extra")
    def test_the_bets_and_plays_of_a_run_give_its_results(self):
        """The same seed, bets and answers show what the bets and decisions tables
        record, and pay the same, through ruins and at a table with another seat."""
        import pandas as pd

        text = (
            '[experiment]\nname = "t"\nrounds = 3000\nseed = 78\nchunk_rounds = 3000\n'
            '[rules]\nsurrender = "early_all"\neven_money_offered = true\nresplit_aces = true\n'
            '[betting]\nmin_bet = 2\nmax_bet = 9\n[bankroll]\nunits = 30\nsession_rounds = 50\n'
            '[[seats]]\nstrategy = "random"\nbettor = "martingale"\n[[seats]]\nstrategy = "book_card"\n'
            '[output]\ndecisions = "parquet"\nbets = "parquet"\n'
        )
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "t.toml"
            path.write_text(text)
            bjsim.run(path, out=str(Path(tmp) / "out"))
            bets = pd.read_parquet(Path(tmp) / "out/bets")
            rows = pd.read_parquet(Path(tmp) / "out/decisions")
        bets, rows = bets[bets["seat"] == 0], rows[rows["seat"] == 0]
        shown, played = bjsim.gym.observations(rows), 0
        env = bjsim.gym.BlackjackEnv(
            rules=EARLY, choose_bets=True, seats=[{"strategy": "agent"}, {"strategy": "book_card"}],
            betting={"min_bet": 2, "max_bet": 9}, bankroll={"units": 30, "session_rounds": 50},
        )
        ruined = 0
        for session, its_bets in bets.groupby("session_in_chunk"):
            obs, _ = env.reset(seed=78 if session == 0 else None)
            done = False
            for bet in its_bets.itertuples():
                self.assertFalse(done)
                self.assertTrue(self.is_bet(obs))
                for name in ("min_bet", "max_bet", "bankroll_start", "rounds_left", "remaining_by_rank"):
                    np.testing.assert_array_equal(obs[name], np.float32(getattr(bet, name)).ravel(), err_msg=name)
                for name in ("rc", "tc", "cards_remaining"):
                    self.assertEqual(obs[name][0], np.float32(getattr(bet, f"{name}_start")), name)
                obs, reward, done, _, info = env.step(bjsim.gym.BET + int(bet.initial_bet))
                while "net" not in info:
                    self.assertFalse(obs["allowed_mask"][11:].any(), "no bets")
                    for name, values in shown.items():
                        seen = obs[name][:11] if name == "allowed_mask" else obs[name]
                        np.testing.assert_array_equal(seen, values[played], err_msg=name)
                    obs, reward, done, _, info = env.step(rows["action"].iloc[played])
                    played += 1
                self.assertAlmostEqual(reward, bet.net, 5)
            self.assertTrue(done)
            ruined += info["ruined"]
        self.assertEqual((session, played), (59, len(rows)))
        self.assertTrue(5 < ruined < 60, ruined)

    def test_the_guides_example_gives_what_the_simulator_does(self):
        guide = (Path(__file__).resolve().parents[3] / "docs/how-to-use.md").read_text(encoding="utf-8")
        section = guide.split("### Let the agent choose its bets")[1].split("\n## ")[0]
        blocks = [re.sub("(?m)^  ", "", b) if b.startswith("  ") else b
                  for b in re.findall(r"```python\n(.*?)```", section, re.S)]
        self.assertEqual(len(blocks), 4)
        scope, out, folder = {}, io.StringIO(), os.getcwd()
        with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(out):
            os.chdir(tmp)
            try:
                for block in blocks:
                    exec(block, scope)
            finally:
                os.chdir(folder)
        mine, simulators = out.getvalue().splitlines()
        self.assertEqual(mine, simulators)
        self.assertRegex(mine, r"^-?\d+\.\d units in 100 sessions")

        # The guide's last environment lets the agent sit out. [FR-RUN-022]
        _, info = scope["env"].reset(seed=1)
        self.assertEqual(info["action_mask"][bjsim.gym.BET], 1)

        env = scope["LogGrowth"](gymnasium.make("bjsim/Blackjack-v0", choose_bets=True, bankroll={"units": 50}))
        for seed in range(5):
            obs, info = env.reset(seed=seed)
            growth, done = 0.0, False
            while not done:
                obs, reward, done, _, info = env.step(scope["policy"](obs, info["action_mask"]))
                growth += reward
            self.assertAlmostEqual(growth, math.log(max(info["bankroll"], 0.1) / 50), 9)


if __name__ == "__main__":
    unittest.main()
