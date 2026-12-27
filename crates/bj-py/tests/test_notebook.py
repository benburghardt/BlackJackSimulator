"""The example notebook, run with fewer rounds. Skipped without its extras.
[FR-RUN-018] [FR-IO-020]"""

import importlib.util
import json
import sys
import unittest
import warnings
from pathlib import Path

NOTEBOOKS = Path(__file__).resolve().parents[3] / "notebooks"
HAS_EXTRAS = all(importlib.util.find_spec(m) for m in ("pyarrow", "matplotlib"))
SMALLER = {"ROUNDS = 1_000_000 ": "ROUNDS = 50_000 ", "LEARNING_ROUNDS = 20_000_000 ": "LEARNING_ROUNDS = 5_000_000 "}


@unittest.skipUnless(HAS_EXTRAS, "needs the notebook extra")
class NotebookTests(unittest.TestCase):
    def test_runs_and_finds_most_of_basic_strategy(self):
        import matplotlib

        matplotlib.use("Agg")
        cells = json.loads((NOTEBOOKS / "explore_a_run.ipynb").read_text(encoding="utf-8"))["cells"]
        code = ["".join(c["source"]) for c in cells if c["cell_type"] == "code"]
        self.assertFalse(any(c.get("outputs") for c in cells), "commit it without output")
        for old, new in SMALLER.items():
            self.assertIn(old, code[0])
            code[0] = code[0].replace(old, new)
        sys.path.insert(0, str(NOTEBOOKS))
        self.addCleanup(sys.path.remove, str(NOTEBOOKS))
        scope = {"display": lambda *tables: None}
        with warnings.catch_warnings():
            warnings.simplefilter("ignore")
            for cell in code:
                exec(compile(cell, "explore_a_run.ipynb", "exec"), scope)
        self.assertGreater(scope["match"], 0.95)
        # At this size a rare play can be misjudged by a lot, but the misses
        # together cost little per decision.
        missed = scope["missed"]
        self.assertLess((missed["cost"] * missed["share"]).sum(), 0.001)


if __name__ == "__main__":
    unittest.main()
