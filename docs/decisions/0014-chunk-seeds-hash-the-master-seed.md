# ADR-0014 — Chunk seeds hash the master seed before adding the chunk index

**Status:** accepted
**Date:** 2026-12-27
**Amends:** [ADR-0004](0004-sweep-expansion-and-seeding.md)
**Requirements:** FR-RUN-003, FR-RUN-010, FR-IO-020

## Context

A chunk's seed was `mix(master + k)`, with `mix` the SplitMix64 finalizer. So
chunk `k` of seed `s` was chunk 0 of seed `s + k`. Runs with seeds 1, 2 and 3
shared all but a few of their chunks, and combining them counted the same rounds
several times. Training and validation runs could overlap in the same way, with
nothing in the output to show it.

## Decision

A chunk's seed is `mix(mix(master) + k)`. Hashing the master seed first puts the
chunk seeds of any two runs in unrelated places among 2^64, so sharing one is no
likelier than a hash collision. The shoe, every seat's strategy and the folds all
take their streams from the chunk seed, so this covers them; bettors draw no
random numbers.

ADR-0004 stands otherwise: a sweep point still has a master seed of its own, and
point 0 still has the run's.

## Alternatives considered

| Option | Why not |
|---|---|
| Keep it, and tell users to space their seeds | Seeds 1, 2 and 3 are what people pick, and the mistake cannot be seen in the results |
| One long stream, with jumps ahead per chunk | Seeds still need hashing to be unrelated, and jumping to chunk `k` costs time in proportion to `k` when replaying it |

## Consequences

**Accepted costs:**
- Every run gives other rounds than before for the same seed. The owner accepted
  that old runs need not replay. The manifest holds a number for the derivation,
  so `bjsim replay` and the viewer refuse an older run instead of dealing other
  rounds than it recorded.

**Gained:**
- Runs with any different seeds can be combined, or used to validate each other.

**Revisit when:** another change breaks replay anyway.
