"""Python bindings for the bjsim blackjack simulator (SPEC section 11).

    import bjsim
    res = bjsim.run("experiments/mistake_curve.toml", rounds=1_000_000)
    res.summary          # pandas DataFrame: one row per (sweep point, seat)
    res.hands_path       # Parquet directory, or None if hands were not written
    bjsim.columns("decisions", role="feature")   # what a model may look at

    env = bjsim.Env(rules={"decks": 6}, seats=[{"strategy": "agent"}, {"strategy": "book_card"}], seed=1)
    obs = env.reset()
    obs, reward, done, info = env.step("H")
"""

from __future__ import annotations

import json
import sys
import warnings
from pathlib import Path
from typing import Any, Optional, Union

from . import _bjsim

__all__ = ["run", "RunResult", "Env", "ACTIONS", "columns", "chart_evs"]

#: Action letters by code, as in the ``decisions`` table (H=0 ... R=4). That
#: table also has codes for insurance, even money and early surrender (SPEC
#: section 9.2), and ``first_action`` in ``hands`` is 9 for a hand that made no
#: play (FR-IO-001).
ACTIONS = ("H", "S", "D", "P", "R")


def columns(table: str, role: Optional[str] = None) -> list[str]:
    """Columns of the ``"hands"``, ``"decisions"`` or ``"bets"`` table, in order. [FR-IO-020]

    ``role`` keeps those of one role: ``key``, ``feature``, ``action``,
    ``reference`` or ``outcome``. Only features may be inputs to a model that is
    to play: outcomes tell it how the round ended (SPEC section 9.1).

    To build training data, leave out rows where ``table_sees_hidden`` is true,
    and give every run a seed of its own. ``fold`` keeps training and validation
    cards apart within a run and across seeds, not between runs with one seed.
    """
    pairs = _bjsim.column_roles(table)
    if role is not None and role not in {r for _, r in pairs}:
        raise ValueError(f"unknown role {role!r}")
    return [name for name, r in pairs if role in (None, r)]


def chart_evs(rules: Optional[dict[str, Any]] = None) -> pd.DataFrame:
    """The EVs that `basic_computed` weighs, one row per chart cell. [FR-STRAT-011]

    Columns ``p_total``, ``p_soft``, ``p_pair`` and ``dealer_up`` name the cell as
    the decisions table does; a pair has a row of its own for when it may be
    split. ``H``, ``S``, ``D``, ``P`` and ``R`` are per initial bet, and missing
    where the action is never legal. Early surrender is put on the scale of the
    others, which assume that the dealer has no blackjack.
    """
    import pandas as pd

    cells = _bjsim.chart_evs(json.dumps(rules or {}))
    names = ["p_total", "p_soft", "p_pair", "dealer_up", *ACTIONS]
    table = pd.DataFrame([(*cell[:4], *cell[4]) for cell in cells], columns=names)
    return table.astype({a: float for a in ACTIONS})


