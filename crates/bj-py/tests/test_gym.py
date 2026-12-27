"""The Gymnasium environment. Skipped without the ``gym`` extra. [FR-RUN-017]"""

import importlib.util
import math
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


if __name__ == "__main__":
    unittest.main()
