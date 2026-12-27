# ADR-0011 — With a bankroll, the oracle plans over exact money, and only alone at the table

**Status:** accepted
**Date:** 2026-12-27
**Requirements:** FR-BET-011, FR-STRAT-025

## Context

The whole-shoe oracle ([ADR-0009](0009-oracle-shoe-objective-and-counter-split-ev.md))
solves a shoe with the position as its only state. Two additions break that:

- Choosing its own bets. It must see the card order before the deal, which a
  `Bettor` must never do (`FR-BET-001`).
- A bankroll. What can be doubled, split or insured depends on the money, a
  seat below the minimum bet stops, and a session can end before the cut card.

The owner's example program handles a bankroll by keeping only the most money at
each position. That is not exact here. In 1,000 random small games, each tried with eight
bankrolls from just below the minimum bet up, more money
led to a worse end in 252: a seat just above ruin must play on through a losing
round that ruin would have spared it, and a flat bettor bets more of what it has.

## Decision

The strategy gets its own call before each deal, `Strategy::plan_round`, with
the table and the seat's money. It returns a bet if the strategy chooses one.
`BetView` stays as it is.

With unlimited funds the position is still enough: the best bet is the table
maximum on a round that will be won and the minimum on any other.

With a bankroll the plan is exact over position, rounds left and money, in
tenths of a unit. No amount is dropped in favor of a larger one, and for the same
reason both answers to insurance and even money are searched. The work stays
small because, from some amount up, the plan for unlimited funds can be played
throughout and nothing beats it; `money_plan` derives that amount for each
position.

Such a plan needs the oracle to be alone, with bets that are its own or flat, and
no `round_cost`. The loader rejects the rest.

## Alternatives considered

| Option | Why not |
|---|---|
| Show a `Bettor` the coming cards | Every bettor would then have access to them, and the bets would be planned apart from the plays |
| Keep only the most money at each position | Not optimal, as above |
| Follow every seat's money at a shared table | The state would grow with each neighbor's bankroll, and a neighbor's ruin changes the deal |
| Plan the whole session | It would need the order of shoes that have not been shuffled yet |
| Count `round_cost` with a bankroll | Ruin would then save the cost of the rounds after it, and the shortcut for enough money would no longer hold |

## Consequences

**Accepted costs:**
- Each shoe is played for the most money at its end. That is not the best play
  for a session of several shoes: the oracle does not avoid a ruin that costs
  nothing in the current shoe.
- There are two planners: one for unlimited funds, one for a bankroll.

**Gained:**
- The oracle's result is a true ceiling per shoe for a given bankroll and table
  limits as well.

**Revisit when:** an experiment needs a whole-shoe oracle with a bankroll beside
other seats.