class RunResult:
    """Outcome of :func:`run`. [FR-RUN-012]"""

    def __init__(self, raw: dict[str, Any]):
        self._raw = raw
        #: Also in every row and manifest. [FR-IO-023]
        self.run_id: str = raw["run_id"]
        self.name: str = raw["name"]
        self.is_sweep: bool = raw["is_sweep"]
        #: Swept keys, in enumeration order. Empty without a sweep.
        self.keys: list[str] = raw["keys"]
        #: One dict per sweep point: config_id, params, output_dir, manifest.
        self.points: list[dict[str, Any]] = raw["points"]
        self.output_dir: Optional[Path] = _path(raw["output_dir"])
        self.summary_path: Optional[Path] = _path(raw["summary_path"])

    @property
    def manifest(self) -> dict[str, Any]:
        """Manifest of the first (for a plain run, the only) point."""
        return self.points[0]["manifest"]

    @property
    def hands_path(self) -> Optional[Path]:
        return self._rows_path("hands")

    @property
    def decisions_path(self) -> Optional[Path]:
        return self._rows_path("decisions")

    @property
    def hands_files(self) -> list[Path]:
        """Every file of the hands table, those of all sweep points included:
        Parquet if it was written, otherwise CSV. ``pandas.read_parquet`` and
        ``pyarrow.dataset.dataset`` take the list as one table. Raises
        ``RuntimeError`` if some are missing or cut short, so that part of the data
        cannot pass for all of it. [FR-IO-006] [FR-IO-026]"""
        return self._files("hands")

    @property
    def decisions_files(self) -> list[Path]:
        """Like :attr:`hands_files`, for the decisions table."""
        return self._files("decisions")

    @property
    def bets_path(self) -> Optional[Path]:
        return self._rows_path("bets")

    @property
    def bets_files(self) -> list[Path]:
        """Like :attr:`hands_files`, for the bets table. [FR-IO-030]"""
        return self._files("bets")

    def _files(self, table: str) -> list[Path]:
        if self.output_dir is None:
            return []
        points = [_path(p["output_dir"]) for p in self.points]
        for d in points:
            # A run needs a directory of its own, but it can have been emptied and
            # used again since. [FR-IO-024]
            manifest = d / "manifest.json"
            if manifest.exists() and json.loads(manifest.read_text(encoding="utf-8"))["run_id"] != self.run_id:
                raise RuntimeError(f"{d} now holds another run")
        problems = [
            message
            for d, p in zip(points, self.points)
            for message in _bjsim.table_problems(d, json.dumps(p["manifest"].get("tables", {})), table)
        ]
        if problems:
            more = f" (and {len(problems) - 1} more like it)" if len(problems) > 1 else ""
            raise RuntimeError(f"the {table} table is not as the run wrote it: {problems[0]}{more}")
        for pattern in (f"{table}/*.parquet", f"{table}_csv/*.csv"):
            files = [f for d in points for f in sorted(d.glob(pattern))]
            if files:
                return files
        return []

    def _rows_path(self, table: str) -> Optional[Path]:
        # A sweep keeps each point's rows under point-NNN/<table>/, beside other
        # files, so its root is no dataset: hands_files lists the rows.
        files = self._files(table)
        if not files:
            return None
        return self.output_dir if self.is_sweep else files[0].parent

    @property
    def summary(self):
        """Per (sweep point, seat) statistics as a pandas DataFrame.

        Amounts are in units. With ``dollars_per_unit`` in the experiment, the
        ``*_dollars`` columns repeat some in dollars. A ``ci_95_upper`` of NaN
        beside a value means that the interval has no upper end.

        ``mean_net``, ``std_dev``, ``n0`` and ``score`` are per round of ``rounds``.
        Where ``[betting]`` has ``sit_out = true``, that includes rounds a seat sat
        out, and more columns tell those apart: ``rounds_played``, ``rounds_sat_out``
        and ``net_per_round_played``. [FR-BET-016]
        """
        import pandas as pd

        rows = []
        for point in self.points:
            for seat in point["manifest"]["seats"]:
                row: dict[str, Any] = {"config_id": point["config_id"]}
                row.update(point["params"])
                row.update(
                    seat=seat["index"],
                    strategy_id=seat["strategy_id"],
                    rounds=seat["total_rounds"],
                    hands=seat["total_hands"],
                    mean_net=seat["mean_net"],
                    std_dev=seat["std_dev"],
                    ci_95_lower=seat["ci_95_lower"],
                    ci_95_upper=seat["ci_95_upper"],
                    shoes=seat["total_shoes"],
                    mean_net_per_shoe=seat["mean_net_per_shoe"],
                    mean_initial_bet=seat["mean_initial_bet"],
                )
                # Only where the table lets seats sit out. [FR-BET-016]
                sit_out = seat.get("sit_out")
                if sit_out is not None:
                    row["rounds_played"] = sit_out["rounds_played"]
                    row["rounds_sat_out"] = sit_out["rounds_sat_out"]
                    played = sit_out["net_per_round_played"] or {}
                    row["net_per_round_played"] = _number(played.get("value"))
                    row["net_per_round_played_ci_95_lower"] = _number(played.get("ci_95_lower"))
                    row["net_per_round_played_ci_95_upper"] = _number(played.get("ci_95_upper"))
                # [FR-BET-009] Missing where a result does not apply.
                sessions = seat["sessions"] or {}
                row["sessions"] = sessions.get("count", 0)
                for name, estimate in (
                    ("return_per_initial_bet", seat["return_per_initial_bet"]),
                    ("n0", seat["n0"]),
                    ("score", seat["score"]),
                    ("risk_of_ruin", sessions.get("risk_of_ruin")),
                    ("mean_drawdown", sessions.get("mean_drawdown")),
                ):
                    estimate = estimate or {}
                    row[name] = _number(estimate.get("value"))
                    row[f"{name}_ci_95_lower"] = _number(estimate.get("ci_95_lower"))
                    row[f"{name}_ci_95_upper"] = _number(estimate.get("ci_95_upper"))
                # [FR-BET-010]
                dollars = point["manifest"]["experiment"].get("dollars_per_unit")
                if dollars is not None:
                    for name in ("mean_net", "mean_initial_bet", "mean_drawdown"):
                        row[f"{name}_dollars"] = row[name] * dollars
                rows.append(row)
        return pd.DataFrame(rows)

    def __repr__(self) -> str:
        return f"RunResult(name={self.name!r}, points={len(self.points)}, output_dir={self.output_dir!s})"


