# ADR-0019 — The bet model learns exact round values, and is a file of its own

**Status:** accepted
**Date:** 2026-12-27
**Requirements:** FR-IO-030, FR-BET-012..014

## Context

[ADR-0016](0016-trained-player-from-counter-evs.md) decided that bets follow a
predicted edge and the Kelly formula. It left open what the edge is learned from,
which variance goes into the formula, and where the model lives.

On 12,000 development round starts at tables of one and 4,000 at tables of seven, a
linear fit of the exact round values explained 97.9% of their variance on other
shoes, the terms of the trained player (SPEC §6.7) 99.8%, and the true count 88.6%.

The mean square of a round's result, per unit bet, was 1.31 over 20 million rounds
of the trained player, and changed with the cards left: from 1.24 to 1.38 for the
middle 98% of rounds, and 1.35 where the edge was above 2%.

## Decision

**The edge is learned from the exact value of the next round** under the perfect
counter's play and insurance, summed over every deal (`round_ev`). The trained
player's own expectation differs by about 0.000004 units per round, far less than
the model's error.

**The variance is learned from the trained player's results**, with the same terms.
One number for all rounds would be up to 5% off, but cheaper. The terms are already
calculated for the edge, so the second prediction costs almost nothing.

**The bet model is a second file**, not a part of the player's. Any player with the
same rules can use it, and the player's file, already examined, does not change.

**Labels ignore the bankroll.** Money too short for doubles and splits is rare at the
bets that Kelly sets.

## Alternatives considered

| Option | Why not |
|---|---|
| Learn the edge from results | A round's deviation is over 1 against edges of about 0.01 |
| Values under the trained player's own play | Needs a second slow calculation, for a difference that cannot be measured |
| One file for plays and bets | A new bet model would change the player's hash, and the player could not be used without it |
| A row for rounds that a ruined seat sits out | It would have no bet, and every use would have to filter it |

## Consequences

**Accepted costs:**
- An exact value takes about half a second of one core, so training has thousands of
  labels, not millions. The fit has 66 weights, so they are enough.
- With a player much worse than the perfect counter the predicted edge is too high,
  and the bets are too.

**Correction, 2026-12-27.** The reason given for a learned variance does not hold. A
review found the learned variance itself 3 to 5% off where the bets are largest, and
the same SCORE with a constant 1.32 (47.8 against 47.7). A constant would have done as
well. The decision stands because the shipped file, already examined, has the
learned one, and it costs almost nothing.

**Revisit when:** a bet model for other rules is wanted, or bankrolls so small that
money often runs short during a round.
