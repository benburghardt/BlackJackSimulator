# ADR-0021 — Small bankrolls use a larger Kelly fraction, not another bettor

**Status:** accepted; its open question, sitting out, is settled in [ADR-0022](0022-sitting-out-needs-a-seat-that-always-plays.md)
**Date:** 2026-12-27
**Requirements:** FR-BET-013, FR-BET-014

## Context

Half Kelly on the trained model hardly leaves the minimum bet with 200 units: to bet 2
it needs an edge of about 2.7%, which 4% of rounds have. The owner asked for different
betting approaches, set a limit of 5% of sessions ruined, and compares by SCORE.

A study tuned each approach on development seeds with that limit, then compared them
once in the simulator, with prototypes that were not kept: the trained player under the
rules of its model (six decks, dealer stands on soft 17, late surrender), alone at the
table, at bets of 1 to 12, sessions of 500 rounds, and 400 million rounds for each bettor
and bankroll (seeds 623000100, 623000200, 623000500 and 623001000).

The choice below is a recommendation of that study. It was followed under the owner's
general go-ahead and not put to the owner on its own.

## Decision

**No new bettor.** The `fraction` that `trained` already has solves most of it, so the
guide says which one suits which bankroll. The default stays one half.

**The guide recommends milder fractions than the best SCORE.** At 200 units that was
3.5, at 100 units 5. A 5% risk per session adds up when the same money is played on, so
the guide says 2.5 and 3.

## Alternatives considered

SCORE and ruined sessions in the study, each approach tuned, by starting bankroll:

| Approach | 100 units | 200 units | 1,000 units | Why not |
|---|---|---|---|---|
| *Larger `fraction` (chosen)* | 35.8, 4.0% | 44.5, 0.1% | 49.1, 0% | |
| Kelly on the bankroll, but on no more than 600 units | 37.2, 3.9% | 46.5, 0.4% | 48.7, 0% | One setting for every bankroll and fewer losing sessions, but at most 2 points of SCORE for one more setting |
| A spread over the predicted edge | 28.9, 4.4% | 47.6, 4.1% | 49.3, 0% | Its SCORE at 200 units is bought with ruin |
| A plan for the whole session by dynamic programming, for SCORE | 38.5, 4.4% | 47.4, 2.0% | 49.2, 0% | At most 3 points, for a solver and more data in the model file |
| The same, for the most profit | 26.7, 4.4% | 31.9, 3.6% | 30.7, 0% | Wins more units only by betting far more, with deep falls |
| The same, for ending ahead | 0.5, 0.3% | 2.2, 0.5% | 0.8, 0% | Ends behind in only 11% of sessions at 200 units, but wins almost nothing, and one session in 20 loses 182 units or more |
| Martingale | none, 40% | none, 11% | none, 0% | Loses money |

Rounding bets to the nearest unit only acts like a slightly larger fraction.

## Consequences

**Accepted costs:**
- The user has to choose the fraction by the bankroll. A wrong one bets far too much or
  hardly at all.
- A fraction above 1 gives up growth of the bankroll for profit in one session.

**The forced minimum bet costs the most, and stays.** On development rounds under the
same rules, half Kelly from 200 units went from a SCORE of 1.2 to 67 when it could bet
nothing, and to only 4 with fractions of a unit. From 1,000 units, bets for a fixed 500
units went from 46 to 72; without the maximum bet they reached 52. Cards of a round sat
out were still dealt, as if someone else played.

**Open:** whether a seat may sit out rounds. It changes the game that is studied, so
that is the owner's decision.

**Revisit when:** the owner decides on sitting out, or one setting for every bankroll is
wanted.
