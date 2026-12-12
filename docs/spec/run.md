# Run Specification

**Domain code:** `RUN`
**Owns:** Experiment runner, chunking, parallelism, streaming aggregation, output formats (Parquet/CSV/Excel), CLI, Python bindings.
**Related:** [SPEC.md](../../SPEC.md) §8–11

## Context

The runner orchestrates simulations: it reads experiment configs, splits work
into deterministic chunks, runs them in parallel via rayon, streams aggregates,
and writes output. The CLI and Python bindings are thin interfaces over this
machinery.

Requirements will be written when M3 implementation begins.

## Out of scope

- Gymnasium compatibility and vectorized environments — Phase 4
- Betting strategy configuration — Phase 3
