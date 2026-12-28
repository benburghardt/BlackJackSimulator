"""Python binding tests. Run from the repo root after `pip install -e crates/bj-py`:

    python -m unittest discover -s crates/bj-py/tests -v
"""

import contextlib
import csv
import importlib.util
import io
import math
import shutil
import statistics
import tempfile
import time
import unittest
import zipfile
from pathlib import Path
from xml.etree import ElementTree

import bjsim

ROOT = Path(__file__).resolve().parents[3]


def first_sheet(path):
    return sheet_cells(path, 1)


def sheet_table(path, name):
    """A sheet's rows as dicts by column header; empty cells are left out."""
    with zipfile.ZipFile(path) as z:
        ns = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
        names = [s.get("name") for s in ElementTree.fromstring(z.read("xl/workbook.xml")).iter(ns + "sheet")]
    rows = {}
    for address, value in sheet_cells(path, names.index(name) + 1).items():
        column = address.rstrip("0123456789")
        rows.setdefault(int(address[len(column):]), {})[column] = value
    header = rows.pop(1)
    return [{header[c]: v for c, v in row.items()} for _, row in sorted(rows.items())]


def sheet_cells(path, number):
    """Cell values of a workbook's nth sheet, by address."""
    ns = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
    with zipfile.ZipFile(path) as z:
        strings = [
            "".join(t.text or "" for t in si.iter(ns + "t"))
            for si in ElementTree.fromstring(z.read("xl/sharedStrings.xml"))
        ]
        sheet = ElementTree.fromstring(z.read(f"xl/worksheets/sheet{number}.xml"))
    cells = {}
    for c in sheet.iter(ns + "c"):
        v = c.find(ns + "v")
        if v is not None:
            cells[c.get("r")] = strings[int(v.text)] if c.get("t") == "s" else v.text
    return cells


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

    def test_overview_agreement_with_basic_computed(self):
        """[FR-IO-018]"""
        text = """
[experiment]
name = "agreement"
rounds = 2000
seed = 1
[rules]
dealer_hits_soft_17 = true
surrender = "late"
[[seats]]
strategy = "basic_computed"
[[seats]]
strategy = "book_card"
[output]
excel_summary = true
"""
        with tempfile.TemporaryDirectory() as tmp:
            config = Path(tmp) / "agreement.toml"
            config.write_text(text)
            res = bjsim.run(config, threads=2, out=str(Path(tmp) / "out"))
            overview = first_sheet(res.summary_path)
        self.assertEqual(overview["X1"], "basic_computed Agreement")
        self.assertEqual(overview["Y1"], "Shoes")
        self.assertGreater(float(overview["Y2"]), 0)
        self.assertLess(float(overview["AA2"]), float(overview["Z2"]))
        self.assertLess(float(overview["Z2"]), float(overview["AB2"]))
        self.assertEqual(float(overview["X2"]), 1.0)
        self.assertEqual(float(overview["W3"]), 1.0)
        self.assertTrue(0.85 < float(overview["X3"]) < 1.0, overview["X3"])

    def test_rounds_sat_out_are_told_from_rounds_played(self):
        """[FR-BET-016] [FR-IO-030]"""
        text = """
[experiment]
name = "sit_out"
rounds = 20000
seed = 1
chunk_rounds = 2000
[betting]
sit_out = %s
dollars_per_unit = 10
[bankroll]
units = 100
session_rounds = 200
[[seats]]
strategy = "basic_computed"
bettor = "kelly"
[[seats]]
strategy = "basic_computed"
[output]
bets = "csv"
excel_summary = true
"""
        near = self.assertAlmostEqual
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "s.toml"
            path.write_text(text % "false")
            res = bjsim.run(path, out=str(Path(tmp) / "off"))
            self.assertNotIn("rounds_sat_out", res.summary)
            self.assertNotIn("sit_out", res.manifest["seats"][0])
            for sheet in ("Betting", "Count_buckets", "Overview"):
                self.assertNotIn("Sat Out", " ".join(sheet_table(res.summary_path, sheet)[0]))

            path.write_text(text % "true")
            res = bjsim.run(path, out=str(Path(tmp) / "on"))
            with open(Path(tmp) / "on/bets_csv/part-000000.csv", newline="") as f:
                first = [r for r in csv.DictReader(f) if r["seat"] == "0"]
            overview, betting, counts = (
                sheet_table(res.summary_path, s) for s in ("Overview", "Betting", "Count_buckets")
            )
        self.assertEqual({float(r["net"]) for r in first if float(r["initial_bet"]) == 0}, {0.0})
        self.assertGreater(sum(float(r["initial_bet"]) == 0 for r in first), 1000)

        kelly, flat = (res.summary.iloc[i] for i in (0, 1))
        seat = res.manifest["seats"][0]
        self.assertEqual((flat["rounds_sat_out"], flat["rounds_played"]), (0, flat["rounds"]))
        self.assertGreater(kelly["rounds_sat_out"], 10_000)
        self.assertEqual(kelly["rounds_played"] + kelly["rounds_sat_out"], kelly["rounds"])
        near(kelly["mean_net"] * kelly["rounds"], kelly["net_per_round_played"] * kelly["rounds_played"], 6)
        self.assertLess(kelly["net_per_round_played_ci_95_lower"], kelly["net_per_round_played"])
        self.assertEqual(seat["sit_out"]["rounds_sat_out"], kelly["rounds_sat_out"])
        # The bets table has a row for every round at the table.
        self.assertEqual(res.manifest["tables"]["bets"]["rows"], kelly["rounds"] + flat["rounds"])

        self.assertEqual(float(overview[0]["Rounds"]), kelly["rounds"])
        near(float(overview[0]["Mean Net"]), kelly["mean_net"], 9)
        near(float(betting[0]["Mean Net ($)"]), 10 * kelly["mean_net"], 9)
        self.assertEqual(float(betting[0]["Rounds"]), kelly["rounds"])
        self.assertEqual(float(betting[0]["Rounds Played"]), kelly["rounds_played"])
        self.assertEqual(float(betting[0]["Rounds Sat Out"]), kelly["rounds_sat_out"])
        near(float(betting[0]["Share Played"]), kelly["rounds_played"] / kelly["rounds"], 9)
        near(float(betting[0]["Net/Round Played"]), kelly["net_per_round_played"], 9)
        self.assertEqual(sum(float(r["S0 N Sat Out"]) for r in counts), kelly["rounds_sat_out"])
        self.assertEqual(sum(float(r["S1 N Sat Out"]) for r in counts), 0)

    def test_a_seat_that_never_bets_has_no_returns(self):
        """[FR-BET-016] [FR-IO-009]"""
        text = """
[experiment]
name = "watcher"
rounds = 2000
seed = 1
[betting]
sit_out = true
[[seats]]
strategy = "basic_computed"
bettor = { type = "spread", units = 0, steps = [[1000, 1]] }
[[seats]]
strategy = "basic_computed"
[output]
excel_summary = true
"""
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "w.toml"
            path.write_text(text)
            res = bjsim.run(path, out=str(Path(tmp) / "out"))
            overview, betting, sweep = (sheet_table(res.summary_path, s) for s in ("Overview", "Betting", "Sweep"))
        watcher = res.summary.iloc[0]
        self.assertEqual((watcher["rounds"], watcher["rounds_played"], watcher["mean_net"]), (2000, 0, 0))
        for name, rows in (("Overview", overview), ("Betting", betting), ("Sweep", sweep)):
            returns = [column for column in rows[1] if column.startswith("Return")]
            self.assertTrue(returns, name)
            for column in returns:
                self.assertNotIn(column, rows[0], name)

    def test_workbook_reports_betting(self):
        """[FR-IO-021] [FR-IO-010] [FR-IO-013] [FR-IO-015]"""
        text = """
[experiment]
name = "bets"
rounds = 20000
seed = 1
chunk_rounds = 2000
[betting]
dollars_per_unit = 10
%s
[[seats]]
strategy = "basic_computed"
bettor = "spread"
[[seats]]
strategy = "basic_computed"
bettor = { type = "flat", units = 2 }
[output]
excel_summary = true
"""
        near = self.assertAlmostEqual
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "bets.toml"
            for name, bankroll in (("free", ""), ("sessions", "[bankroll]\nunits = 60\nsession_rounds = 200")):
                path.write_text(text % bankroll)
                res = bjsim.run(path, out=str(Path(tmp) / name))
                betting = sheet_table(res.summary_path, "Betting")
                sweep = sheet_table(res.summary_path, "Sweep")
                seats = res.summary
                for i, (sheet, line) in enumerate(zip(betting, sweep)):
                    s = seats.iloc[i]
                    for column, key in (
                        ("Return/Initial Bet", "return_per_initial_bet"), ("N0", "n0"), ("SCORE", "score"),
                        ("Risk of Ruin", "risk_of_ruin"), ("Mean Drawdown", "mean_drawdown"),
                    ):
                        for suffix, ending in (("", ""), (" CI Lower", "_ci_95_lower"), (" CI Upper", "_ci_95_upper")):
                            value = s[key + ending]
                            self.assertEqual(column + suffix in sheet, not math.isnan(value), column)
                            if not math.isnan(value):
                                near(float(sheet[column + suffix]), value, 9)
                    near(float(sheet["Mean Initial Bet"]), s["mean_initial_bet"], 9)
                    near(float(sheet["Mean Net ($)"]), 10 * s["mean_net"], 9)
                    near(float(line["Return/Initial Bet"]), s["return_per_initial_bet"], 9)
                    near(float(line["95% CI Lower"]), s["return_per_initial_bet_ci_95_lower"], 9)
                    near(float(line["95% CI Upper"]), s["return_per_initial_bet_ci_95_upper"], 9)
                    self.assertEqual("Risk of Ruin" in line, name == "sessions")

                [pair] = sheet_table(res.summary_path, "Compare")
                near(
                    float(pair["Return Diff (A−B)"]),
                    seats["return_per_initial_bet"][0] - seats["return_per_initial_bet"][1], 9,
                )
                width = lambda low, high: float(high) - float(low)
                apart = math.hypot(*(
                    width(s["return_per_initial_bet_ci_95_lower"], s["return_per_initial_bet_ci_95_upper"])
                    for _, s in seats.iterrows()
                ))
                # They share the dealer's cards, so their difference is surer.
                self.assertLess(width(pair["CI Lower"], pair["CI Upper"]), 0.95 * apart)

                buckets = {b["TC Bucket"]: b for b in sheet_table(res.summary_path, "Count_buckets")}
                near(float(buckets["0"]["S0 Mean Bet"]), 1.0)
                if name == "free":
                    near(float(buckets["4"]["S0 Mean Bet"]), 6.0, delta=2.0)
                    near(float(buckets["4"]["S1 Mean Bet"]), 2.0)

    def test_workbook_reports_situations_with_their_uncertainty(self):
        """[FR-IO-011] [FR-IO-012]"""
        text = """
[experiment]
name = "situations"
rounds = 150000
seed = 1
[rules]
surrender = "late"
[[seats]]
strategy = "explore"
base = "basic_computed"
[[seats]]
strategy = "explore"
base = "dealer_mimic"
[[seats]]
strategy = "explore"
base = "basic_computed"
scope = "all"
[output]
hands = "csv"
excel_summary = true
"""
        ups = ["2", "3", "4", "5", "6", "7", "8", "9", "10", "A"]
        actions = ["Hit", "Stand", "Double", "Split", "Surrender"]
        seats = [{}, {}, {}]
        with tempfile.TemporaryDirectory() as tmp:
            config = Path(tmp) / "situations.toml"
            config.write_text(text)
            res = bjsim.run(config, threads=2, out=str(Path(tmp) / "out"))
            grids = [sheet_table(res.summary_path, f"EV_seat{s}_explore") for s in range(3)]
            plays = [sheet_table(res.summary_path, f"ActionEV_s{s}_explore") for s in range(3)]
            for part in sorted((Path(tmp) / "out/hands_csv").glob("*.csv")):
                with open(part, newline="") as f:
                    for h in csv.DictReader(f):
                        key = (h["chunk_id"], h["round_in_chunk"])
                        r = seats[int(h["seat"])].setdefault(key, {"net": 0.0})
                        r["net"] += float(h["net"]) / float(h["initial_bet"])
                        if h["hand_idx"] == "0":
                            up = "A" if h["dealer_up"] == "1" else h["dealer_up"]
                            r["cell"] = (h["start_class"], up)
                            r["first"] = h["actions"][:1]

        def interval(values):
            return 1.96 * statistics.stdev(values) / math.sqrt(len(values))

        doubts = set()
        for rounds, grid, table in zip(seats, grids, plays):
            cells = {}
            for r in rounds.values():
                cells.setdefault(r["cell"], []).append((r["first"], r["net"]))
            self.assertEqual(sum(int(row.get("N Overall", 0)) for row in grid), 150_000)
            for row in grid:
                for up in ups:
                    nets = [net for _, net in cells.get((row["Start Class"], up), [])]
                    self.assertEqual(int(row.get(f"N {up}", 0)), len(nets))
                    if nets:
                        self.assertAlmostEqual(float(row[up]), statistics.fmean(nets), places=6)
            for row in table:
                tried = {}
                for code, net in cells[row["Start Class"], row["Dealer Up"]]:
                    tried.setdefault(code, []).append(net)
                results = {}
                for name, code in zip(actions, "HSDPR"):
                    nets = tried.get(code, [])
                    self.assertEqual(int(row.get(f"{name} N", 0)), len(nets))
                    if len(nets) > 1:
                        half = float(row[f"{name} CI±"])
                        self.assertAlmostEqual(half, interval(nets), places=6)
                        results[name] = (float(row[f"{name} EV"]), half, len(nets))
                best, clear = row.get("Best Action", ""), row["Best Is Clear"]
                if table is not plays[0]:
                    # Later plays too poor to say what the first is worth.
                    self.assertEqual(best, "")
                    self.assertTrue(clear.startswith("Not ranked"), clear)
                    self.assertFalse([k for k in row if k.startswith("Matches")])
                    continue
                doubts.add(clear)
                if clear == "Yes":
                    ev, half, _ = results.pop(best)
                    self.assertTrue(all(n >= 100 and e + h < ev - half for e, h, n in results.values()), row)
                else:
                    self.assertTrue(best == "" or best.endswith("?"), row)
        self.assertEqual(doubts, {"Yes", "No: intervals overlap", "No: few samples"})

        self.assertIn("dealer_mimic", plays[1][0]["Best Is Clear"])
        self.assertIn("scope", plays[2][0]["Best Is Clear"])

        twenty = next(r for r in plays[0] if (r["Start Class"], r["Dealer Up"]) == ("P10", "10"))
        self.assertEqual((twenty["Best Action"], twenty["Best Is Clear"]), ("Stand", "Yes"))
        for chart in ("Book Card", "Basic Computed", "Base Chart"):
            self.assertEqual(twenty[f"Matches {chart}"], "Yes")

    def test_chart_evs(self):
        """[FR-STRAT-011]"""
        evs = bjsim.chart_evs({"surrender": "late"}).set_index(["p_total", "p_soft", "p_pair", "dealer_up"])
        self.assertEqual(len(evs), 370)
        self.assertEqual(evs.loc[(16, False, True, 6)].idxmax(), "P")
        self.assertEqual(evs.loc[(16, False, False, 10)].idxmax(), "R")
        self.assertEqual(evs.loc[(11, False, False, 6)].idxmax(), "D")
        self.assertTrue(math.isnan(bjsim.chart_evs()["R"].max()))
        with self.assertRaises(ValueError):
            bjsim.chart_evs({"decks": 0})

    def test_columns_have_roles(self):
        """[FR-IO-020]"""
        every = bjsim.columns("decisions")
        roles = {r: bjsim.columns("decisions", role=r) for r in ("key", "feature", "action", "reference", "outcome")}
        self.assertEqual(sorted(every), sorted(sum(roles.values(), [])))
        self.assertTrue(all(c.startswith("out_") for c in roles["outcome"]))
        self.assertIn("remaining_by_rank", roles["feature"])
        with self.assertRaises(ValueError):
            bjsim.columns("decisions", role="label")
        with self.assertRaises(ValueError):
            bjsim.columns("shoes")

    def test_row_files_and_run_id(self):
        """[FR-IO-006] [FR-IO-023]"""
        import pandas as pd

        text = (
            '[experiment]\nname = "f"\nrounds = 300\nseed = 1\nchunk_rounds = 100\n'
            '[[seats]]\nstrategy = "random"\n[output]\nhands = "%s"\n'
        )
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "f.toml"
            path.write_text(text % "both")
            both = bjsim.run(path, out=str(Path(tmp) / "both"))
            self.assertEqual([f.suffix for f in both.hands_files], [".parquet"] * 3)
            self.assertEqual(len(list(both.hands_path.iterdir())), 3)
            self.assertEqual(both.decisions_files, [])
            self.assertIsNone(both.decisions_path)
            path.write_text(text % "csv" + '[sweep]\n"rules.decks" = [1, 2]\n')
            swept = bjsim.run(path, out=str(Path(tmp) / "swept"))
            self.assertEqual(len(swept.hands_files), 6)
            rows = pd.concat(pd.read_csv(f) for f in swept.hands_files)
            self.assertEqual(set(rows["run_id"]), {swept.run_id})
            self.assertEqual({p["manifest"]["run_id"] for p in swept.points}, {swept.run_id})
            self.assertRegex(swept.manifest["git_commit"], "^([0-9a-f]{40}(-dirty)?|unknown)$")

    def test_missing_rows_are_an_error(self):
        """[FR-IO-026]"""
        text = (
            '[experiment]\nname = "m"\nrounds = 300\nseed = 1\nchunk_rounds = 100\n'
            '[[seats]]\nstrategy = "book_card"\n[output]\nhands = "both"\ndecisions = "csv"\nbets = "parquet"\n'
            '[sweep]\n"rules.decks" = [1, 2]\n'
        )
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "m.toml"
            path.write_text(text)
            res = bjsim.run(path, out=str(Path(tmp) / "out"))
            tables = res.points[1]["manifest"]["tables"]
            self.assertEqual(tables["hands"]["parquet"]["files"], 3)
            with open(res.decisions_files[0], encoding="utf-8") as f:
                self.assertGreater(len(f.readlines()), 1)
            # The lists hold Parquet, so the CSV copy may go.
            shutil.rmtree(Path(res.points[0]["output_dir"]) / "hands_csv")
            self.assertEqual(len(res.hands_files), 6)
            mine = Path(res.points[0]["output_dir"]) / "hands" / "mine.parquet"
            mine.write_bytes(b"")
            with self.assertRaisesRegex(RuntimeError, "4 files, but the run wrote only 3: take out"):
                res.hands_files
            mine.unlink()
            res.hands_files[4].unlink()
            with self.assertRaisesRegex(RuntimeError, "hands table is not as the run wrote it.*point-001.*2 files.*wrote 3"):
                res.hands_files
            with self.assertRaisesRegex(RuntimeError, "not as the run wrote it"):
                res.hands_path
            cut = res.decisions_files[0]
            cut.write_bytes(cut.read_bytes()[:-20])
            with self.assertRaisesRegex(RuntimeError, "cut short"):
                res.decisions_files
            cut = res.bets_files[0]
            cut.write_bytes(cut.read_bytes()[:-20])
            with self.assertRaisesRegex(RuntimeError, "bets table is not as the run wrote it.*cut short"):
                res.bets_files
            cut.unlink()
            with self.assertRaisesRegex(RuntimeError, "bets table is not as the run wrote it.*2 files.*wrote 3"):
                res.bets_path

    def test_manifest_holds_every_setting(self):
        """[FR-IO-025]"""
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "s.toml"
            path.write_text('[experiment]\nname = "s"\nrounds = 100\nseed = 1\n[[seats]]\nstrategy = "random"\n')
            config = bjsim.run(path).manifest["resolved_config"]
        self.assertEqual(config["rules"]["decks"], 6)
        self.assertEqual(config["seats"][0]["params"]["p_insurance"], 0.5)

    def test_progress_is_shown_only_when_asked(self):
        """[FR-RUN-020]"""
        text = (
            '[experiment]\nname = "p"\nrounds = %d\nseed = 1\nchunk_rounds = 1000\nthreads = 1\n'
            '[[seats]]\nstrategy = "perfect_counter"\n'
        )
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "p.toml"
            path.write_text(text % 1000)
            # Enough rounds for about five seconds here.
            start = time.perf_counter()
            bjsim.run(path)
            path.write_text(text % int(1000 * max(1, 5 / (time.perf_counter() - start))))
            for progress in (False, True):
                shown = io.StringIO()
                with contextlib.redirect_stderr(shown):
                    bjsim.run(path, progress=progress)
                if progress:
                    self.assertRegex(shown.getvalue(), r"^\r\d+%, [\d,.]+ rounds/s, .* left")
                    self.assertTrue(shown.getvalue().endswith(" \r"))
                else:
                    self.assertEqual(shown.getvalue(), "")

    def test_a_directory_holds_one_run(self):
        """[FR-IO-024]"""
        text = (
            '[experiment]\nname = "u"\nrounds = %d\nseed = 1\nchunk_rounds = 100\n'
            '[[seats]]\nstrategy = "book_card"\n[output]\nhands = "csv"\n'
        )
        with tempfile.TemporaryDirectory() as tmp:
            path, out = Path(tmp) / "u.toml", Path(tmp) / "out"
            path.write_text(text % 200)
            first = bjsim.run(path, out=str(out))
            self.assertEqual(len(first.hands_files), 2)
            path.write_text(text % 100)
            with self.assertRaisesRegex(Exception, "out.*empty"):
                bjsim.run(path, out=str(out))
            self.assertEqual(len(first.hands_files), 2)
            # Emptied by hand and used again: the old result must not show the new rows.
            shutil.rmtree(out)
            second = bjsim.run(path, out=str(out))
            self.assertEqual(len(second.hands_files), 1)
            with self.assertRaisesRegex(RuntimeError, "another run"):
                first.hands_files

    @unittest.skipUnless(importlib.util.find_spec("pyarrow"), "needs the parquet extra")
    def test_tables_load_as_datasets(self):
        """[FR-IO-006] [FR-IO-020]"""
        import pandas as pd
        import pyarrow.dataset as ds

        text = (
            '[experiment]\nname = "d"\nrounds = 300\nseed = 1\nchunk_rounds = 100\n'
            '[[seats]]\nstrategy = "random"\n[output]\nhands = "both"\ndecisions = "both"\nbets = "both"\n'
            '[sweep]\n"rules.decks" = [1, 2]\n'
        )
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "d.toml"
            path.write_text(text)
            res = bjsim.run(path, out=str(Path(tmp) / "out"))
            table = ds.dataset([str(f) for f in res.decisions_files]).to_table()
            self.assertEqual(table.column_names, bjsim.columns("decisions"))
            for field in table.schema:
                role = field.metadata[b"bjsim.role"].decode()
                self.assertIn(field.name, bjsim.columns("decisions", role=role))
            self.assertEqual(set(table["config_id"].to_pylist()), {0, 1})
            # [FR-IO-030]
            bets = ds.dataset([str(f) for f in res.bets_files]).to_table()
            self.assertEqual(bets.column_names, bjsim.columns("bets"))
            self.assertEqual(bets.num_rows, 600)
            self.assertEqual(res.bets_path, res.output_dir)
            # A point's directory is a dataset too, with the CSV files beside it.
            first = pd.read_parquet(Path(res.points[0]["output_dir"]) / "hands")
            self.assertEqual(first["round_in_chunk"].max(), 99)
            self.assertAlmostEqual(
                (first["net"].astype(float) + first["insurance_net"]).sum() / 300, res.summary["mean_net"][0], 9
            )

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

    def test_bettor_and_bankroll(self):
        """[FR-BET-001] [FR-BET-006] [FR-BET-007]"""
        flat = {"strategy": "agent", "bettor": {"type": "flat", "units": 5}}
        env = bjsim.Env(seats=[flat], seed=2, bankroll={"units": 20, "session_rounds": 50})
        short = 0
        for _ in range(2000):
            obs, done = env.reset(), False
            short += "D" not in obs["allowed"] and len(obs["cards"]) == 2
            while not done:
                action = "D" if "D" in obs["allowed"] else ("H" if obs["total"] < 17 else "S")
                obs, reward, done, info = env.step(action)
            self.assertLessEqual(info["hands"][0]["bet"], 10.0)
            self.assertEqual(reward, sum(h["net"] for h in info["hands"]))
        self.assertGreater(short, 50)

        with self.assertRaisesRegex(ValueError, "minimum bet"):
            bjsim.Env(bankroll={"units": 0})
        with self.assertRaisesRegex(ValueError, "max_bet"):
            bjsim.Env(betting={"max_bet": 0})
        with self.assertRaisesRegex(ValueError, "unknown field"):
            bjsim.Env(betting={"maximum": 5})
        with self.assertRaisesRegex(ValueError, "bettor"):
            bjsim.Env(seats=[{"strategy": "agent", "bettor": "lucky"}])

    def test_betting_results(self):
        """[FR-BET-009] [FR-BET-010]"""
        text = """
[experiment]
name = "money"
rounds = 2000
seed = 4
chunk_rounds = 1000
%s
[[seats]]
strategy = "book_card"
bettor = "martingale"
[sweep]
"bankroll.units" = [20, 400]
"""
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "money.toml"
            path.write_text(text % "[bankroll]\nsession_rounds = 100\n[betting]\ndollars_per_unit = 25")
            res = bjsim.run(path)
            path.write_text(text.split("[sweep]")[0] % "")
            free = bjsim.run(path).summary.iloc[0]
        s = res.summary
        self.assertEqual(list(s["bankroll.units"]), [20, 400])
        self.assertEqual(list(s["sessions"]), [20, 20])
        self.assertGreater(s["risk_of_ruin"][0], s["risk_of_ruin"][1])
        for name in ("return_per_initial_bet", "risk_of_ruin", "mean_drawdown"):
            self.assertTrue((s[f"{name}_ci_95_lower"] <= s[name]).all(), name)
            self.assertTrue((s[f"{name}_ci_95_upper"] >= s[name]).all(), name)
        self.assertEqual(s["mean_drawdown_dollars"][0], 25 * s["mean_drawdown"][0])
        self.assertTrue((s["n0"].isna() == (s["mean_net"] <= 0)).all())
        self.assertEqual(free["sessions"], 0)
        self.assertTrue(math.isnan(free["risk_of_ruin"]) and math.isnan(free["mean_drawdown"]))
        self.assertNotIn("mean_net_dollars", free)

    def test_config_errors(self):
        with self.assertRaises(ValueError):
            bjsim.Env(seats=[{"strategy": "book_card"}])
        with self.assertRaises(ValueError):
            bjsim.Env(rules={"no_such_rule": 1})
        with self.assertRaises(ValueError):
            bjsim.Env(seats=[{"strategy": "agent"}, {"strategy": "oracle_shoe"}])

    def test_unknown_keys_are_rejected(self):
        """[FR-RUN-002] [FR-RUN-013]"""
        agent = {"strategy": "agent"}
        for neighbour, key in [
            ({"strategy": "book_card", "error_rate": 0.1}, "error_rate"),
            ({"strategy": "noisy", "params": {"base": "book_card", "eror_rate": 0.1}}, "eror_rate"),
            ({"strategy": "book_card", "params": 3}, "params"),
        ]:
            with self.assertRaisesRegex(ValueError, key):
                bjsim.Env(seats=[agent, neighbour])
        with self.assertRaisesRegex(ValueError, "base"):
            bjsim.Env(seats=[{"strategy": "agent", "base": "book_card"}])
        bjsim.Env(seats=[agent, {"strategy": "book_card", "params": None}])
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "typo.toml"
            path.write_text(
                '[experiment]\nname = "t"\nrounds = 10\nseed = 1\n[rules]\ndeck = 2\n'
                '[[seats]]\nstrategy = "book_card"\n'
            )
            with self.assertRaisesRegex(RuntimeError, "deck"):
                bjsim.run(path)

    def test_chart_warnings(self):
        """[FR-STRAT-022] [FR-STRAT-023]"""
        with tempfile.TemporaryDirectory() as tmp:
            chart = Path(tmp) / "s17.toml"
            chart.write_text('[meta]\napplies_to = { dealer_hits_soft_17 = false }\n')
            seats = [{"strategy": "agent"}, {"strategy": chart.as_posix()}]
            with self.assertWarnsRegex(UserWarning, "dealer_hits_soft_17 = true"):
                bjsim.Env(rules={"dealer_hits_soft_17": True}, seats=seats)
            config = Path(tmp) / "run.toml"
            config.write_text(
                f'[experiment]\nname = "w"\nrounds = 10\nseed = 1\n[[seats]]\nstrategy = "{chart.as_posix()}"\n'
            )
            with self.assertWarnsRegex(UserWarning, "filled in by default: hard 4"):
                bjsim.run(config)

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
