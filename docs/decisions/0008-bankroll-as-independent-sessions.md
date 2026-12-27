# ADR-0008 — A bankroll is simulated as many independent sessions inside chunks

**Status:** accepted
**Date:** 2026-12-26
**Requirements:** FR-BET-006, NFR-BET-001

## Context

M13 adds variable bets and a bankroll. A bankroll makes each round depend on
the rounds before it: the money left limits bets, doubles and splits, and
running out ends play. The runner gets its speed and reproducibility from
chunks that do not depend on each other: each is seeded on its own, they run
in parallel with identical results for any thread count (`FR-RUN-003`,
`NFR-RUN-002`), and replay regenerates a chunk without the ones before it
([ADR-0007](0007-replay-by-regeneration.md)).

## Decision

A run plays many independent sessions. Each starts with a fresh bankroll and
lies inside one chunk, so no bankroll crosses a chunk boundary. The owner
approved this with defaults of a 200-unit bankroll and 500-round sessions.

## Alternatives considered

| Option | Why not |
|---|---|
| One bankroll for the whole run | Each chunk would need the final bankroll of the chunk before it, so chunks could neither run in parallel nor be replayed on their own |

## Consequences

**Accepted costs:**
- A session cannot be longer than a chunk.
- Session length and `chunk_rounds` interact: a session can be cut off by the
  end of its chunk. How that is counted is open in
  [bet.md](../spec/bet.md).

**Gained:**
- Chunks stay parallel, deterministic and independently replayable.
- One run gives many bankroll outcomes, which is what an estimate of risk of
  ruin with a confidence interval needs.

**Revisit when:** a study needs a session longer than a chunk can hold.
