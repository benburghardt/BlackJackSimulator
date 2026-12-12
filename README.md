# bjsim

A high-throughput blackjack strategy simulator that measures, with statistical
confidence, how player decisions and table rules affect results.

Blackjack house edges for sensible strategies are 0.3–2%, and small differences
(a chart shortcut, a 1% mistake rate) need 10M+ rounds to resolve. bjsim runs
10M–100M+ rounds in minutes, supports multiple strategies at the same table,
and reports confidence intervals so noise isn't mistaken for signal.

**Status:** M2 complete (strategy + CLI). I/O, runner, and advanced strategies not yet built.
**Owner:** Ben Burghardt

## Quickstart

### Prerequisites

- Rust stable (2021 edition or later)

### Build

```bash
git clone <repo-url>
cd bjsim
cargo build --release
```

### Verify

```bash
cargo test --workspace                # all unit + scenario + property tests
cargo test --workspace -- --ignored   # allocation test
cargo clippy --workspace              # lint
```

## Project layout

```
crates/
  bj-core/       Cards, shoe, rules, hand evaluation, round state machine, events
  bj-strategy/   Strategy trait, chart loading, built-in strategies
  bj-cli/        `bjsim` binary
strategies/      Chart files (TOML)
docs/            Documentation set
  spec/          Requirements by domain
  decisions/     Architecture decision records
```

Future crates (`bj-sim`, `bj-io`, `bj-py`) are defined in SPEC.md but not
yet implemented.

### Strategy chart

```bash
cargo run --bin bjsim -- strategy show book_card
cargo run --bin bjsim -- strategy show strategies/book_card.toml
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

## Non-goals (Phase 1)

- No variable betting — every seat bets 1 unit every round
- No count-based play changes — counts are recorded, not acted on
- No GUI — the engine emits events that Phase 2 will consume
- No continuous shuffling machine
