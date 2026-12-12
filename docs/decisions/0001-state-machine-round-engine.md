# ADR-0001 — Resumable state machine for the round engine

**Status:** accepted
**Date:** 2026-12-11
**Requirements:** FR-ENGINE-004

## Context

The round engine needs to support four different driving modes: batch
simulation (fast, strategy objects supply decisions), Python step API (an
external agent supplies one decision at a time), a Phase 2 visual replayer
(pause, step, variable speed), and oracle look-ahead (clone the table mid-round
and play out alternatives). A deep call chain that calls into strategies
directly would work for batch mode but cannot be paused, stepped, or cloned
mid-decision.

## Decision

The round engine is a state machine. `Table::begin_round()` and
`Table::apply(decision)` return a `Step` enum (`NeedDecision`, `NeedInsurance`,
`RoundComplete`). A thin driver loop on the outside asks each seat's strategy
for its decision and feeds it back. The engine never calls strategies directly.

## Alternatives considered

| Option | Why not |
|---|---|
| Callback-based: engine calls `strategy.decide()` directly | Cannot pause mid-round, cannot clone mid-decision for oracle look-ahead, couples the engine to the strategy trait |
| Async/await with yielding | Adds runtime complexity, Rust async is not free to clone, and the oracle needs cheap cloning of in-progress rounds |
| Coroutine/generator | Unstable in Rust; same cloning problem as async |

## Consequences

**Accepted costs:**
- The state machine has more explicit states to maintain than a simple
  recursive implementation.
- Every decision point requires encoding the full resumable state.

**Gained:**
- One engine implementation serves all four driving modes.
- `Table` can implement `Clone`, enabling oracle look-ahead by cloning mid-round.
- Testing is simpler: inject any decision sequence without mocking strategies.

**Revisit when:** never — this is load-bearing for Phases 2 and 4.
