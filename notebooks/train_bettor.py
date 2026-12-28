"""Train a bettor that knows what the next round is worth, and test it with a bankroll.

It learns two things about a round from the cards not yet seen, before it is dealt:
its value to the perfect counter, which bjsim can calculate exactly but slowly, and
the variance of the trained player's results. bjsim's `trained` bettor then bets a
share of its bankroll by them. Run it from the repository's folder. [FR-BET-012]

    python notebooks/train_bettor.py -o my_bettor.json          # some minutes
    python notebooks/train_bettor.py --full -o my_bettor.json   # the shipped model
    python notebooks/train_bettor.py --exam my_bettor.json      # how good is it?
    python notebooks/train_bettor.py --tuned my_bettor.json     # and against tuned count bets?
    python notebooks/train_bettor.py --fractions my_bettor.json # which fraction for which bankroll?
    python notebooks/train_bettor.py --sit-out my_bettor.json   # what is sitting out worth?
    python notebooks/train_bettor.py --table-sizes my_bettor.json # and with more players?

Both are least-squares fits on the terms of `train_player.py`. SPEC.md section 6.8
explains the file.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import tempfile
from pathlib import Path

import numpy as np
import pyarrow.parquet as pq

from train_player import DECISIONS, RIDGE, RULES, TERMS, Decisions, Player, ratio, simulate, simulator_commit, terms

ROOT = Path(__file__).resolve().parent.parent
PLAYER = ROOT / "strategies" / "trained_6d_s17.json"

#: Round starts to value, and rounds whose results give the variance, with the first
#: seed of each. A third as many starts are taken from tables of seven, whose shoes
#: get deeper, and a tenth as many rounds. The exam's seeds belong to it alone: they
#: were fixed before anything was trained.
TRAINING = {"starts": 3_000, "seed": 163_800_000, "rounds": 5_000_000, "rounds_seed": 163_810_000}
FULL_TRAINING = {"starts": 12_000, "seed": 163_000_000, "rounds": 40_000_000, "rounds_seed": 163_500_000}
HELD_OUT = {"starts": 1_500, "seed": 164_000_000}
#: `SEEDS` says which seeds the parts of an exam use, counted from its first.
EXAM = {"starts": 1_000, "starts_of_7": 300, "rounds": 50_000_000, "growth_rounds": 20_000_000,
        "counter_rounds": 2_000_000, "money_rounds": 100_000, "seed": 164_500_000}
FULL_EXAM = {"starts": 5_000, "starts_of_7": 1_500, "rounds": 200_000_000, "growth_rounds": 100_000_000,
             "counter_rounds": 20_000_000, "money_rounds": 1_000_000, "seed": 169_000_000}
SEEDS = {"edge": 100_001, "edge_of_7": 100_007, "runs": 200_001, "growth": 210_000, "kelly_growth": 220_000, "money": 300_001}

#: The later comparison with count bets tuned to these rules: round starts for the
#: line of the edge over the count, then the rounds and first seeds of the runs.
TUNED = {"starts": 2_000, "seed": 165_000_000, "rounds": 50_000_000, "growth_rounds": 20_000_000}
FULL_TUNED = {"starts": 12_000, "seed": 170_000_000, "rounds": 1_000_000_000, "growth_rounds": 500_000_000}
#: The default steps, each one count earlier.
EARLY_SPREAD = '{ type = "spread", steps = [[1, 2], [2, 4], [3, 8], [4, 12]] }'

#: Kelly fractions to try with a bankroll of so many units, and the size and first seed
#: of their runs. The larger ones for 100 and 200 units come from development runs.
FRACTIONS = [(100, 0.5), (100, 3.0), (200, 0.5), (200, 2.5), (500, 1.0), (500, 1.5), (1000, 0.5), (1000, 0.7)]
FRACTION_RUNS = {"rounds": 50_000_000, "session_rounds": 20_000_000, "seed": 175_000_000}
FULL_FRACTION_RUNS = {"rounds": 1_000_000_000, "session_rounds": 100_000_000, "seed": 180_000_000}

#: The seat beside the bettor whenever sitting out is measured: it always plays.
BESIDE = 'strategy = "basic_computed"\nbettor = "flat"'
#: The line `edge_by_count` found, as docs/spec/bet.md records it.
TUNED_COUNT = "base_edge = -0.0027, edge_per_count = 0.0067"
#: Bettors to compare with and without `sit_out`: a bankroll, a bettor and its
#: settings in each case, `None` where that case is left out. The fractions are the
#: guide's, and for sitting out also those that did best in development runs.
SIT_OUT = [
    (200, "trained", "fraction = 2.5", "fraction = 2.5"),
    (200, "trained", None, "fraction = 1.5"),
    (200, "trained", "fraction = 0.5", "fraction = 0.5"),
    (1000, "trained", "fraction = 0.5", "fraction = 0.5"),
    (1000, "trained", None, "fraction = 0.3"),
    (200, "kelly", f"{TUNED_COUNT}, fraction = 2.5", f"{TUNED_COUNT}, fraction = 2.5"),
    (1000, "kelly", f"{TUNED_COUNT}, fraction = 0.5", f"{TUNED_COUNT}, fraction = 0.5"),
]
#: The size and first seed of their runs.
SIT_OUT_RUNS = {"rounds": 50_000_000, "session_rounds": 20_000_000, "seed": 185_000_000}
FULL_SIT_OUT_RUNS = {"rounds": 1_000_000_000, "session_rounds": 200_000_000, "seed": 190_000_000}

#: The trained bets of the guide by how many `BESIDE` seats play too, and the size and
#: first seed of their runs.
TABLE_SIZES = [(units, fraction, others) for units, fraction in ((200, 2.5), (1000, 0.5)) for others in (1, 3, 5)]
TABLE_SIZE_RUNS = {"rounds": 50_000_000, "seed": 187_000_000}
FULL_TABLE_SIZE_RUNS = {"rounds": 500_000_000, "seed": 195_000_000}

#: What FR-BET-012 and FR-BET-014 ask for.
MIN_EXPLAINED, MAX_RUIN, MIN_ERRORS = 0.95, 0.05, 3
UNITS, SESSION, MIN_BET, MAX_BET = 1000, 500, 1, 12

BATCH = 10_000_000
#: Rounds from one valued start to the next. Neither divides evenly into a shoe.
EVERY = {1: 21, 7: 27}


def seats(count: int, strategy: Path | str, bettor: str = '"flat"') -> list[str]:
    name = strategy.as_posix() if isinstance(strategy, Path) else strategy
    return [f"strategy = {json.dumps(name)}\nbettor = {bettor}"] * count


def bets(seat_list: list[str], rounds: int, seed: int, columns: list[str], extra: str = "", options: str = "", chunk=10_000):
    """Simulate and yield the bets table, file by file."""
    done = 0
    while done < rounds:
        size = min(BATCH, rounds - done)
        with tempfile.TemporaryDirectory() as tmp:
            output = f'{extra}[output]\nbets = "parquet"\n{options}'
            run = simulate(Path(tmp), seat_list, size, seed + done // BATCH, output, chunk)
            for path in run.bets_files:
                yield pq.read_table(path, columns=columns)
        done += size


def unseen(table) -> np.ndarray:
    return table["remaining_by_rank"].combine_chunks().flatten().to_numpy().reshape(-1, 10)


def valued_starts(starts: int, seed: int, table_seats: int = 1):
    """Unseen cards before a deal, the round's exact value, and the chunk of each."""
    every = EVERY[table_seats]
    cards, values, chunk = [], [], []
    columns = ["remaining_by_rank", "round_ev", "seat"]
    options = f"round_ev = true\nsample_every = {every}\n"
    for i, t in enumerate(bets(seats(table_seats, PLAYER), starts * every, seed, columns, "", options, every * 50)):
        # Every seat at the table has the same cards to go by.
        first = t["seat"].to_numpy() == 0
        cards.append(unseen(t)[first])
        values.append(t["round_ev"].to_numpy()[first].astype(np.float64))
        chunk += [i] * first.sum()
    return np.concatenate(cards), np.concatenate(values), np.array(chunk)


