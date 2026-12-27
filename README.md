# bjsim

A high-throughput blackjack strategy simulator that measures, with statistical
confidence, how player decisions and table rules affect results.

Blackjack house edges for sensible strategies are 0.3–2%, and small differences
(a chart shortcut, a 1% mistake rate) need 10M+ rounds to resolve. bjsim runs
10M–100M+ rounds in minutes, supports multiple strategies at the same table,
and reports confidence intervals so noise isn't mistaken for signal.

**Status:** M1–M15 are built: the simulator, the visualizer (live tables, and replay of finished runs and event logs), the computed and counting strategies, bets and bankrolls, and game history for training models. M16, a player trained on that history, is in progress: it plays by the cards it has not seen, but does not size its bets yet. See [SPEC.md](SPEC.md) §13.
**Owner:** Ben Burghardt

**New here? Read [How to use bjsim](docs/how-to-use.md).** It covers installing,
every command and setting, reading the results, Python, and the visualizer, and
assumes no knowledge of Rust or of blackjack statistics.

## Quickstart

### Prerequisites

- Rust stable (2021 edition or later; 1.92+ for the visualizer, which Tauri 2 requires)
- Python 3.9+ (only for the `bjsim` Python package)
- Node 18+ and the Tauri CLI (`cargo install tauri-cli --version "^2"`), only for the visualizer

### Build and run

```bash
git clone https://github.com/benburghardt/BlackJackSimulator.git
cd BlackJackSimulator
cargo run --release --bin bjsim -- run experiments/example.toml --rounds 200000 --out runs/quickstart
```

This prints each seat's result with its confidence interval and writes
`runs/quickstart/summary.xlsx` and the raw tables. Next steps are in the guide:

| To | See |
|---|---|
| Pick an experiment for a question | [Which experiment answers my question?](docs/how-to-use.md#4-which-experiment-answers-my-question) |
| Write an experiment | [Write your own experiment](docs/how-to-use.md#5-write-your-own-experiment) |
| Understand the output | [Read the results](docs/how-to-use.md#12-read-the-results) |
| Analyze runs or train a model in Python | [Python: run and analyze](docs/how-to-use.md#14-python-run-and-analyze) |
| Train a player that beats basic strategy | [Train a player](docs/how-to-use.md#train-a-player) |
| Watch a table being played | [The visualizer](docs/how-to-use.md#17-the-visualizer) |

### Verify

```bash
cargo test --workspace --exclude bj-viz                # all unit + scenario + property tests
cargo clippy --workspace --exclude bj-viz              # lint
```

`bj-viz` (the Tauri visualizer) is left out so the simulator builds without
Tauri; see [ADR-0005](docs/decisions/0005-tauri-visualizer-placement.md). The
slow statistical tests, and the checks for the visualizer and the Python
package, are in [AGENTS.md](AGENTS.md), with a map of the repository.

## Documentation

| Document | Purpose |
|---|---|
| [docs/how-to-use.md](docs/how-to-use.md) | User guide: every feature, and how to read the output |
| [SPEC.md](SPEC.md) | Full project specification |
| [AGENTS.md](AGENTS.md) | Conventions and navigation index |
| [DOCS-SYSTEM.md](DOCS-SYSTEM.md) | How the documentation standard works |
| [docs/architecture.md](docs/architecture.md) | System shape and boundaries |
| [docs/spec/index.md](docs/spec/index.md) | Requirements and command map |
| [docs/decisions/](docs/decisions/) | Architecture decision records |
| [docs/DECISIONS.md](docs/DECISIONS.md) | Implementation choices on spec ambiguities |

## Non-goals

- No continuous shuffling machine
- No model training inside the simulator: scripts in `notebooks/` do it, through Python
- No human play, animation or installer in the visualizer

## License

[MIT](LICENSE)

The MIT license does not cover some published figures in the tests. They are
cited from [Wizard of Odds](https://wizardofodds.com/), whose site says "All
rights reserved", and are included only to check the simulator:

- expected returns by hand: `crates/bj-strategy/tests/data/woo_6d_s17_*.tsv`
- strategy charts: `crates/bj-strategy/tests/published_charts.rs`
- dealer bust rates: `crates/bj-strategy/tests/ev_validation.rs`
- house edges: `crates/bj-sim/tests/validation.rs`
