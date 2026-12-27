# bjsim

A high-throughput blackjack strategy simulator that measures, with statistical
confidence, how player decisions and table rules affect results.

Blackjack house edges for sensible strategies are 0.3–2%, and small differences
(a chart shortcut, a 1% mistake rate) need 10M+ rounds to resolve. bjsim runs
10M–100M+ rounds in minutes, supports multiple strategies at the same table,
and reports confidence intervals so noise isn't mistaken for signal.

**Status:** M1–M15 are built, which completes the approved work: the simulator, the visualizer (live tables, and replay of finished runs and event logs), the computed and counting strategies, bets and bankrolls, and game history for training models. See [SPEC.md](SPEC.md) §13.
**Owner:** Ben Burghardt

## Quickstart

### Prerequisites

- Rust stable (2021 edition or later; 1.92+ for the visualizer, which Tauri 2 requires)
- Python 3.9+ (only for the `bjsim` Python package)
- Node 18+ and the Tauri CLI (`cargo install tauri-cli --version "^2"`), only for the visualizer

### Build

```bash
git clone https://github.com/benburghardt/BlackJackSimulator.git
cd BlackJackSimulator
cargo build --release
```

### Verify

```bash
cargo test --workspace --exclude bj-viz                # all unit + scenario + property tests
cargo test --release --workspace --exclude bj-viz -- --ignored   # statistical validation, published charts and throughput; about 20 minutes
cargo clippy --workspace --exclude bj-viz              # lint
```

`bj-viz` (the Tauri visualizer) is left out so the simulator builds without
Tauri; see [ADR-0005](docs/decisions/0005-tauri-visualizer-placement.md).

## Project layout

```
crates/
  bj-core/       Cards, shoe, rules, hand evaluation, round state machine, events
  bj-strategy/   Strategy trait, chart loading, built-in strategies
  bj-sim/        Experiment runner: config, seeding, parallelism, aggregation, manifest
  bj-io/         Parquet/CSV writers, Excel summary workbook
  bj-cli/        `bjsim` binary
  bj-py/         `bjsim` Python package (PyO3 + maturin)
  bj-viz/        Visualizer desktop app (Tauri 2; frontend in ui/)
strategies/      Chart files (TOML)
experiments/     Experiment config files (TOML)
notebooks/       Example notebook, and the script that finds basic strategy
docs/            Documentation set
  spec/          Requirements by domain
  decisions/     Architecture decision records
```

### Run a simulation

```bash
cargo run --release --bin bjsim -- run experiments/example.toml
cargo run --release --bin bjsim -- run experiments/example.toml --threads 1 --rounds 100000 --seed 99
```

### Check an experiment, or measure speed

```bash
cargo run --release --bin bjsim -- validate experiments/example.toml
cargo run --release --bin bjsim -- bench --strategy basic_computed    # book_card if not given
```

### Run with output

```bash
cargo run --release --bin bjsim -- run experiments/example.toml --out my_run    # refused if my_run already holds a run
ls my_run/hands/ my_run/decisions/    # Parquet; CSV goes to hands_csv/ and decisions_csv/
```

The columns, and which of them a model may use as input, are in
[SPEC.md](SPEC.md) §9.

### Run a sweep

Any experiment with a `[sweep]` section runs every point of the cartesian
product. See `experiments/rule_sensitivity.toml`; `experiments/` holds the
SPEC §14 studies.

```bash
cargo run --release --bin bjsim -- run experiments/mistake_curve.toml --rounds 1000000 --out my_sweep
ls my_sweep/              # point-000/ … point-005/, sweep.json, summary.xlsx
```

### Bets and bankrolls

`experiments/betting/` compares flat bets with a count spread, half Kelly,
Martingale and an oracle that chooses its bets, and reports return per initial bet, N0, SCORE and risk of ruin. The
settings are in [bet.md](docs/spec/bet.md).

```bash
cargo run --release --bin bjsim -- run experiments/betting/spread_illustrious_18.toml --rounds 20000000
```

### Python

```bash
python -m venv .venv
.venv/Scripts/python -m pip install maturin pandas    # .venv/bin/python on Linux/macOS
.venv/Scripts/python -m pip install -e "crates/bj-py[parquet]"    # leave out [parquet] if you only need summaries
```

```python
import bjsim
res = bjsim.run("experiments/mistake_curve.toml", rounds=1_000_000)
res.summary                      # pandas DataFrame, one row per sweep point x seat
res.hands_files                  # with [output] hands on: pandas.read_parquet(res.hands_files)
bjsim.columns("decisions", role="feature")   # what a model may look at; read help(bjsim.columns) before training

env = bjsim.Env(rules={"decks": 6}, seats=[{"strategy": "agent"}, {"strategy": "book_card"}], seed=1)
obs = env.reset()
obs, reward, done, info = env.step("H")
```

`bjsim.gym` offers the same seat as a Gymnasium environment, with insurance and a
mask of the legal actions. It needs the `gym` extra.

```python
import gymnasium, bjsim.gym
env = gymnasium.make("bjsim/Blackjack-v0", rules={"decks": 6})
obs, info = env.reset(seed=1)
obs, reward, terminated, truncated, info = env.step(env.action_space.sample(info["action_mask"]))
```

`notebooks/explore_a_run.ipynb` looks at a run's history and then finds basic
strategy from the outcomes of random play. It needs the `notebook` extra:

```bash
.venv/Scripts/python -m pip install -e "crates/bj-py[notebook]"
.venv/Scripts/jupyter lab notebooks/explore_a_run.ipynb
```

### Replay a specific round

For a sweep, point `--run` at the point's directory (`my_sweep/point-003`).

```bash
cargo run --bin bjsim -- replay --run my_run --chunk 0 --round 5 --events
```

To keep the first rounds' events in a file the visualizer can open:

```bash
cargo run --release --bin bjsim -- run experiments/example.toml --out my_log --events 1000   # my_log/events.jsonl
```

### Visualizer

Plays a table one event at a time, forwards or backwards, or jumps to a round
by chunk and round number. It opens an experiment (`.toml`), a finished run
(its `manifest.json`) or an event log (`events.jsonl`). Beside the table it
shows the strategy chart of the seat that is playing, with the cell used and any
departure from it marked, each hand's bet, and each seat's bankroll with a chart of
it over the rounds played.

```bash
npm --prefix crates/bj-viz/ui install    # once
cd crates/bj-viz && cargo tauri dev
```

### Strategy chart

```bash
cargo run --bin bjsim -- strategy show book_card
cargo run --bin bjsim -- strategy show strategies/book_card.toml
```

### Compute optimal basic strategy

```bash
cargo run --release --bin bjsim -- strategy compute --rules experiments/example.toml -o computed.toml
cargo run --bin bjsim -- strategy show computed.toml
```

### Compare two strategy charts

```bash
cargo run --release --bin bjsim -- strategy diff book_card basic_computed --rules experiments/example.toml
```

## Documentation

| Document | Purpose |
|---|---|
| [SPEC.md](SPEC.md) | Full project specification |
| [AGENTS.md](AGENTS.md) | Conventions and navigation index |
| [DOCS-SYSTEM.md](DOCS-SYSTEM.md) | How the documentation standard works |
| [docs/architecture.md](docs/architecture.md) | System shape and boundaries |
| [docs/spec/index.md](docs/spec/index.md) | Requirements and command map |
| [docs/decisions/](docs/decisions/) | Architecture decision records |
| [docs/DECISIONS.md](docs/DECISIONS.md) | Implementation choices on spec ambiguities |

## Non-goals

- No continuous shuffling machine
- No model training inside the simulator
- No human play, animation or installer in the visualizer
