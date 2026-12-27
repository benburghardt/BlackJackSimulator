# ADR-0009 — The oracle can plan a whole shoe; the perfect counter values splits with a fixed policy

**Status:** accepted
**Date:** 2026-12-26
**Requirements:** FR-STRAT-025, FR-STRAT-026

## Context

The owner asked for two reference players: an oracle that knows the card order
and plays the perfect game for it, and a perfect counter that knows only which
cards it has not seen. `oracle_shoe` (`FR-STRAT-016`) knows the order but wins
each round on its own, ignoring where the round leaves the next one. The EV
functions behind `basic_computed` keep the composition fixed while a hand is
drawn ([ADR-0002](0002-split-ev-approximation.md)), which a player who tracks
every card should not.

Design prototypes, not repo code, gave these figures for the oracle: 150
six-deck shoes, heads-up, 1-unit bets, S17, late surrender, double after split,
75% penetration, one burn card.

| Plan | Net per round | Net per shoe |
|---|---|---|
| Best net each round | 1.019 | 42.2 |
| Best total for the shoe | 1.590 | 59.7 |
| Best average per round | 1.666 | 56.6 |

## Decision

`oracle_shoe` gains an objective. `round` keeps today's behavior; `shoe`
maximizes the total to the cut card by dynamic programming over shoe position,
as the owner's example program does. An optional cost per round turns the
total into the best average.

The perfect counter gets its own EV calculation, which removes every drawn
card. It values a split exactly, resplits included, for a fixed way of playing
the hands after the split.

## Alternatives considered

| Option | Why not |
|---|---|
| Keep only the per-round oracle | It is not the perfect game for the shoe: the prototype wins about 40% more per shoe by planning ahead |
| Use the existing `basic_computed` EV functions for the counter | They keep the composition fixed (D-003, D-004), so they ignore the information the counter is meant to use |
| Value splits with later hands adapting to cards seen in earlier ones | Every later hand's value would depend on all the cards of the hands before it |

## Consequences

**Accepted costs:**
- There is no single "best" oracle number: `shoe` is the ceiling per shoe, not
  per round. Both metrics must be reported.
- Planning a shoe needs neighbors whose play can be predicted, so some tables
  are rejected.
- The counter slightly undervalues splitting: by 0 to 0.025 units on 14–17
  card shoes in the prototype, not measured at six decks.
- There are two EV calculations to maintain, one for charts and one for the
  counter.

**Gained:**
- A true ceiling for a known card order, and one for counting cards.
- Published charts and existing `basic_computed` results are untouched.

**Revisit when:** the split undervaluation, measured at six decks, is large
enough to change a decision.

## Later measurement

**2026-12-27:** The 0 to 0.025 units given above for the split undervaluation is
typical, not a bound. An independent review measured a mean of 0.005 to 0.008
and a maximum of 0.245 units, on extreme shoes of 11 to 15 unseen cards. The
decision stands. Six decks remain unmeasured.
