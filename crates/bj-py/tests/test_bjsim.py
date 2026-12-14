"""Python binding tests. Run from the repo root after `pip install -e crates/bj-py`:

    python -m unittest discover -s crates/bj-py/tests -v
"""

import tempfile
import unittest
from pathlib import Path

import bjsim

ROOT = Path(__file__).resolve().parents[3]


class RunTests(unittest.TestCase):
    """[FR-RUN-012]"""

    def test_plain_run_summary_and_paths(self):
        with tempfile.TemporaryDirectory() as tmp:
            res = bjsim.run(ROOT / "experiments/example.toml", rounds=2_000, threads=2, out=tmp)
            self.assertFalse(res.is_sweep)
            df = res.summary
            self.assertEqual(len(df), 2)
            self.assertEqual(list(df["rounds"]), [2_000, 2_000])
            self.assertEqual(res.hands_path, Path(tmp) / "hands")
            self.assertTrue(any(res.hands_path.glob("*.parquet")))
            self.assertEqual(res.manifest["experiment"]["rounds"], 2_000)

    def test_sweep_summary_has_param_columns(self):
        with tempfile.TemporaryDirectory() as tmp:
            res = bjsim.run(ROOT / "experiments/mistake_curve.toml", rounds=500, threads=2, out=tmp)
            self.assertTrue(res.is_sweep)
            df = res.summary
            self.assertEqual(len(df), 6)
            self.assertEqual(list(df["config_id"]), list(range(6)))
            self.assertEqual(
                list(df["seats[0].params.error_rate"]), [0.0, 0.01, 0.02, 0.05, 0.10, 0.20]
            )
            self.assertIsNone(res.hands_path)
            self.assertTrue((Path(tmp) / "summary.xlsx").exists())

    def test_bad_path_raises(self):
        with self.assertRaises(RuntimeError):
            bjsim.run("does/not/exist.toml")


class EnvTests(unittest.TestCase):
    """[FR-RUN-013]"""

    def make(self, seed=1):
        return bjsim.Env(
            rules={"decks": 6, "dealer_hits_soft_17": False},
            seats=[{"strategy": "agent"}, {"strategy": "book_card"}],
            seed=seed,
        )

    def play(self, env, episodes):
        total = 0.0
        for _ in range(episodes):
            obs = env.reset()
            done = False
            while not done:
                self.assertIn("S", obs["allowed"])
                action = "H" if obs["total"] < 17 else "S"
                obs, reward, done, info = env.step(action)
            self.assertIsNone(obs)
            self.assertIn("hands", info)
            total += reward
        return total

    def test_episode_loop(self):
        env = self.make()
        obs = env.reset()
        for key in ("cards", "total", "dealer_up", "allowed", "true_count", "remaining_by_rank"):
            self.assertIn(key, obs)
        self.assertEqual(len(obs["remaining_by_rank"]), 10)
        self.play(env, 500)

    def test_deterministic_by_seed(self):
        self.assertEqual(self.play(self.make(7), 300), self.play(self.make(7), 300))

    def test_action_codes_and_errors(self):
        env = self.make()
        obs = env.reset()
        with self.assertRaises(ValueError):
            env.step("X")
        with self.assertRaises(ValueError):
            env.step(9)
        if "P" not in obs["allowed"]:
            with self.assertRaises(ValueError):
                env.step("P")
        env.step(1)  # stand by code

    def test_config_errors(self):
        with self.assertRaises(ValueError):
            bjsim.Env(seats=[{"strategy": "book_card"}])
        with self.assertRaises(ValueError):
            bjsim.Env(rules={"no_such_rule": 1})
        with self.assertRaises(ValueError):
            bjsim.Env(seats=[{"strategy": "agent"}, {"strategy": "oracle_shoe"}])

    def test_noisy_neighbour_params(self):
        env = bjsim.Env(
            seats=[{"strategy": "noisy", "params": {"base": "book_card", "error_rate": 0.1}},
                   {"strategy": "agent"}],
            seed=3,
        )
        self.assertEqual(env.agent_seat, 1)
        self.play(env, 50)


if __name__ == "__main__":
    unittest.main()
