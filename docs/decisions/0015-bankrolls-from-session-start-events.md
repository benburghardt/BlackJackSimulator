# ADR-0015 — Bankrolls are followed from session starts and results

**Status:** accepted
**Date:** 2026-12-27
**Requirements:** FR-VIZ-009, FR-VIZ-010, FR-IO-016, FR-BET-006

## Context

The viewer has to show each seat's bankroll, and it is rebuilt from events
([ADR-0006](0006-visualizer-view-rebuilt-from-events.md)). The events held bets
and results, but not what a session starts with or when one starts. A session
can end early, so its length alone does not say when the next begins.

## Decision

A `SessionStart` event, sent before the bets of a session's first round, holds
the starting bankroll and the minimum bet. The view adds each round's net to the
bankroll, with the rounding the run uses, and finds a seat ruined when less than
the minimum bet is left.

`SessionStart` comes from bj-sim, which keeps the bankrolls, not from the
engine. The opening shuffle comes before it, so the view is also told the first
session's bankroll when it is made, as it is the rules; for a log that is its
first `SessionStart`.

A log with a bankroll is format version 3, which an older viewer refuses instead
of misreading. Versions 1 and 2 are still written when they are enough, and
still read. The header also holds the dollar value of a unit, which is optional
when read.

The bankroll chart is kept as a history beside the view, not in it, and thinned
to the width of the drawing in Rust.

## Alternatives considered

| Option | Why not |
|---|---|
| An event with every seat's bankroll each round | Repeats what the results already say, for every round and seat |
| Session length and bankroll in the log's header | The view would have to repeat the rules for when a session ends |
| Keep the history in `TableView` | The view is copied for every step and checkpoint |

## Consequences

**Accepted costs:**
- The view repeats one line of the run's arithmetic. They share the function,
  and a test compares the two after every round.
- A version 2 log written before this does not say whether there was a
  bankroll. The viewer shows what each seat won, and says why.

**Gained:**
- Live tables, runs and logs show bankrolls through the same code.

**Revisit when:** Seats can start with different bankrolls, or a bankroll changes
other than by a round's result.
