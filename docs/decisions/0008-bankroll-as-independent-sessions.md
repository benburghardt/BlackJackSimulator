# ADR-0008 — A bankroll is simulated as many independent sessions inside chunks

**Status:** accepted; the session layout below is proposed and awaits the owner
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
approved this with defaults of a 200-unit bankroll and 500-round sessions. Every
session starts with a fresh shuffle and a full bankroll, including after a
ruin, and none is cut off by the end of its chunk.

### Session layout (proposed)

Those last two rules pull against each other. If a ruined seat starts over at
once and the chunk still ends after a fixed number of rounds, the last session
is usually cut short. And at a table with several seats, one seat's fresh
shuffle would interrupt the others' sessions.

The proposal fixes the number of sessions in a chunk instead of the number of
rounds:

1. Sessions belong to the table. All seats start one together, with a fresh
   shuffle and full bankrolls.
2. A chunk plays `chunk_rounds ÷ session length` sessions, one after another.
   `rounds` and `chunk_rounds` must be multiples of the session length;
   anything else is an error at load that names the nearest valid value.
3. A ruined seat sits out, with no bet and no cards, until the table's session
   ends. The session ends after its full length, or as soon as every seat is
   ruined, and the next one starts at once.

A seat alone at the table therefore starts over right after a ruin. Only at a
shared table does it wait for the others.

## Alternatives considered

| Option | Why not |
|---|---|
| One bankroll for the whole run | Each chunk would need the final bankroll of the chunk before it, so chunks could neither run in parallel nor be replayed on their own |
| Layout: restart at once, fixed rounds per chunk, count the cut-off session | A session with fewer rounds has less time to go broke, so risk of ruin comes out too low |
| Layout: the same, but discard the cut-off session | Sessions that go broke early are more likely to fit in the space left, so risk of ruin comes out too high |
| Layout: each seat restarts at once at a shared table | Its fresh shuffle takes the shoe away from seats in the middle of a session; without the shuffle, the session does not start fresh |
| Layout: end everyone's session when one seat is ruined | A seat's session length would depend on its neighbors' luck, and its risk of ruin would come out too low |
| Layout: keep dealing a ruined seat uncounted hands | The other seats' cards would not change, but the simulator would play and record hands that are not part of any result |

## Consequences

**Accepted costs:**
- A session cannot be longer than a chunk.
- With the proposed layout, a run plays at most `rounds` rounds, and fewer when
  every seat of a session goes broke early. A chunk's last round is known only
  once it has been played, which `bjsim replay` and the viewer must handle.
- With the proposed layout, seats at a shared table play different numbers of
  rounds, and a ruined seat leaving changes the cards the others get. The deal
  stays random for them, but fewer hands per round means more rounds per shoe,
  so a counter's results can shift slightly. Bankroll studies are cleanest
  with one seat per table.

**Gained:**
- Chunks stay parallel, deterministic and independently replayable.
- With the proposed layout, every session runs to its natural end and their
  number is fixed in advance, so the share that go broke is an unbiased
  estimate.
- One run gives many bankroll outcomes, which is what an estimate of risk of
  ruin with a confidence interval needs.

**Revisit when:** a study needs a session longer than a chunk can hold.
