# ADR-0016 — Trained players learn the perfect counter's EVs, and bets follow a predicted edge

**Status:** accepted
**Date:** 2026-12-27
**Requirements:** FR-STRAT-027..031, FR-IO-030, FR-BET-012..014

## Context

Training policies and bet sizes was out of scope through M15. The owner now wants a
model that sees the history of the shoe and the hand, makes every playing decision,
sets the next bet, and does better than the book. They approved building it in five
steps (M16): a trainer, playing its model, a table of bets, a model of the next
round's edge with bets sized from it, and tests with a bankroll.

A study, not repo code, compared ways to learn on six decks, S17, late surrender:

| Learned from | Result |
|---|---|
| The actions of `oracle_shoe` | Loses 9 to 36% of a bet per round. The oracle acts on cards the model cannot see |
| The perfect counter's EVs, regression per hand, up-card and action | With squares and products of the inputs, closes 99.85% of the gap between basic strategy and the perfect counter |
| The same, with a small neural network | Closes 99.64% |

The next round's edge follows from the unseen cards almost exactly (98.1% of its
variance with a linear, 99.8% with a squared regression), but one round's result has
a deviation of over one unit against edges of around 0.01.

## Decision

**Learn what each action is worth**, from the perfect counter's EVs (`FR-IO-022`),
and play the highest. The model is a regression for each hand total, up-card and
action, on the shares of the unseen cards and how many there are, with squares and
products. A network has to beat it to replace it; the study's did not. The simulator
only evaluates it.

**The model is one JSON file** that a person can read, with its rules, versions and
training inside. The simulator refuses it at a table with any other rule, the number
of seats aside, since a model gives no sign of its own that it is out of its depth.

**What was not learned is not guessed.** Hands with too little data, and shoes
deeper than any in training, are played by `basic_computed`.

**Bets will come from a predicted edge and the Kelly formula**, not from a model
that outputs a bet. Half Kelly, at most 5% risk of ruin per session, and SCORE as the
measure are the owner's choices.

## Alternatives considered

| Option | Why not |
|---|---|
| Copy an oracle's actions | See above |
| Copy the perfect counter's actions | Throws away how close two actions are, and gives nothing to bet from |
| Learn from results alone | Needs far more rounds for the same accuracy. A possible later experiment |
| Learn plays and bets together, end to end | Each needs different data, and one that fails would not show which part is wrong |
| Python's pickle, or a NumPy archive | A pickle can run code when loaded; an archive cannot be read or compared as text |
| ONNX and its runtime | A large dependency for a sum of products |
| Play under other rules with a warning | It would play badly, and the results would look valid |

## Consequences

**Accepted costs:**
- Every set of rules needs a model of its own.
- The model can at best equal the perfect counter, whose split values are slightly
  low ([ADR-0009](0009-oracle-shoe-objective-and-counter-split-ev.md)).
- The inputs are defined twice, in the trainer and in the simulator. Their version
  is in the file, and a test compares the two.

**Gained:**
- Play close to the perfect counter's at the speed of a simple strategy.
- Labels without noise, so minutes of training data are enough.

**Revisit when:** a model for other rules is wanted, or learning from results alone
is tried.
