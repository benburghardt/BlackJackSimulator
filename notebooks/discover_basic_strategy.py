"""Find basic strategy from recorded outcomes alone, and check what was found.

The proof of FR-IO-020. An ``explore`` seat plays every legal action at random.
From its decisions table this takes the state, the action, ``out_reward`` and
which decision follows which, and works back from the last decisions of a round to
the first, so that each action is judged by the best play after it. No reference
column is read, and no strategy but the random one has touched the data.

    python notebooks/discover_basic_strategy.py                  # a few minutes
    python notebooks/discover_basic_strategy.py --full           # the proof

What is learned is one value per cell of a basic strategy chart and action:

- Hitting, standing, doubling and surrendering are worth the same whatever else is
  legal, so their values are per total, soft or hard, and up-card.
- Splitting is valued per pair and up-card, whether or not the pair comes from an
  earlier split. A chart has one row for both.
- Insurance is one question, whatever the hand.

The simulation runs in batches whose files are deleted once they are counted.
"""

from __future__ import annotations

import argparse
import json
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np
import pandas as pd
import pyarrow.parquet as pq

import bjsim

#: The size and seeds of the proof, fixed before it was run. A pilot of 400M rounds
#: on other seeds showed how often each cell comes up. With the calculator's EVs
#: that gives the expected number of misses that cost more than 0.01: 0.4 at 400M
#: rounds and 0.006 at this size.
FULL = {"rounds": 2_000_000_000, "seed": 880_000_000, "exam_rounds": 10_000_000, "exam_seed": 880_001_000}

#: The rules of the proof; what is not named here has the simulator's default.
RULES = {"surrender": "late"}

NEAR_TIE = 0.01  # units per initial bet
LETTERS = dict(enumerate(bjsim.ACTIONS)) | {5: "decline insurance", 6: "insure"}

# A state is (dealer_up, total, soft, pair, legal plays); a value belongs to a
# group of states and one action. Both are numbered within their up-card.
TOTALS = 22
STATES = TOTALS * 2 * 2 * 32
SPLIT_GROUPS = 4 * 2 * TOTALS  # after hit, stand, double and surrender
INSURANCE_GROUPS = SPLIT_GROUPS + 2 * TOTALS
GROUPS = INSURANCE_GROUPS + 2
ACTION_ROW = np.array([0, 1, 2, 0, 3])  # splits have groups of their own
STATE_COLUMNS = ["dealer_up", "p_total", "p_soft", "p_pair", "allowed_mask"]


def state_index(total, soft, pair, mask):
    return ((total * 2 + soft) * 2 + pair) * 32 + (mask & 31)


def group_index(action, total, soft):
    hand = total * 2 + soft
    plays = np.where(action == 3, SPLIT_GROUPS + hand, ACTION_ROW[np.minimum(action, 4)] * 2 * TOTALS + hand)
    return np.where(action >= 5, INSURANCE_GROUPS + action - 5, plays)


class Counts:
    """How often each action was taken, what it paid at once, and which states
    followed."""

    def __init__(self):
        self.n = np.zeros((11, GROUPS))
        self.reward = np.zeros((11, GROUPS))
        self.squares = np.zeros((11, GROUPS))
        self.next = np.zeros((11, GROUPS, STATES), np.int64)
        self.rounds = 0

    def add(self, table: pd.DataFrame) -> None:
        """Count one chunk's rows, all of one seat."""
        up, total, soft, pair, mask = (table[c].to_numpy(np.int64) for c in STATE_COLUMNS)
        group = up * GROUPS + group_index(table["action"].to_numpy(np.int64), total, soft)
        reward = table["out_reward"].to_numpy(np.float64)
        size = 11 * GROUPS
        self.n += np.bincount(group, minlength=size).reshape(11, GROUPS)
        self.reward += np.bincount(group, reward, size).reshape(11, GROUPS)
        self.squares += np.bincount(group, reward**2, size).reshape(11, GROUPS)

        rounds = table["round_in_chunk"].to_numpy(np.int64)
        previous = table["prev_decision_idx"].to_numpy(np.float64)
        later = np.flatnonzero(~np.isnan(previous))
        key = rounds * 256 + table["decision_idx"].to_numpy(np.int64)
        parent = np.searchsorted(key, rounds[later] * 256 + previous[later].astype(np.int64))
        cell = group[parent] * STATES + state_index(total, soft, pair, mask)[later]
        cells, times = np.unique(cell, return_counts=True)
        self.next.reshape(-1)[cells] += times

    def add_run(self, decisions: Path) -> None:
        columns = [*STATE_COLUMNS, "seat", "round_in_chunk", "decision_idx", "prev_decision_idx", "action", "out_reward"]

        def read(path):
            table = pq.read_table(path, columns=columns, use_threads=False).to_pandas()
            assert (table.pop("seat") == 0).all(), "one seat only: rows are linked by round"
            return table

        with ThreadPoolExecutor(8) as pool:
            for table in pool.map(read, sorted(decisions.glob("*.parquet"))):
                self.add(table)


def legal_groups():
    """For every state, its hand and the group of each legal play."""
    total, soft, pair, mask = np.unravel_index(np.arange(STATES), (TOTALS, 2, 2, 32))
    groups = np.stack([group_index(np.full(STATES, a), total, soft) for a in range(5)], axis=1)
    legal = mask[:, None] >> np.arange(5) & 1 == 1
    return groups, legal