def solve(squares: np.ndarray, products: np.ndarray) -> np.ndarray:
    diagonal = np.diag(squares).copy()
    diagonal[0] = 0  # the constant is not held back
    return np.linalg.solve(squares + RIDGE * np.diag(diagonal), products)


def explained(edge: np.ndarray, starts) -> tuple[float, float]:
    """The share of the variance of the exact values that the model explains, and its
    standard error with chunks as the sample."""
    cards, values, chunk = starts
    missed = (values - terms(cards) @ edge) ** 2
    spread = (values - values.mean()) ** 2
    share, error = ratio(np.bincount(chunk, missed), np.bincount(chunk, spread))
    return 1 - share, error


def train(starts: int, seed: int, rounds: int, rounds_seed: int) -> dict:
    single, several = valued_starts(starts, seed), valued_starts(starts // 3, seed + 100_000, 7)
    cards, values = (np.concatenate(both) for both in list(zip(single, several))[:2])
    x = terms(cards)
    edge = solve(x.T @ x, x.T @ values)
    print(f"{len(cards):,} round starts valued", flush=True)

    squares, products = np.zeros((TERMS, TERMS)), np.zeros(TERMS)
    for count, size, first in ((1, rounds, rounds_seed), (7, rounds // 10, rounds_seed + 100_000)):
        for t in bets(seats(count, PLAYER), size, first, ["remaining_by_rank", "net"], chunk=100_000):
            x = terms(unseen(t))
            squares += x.T @ x
            products += x.T @ t["net"].to_numpy().astype(np.float64) ** 2
        print(f"{size:,} rounds read at tables of {count}", flush=True)
    # The few deepest shoes are left out, as `train_player.py` does.
    return {"edge": edge, "variance": solve(squares, products), "min_unseen": int(np.quantile(cards.sum(axis=1), 0.001))}


def write(model: dict, path: Path, name: str, training: dict) -> None:
    head = {"format": "bjsim-bettor", "format_version": 1, "feature_version": 1, "name": name,
            "rules": {**RULES, "seats": 1}, "training": training, "min_unseen": model["min_unseen"]}
    text = json.dumps(head, indent=1)[:-2]
    for what in ("edge", "variance"):
        text += f',\n "{what}": [' + ",".join(f"{w:.6g}" for w in model[what]) + "]"
    path.write_text(text + "\n}\n", encoding="utf-8", newline="\n")


def bankroll(units: int = UNITS, sit_out: bool = False) -> str:
    option = "sit_out = true\n" if sit_out else ""
    return f"[betting]\nmin_bet = {MIN_BET}\nmax_bet = {MAX_BET}\n{option}[bankroll]\nunits = {units}\nsession_rounds = {SESSION}\n"


def error_of(interval: dict) -> float:
    return (interval["ci_95_upper"] - interval["ci_95_lower"]) / 2 / 1.96


def session_nets(bettor: str, rounds: int, seed: int, units: int = UNITS, beside: list[str] | None = None, sit_out: bool = False) -> np.ndarray:
    """What each session of the first seat won or lost, in units."""
    nets = []
    columns = ["chunk_id", "session_in_chunk", "bankroll_start", "net", "seat"]
    for t in bets(seats(1, PLAYER, bettor) + (beside or []), rounds, seed, columns, bankroll(units, sit_out), chunk=100_000):
        mine = t["seat"].to_numpy() == 0
        chunk, session, start, net = (t[c].to_numpy()[mine] for c in columns[:4])
        first = np.flatnonzero(np.r_[True, (np.diff(session.astype(np.int64)) != 0) | (np.diff(chunk.astype(np.int64)) != 0)])
        last = np.r_[first[1:], len(session)] - 1
        nets.append(start[last] + net[last] - start[first])
    return np.concatenate(nets)


def log_growth(bettor: str, rounds: int, seed: int) -> tuple[float, float]:
    """The mean logarithm of a session's last bankroll over its first, with its
    standard error. Kelly bets aim at this. A ruined seat counts as left with one
    minimum bet, since the logarithm of nothing has no value."""
    grown = np.log(np.maximum(UNITS + session_nets(bettor, rounds, seed), MIN_BET) / UNITS)
    return float(grown.mean()), float(grown.std(ddof=1) / len(grown) ** 0.5)


def edge_by_count(starts: int, seed: int) -> tuple[float, float]:
    """The line that best gives a round's exact value from the count `kelly` goes by,
    over the counts of 0 and up, where it raises its bets. Returns `base_edge` and
    `edge_per_count`, to a hundredth of a percent."""
    cards, values, _ = valued_starts(starts, seed)
    # Aces come first. The burned card is unseen, but not in the shoe.
    high, low = cards[:, 0] + cards[:, 9], cards[:, 1:6].sum(axis=1)
    count = (high.astype(np.int64) - low) * 52 / (cards.sum(axis=1) - 1)
    slope, base = np.polyfit(count[count >= 0], values[count >= 0], 1)
    return round(float(base), 4), round(float(slope), 4)


def tuned(model: Path, starts: int, seed: int, rounds: int, growth_rounds: int) -> None:
    """The trained bets against count bets fitted to these rules and against the
    defaults, all with the trained player. For information: nothing to pass. [FR-BET-014]"""
    base, slope = edge_by_count(starts, seed)
    print(f"edge at a true count of 0 and up: {base:.2%} + {slope:.2%} x count, from {starts:,} round starts", flush=True)
    bettors = {
        "trained": f'{{ type = "trained", model = {json.dumps(model.resolve().as_posix())} }}',
        "tuned kelly": f'{{ type = "kelly", fraction = 0.5, base_edge = {base}, edge_per_count = {slope} }}',
        "early spread": EARLY_SPREAD,
        "kelly": '"kelly"',
        "spread": '"spread"',
    }
    print(f"\n{'bettor':14}{'net per 1,000':>16}{'per bet':>18}{'bet':>6}{'SD':>6}{'SCORE':>14}{'ruined':>10}{'drawdown':>10}{'growth per session':>21}")
    measured = {}
    for i, (name, bettor) in enumerate(bettors.items()):
        with tempfile.TemporaryDirectory() as tmp:
            r = simulate(Path(tmp), seats(1, PLAYER, bettor), rounds, seed + 200_001 + i, bankroll(), 100_000).manifest["seats"][0]
        growth, growth_error = log_growth(bettor, growth_rounds, seed + 210_000 + 1_000 * i)
        score, per_bet, sessions = r["score"], r["return_per_initial_bet"], r["sessions"]
        measured[name] = [(score["value"], error_of(score)), (growth, growth_error)]
        print(f"{name:14}{1000 * r['mean_net']:>+9.2f} ± {1960 * error_of(r):.2f}{per_bet['value']:>+10.3%} ± {1.96 * error_of(per_bet):.3%}"
              f"{r['mean_initial_bet']:>6.2f}{r['std_dev']:>6.2f}{score['value']:>8.1f} ± {1.96 * error_of(score):.1f}"
              f"{sessions['risk_of_ruin']['value']:>10.4%}{sessions['mean_drawdown']['value']:>10.1f}{growth:>12.3%} ± {1.96 * growth_error:.3%}", flush=True)
    print("\nthe trained bets' lead, with 95% intervals:")
    for name in list(bettors)[1:]:
        line = f"  over {name:14}"
        for what, scale, (ours, our_error), (theirs, their_error) in zip(("SCORE", "growth"), (1, 100), measured["trained"], measured[name]):
            error = float(np.hypot(our_error, their_error))
            line += f"{what} {scale * (ours - theirs):+.3f}{'%' if scale > 1 else ''} ± {1.96 * scale * error:.3f} ({(ours - theirs) / error:.1f} standard errors)  "
        print(line)


def fractions(model: Path, rounds: int, session_rounds: int, seed: int) -> None:
    """What Kelly fractions do with small and large bankrolls, with the trained player.
    For information: nothing to pass. [FR-BET-014]"""
    print(f"sessions of {SESSION} rounds, bets of {MIN_BET} to {MAX_BET}. Per 1,000 rounds, with 95% intervals:")
    print(f"{'units':>6}{'fraction':>10}{'net':>16}{'bet':>6}{'SCORE':>14}{'ruined sessions':>28}{'losing sessions':>18}")
    for i, (units, fraction) in enumerate(FRACTIONS):
        bettor = f'{{ type = "trained", model = {json.dumps(model.resolve().as_posix())}, fraction = {fraction} }}'
        with tempfile.TemporaryDirectory() as tmp:
            r = simulate(Path(tmp), seats(1, PLAYER, bettor), rounds, seed + 200_001 + i, bankroll(units), 100_000).manifest["seats"][0]
        lost = session_nets(bettor, session_rounds, seed + 210_000 + 1_000 * i, units) < 0
        ruin = r["sessions"]["risk_of_ruin"]
        score = f"{r['score']['value']:.1f} ± {1.96 * error_of(r['score']):.1f}" if r["score"] else "none"
        print(f"{units:>6,}{fraction:>10}{1000 * r['mean_net']:>+9.2f} ± {1960 * error_of(r):.2f}{r['mean_initial_bet']:>6.2f}{score:>14}"
              f"{ruin['value']:>10.4%} ({ruin['ci_95_lower']:.4%} to {ruin['ci_95_upper']:.4%})"
              f"{lost.mean():>10.2%} ± {1.96 * lost.std(ddof=1) / len(lost) ** 0.5:.2%}", flush=True)


def sitting_out(model: Path, rounds: int, session_rounds: int, seed: int) -> None:
    """The same bettors when they must bet every round and when they may sit out, with
    the trained player beside a seat that always plays. For information: nothing to
    pass. [FR-BET-016]"""
    print(f"sessions of {SESSION} rounds, bets of {MIN_BET} to {MAX_BET}, beside a basic_computed seat. With 95% intervals:")
    print(f"{'units':>6} {'bettor':28}{'sits out':>9}{'net / 1,000 at table':>22}{'net / 1,000 played':>21}{'played':>9}{'bet':>6}{'SCORE':>14}"
          f"{'ruined sessions':>32}{'losing sessions':>18}")
    for i, (units, kind, *settings) in enumerate(SIT_OUT):
        found = []
        for sit_out, setting in enumerate(settings):
            if setting is None:
                continue
            run = 2 * i + sit_out
            name = f"{kind}, {setting}".replace(f"kelly, {TUNED_COUNT}", "tuned kelly")
            path = f"model = {json.dumps(model.resolve().as_posix())}, " if kind == "trained" else ""
            bettor = f'{{ type = "{kind}", {path}{setting} }}'
            with tempfile.TemporaryDirectory() as tmp:
                table = seats(1, PLAYER, bettor) + [BESIDE]
                r = simulate(Path(tmp), table, rounds, seed + 200_001 + run, bankroll(units, bool(sit_out)), 100_000).manifest["seats"][0]
            lost = session_nets(bettor, session_rounds, seed + 210_000 + 1_000 * run, units, [BESIDE], bool(sit_out)) < 0
            net, net_error = 1000 * r["mean_net"], 1960 * error_of(r)
            split = r.get("sit_out")
            played = split["rounds_played"] / r["total_rounds"] if split else 1.0
            per = split["net_per_round_played"] if split else None
            per_played, per_error = (1000 * per["value"], 1960 * error_of(per)) if per else (net, net_error)
            ruin = r["sessions"]["risk_of_ruin"]
            score = f"{r['score']['value']:.1f} ± {1.96 * error_of(r['score']):.1f}" if r["score"] else "none"
            print(f"{units:>6,} {name:28}{'yes' if sit_out else 'no':>9}{f'{net:+.2f} ± {net_error:.2f}':>22}"
                  f"{f'{per_played:+.2f} ± {per_error:.2f}':>21}{played:>9.2%}{r['mean_initial_bet']:>6.2f}{score:>14}"
                  f"{ruin['value']:>10.4%} ({ruin['ci_95_lower']:.4%} to {ruin['ci_95_upper']:.4%})"
                  f"{lost.mean():>10.2%} ± {1.96 * lost.std(ddof=1) / len(lost) ** 0.5:.2%}", flush=True)
            found.append((net, net_error, r["score"]))
        if len(found) == 2 and all(s for _, _, s in found):
            (net, error, score), (net2, error2, score2) = found
            print(f"{'':7}sitting out gains {net2 - net:+.2f} ± {np.hypot(error, error2):.2f} per 1,000 rounds at the table and "
                  f"{score2['value'] - score['value']:+.1f} ± {1.96 * np.hypot(error_of(score), error_of(score2)):.1f} SCORE", flush=True)


def table_sizes(model: Path, rounds: int, seed: int) -> None:
    """What sitting out is worth beside more or fewer seats that always play. For
    information: nothing to pass. [FR-BET-016]"""
    print(f"sessions of {SESSION} rounds, bets of {MIN_BET} to {MAX_BET}. Net per 1,000 rounds at the table, with 95% intervals:")
    print(f"{'units':>6}{'fraction':>10}{'others':>8}{'sits out':>10}{'net':>18}{'played':>9}{'SCORE':>14}")
    for i, (units, fraction, others) in enumerate(TABLE_SIZES):
        bettor = f'{{ type = "trained", model = {json.dumps(model.resolve().as_posix())}, fraction = {fraction} }}'
        found = []
        for sit_out in (False, True):
            with tempfile.TemporaryDirectory() as tmp:
                table = seats(1, PLAYER, bettor) + [BESIDE] * others
                r = simulate(Path(tmp), table, rounds, seed + 200_001 + 2 * i + sit_out, bankroll(units, sit_out), 100_000).manifest["seats"][0]
            net, net_error = 1000 * r["mean_net"], 1960 * error_of(r)
            played = r["sit_out"]["rounds_played"] / r["total_rounds"] if sit_out else 1.0
            score, score_error = (r["score"]["value"], 1.96 * error_of(r["score"])) if r["score"] else (float("nan"),) * 2
            found.append((net, net_error, score, score_error))
            print(f"{units:>6,}{fraction:>10}{others:>8}{'yes' if sit_out else 'no':>10}{f'{net:+.2f} ± {net_error:.2f}':>18}"
                  f"{played:>9.2%}{f'{score:.1f} ± {score_error:.1f}':>14}", flush=True)
        (net, error, score, score_error), (net2, error2, score2, score_error2) = found
        print(f"{'':24}gains {net2 - net:+.2f} ± {np.hypot(error, error2):.2f} net and "
              f"{score2 - score:+.1f} ± {np.hypot(score_error, score_error2):.1f} SCORE", flush=True)


def loss_with_little_money(bettor: str, units: int, rounds: int, seed: int) -> dict:
    """What the trained player gives up per round against the perfect counter, who
    knows which doubles and splits the seat can still pay for. In units, not bets."""
    player, lost, short, count, unpaid = Player.load(PLAYER), [], [], 0, 0
    with tempfile.TemporaryDirectory() as tmp:
        run = simulate(Path(tmp), seats(1, PLAYER, bettor), rounds, seed, bankroll(units) + DECISIONS)
        for path in sorted(run.decisions_files):
            d, t = Decisions(path), pq.read_table(path, columns=["initial_bet", "extra_bets"])
            bet, extra = t["initial_bet"].to_numpy()[d.plays], t["extra_bets"].to_numpy()[d.plays]
            action = d.action[d.plays]
            if (player.choose(d) != d.action).any():
                raise SystemExit("bjsim played a decision differently from this script")
            evs = d.evs[d.plays]
            chosen = evs[np.arange(len(evs)), action]
            # A play that the seat cannot pay for has no value in the table.
            unpaid += int((np.isnan(chosen) | (((action == 2) | (action == 3)) & (extra < 1))).sum())
            given_up = (np.nanmax(evs, axis=1) - chosen) * bet
            few = extra < 7  # splitting to four hands and doubling them all takes seven
            lost.append(given_up.sum())
            short.append(given_up[few].sum())
            count += few.sum()
    per_file = [rounds / len(lost)] * len(lost)
    return {"loss": ratio(lost, per_file), "short": ratio(short, per_file), "decisions": int(count), "unpaid": unpaid}


def exam(model: Path, starts: int, starts_of_7: int, rounds: int, growth_rounds: int, counter_rounds: int, money_rounds: int, seed: int) -> bool:
    """The tests of FR-BET-012 and FR-BET-014, and comparisons. The count bets are the
    defaults, not tuned to these rules: `tuned` has those. [FR-BET-012] [FR-BET-014]"""
    edge = np.array(json.loads(model.read_text(encoding="utf-8"))["edge"])
    trained = f'{{ type = "trained", model = {json.dumps(model.resolve().as_posix())} }}'
    at = {part: seed + offset for part, offset in SEEDS.items()}

    share, error = explained(edge, valued_starts(starts, at["edge"]))
    results = {"edge": share - 1.96 * error >= MIN_EXPLAINED}
    print(f"edge explained: {share:.2%} ± {1.96 * error:.2%} at a table of one", flush=True)
    share, error = explained(edge, valued_starts(starts_of_7, at["edge_of_7"], 7))
    print(f"                {share:.2%} ± {1.96 * error:.2%} at a table of seven", flush=True)

    print(f"\n{UNITS:,} units, sessions of {SESSION} rounds, bets of {MIN_BET} to {MAX_BET}. Per 1,000 rounds, with 95% intervals:")
    print(f"{'player':17}{'bettor':9}{'net':>16}{'per bet':>18}{'bet':>6}{'SD':>6}{'SCORE':>14}{'ruined sessions':>20}{'drawdown':>14}")
    runs = {}
    for i, (name, strategy, bettor, size) in enumerate((
        ("trained", PLAYER, trained, rounds),
        ("trained", PLAYER, '"spread"', rounds),
        ("trained", PLAYER, '"kelly"', rounds),
        ("basic_computed", "basic_computed", '"flat"', rounds),
        ("basic_computed", "basic_computed", '"spread"', rounds),
        ("illustrious_18", "illustrious_18", '"spread"', rounds),
        ("perfect_counter", "perfect_counter", trained, counter_rounds),
    )):
        with tempfile.TemporaryDirectory() as tmp:
            chunk = 100_000 if size == rounds else 10_000
            r = simulate(Path(tmp), seats(1, strategy, bettor), size, at["runs"] + i, bankroll(), chunk).manifest["seats"][0]
        kind = "trained" if bettor == trained else bettor.strip('"')
        runs[name, kind] = r
        per_bet, ruin, fall = r["return_per_initial_bet"], r["sessions"]["risk_of_ruin"], r["sessions"]["mean_drawdown"]
        score = f"{r['score']['value']:.1f} ± {1.96 * error_of(r['score']):.1f}" if r["score"] else "none"
        print(f"{name:17}{kind:9}{1000 * r['mean_net']:>+9.2f} ± {1960 * error_of(r):.2f}"
              f"{per_bet['value']:>+10.3%} ± {1.96 * error_of(per_bet):.3%}{r['mean_initial_bet']:>6.2f}{r['std_dev']:>6.2f}{score:>14}"
              f"{ruin['value']:>9.4%} (<{ruin['ci_95_upper']:.4%}){fall['value']:>8.1f} ± {1.96 * error_of(fall):.1f}", flush=True)

    ours, spread = runs["trained", "trained"]["score"], runs["trained", "spread"]["score"]
    results["SCORE"] = False
    if ours and spread:
        gain, error = ours["value"] - spread["value"], float(np.hypot(error_of(ours), error_of(spread)))
        results["SCORE"] = gain > MIN_ERRORS * error
        print(f"\nSCORE above the spread's: {gain:+.1f} ± {1.96 * error:.1f}, {gain / error:.1f} standard errors")
    results["ruin"] = runs["trained", "trained"]["sessions"]["risk_of_ruin"]["ci_95_upper"] <= MAX_RUIN

    (ours, our_error), (kelly, kelly_error) = (log_growth(b, growth_rounds, at[part]) for b, part in ((trained, "growth"), ('"kelly"', "kelly_growth")))
    gain, error = ours - kelly, float(np.hypot(our_error, kelly_error))
    results["growth"] = gain > MIN_ERRORS * error
    print(f"growth per session: {ours:.3%} ± {1.96 * our_error:.3%}, half Kelly on the true count {kelly:.3%} ± {1.96 * kelly_error:.3%}, "
          f"{gain / error:.1f} standard errors apart", flush=True)

    print("\nlost by the trained player against the perfect counter with the same money, in units per round:")
    for i, (name, bettor, units) in enumerate((("trained", trained, UNITS), ("trained", trained, 200), ("spread", '"spread"', 200))):
        m = loss_with_little_money(bettor, units, money_rounds, at["money"] + i)
        results["affordable"] = results.get("affordable", True) and m["unpaid"] == 0
        print(f"  {units:>5,} units, {name:8} {m['loss'][0]:.7f} ± {1.96 * m['loss'][1]:.7f}, of which {m['short'][0]:.7f} in the {m['decisions']:,} "
              f"decisions with less than 7 more bets at hand; {m['unpaid']} plays it could not pay for", flush=True)
    for test, passed in results.items():
        print(f"{test}: {'PASSED' if passed else 'NOT PASSED'}")
    return all(results.values())


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("-o", "--output", type=Path, help="train, and write the model to this .json file")
    parser.add_argument("--name", help="the model's name in manifests; the file's name if left out")
    parser.add_argument("--exam", type=Path, metavar="MODEL", help="test this model file")
    parser.add_argument("--tuned", type=Path, metavar="MODEL", help="compare this model file with count bets tuned to its rules")
    parser.add_argument("--fractions", type=Path, metavar="MODEL", help="try this model file with other Kelly fractions and bankrolls")
    parser.add_argument("--sit-out", type=Path, metavar="MODEL", help="compare this model file and count bets with and without sitting out")
    parser.add_argument("--table-sizes", type=Path, metavar="MODEL", help="try sitting out with this model file beside 1, 3 and 5 other seats")
    parser.add_argument("--full", action="store_true", help="the size and seeds of the shipped model, of its exam or of the comparison")
    args = parser.parse_args()
    if sum(path is not None for path in (args.output, args.exam, args.tuned, args.fractions, args.sit_out, args.table_sizes)) != 1:
        parser.error("give one of -o to train, --exam to test, --tuned to compare, --fractions to try bankrolls, --sit-out and --table-sizes to try that")
    if args.tuned:
        return tuned(args.tuned, **(FULL_TUNED if args.full else TUNED))
    if args.fractions:
        return fractions(args.fractions, **(FULL_FRACTION_RUNS if args.full else FRACTION_RUNS))
    if args.sit_out:
        return sitting_out(args.sit_out, **(FULL_SIT_OUT_RUNS if args.full else SIT_OUT_RUNS))
    if args.table_sizes:
        return table_sizes(args.table_sizes, **(FULL_TABLE_SIZE_RUNS if args.full else TABLE_SIZE_RUNS))
    if args.exam:
        raise SystemExit(0 if exam(args.exam, **(FULL_EXAM if args.full else EXAM)) else 1)

    chosen = FULL_TRAINING if args.full else TRAINING
    model = train(**chosen)
    share, error = explained(model["edge"], valued_starts(**HELD_OUT))
    training = {
        "script": "notebooks/train_bettor.py",
        "simulator_commit": simulator_commit(),
        "edge_from": "the perfect counter's value of the next round (round_ev)",
        "variance_from": f"results of strategies/{PLAYER.name}, SHA-256 {hashlib.sha256(PLAYER.read_bytes()).hexdigest()}",
        **chosen,
        "ridge": RIDGE,
        "held_out": {**HELD_OUT, "variance_explained": round(share, 5), "standard_error": round(error, 5)},
    }
    write(model, args.output, args.name or args.output.stem, training)
    print(f"explains {share:.2%} ± {1.96 * error:.2%} of how the next round's value varies, on held-out shoes\nwrote {args.output}")


if __name__ == "__main__":
    main()
