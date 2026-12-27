# ADR-0002 — Split EV approximation and total-dependent composition

**Status:** superseded by [ADR-0010](0010-limits-of-the-ev-approximation.md)
**Date:** 2026-12-14
**Requirements:** FR-STRAT-011

## Context

Computing the exact EV of splitting a pair requires modeling all possible
resplit outcomes, correlations between the two post-split hands, and the
composition changes from cards dealt to each hand. An exact calculation is
exponentially expensive for resplits and would couple the EV calculator to a
specific max-split-hands limit.

## Decision

**Split EV:** Approximate as EV(one post-split hand) × 2. The post-split hand
draws one card from the composition, then plays optimally (hit, stand, double
if DAS permitted). Resplitting is not modeled.

**Composition model:** The composition used for all player EV calculations in
basic strategy mode is the full shoe minus the three visible initial cards
(player's two cards + dealer up-card). The composition is NOT updated when the
player draws additional cards during hit/double. This is a standard
simplification used by published basic strategy generators.

## Alternatives considered

| Option | Why not |
|---|---|
| Exact recursive split with resplit modeling | Exponential complexity; marginal accuracy gain for basic strategy |
| Update composition on each player draw | Would require per-draw memoization keys; basic strategy tables don't depend on exact draw order |
| Infinite deck approximation (no composition tracking) | Loses accuracy for small deck counts (1-2 decks); composition tracking is cheap |

## Consequences

**Accepted costs:**
- Split EVs are slightly less accurate than an exact calculation, particularly
  for resplit scenarios. The error is small enough that it doesn't change any
  basic strategy cell in practice.
- The composition model means player draw probabilities are slightly off for
  multi-card hands. This is the same approximation used by standard references.

**Gained:**
- Chart computation runs in under a second for any rule set.
- The EV calculator is simple to understand and verify.
- Results match published basic strategy charts from Wizard of Odds.

**Revisit when:** implementing composition-dependent (oracle) strategies in M7,
which will need exact composition tracking per draw.
