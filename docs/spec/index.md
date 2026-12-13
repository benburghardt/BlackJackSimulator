# Specification Index

## Domains

| Domain | Covers | File | Next ID |
|---|---|---|---|
| `ENGINE` | Cards, shoe, hands, round state machine, rules, settlement, events | [engine.md](engine.md) | `FR-ENGINE-009` |
| `STRAT` | Strategy trait, chart loading, built-in strategies, EV calculator, oracles | [strat.md](strat.md) | `FR-STRAT-010` |
| `RUN` | Experiment runner, parallelism, aggregation, output formats, CLI, Python bindings | [run.md](run.md) | `FR-RUN-009` |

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
| `FR-STRAT-001` | Strategy trait with decide/insurance/even_money/privileges/on_event | active |
| `FR-STRAT-002` | Chart TOML format with hard/soft/pairs tables and cell codes | active |
| `FR-STRAT-003` | Charts compile to flat lookup; no hashing in hot path | active |
| `FR-STRAT-004` | book_card.toml transcription of SPEC §6.3 | active |
| `FR-STRAT-005` | DealerMimic: hit below 17, never doubles/splits/surrenders | active |
| `FR-STRAT-006` | RandomStrategy: uniform over legal actions | active |
| `FR-STRAT-007` | NoisyStrategy: error_rate probability of random other action | active |
| `FR-STRAT-008` | ExploreStrategy: first decision random, then follows base | active |
| `FR-STRAT-009` | bjsim strategy show prints chart grid | active |
| `NFR-STRAT-001` | CloneBox enables Box&lt;dyn Strategy&gt; cloning for oracle look-ahead | active |
| `FR-RUN-001` | ExperimentConfig parsed from TOML with experiment/rules/seats/output sections | active |
| `FR-RUN-002` | Strategy resolver maps config strings to Strategy instances | active |
| `FR-RUN-003` | Deterministic chunk seeding via SplitMix64 | active |
| `FR-RUN-004` | Single-chunk driver loop producing ChunkResult | active |
| `FR-RUN-005` | Welford streaming aggregation with parallel merge | active |
| `FR-RUN-006` | Rayon parallel runner with deterministic results | active |
| `FR-RUN-007` | Manifest output with timing, config echo, per-seat stats | active |
| `FR-RUN-008` | CLI `run` subcommand with experiment file + optional overrides | active |
| `NFR-RUN-001` | ≥1M seat-rounds/sec per core throughput | active |
| `NFR-RUN-002` | Identical results regardless of thread count | active |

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