def solve(counts: Counts) -> np.ndarray:
    """The value of every group, by working backwards until nothing changes."""
    groups, legal = legal_groups()
    values = np.full((11, GROUPS), np.nan)
    for up in range(1, 11):
        n, seen = counts.n[up], counts.n[up] > 0
        follow = counts.next[up][seen] / n[seen][:, None]
        paid = counts.reward[up][seen] / n[seen]
        best = np.zeros(STATES)
        value = np.full(GROUPS, -np.inf)
        for _ in range(100):
            value[seen] = paid + follow @ best
            new = np.where(legal, value[groups], -np.inf).max(axis=1)
            new[np.isinf(new)] = 0.0
            change = np.abs(new - best).max()
            best = new
            if change < 1e-12:
                break
        values[up] = np.where(seen, value, np.nan)
    return values


def choose(values: np.ndarray, decisions: pd.DataFrame) -> np.ndarray:
    """The learned action in each of these states."""
    up, total, soft, _, mask = (decisions[c].to_numpy(np.int64) for c in STATE_COLUMNS)
    best = np.full(len(decisions), -1)
    highest = np.full(len(decisions), -np.inf)
    for action in range(7):
        value = values[up, group_index(np.full(len(decisions), action), total, soft)]
        better = (mask >> action & 1 == 1) & (value > highest)
        best[better], highest[better] = action, value[better]
    return best


def simulate(folder: Path, name: str, seat: str, rounds: int, seed: int) -> Path:
    config = folder / f"{name}.toml"
    rules = "".join(f"{k} = {json.dumps(v)}\n" for k, v in RULES.items())
    config.write_text(
        f'[experiment]\nname = "{name}"\nrounds = {rounds}\nseed = {seed}\nchunk_rounds = 200000\n'
        f'[rules]\n{rules}[[seats]]\n{seat}\n[output]\ndecisions = "parquet"\n'
    )
    out = folder / name
    bjsim.run(config, out=str(out))
    return out / "decisions"


def collect(rounds: int, seed: int, batch: int = 100_000_000, log=print) -> Counts:
    """Play random rounds, batch after batch with a seed of its own each."""
    counts = Counts()
    seat = 'strategy = "explore"\nbase = "random"\nscope = "all"'
    while counts.rounds < rounds:
        size = min(batch, rounds - counts.rounds)
        with tempfile.TemporaryDirectory() as tmp:
            counts.add_run(simulate(Path(tmp), "explore", seat, size, seed))
        counts.rounds += size
        seed += 1
        log(f"{counts.rounds:,} rounds counted", flush=True)
    return counts


def exam(rounds: int, seed: int) -> pd.DataFrame:
    """The decisions `basic_computed` meets when it plays, and how often each."""
    columns = [*STATE_COLUMNS, "basic_action"]
    with tempfile.TemporaryDirectory() as tmp:
        folder = simulate(Path(tmp), "exam", 'strategy = "basic_computed"', rounds, seed)
        parts = [pq.read_table(f, columns=columns).to_pandas().value_counts() for f in sorted(folder.glob("*.parquet"))]
    return pd.concat(parts).groupby(level=columns).sum().rename("times").reset_index()


def grade(values: np.ndarray, decisions: pd.DataFrame) -> tuple[float, pd.DataFrame]:
    """The share of decisions that match, and the misses with what each costs
    by the EV calculator."""
    decisions = decisions.assign(learned=choose(values, decisions))
    missed = decisions[decisions["learned"] != decisions["basic_action"]].copy()
    match = 1 - missed["times"].sum() / decisions["times"].sum()

    evs = bjsim.chart_evs(RULES).set_index(["p_total", "p_soft", "p_pair", "dealer_up"])

    def cost(row):
        # A pair that may not be split is played as its total.
        cell = (row["p_total"], row["p_soft"], bool(row["allowed_mask"] & 8), row["dealer_up"])
        if row["basic_action"] > 4 or cell not in evs.index:
            return np.nan
        ev = evs.loc[cell]
        return ev[LETTERS[row["basic_action"]]] - ev[LETTERS[row["learned"]]]

    missed["cost"] = [cost(row) for _, row in missed.iterrows()]
    missed["share"] = missed["times"] / decisions["times"].sum()
    for column in ("basic_action", "learned"):
        missed[column] = missed[column].map(LETTERS)
    return match, missed.sort_values("times", ascending=False).drop(columns="times").reset_index(drop=True)


def passes(match: float, missed: pd.DataFrame) -> bool:
    return bool(match >= 0.95 and (missed["cost"].abs() <= NEAR_TIE).all())


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--rounds", type=lambda s: int(float(s)), default=20_000_000)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--exam-rounds", type=lambda s: int(float(s)), default=1_000_000)
    parser.add_argument("--exam-seed", type=int, default=1_000_001)
    parser.add_argument("--full", action="store_true", help=f"the size and seeds of the proof: {FULL}")
    parser.add_argument("--save", type=Path, help="write the learned values to this .npz file")
    args = vars(parser.parse_args())
    if args.pop("full"):
        args.update(FULL)
    print({k: v for k, v in args.items() if k != "save"}, RULES)
    counts = collect(args["rounds"], args["seed"])
    values = solve(counts)
    if args["save"]:
        np.savez_compressed(args["save"], values=values, n=counts.n, reward=counts.reward, squares=counts.squares)
    match, missed = grade(values, exam(args["exam_rounds"], args["exam_seed"]))
    print(f"{match:.4%} of decisions match basic_computed; {len(missed)} states missed")
    if len(missed):
        print(missed.to_string())
    print("PASSED" if passes(match, missed) else "NOT PASSED", f"(95% and every miss within {NEAR_TIE})")


if __name__ == "__main__":
    main()
