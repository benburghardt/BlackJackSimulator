"""Train a player that knows which cards are unseen, and test how good it is.

It learns what each action is worth from the perfect counter, which calculates
that exactly but slowly, and writes one JSON file that bjsim plays as a strategy.
[FR-STRAT-027]

    python notebooks/train_player.py -o my_player.json          # a minute or two
    python notebooks/train_player.py --full -o my_player.json   # the shipped model
    python notebooks/train_player.py --exam my_player.json      # how good is it?

For every hand total, up-card and action there is one least-squares fit of the
action's value on the shares of the unseen cards, their number, and the squares and
products of these. SPEC.md section 6.7 explains the file and these terms.

The training tables play basic strategy with many mistakes, so that good and bad
hands of every kind come up. Some have seven seats: their shoes get deeper. The
simulation runs in batches whose files are deleted once they are read.
"""

from __future__ import annotations

import argparse
import json
import tempfile
from pathlib import Path

import numpy as np
import pyarrow.parquet as pq

import bjsim

#: What the model is for: every rule, since the model is refused where one differs.
RULES = {
    "decks": 6,
    "dealer_hits_soft_17": False,
    "blackjack_payout": 1.5,
    "penetration": 0.75,
    "burn_cards": 1,
    "hole_card": "us_peek",
    "enhc_lose": "all",
    "insurance_offered": True,
    "even_money_offered": False,
    "surrender": "late",
    "double_on": "any_two",
    "double_after_split": True,
    "max_split_hands": 4,
    "resplit_aces": False,
    "hit_split_aces": False,
    "dealer_plays_if_all_resolved": False,
}

#: Rounds and first seed. Each batch of training rounds has a seed of its own. The
#: exam's seeds belong to it alone: they were fixed before anything was trained.
TRAINING = {"rounds": 400_000, "seed": 160_500_000}
FULL_TRAINING = {"rounds": 4_000_000, "seed": 160_000_000}
HELD_OUT = {"rounds": 200_000, "seed": 161_000_000}
EXAM = {"rounds": 100_000, "raw_rounds": 5_000_000, "seed": 161_000_001}
FULL_EXAM = {"rounds": 1_000_000, "raw_rounds": 100_000_000, "seed": 169_000_001}

#: What FR-STRAT-031 asks for.
MIN_GAP_CLOSED, MAX_LOSS, MIN_ERRORS = 0.95, 0.0002, 3

BATCH = 500_000
TRAINING_SEAT = 'strategy = "noisy"\nbase = "basic_computed"\nerror_rate = 0.25\n'
MIN_ROWS = 1000  # fewer decisions than this are too few to fit
RIDGE = 1e-6  # keeps a fit steady where a term hardly varies

HIT, STAND, DOUBLE, SPLIT, SURRENDER, DECLINE, TAKE = range(7)
TIE_ORDER = [STAND, HIT, DOUBLE, SPLIT, SURRENDER]
EVS = ["ev_hit", "ev_stand", "ev_double", "ev_split", "ev_surrender"]
COLUMNS = ["decision_kind", "p_total", "p_soft", "p_pair", "p_cards", "dealer_up", "remaining_by_rank",
           "action", "basic_action", *EVS, "ev_take"]

PRODUCTS = np.triu_indices(10)
TERMS = 1 + 10 + len(PRODUCTS[0])
HANDS = [(total, False) for total in range(4, 22)] + [(total, True) for total in range(12, 22)]
# Every fit has a number: hits, stands and doubles by hand and up-card, then splits
# by pair and up-card, then insurance.
HAND_CELLS, SPLIT_CELLS = len(HANDS) * 10, 100
INSURANCE = 3 * HAND_CELLS + SPLIT_CELLS
FITS = INSURANCE + 1


def terms(unseen: np.ndarray) -> np.ndarray:
    """The terms of SPEC section 6.7, for rows of unseen cards by value."""
    unseen = unseen.astype(np.float64)
    n = unseen.sum(axis=1, keepdims=True)
    x = np.hstack([10 * (unseen[:, :9] / n - 1 / 13), 52 / n])
    return np.hstack([np.ones((len(x), 1)), x, x[:, PRODUCTS[0]] * x[:, PRODUCTS[1]]])


