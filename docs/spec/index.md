# Specification Index

## Domains

| Domain | Covers | File | Next ID |
|---|---|---|---|
| `ENGINE` | Cards, shoe, hands, round state machine, rules, settlement, events | [engine.md](engine.md) | `FR-ENGINE-009` |
| `STRAT` | Strategy trait, chart loading, built-in strategies, EV calculator, oracles | [strat.md](strat.md) | `FR-STRAT-001` |
| `RUN` | Experiment runner, parallelism, aggregation, output formats, CLI, Python bindings | [run.md](run.md) | `FR-RUN-001` |

## Status legend

| Status | Meaning |
|---|---|
| `draft` | agreed in principle, not implemented |
| `active` | implemented and verified |
| `partial` | implemented, with a stated gap |
| `removed` | no longer required; kept so the ID is never reused |

## Requirement registry

| ID | Summary | Status |
|---|---|---|
| `FR-ENGINE-001` | Cards stored as u8 rank codes, no suits | active |
| `FR-ENGINE-002` | Shoe with Fisher-Yates shuffle, cut card, and burn | active |
| `FR-ENGINE-003` | Hand evaluation: totals, soft, pair, blackjack, bust | active |
| `FR-ENGINE-004` | Round engine is a resumable state machine | active |
| `FR-ENGINE-005` | Settlement follows payout rules per outcome | active |
| `FR-ENGINE-006` | Event stream emitted to Observer trait | active |
| `FR-ENGINE-007` | All table rules configurable via Rules struct | active |
| `FR-ENGINE-008` | Stacked shoe constructor for deterministic tests | active |
| `NFR-ENGINE-001` | No heap allocation per round in hot path | active |
| `NFR-ENGINE-002` | Table is Clone (required by oracle strategies) | active |

## Command map

| Command | Purpose | Requirements |
|---|---|---|
| `bjsim run <experiment.toml>` | Run a simulation | `FR-RUN-*` |
| `bjsim replay --run DIR --chunk K --round R` | Replay a specific round | `FR-RUN-*` |
| `bjsim strategy show <id\|path>` | Print a strategy chart | `FR-STRAT-*` |
| `bjsim strategy compute --rules <rules.toml>` | Generate basic strategy chart | `FR-STRAT-*` |
| `bjsim strategy diff <a> <b>` | Show cells that differ between charts | `FR-STRAT-*` |
| `bjsim validate <experiment.toml>` | Config consistency check | `FR-RUN-*` |
| `bjsim bench` | Benchmark rounds per second | `NFR-ENGINE-*` |
