# ADR-0010 — Keep the split and fixed-composition approximations, exact enough for charts from four decks up

**Status:** accepted
**Date:** 2026-12-26
**Supersedes:** [ADR-0002](0002-split-ev-approximation.md)
**Requirements:** FR-STRAT-011, FR-STRAT-012, NFR-STRAT-004

## Context

ADR-0002 values a split as twice one post-split hand, without resplits, and
keeps the shoe fixed while a hand draws. It claimed that this changes no
basic-strategy cell and that the results match published charts, but nothing
tested either claim. The validation of `NFR-STRAT-004` now does, and both hold
for four to six decks only:

| Decks | Against published charts (S17 and H17, peek and ENHC, with and without DAS) |
|---|---|
| 4, 5, 6 | Every cell agrees |
| 8 | One cell differs, and is a tie when played out |
| 1, 2 | Three to five cells differ per chart |

Not every difference is an error. Played out, the published play earns more in
one-deck soft 13 vs 4 and two-deck 11 vs A and 6-6 vs 7, the last two by 0.003
and 0.006 units; other cells are ties, or favor the computed play.

The fixed composition puts hit and double EVs off by up to about 0.02 units on
one deck, shrinking in proportion to the number of decks. Leaving out resplits
costs more: where they are allowed, the measured split EV is up to 0.10 units
higher than calculated (8-8 vs 7, six decks). That does not change a six-deck
cell, but the calculated split EVs should not be read as exact.

## Decision

Keep both approximations of ADR-0002 unchanged for `basic_computed` and
`oracle_hole`. State their limit, and let the validation tests list the cells
that are affected, so that any new one fails.

## Alternatives considered

| Option | Why not |
|---|---|
| Remove drawn cards from the composition here too | SPEC §7 sets the fixed composition as the basic-strategy convention. The perfect counter gets its own exact calculation instead (ADR-0009) |
| Correct the affected cells by hand | A generated chart would no longer be what the calculator says for its rules |

## Consequences

**Accepted costs:**
- One- and two-deck `basic_computed` charts are slightly below the best
  total-dependent play in a few cells.
- An experiment that compares strategies at one or two decks should allow for
  this before calling `basic_computed` the best chart.

**Gained:**
- Charts still compute quickly, and their limits are measured.

**Revisit when:** one- or two-deck results need a chart that is optimal in every
cell.
