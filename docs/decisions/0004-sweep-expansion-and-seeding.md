# ADR-0004 — Sweeps expand at the TOML level; each point gets its own seed stream

**Status:** accepted, amended by [ADR-0014](0014-chunk-seeds-hash-the-master-seed.md)
**Date:** 2026-12-14
**Requirements:** FR-RUN-009, FR-RUN-010, FR-RUN-011

## Context

SPEC §8.1 defines `[sweep]` as a cartesian product over `rules.*` and
`seats[i].params.*` keys. SPEC §8.2 says chunk seeds come from
`hash(master_seed, config_hash, k)`. Until M8 they came from
`hash(master_seed, k)`. Every point must stay replayable with
`bjsim replay`, which rebuilds a run from the TOML stored in its manifest.

## Decision

A sweep is expanded on the parsed TOML value. Each point gets complete TOML
text of its own (overrides applied, `[sweep]` removed), which is parsed as an
ordinary config and stored in that point's manifest. A point's master seed is
derived from the run seed and its `config_id`. `config_id` 0 returns the run
seed unchanged. The owner chose per-point streams over shared streams on
2026-12-14.

## Alternatives considered

| Option | Why not |
|---|---|
| Shared seeds across points (common random numbers) | Tighter comparisons between points, but the points become correlated, the independent per-point CIs no longer mean what they say, and it departs from SPEC §8.2. |
| Hash the whole config (`config_hash` literally) | Any cosmetic config change would reshuffle every stream, and plain runs would lose their existing results. `config_id` is stable and unique within a sweep. |
| Expand on `ExperimentConfig` | Points would have no TOML of their own, so `replay` could not rebuild them. |

## Consequences

**Accepted costs:**
- The stored config TOML is re-serialized, so comments in the original file
  are not kept in manifests.
- Reordering or renaming sweep keys changes which `config_id` (and seed) a
  combination gets.

**Gained:**
- Plain runs give the same results as before M8, and any point replays exactly.
- CLI overrides are written into the stored TOML, so `replay` honours
  `--seed`/`--rounds`. Before M8, overrides were silently lost on replay.

**Revisit when:** a study needs paired comparisons across points tighter than
independent CIs allow. Add common random numbers as an opt-in then.
