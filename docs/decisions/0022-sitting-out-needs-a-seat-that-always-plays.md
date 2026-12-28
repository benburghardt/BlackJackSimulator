# ADR-0022 — Sitting out needs a seat that always plays, and is counted per round at the table

**Status:** accepted
**Date:** 2026-12-28
**Requirements:** FR-BET-015, FR-BET-016, FR-RUN-022

## Context

ADR-0021 found that the forced minimum bet costs a counter more than anything else, and
left open whether a seat may sit out. The owner then asked for it as an option, off by
default, in the simulator and the Python environment. Everything below is our
recommendation, followed under the owner's general go-ahead and not put to the owner
point by point.

Two problems come with it. If nobody bets, no cards are dealt, so the count stays where it
is and a seat that waits for a better one waits for ever. And a seat that plays only good
rounds has a splendid result per round played, however much time it spends watching.

## Decision

**A table with the option needs a seat that never sits out**, and the config is refused
without one. Seats may sit out only while such a seat has the money to play. After that,
those left must bet at least the minimum until the session ends. So every round deals
cards to someone.

**Results are per round at the table.** A round sat out counts as one with a net of 0 in
mean net, N0 and SCORE. The net per round played is reported beside them.

**`kelly` and `trained` sit out only without an edge.** With one, a bet that comes out below
the minimum is raised to it, as before.

**A sit-out is recorded as a bet of 0**, in the events, the `bets` table and the
Gymnasium action, where `BET + 0` shares its number with declining an early surrender.

## Alternatives considered

- **An invisible player who takes the cards.** It is what the study behind ADR-0021
  assumed. The user would see a one-seat table that behaves like another one.
- **Let rounds without cards pass, or shuffle after some.** A session would then end, but
  a count that never moves makes a run of empty rounds, or a free fresh shoe on demand.
- **End the session when the last seat that always plays is ruined.** Sessions would end
  early for a reason that has nothing to do with the seat studied, and more often in some
  shoes than in others.
- **Results per round played, or a setting for it.** The same bets would look about three
  times as good only because the denominator leaves out the waiting.
- **Sit out when the Kelly bet is below one unit.** It plays fewer rounds, 9% instead of
  30% with half Kelly at 200 units, for a SCORE of 49.5 instead of 46.0 there and none that
  can be told apart at the recommended fractions (200 million development rounds each, 95%
  intervals of about ± 2). "Sits out without an edge" is easier to explain.
- **`min_bet = 0` instead of an option.** It would mix the smallest bet with the choice not
  to bet, and `flat` and `martingale` start from `min_bet`.
- **A separate action number for sitting out.** It would change the action space with the
  option. The two meanings never meet: one belongs to a bet, the other to an early
  surrender offer.

## Consequences

**Accepted costs:**
- A one-seat table cannot be studied with sitting out. Results depend on how many others
  play: a round watched uses fewer cards than one played, so a seat that waits sees good
  counts in a smaller share of rounds. The study of ADR-0021 had no such effect and found
  more than [the simulator does](../spec/bet.md#what-sitting-out-is-worth).
- Rounds in which a seat is made to bet, because the others are ruined, are in its results.
  A second seat with small flat bets and the same bankroll makes them rare.
- Many casinos restrict sitting out and joining in mid-shoe. The simulator does not model
  that.

**Revisit when:** results for a table with nobody else at it are wanted.