def run(
    path: Union[str, Path],
    rounds: Optional[int] = None,
    seed: Optional[int] = None,
    threads: Optional[int] = None,
    out: Optional[str] = None,
    progress: bool = False,
) -> RunResult:
    """Run an experiment file (with or without a ``[sweep]``). [FR-RUN-012]

    Keyword arguments override the file, like the CLI flags of ``bjsim run``.
    ``out`` must not hold another run (FR-IO-024).
    ``progress=True`` shows on ``sys.stderr`` how far a run of more than about two
    seconds has got. [FR-RUN-020]
    A chart file that does not fit the rules, or leaves rows out, gives a
    ``UserWarning``.
    """
    show = _show_progress if progress else None
    raw = json.loads(
        _bjsim.run_json(str(path), rounds=rounds, seed=seed, threads=threads, out=out, show_progress=show)
    )
    _warn(raw["warnings"])
    return RunResult(raw)


class Env:
    """One table where the seat with strategy ``"agent"`` is played by you. [FR-RUN-013]

    ``reset()`` deals rounds until the agent has a decision and returns the
    observation. ``step(action)`` takes an action letter (H, S, D, P, R) or
    code (0-4) and returns ``(obs, reward, done, info)``. ``obs`` is ``None``
    when ``done``; ``reward`` is the agent's net for the round, including
    splits and doubles, and 0 until then. The agent declines insurance and
    even money. Under early surrender the offer is a question of its own, asked
    first: ``obs["decision_kind"]`` is then ``"early_surrender"`` instead of
    ``"play"``, and any action but R declines it. Rounds that end before the agent
    acts (a blackjack on either side) are counted in ``skipped_rounds`` and
    ``skipped_net``.

    ``obs["cards"]`` is a ``bytes`` object with a value per card, ace 1 and
    ten-value cards 10: ``list(obs["cards"])`` gives the numbers.

    ``betting`` and ``bankroll`` take the keys of the experiment file's
    ``[betting]`` and ``[bankroll]`` tables; ``bankroll={}`` turns sessions on
    with their defaults. A seat's ``bettor`` sets its bets, the agent's too, and
    ``reward`` is in units, not in bets. [FR-BET-001] [FR-BET-006]
    With ``betting={"sit_out": True}`` that bettor may sit rounds out, which are
    played without you and counted in ``sat_out_rounds``. [FR-RUN-022]
    """

    def __init__(
        self,
        rules: Optional[dict[str, Any]] = None,
        seats: Optional[list[dict[str, Any]]] = None,
        seed: int = 0,
        betting: Optional[dict[str, Any]] = None,
        bankroll: Optional[dict[str, Any]] = None,
    ):
        if seats is None:
            seats = [{"strategy": "agent"}]
        money = json.dumps({"betting": betting, "bankroll": bankroll})
        self._env = _bjsim.NativeEnv(json.dumps(rules or {}), json.dumps(seats), money, seed)
        _warn(self._env.warnings)

    def reset(self) -> dict[str, Any]:
        return self._env.reset()

    def step(self, action: Union[str, int]):
        return self._env.step(action)

    @property
    def agent_seat(self) -> int:
        return self._env.agent_seat

    @property
    def skipped_rounds(self) -> int:
        return self._env.skipped_rounds

    @property
    def skipped_net(self) -> float:
        return self._env.skipped_net

    @property
    def sat_out_rounds(self) -> int:
        return self._env.sat_out_rounds


def _show_progress(text: str) -> None:
    """[FR-RUN-020]"""
    sys.stderr.write(text)
    sys.stderr.flush()


def _warn(messages: list[str]) -> None:
    """[FR-STRAT-022] [FR-STRAT-023]"""
    for message in messages:
        warnings.warn(message, stacklevel=3)


def _number(value: Optional[float]) -> float:
    """A missing result as NaN, so that the column stays numeric."""
    return float("nan") if value is None else value


def _path(p: Optional[str]) -> Optional[Path]:
    return Path(p) if p else None
