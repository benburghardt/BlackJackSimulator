"""The bettor's trainer script and the model that ships. Skipped without pyarrow.
[FR-BET-012] [FR-BET-013] [FR-BET-014]"""

import contextlib
import hashlib
import importlib.util
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SHIPPED = ROOT / "strategies" / "trained_6d_s17_bets.json"


@unittest.skipUnless(importlib.util.find_spec("pyarrow"), "needs the parquet extra")
class TrainBettorTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        sys.path.insert(0, str(ROOT / "notebooks"))
        cls.addClassCleanup(sys.path.remove, str(ROOT / "notebooks"))
        import numpy
        import train_bettor

        cls.np, cls.t = numpy, train_bettor
        tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(tmp.cleanup)
        cls.model = Path(tmp.name) / "small.json"
        cls.train(cls.model)

    @classmethod
    def train(cls, path):
        with contextlib.redirect_stdout(io.StringIO()):
            model = cls.t.train(starts=150, seed=77, rounds=200_000, rounds_seed=78)
        cls.t.write(model, path, "small", {})

    def test_the_simulator_bets_what_the_script_calculates(self):
        np, t = self.np, self.t
        columns = ["remaining_by_rank", "bankroll_start", "initial_bet"]
        for path in (self.model, SHIPPED):
            model = json.loads(path.read_text(encoding="utf-8"))
            bettor = f'{{ type = "trained", model = {json.dumps(path.as_posix())} }}'
            raised = 0
            for table in t.bets(t.seats(2, t.PLAYER, bettor), 100_000, 501, columns, t.bankroll(300)):
                cards = t.unseen(table)
                edge, variance = (t.terms(cards) @ np.array(model[what]) for what in ("edge", "variance"))
                bankroll = table["bankroll_start"].to_numpy()
                bet = np.floor(0.5 * bankroll * edge / variance + 1e-9)
                bet[(edge <= 0) | (variance <= 0) | (cards.sum(axis=1) < model["min_unseen"])] = 0
                most = np.minimum(t.MAX_BET, np.floor(bankroll))
                bet = np.clip(bet, t.MIN_BET, most)
                np.testing.assert_array_equal(bet, table["initial_bet"].to_numpy())
                raised += (bet > 1).sum()
            self.assertGreater(raised, 1000)

    def test_training_again_gives_the_same_model(self):
        again = self.model.with_name("again.json")
        self.train(again)
        self.assertEqual(again.read_bytes(), self.model.read_bytes())

    def test_an_exam_measures_everything_and_fails_a_poor_model(self):
        poor = json.loads(self.model.read_text(encoding="utf-8"))
        poor["edge"] = [-w for w in poor["edge"]]
        path = self.model.with_name("poor.json")
        path.write_text(json.dumps(poor), encoding="utf-8")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            passed = self.t.exam(path, starts=60, starts_of_7=60, rounds=1_000_000, growth_rounds=500_000,
                                 counter_rounds=10_000, money_rounds=10_000, seed=500)
        self.assertFalse(passed)
        for line in ("edge: NOT PASSED", "SCORE: NOT PASSED", "ruin: PASSED", "growth: NOT PASSED", "affordable: PASSED"):
            self.assertIn(line, out.getvalue())

    def test_no_seed_is_used_twice(self):
        t = self.t
        runs = []

        def add(first, rounds=1):
            runs.extend(range(first, first + -(-rounds // t.BATCH)))

        for sizes in (t.TRAINING, t.FULL_TRAINING):
            add(sizes["seed"]), add(sizes["seed"] + 100_000)
            add(sizes["rounds_seed"], sizes["rounds"]), add(sizes["rounds_seed"] + 100_000, sizes["rounds"] // 10)
        add(t.HELD_OUT["seed"])
        for sizes in (t.EXAM, t.FULL_EXAM):
            at = {part: sizes["seed"] + offset for part, offset in t.SEEDS.items()}
            add(at["edge"]), add(at["edge_of_7"])
            add(at["growth"], sizes["growth_rounds"]), add(at["kelly_growth"], sizes["growth_rounds"])
            runs += [at["runs"] + i for i in range(7)] + [at["money"] + i for i in range(3)]
        for sizes in (t.TUNED, t.FULL_TUNED):
            add(sizes["seed"])
            for i in range(5):
                add(sizes["seed"] + 200_001 + i), add(sizes["seed"] + 210_000 + 1_000 * i, sizes["growth_rounds"])
        for sizes in (t.FRACTION_RUNS, t.FULL_FRACTION_RUNS):
            for i in range(len(t.FRACTIONS)):
                add(sizes["seed"] + 200_001 + i), add(sizes["seed"] + 210_000 + 1_000 * i, sizes["session_rounds"])
        for sizes in (t.SIT_OUT_RUNS, t.FULL_SIT_OUT_RUNS):
            for i in range(2 * len(t.SIT_OUT)):
                add(sizes["seed"] + 200_001 + i), add(sizes["seed"] + 210_000 + 1_000 * i, sizes["session_rounds"])
        for sizes in (t.TABLE_SIZE_RUNS, t.FULL_TABLE_SIZE_RUNS):
            for i in range(2 * len(t.TABLE_SIZES)):
                add(sizes["seed"] + 200_001 + i)
        self.assertEqual(len(runs), len(set(runs)))

    def test_the_tuned_count_bets_follow_the_edge(self):
        """[FR-BET-014]"""
        t = self.t
        base, slope = t.edge_by_count(starts=300, seed=600)
        # The rule of thumb is half a percent for each count; this player gets more of it.
        self.assertAlmostEqual(base, -0.003, delta=0.0015)
        self.assertAlmostEqual(slope, 0.007, delta=0.0015)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            t.tuned(SHIPPED, starts=60, seed=700, rounds=500_000, growth_rounds=500_000)
        for bettor in ("tuned kelly", "early spread", "kelly", "spread"):
            self.assertIn(f"  over {bettor}", out.getvalue())

    def test_a_larger_fraction_leaves_the_minimum_with_little_money(self):
        """[FR-BET-014]"""
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.t.fractions(SHIPPED, rounds=200_000, session_rounds=100_000, seed=900)
        rows = [line.split() for line in out.getvalue().splitlines()[2:]]
        self.assertEqual([(int(r[0].replace(",", "")), float(r[1])) for r in rows], self.t.FRACTIONS)
        bet = {(r[0], r[1]): float(r[5]) for r in rows}
        self.assertLess(bet["200", "0.5"], 1.2)
        self.assertGreater(bet["200", "2.5"], 1.7)

    def test_sitting_out_is_compared_per_round_at_the_table(self):
        """[FR-BET-016]"""
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.t.sitting_out(SHIPPED, rounds=200_000, session_rounds=100_000, seed=950)
        rows = [line.split("fraction = ")[1].split() for line in out.getvalue().splitlines() if "fraction = " in line]
        self.assertEqual(len(rows), sum(case is not None for _, _, *both in self.t.SIT_OUT for case in both))
        for _, sits_out, net, _, _, net_played, _, _, played, *_ in rows:
            played = float(played.rstrip("%")) / 100
            self.assertAlmostEqual(float(net), float(net_played) * played, delta=0.05)
            self.assertTrue(played == 1 if sits_out == "no" else 0.2 < played < 0.4, played)

    def test_sitting_out_is_compared_by_table_size(self):
        """[FR-BET-016]"""
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.t.table_sizes(SHIPPED, rounds=200_000, seed=970)
        rows = [line.split() for line in out.getvalue().splitlines()[2:] if "gains" not in line]
        shown = [(int(r[0].replace(",", "")), float(r[1]), int(r[2])) for r in rows]
        self.assertEqual(shown, [case for case in self.t.TABLE_SIZES for _ in range(2)])
        for row in rows:
            played = float(row[7].rstrip("%")) / 100
            self.assertTrue(played == 1 if row[3] == "no" else 0.25 < played < 0.4, played)

    def test_the_shipped_model_says_where_it_comes_from(self):
        model = json.loads(SHIPPED.read_text(encoding="utf-8"))
        training = model["training"]
        self.assertEqual({k: training[k] for k in self.t.FULL_TRAINING}, self.t.FULL_TRAINING)
        self.assertIn(hashlib.sha256(self.t.PLAYER.read_bytes()).hexdigest(), training["variance_from"])
        self.assertGreater(training["held_out"]["variance_explained"], 0.95)
        self.assertFalse(training["simulator_commit"].endswith("-dirty"))


if __name__ == "__main__":
    unittest.main()
