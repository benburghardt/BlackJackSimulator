"""The trainer script and the model that ships. Skipped without pyarrow.
[FR-STRAT-027] [FR-STRAT-031]"""

import contextlib
import importlib.util
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

import bjsim

ROOT = Path(__file__).resolve().parents[3]
SHIPPED = ROOT / "strategies" / "trained_6d_s17.json"


@unittest.skipUnless(importlib.util.find_spec("pyarrow"), "needs the parquet extra")
class TrainPlayerTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        sys.path.insert(0, str(ROOT / "notebooks"))
        cls.addClassCleanup(sys.path.remove, str(ROOT / "notebooks"))
        import train_player

        cls.t = train_player
        cls.tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.tmp.cleanup)
        cls.model = Path(cls.tmp.name) / "small.json"
        cls.train(cls.model)

    @classmethod
    def train(cls, path):
        argv, sys.argv = sys.argv, ["train_player.py", "-o", str(path), "--rounds", "1e5", "--seed", "77"]
        try:
            with contextlib.redirect_stdout(io.StringIO()):
                cls.t.main()
        finally:
            sys.argv = argv

    def test_the_simulator_plays_what_the_script_calculates(self):
        # `loss_on_own_path` stops at the first decision that differs. Small as it
        # is, the model leaves some hands to basic strategy, so those count too.
        player = self.t.Player.load(self.model)
        self.assertLess(player.known.sum(), self.t.FITS)
        for model in (self.model, SHIPPED):
            player = self.t.Player.load(model)
            loss, error = self.t.loss_on_own_path(player, model, 20_000, 501)
            self.assertTrue(0 <= loss < 0.001, loss)

    def test_a_small_training_run_already_beats_basic_strategy(self):
        closed, _ = self.t.gap_closed(self.t.Player.load(self.model), 50_000, 502)
        self.assertGreater(closed, 0.5)

    def test_training_again_gives_the_same_model(self):
        again = Path(self.tmp.name) / "again" / "small.json"
        again.parent.mkdir()
        self.train(again)
        first, second = (json.loads(p.read_text(encoding="utf-8")) for p in (self.model, again))
        self.assertEqual(first["training"], second["training"])
        a, b = self.t.Player.load(self.model), self.t.Player.load(again)
        self.assertTrue((a.known == b.known).all())
        difference = abs(a.weights - b.weights)[a.known].max()
        self.assertLess(difference, 1e-3)

    def test_no_seed_is_used_for_two_purposes(self):
        t = self.t

        def training(size):
            return [s for table in t.tables_of(**size) for _, s in t.batches(table["rounds"], table["first_seed"])]

        def exam(size):
            return [size["seed"] + i for i in range(4)]

        seeds = [*training(t.TRAINING), *training(t.FULL_TRAINING), t.HELD_OUT["seed"], *exam(t.EXAM), *exam(t.FULL_EXAM)]
        self.assertEqual(len(seeds), len(set(seeds)))
        # As written in FR-STRAT-031 before the model was trained.
        self.assertEqual(t.FULL_EXAM, {"rounds": 1_000_000, "raw_rounds": 100_000_000, "seed": 169_000_001})

    def test_the_shipped_model_is_the_full_one_for_its_rules(self):
        model = json.loads(SHIPPED.read_text(encoding="utf-8"))
        self.assertEqual(model["rules"], {**self.t.RULES, "seats": 1})
        self.assertEqual(model["training"]["tables"], self.t.tables_of(**self.t.FULL_TRAINING))
        self.assertNotIn("dirty", model["training"]["simulator_commit"])
        self.assertNotIn(b"\r", SHIPPED.read_bytes())

    def test_a_model_can_sit_beside_an_agent(self):
        path = os.path.relpath(SHIPPED).replace("\\", "/")
        env = bjsim.Env(rules={"surrender": "late"}, seats=[{"strategy": "agent"}, {"strategy": path}], seed=3)
        for _ in range(20):
            env.reset()
            done = False
            while not done:
                _, _, done, _ = env.step("S")
        with self.assertRaisesRegex(ValueError, "surrender"):
            bjsim.Env(seats=[{"strategy": "agent"}, {"strategy": path}])


if __name__ == "__main__":
    unittest.main()
