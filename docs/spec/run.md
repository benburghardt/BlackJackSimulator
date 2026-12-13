# Run Specification

**Domain code:** `RUN`
**Owns:** Experiment runner, chunking, parallelism, streaming aggregation, output formats (Parquet/CSV/Excel), CLI, Python bindings.
**Related:** [SPEC.md](../../SPEC.md) §8–11

## Context

The runner orchestrates simulations: it reads experiment configs, splits work
into deterministic chunks, runs them in parallel via rayon, streams aggregates,
and writes output. The CLI and Python bindings are thin interfaces over this
machinery.

## Functional requirements

### FR-RUN-001 — Experiment config parsed from TOML

`ExperimentConfig` is parsed from a TOML file with `[experiment]`, `[rules]`,
`[[seats]]`, and `[output]` sections. Missing rules fields default from
`Rules::default()`. Seat count is derived from the `[[seats]]` array length.
The `[sweep]` section is recognized but rejected as "not yet implemented".

**Acceptance:** Valid TOML parses; invalid configs produce clear errors.

### FR-RUN-002 — Strategy resolver

`resolve_strategy()` maps a seat config's strategy string + params to a
`Box<dyn Strategy>`:

- `"book_card"` → `ChartStrategy` from `book_card()`
- Path ending `.toml` → `ChartStrategy` from `load_chart_file()`
- `"dealer_mimic"` → `DealerMimic` (reads `hit_soft_17` from params)
- `"random"` → `RandomStrategy` (reads `p_insurance` from params)
- `"noisy"` → `NoisyStrategy` (requires `base` and `error_rate` params)
- `"explore"` → `ExploreStrategy` (requires `base` param)

**Acceptance:** All built-in names resolve; unknown name errors; `.toml` path resolves.

### FR-RUN-003 — Deterministic chunk seeding

`derive_chunk_seed(master_seed, chunk_idx)` uses SplitMix64 finalizer.
Each chunk creates its own `Xoshiro256PlusPlus` from the derived seed for
shuffling, plus per-seat RNGs seeded from `splitmix64(chunk_seed + seat_idx + 1)`.

**Acceptance:** Known test vectors match; same seed → same output.

### FR-RUN-004 — Single-chunk driver loop

`run_chunk()` creates a fresh `Table`, shuffles, runs N rounds, drives the
state machine with strategy decisions, and accumulates per-seat results into
`SeatAccumulator`s.

**Acceptance:** 1000 rounds produce correct structure and counts.

### FR-RUN-005 — Welford streaming aggregation with parallel merge

`WelfordAccumulator` tracks count/mean/M2 with `push(x)` and `merge(other)`
(Chan's parallel algorithm). `SeatAccumulator` wraps one Welford for net, plus
round/hand/wagered totals.

**Acceptance:** Merge of two halves equals single-pass result.

### FR-RUN-006 — Rayon parallel runner

`run_experiment()` splits rounds into chunks, dispatches via
`rayon::par_iter().map_init().reduce()`. Each chunk resolves strategies
per-thread to avoid Sync requirements. Merge via accumulator reduction.

**Acceptance:** Determinism test passes (1 thread vs 4 threads identical).

### FR-RUN-007 — Manifest output

`Manifest` JSON includes: experiment name, seed, rounds, chunk_size, threads
used, start/end time (ISO 8601), wall_clock_secs, throughput
(seat-rounds/sec), per-seat summary (strategy_id, mean_net, std_dev,
ci_95_lower, ci_95_upper, total_rounds, total_hands), software version.

**Acceptance:** Manifest serializes to valid JSON with all fields.

### FR-RUN-008 — CLI `run` subcommand

`bjsim run <experiment.toml> [--rounds N] [--seed S] [--threads T]`
parses config, applies CLI overrides, runs experiment, prints manifest JSON
to stdout and summary to stderr.

**Acceptance:** CLI runs and produces expected output.

## Non-functional requirements

### NFR-RUN-001 — Throughput ≥1M seat-rounds/sec per core

Single-threaded with `book_card` strategy, 6-deck shoe, 1M rounds.

### NFR-RUN-002 — Identical results regardless of thread count

Same config with 1 and 4 threads produces bit-identical mean/variance per seat.

## Out of scope (M3)

- Excel summary — M5
- Sweep experiments — M8
- Python bindings — later milestone
- Gymnasium compatibility — Phase 4
- Betting strategy configuration — later

**Note:** Parquet/CSV output and replay are now in domain `IO`, see [io.md](io.md).
