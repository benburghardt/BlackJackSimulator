# ADR-0020 — A session is the episode when an agent chooses its bets

**Status:** accepted
**Date:** 2026-12-27
**Requirements:** FR-RUN-021

## Context

In the Gymnasium environment (`FR-RUN-017`) a round is an episode, the reward is per
initial bet, and rounds without a decision are skipped. None of that suits an agent
that bets: every round has a decision, a bet matters through the money it leaves for
later rounds, and a reward per initial bet would not show the size of the bet.

The owner asked for models that choose their own bets. On 2026-12-27 the owner
confirmed two of the choices below: a session's last round terminates the episode, and
the reward is in plain units, with log growth left to a wrapper. The others are
recommendations made while building it. They were followed under the owner's general
go-ahead and not put to the owner one by one.

## Decision

**An option of the same environment**, `choose_bets`, off by default.

**One flat list of actions.** Bets follow the play codes: 10 + n bets n units. One
mask covers both kinds of decision, and the play codes stay those of the decisions
table.

**One observation for both kinds.** A bet shows the same entries as a play, with the
hand's at 0. The limits and the session's remaining rounds are added to both.

**An episode is a session**, and the reward is each round's net in units. The rewards
add up to the session's net, and no round has to be reported apart.

**The end of a session terminates, at full length as well as by ruin.** The remaining
rounds are observed, and no money is carried on, so nothing follows that a learner
should estimate. Truncation would tell it to add a value for play after the last round.

**Other goals are left to a wrapper.** `info` has the bankroll at every step, enough
to reward its logarithmic growth.

## Alternatives considered

| Option | Why not |
|---|---|
| A second registered environment | The same table and code under two names |
| A pair of actions, bet and play, at every step | One of the two is meaningless at every step, and a mask per part cannot say which |
| A bet as a continuous share of the bankroll | Bets are whole units, so it would be rounded, and it cannot be masked |
| An episode per round, with the bankroll carried over | A learner would not see that a bet costs later rounds money |
| Truncate at full length, terminate only on ruin | See above. It would fit an agent meant to play on without end, but sessions do end |
| Reward per initial bet, as without the option | The sum would not depend on the bet sizes |
| A setting for a log-growth reward | One more definition of the reward to keep, for a few lines in a wrapper |
| Unlimited funds | There is no session, and so no end of the episode |

## Consequences

**Accepted costs:**
- Episodes are long: over a thousand steps at the default 500 rounds. A shorter
  `session_rounds` shortens them.
- The size of the action space follows the table maximum, so a model fits only tables
  with the same maximum.
- Rewards are in units with the option and per initial bet without it.

**Revisit when:** the owner decides otherwise, or an agent trained here is to play as a
strategy and bettor in a run.