class Decisions:
    """One file of the decisions table, with the perfect counter's values."""

    def __init__(self, path: Path):
        table = pq.read_table(path, columns=COLUMNS)
        column = {c: table[c].to_numpy() for c in COLUMNS if c not in ("p_cards", "remaining_by_rank")}
        self.unseen = table["remaining_by_rank"].combine_chunks().flatten().to_numpy().reshape(-1, 10)
        self.plays = column["decision_kind"] == "play"
        self.action = column["action"].astype(np.int64)
        self.basic_action = column["basic_action"].astype(np.int64)
        self.evs = np.stack([column[c].astype(np.float64) for c in EVS], axis=1)
        self.ev_take = column["ev_take"].astype(np.float64)

        total, soft = column["p_total"].astype(np.int64), column["p_soft"].astype(bool)
        up = column["dealer_up"].astype(np.int64)
        hand = np.where(soft, 18 + total - 12, total - 4) * 10 + up - 1
        # A pair's value: half its total, but an ace for A-A, which is soft 12.
        pair = np.where(soft, 1, total // 2)
        split = 3 * HAND_CELLS + (pair - 1) * 10 + up - 1
        #: The fit of hitting, standing, doubling and splitting each hand; -1 if illegal.
        self.fits = np.stack([hand, HAND_CELLS + hand, 2 * HAND_CELLS + hand, split], axis=1)
        self.fits[np.isnan(self.evs[:, :4]) | ~self.plays[:, None]] = -1

    def targets(self):
        """For each fit there are data for: its number, its rows and the values there."""
        for action in range(4):
            fits = self.fits[:, action]
            order = np.argsort(fits, kind="stable")
            numbers, starts = np.unique(fits[order], return_index=True)
            for number, rows in zip(numbers, np.split(order, starts[1:])):
                if number >= 0:
                    yield number, rows, self.evs[rows, action]
        offers = np.flatnonzero(~self.plays)
        yield INSURANCE, offers, self.ev_take[offers]


class Player:
    """A model: weights for each fit, all missing where there was too little data."""

    def __init__(self, weights: np.ndarray, min_unseen: int):
        self.weights, self.min_unseen = weights, min_unseen
        self.known = ~np.isnan(weights[:, 0])

    @classmethod
    def load(cls, path: Path) -> "Player":
        """Read back what `write` wrote. bjsim checks a file far more strictly."""
        model = json.loads(Path(path).read_text(encoding="utf-8"))
        weights = np.full((FITS, TERMS), np.nan)
        for h in model["hands"]:
            cell = HANDS.index((h["total"], h["soft"])) * 10 + h["up"] - 1
            for i, action in enumerate(("hit", "stand", "double")):
                if h[action] is not None:
                    weights[i * HAND_CELLS + cell] = h[action]
        for s in model["splits"]:
            if s["split"] is not None:
                weights[3 * HAND_CELLS + (s["pair"] - 1) * 10 + s["up"] - 1] = s["split"]
        weights[INSURANCE] = model["insurance"]
        return cls(weights, model["min_unseen"])

    def choose(self, d: Decisions) -> np.ndarray:
        """The action code it plays at each decision."""
        x = terms(d.unseen)
        values = np.full((len(x), 5), -np.inf)
        guess = d.unseen.sum(axis=1) < self.min_unseen
        for action in range(4):
            legal = d.fits[:, action] >= 0
            known = legal & self.known[d.fits[:, action]]
            values[known, action] = np.einsum("ij,ij->i", x[known], self.weights[d.fits[known, action]])
            guess |= legal & ~known
        values[~np.isnan(d.evs[:, SURRENDER]), SURRENDER] = -0.5
        best = np.array(TIE_ORDER)[values[:, TIE_ORDER].argmax(axis=1)]
        insure = np.where(x @ self.weights[INSURANCE] > 0, TAKE, DECLINE)
        return np.where(guess, d.basic_action, np.where(d.plays, best, insure))


DECISIONS = '[output]\ndecisions = "parquet"\ncounter_ev = true\n'


def simulate(folder: Path, seats: list[str], rounds: int, seed: int, extra: str = "", chunk: int = 10_000):
    """Run these seats under `RULES`. `extra` holds other sections of the experiment."""
    config = folder / f"{seed}.toml"
    rules = "".join(f"{k} = {json.dumps(v)}\n" for k, v in RULES.items())
    config.write_text(
        f'[experiment]\nname = "train"\nrounds = {rounds}\nseed = {seed}\nchunk_rounds = {chunk}\n[rules]\n{rules}{extra}'
        + "".join(f"[[seats]]\n{seat}\n" for seat in seats)
    )
    return bjsim.run(config, out=str(folder / str(seed)) if "[output]" in extra else None)


def files(seats: list[str], rounds: int, seed: int):
    """Simulate and yield file after file of decisions, always in the same order."""
    with tempfile.TemporaryDirectory() as tmp:
        for path in sorted(simulate(Path(tmp), seats, rounds, seed, DECISIONS).decisions_files):
            yield Decisions(path)


def batches(rounds: int, seed: int) -> list[tuple[int, int]]:
    """Rounds and seed of each run that together play this many rounds."""
    return [(min(BATCH, rounds - done), seed + i) for i, done in enumerate(range(0, rounds, BATCH))]


def tables_of(rounds: int, seed: int) -> list[dict]:
    """A quarter as many rounds again are played at tables of seven."""
    return [{"seats": 1, "rounds": rounds, "first_seed": seed},
            {"seats": 7, "rounds": rounds // 4, "first_seed": seed + 100_000}]


class Sums:
    """What the least-squares fits need to know of the training data."""

    def __init__(self):
        self.squares = np.zeros((FITS, TERMS, TERMS))
        self.products = np.zeros((FITS, TERMS))
        self.rows = np.zeros(FITS, np.int64)
        self.depth = np.zeros(8 * 52 + 1, np.int64)  # decisions by number of unseen cards

    def add(self, d: Decisions) -> None:
        x = terms(d.unseen)
        for fit, at, values in d.targets():
            self.squares[fit] += x[at].T @ x[at]
            self.products[fit] += x[at].T @ values
            self.rows[fit] += len(at)
        self.depth += np.bincount(d.unseen.sum(axis=1), minlength=len(self.depth))

    def fit(self, min_rows: int = MIN_ROWS, ridge: float = RIDGE) -> Player:
        if self.rows[INSURANCE] < min_rows:
            raise SystemExit("too few rounds to train on")
        weights = np.full((FITS, TERMS), np.nan)
        for fit in np.flatnonzero(self.rows >= min_rows):
            diagonal = np.diag(self.squares[fit]).copy()
            diagonal[0] = 0  # the constant is not held back
            weights[fit] = np.linalg.solve(self.squares[fit] + ridge * np.diag(diagonal), self.products[fit])
        # Deeper shoes than all but a few in training are left to basic strategy.
        min_unseen = int(np.searchsorted(np.cumsum(self.depth), 0.001 * self.depth.sum()))
        return Player(weights, min_unseen)


def collect(rounds: int, seed: int) -> Sums:
    sums = Sums()
    for table in tables_of(rounds, seed):
        for size, batch_seed in batches(table["rounds"], table["first_seed"]):
            for d in files([TRAINING_SEAT] * table["seats"], size, batch_seed):
                sums.add(d)
        print(f"{table['rounds']:,} rounds read at tables of {table['seats']}", flush=True)
    return sums


def ratio(top: list[float], bottom: list[float]) -> tuple[float, float]:
    """Sum over sum, and its standard error with chunks as the sample."""
    top, bottom = np.array(top), np.array(bottom)
    value = top.sum() / bottom.sum()
    n = len(top)
    error = np.sqrt(((top - value * bottom) ** 2).sum() * n / max(n - 1, 1)) / bottom.sum()
    return float(value), float(error)


def gap_closed(player: Player, rounds: int, seed: int) -> tuple[float, float]:
    """On the plays basic strategy meets, the share of what it gives up against the
    perfect counter that the player wins back."""
    won, given_up = [], []
    for d in files(['strategy = "basic_computed"'], rounds, seed):
        evs, at = d.evs[d.plays], np.arange(d.plays.sum())
        basic = evs[at, d.basic_action[d.plays]]
        given_up.append((np.nanmax(evs, axis=1) - basic).sum())
        won.append((evs[at, player.choose(d)[d.plays]] - basic).sum())
    return ratio(won, given_up)


def loss_on_own_path(player: Player, model: Path, rounds: int, seed: int) -> tuple[float, float]:
    """What the player gives up per round, insurance included, playing in bjsim."""
    lost = []
    for d in files([f"strategy = {json.dumps(str(model))}"], rounds, seed):
        wrong = (player.choose(d) != d.action).sum()
        if wrong:
            raise SystemExit(f"bjsim played {wrong} decisions of one chunk differently from this script")
        evs = d.evs[d.plays]
        plays = np.nanmax(evs, axis=1) - evs[np.arange(len(evs)), d.action[d.plays]]
        take = d.ev_take[~d.plays]
        insurance = np.maximum(take, 0) - np.where(d.action[~d.plays] == TAKE, take, 0)
        lost.append(plays.sum() + insurance.sum())
    return ratio(lost, [rounds / len(lost)] * len(lost))


def gain_in_results(model: Path, rounds: int, seed: int) -> tuple[float, float, list[dict]]:
    """Mean net per round above basic strategy's, from two separate runs."""
    with tempfile.TemporaryDirectory() as tmp:
        seats = [f"strategy = {json.dumps(str(model))}", 'strategy = "basic_computed"']
        runs = [simulate(Path(tmp), [seat], rounds, seed + i).manifest["seats"][0]
                for i, seat in enumerate(seats)]
    errors = [r["std_dev"] / r["total_rounds"] ** 0.5 for r in runs]
    return runs[0]["mean_net"] - runs[1]["mean_net"], float(np.hypot(*errors)), runs


def exam(model: Path, rounds: int, raw_rounds: int, seed: int) -> bool:
    """The three tests of FR-STRAT-031. [FR-STRAT-031]"""
    player = Player.load(model)
    closed, error = gap_closed(player, rounds, seed)
    results = [closed - 1.96 * error >= MIN_GAP_CLOSED]
    print(f"gap closed:  {closed:.3%} ± {1.96 * error:.3%} of what basic strategy gives up in play", flush=True)
    loss, error = loss_on_own_path(player, model, rounds, seed + 1)
    results.append(loss + 1.96 * error <= MAX_LOSS)
    print(f"own loss:    {loss:.7f} ± {1.96 * error:.7f} units per round, insurance included", flush=True)
    gain, error, runs = gain_in_results(model, raw_rounds, seed + 2)
    results.append(gain > MIN_ERRORS * error)
    for run in runs:
        print(f"  {run['strategy_id']}: {run['mean_net']:+.6f} per round in {run['total_rounds']:,} rounds")
    print(f"results:     {gain:+.6f} units per round above basic strategy, {gain / error:.1f} standard errors")
    for test, passed in zip(("gap closed", "own loss", "results"), results):
        print(f"{test}: {'PASSED' if passed else 'NOT PASSED'}")
    return all(results)


def write(player: Player, path: Path, name: str, training: dict) -> None:
    """One line per hand and up-card, so that two models can be compared as text."""
    def numbers(fit):
        if not player.known[fit]:
            return "null"
        return "[" + ",".join(f"{w:.6g}" for w in player.weights[fit]) + "]"

    hands = [
        f'{{"total":{total},"soft":{json.dumps(soft)},"up":{up},'
        + ",".join(f'"{a}":{numbers(i * HAND_CELLS + row * 10 + up - 1)}' for i, a in enumerate(("hit", "stand", "double")))
        + "}"
        for row, (total, soft) in enumerate(HANDS) for up in range(1, 11)
    ]
    splits = [f'{{"pair":{pair},"up":{up},"split":{numbers(3 * HAND_CELLS + (pair - 1) * 10 + up - 1)}}}'
              for pair in range(1, 11) for up in range(1, 11)]
    head = {"format": "bjsim-player", "format_version": 1, "feature_version": 1, "name": name, "rules": {**RULES, "seats": 1},
            "training": training, "min_unseen": player.min_unseen}
    text = json.dumps(head, indent=1)[:-2] + f',\n "insurance": {numbers(INSURANCE)},\n "hands": [\n'
    text += ",\n".join(hands) + '\n ],\n "splits": [\n' + ",\n".join(splits) + "\n ]\n}\n"
    path.write_text(text, encoding="utf-8", newline="\n")


def simulator_commit() -> str:
    with tempfile.TemporaryDirectory() as tmp:
        return simulate(Path(tmp), ['strategy = "book_card"'], 1, 0).manifest["git_commit"]


def main() -> None:
    size = lambda s: int(float(s))  # noqa: E731
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("-o", "--output", type=Path, help="train, and write the model to this .json file")
    parser.add_argument("--name", help="what results call the player; the file's name if left out")
    parser.add_argument("--rounds", type=size, help=f"rounds to train on, and a quarter as many at tables of seven (default {TRAINING['rounds']:,})")
    parser.add_argument("--seed", type=int, help=f"first training seed (default {TRAINING['seed']})")
    parser.add_argument("--exam", type=Path, metavar="MODEL", help="test this model file")
    parser.add_argument("--full", action="store_true", help="the size and seeds of the shipped model, or of its exam")
    args = parser.parse_args()
    if (args.output is None) == (args.exam is None):
        parser.error("give either -o to train or --exam to test")
    if args.exam:
        raise SystemExit(0 if exam(args.exam, **(FULL_EXAM if args.full else EXAM)) else 1)

    chosen = dict(FULL_TRAINING if args.full else TRAINING)
    chosen.update({k: v for k, v in (("rounds", args.rounds), ("seed", args.seed)) if v is not None})
    sums = collect(**chosen)
    player = sums.fit()
    closed, error = gap_closed(player, **HELD_OUT)
    training = {
        "script": "notebooks/train_player.py",
        "simulator_commit": simulator_commit(),
        "learned_from": "the perfect counter's EVs (counter_ev)",
        "training_seat": " ".join(TRAINING_SEAT.split("\n")).strip(),
        "decisions": int(sums.depth.sum()),
        "tables": tables_of(**chosen),
        "min_rows": MIN_ROWS,
        "ridge": RIDGE,
        "held_out": {**HELD_OUT, "gap_closed": round(closed, 5), "standard_error": round(error, 5)},
    }
    write(player, args.output, args.name or args.output.stem, training)
    legal = 3 * HAND_CELLS + SPLIT_CELLS
    print(f"{player.known[:legal].sum()} of {legal} actions learned; closes {closed:.2%} ± {1.96 * error:.2%} of the "
          f"gap to the perfect counter on held-out shoes\nwrote {args.output}")


if __name__ == "__main__":
    main()
