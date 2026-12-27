# ADR-0012 — Chart cells are worked out from events and each seat's chart

**Status:** accepted
**Date:** 2026-12-27
**Requirements:** FR-VIZ-008, FR-IO-016, FR-ENGINE-006

## Context

The viewer has to highlight the chart cell behind each play. No event names a
cell, and an event log held only strategy names, which say nothing about the
chart inside a `noisy` seat or a chart file. ADR-0006 rules out asking the
engine or the strategy: the view is rebuilt from events, so that a log is drawn
like a live table.

Which cell is read depends on the cards, the up-card and what the seat was
allowed to do. A pair that cannot be split, for one, is played by its total.

## Decision

A chart is a fixed property of the table, as the rules are. The strategy names
its chart (`Strategy::chart`, forwarded by wrappers), `TableView` is given each
seat's chart when it is made, and an event log's header holds them.
`PlayerDecision` now carries the actions that were allowed. From these the view
finds the cell with the lookup the strategies themselves use.

The log's format version stays at 1. Both additions are optional when read, and
older readers ignore them.

## Alternatives considered

| Option | Why not |
|---|---|
| Put the cell in the `PlayerDecision` event | The engine would have to know about charts, which it sits below |
| Work the allowed actions out again in the view | Repeats the split, double and surrender rules, and could not know when a bankroll is too small (`FR-BET-007`) |
| Resolve a log's charts again from its strategy names | Fails for wrapped strategies and chart files, and `basic_computed` may have changed since |

## Consequences

**Accepted costs:**
- A log's first line grows by about two kilobytes for each seat with a chart.
- A wrapper that does not forward `chart` shows "no chart" without any error.
- Declining early surrender still has no event. The view infers it from the
  hand's first play, and misses it when a dealer blackjack ends the round.

**Gained:**
- Deviations, errors and random plays are found the same way for every strategy,
  by comparing the play with the chart.
- A log can be drawn without the chart files it was played from.

**Revisit when:** A strategy plays from more than one chart, or declined early
surrenders have to be shown.
