# Betting Specification

**Domain code:** `BET`
**Owns:** How much each seat bets, the bankroll it bets from, sessions, and the risk results they produce.
**Related:** [SPEC.md](../../SPEC.md) §13, §15 · [engine.md](engine.md) · [strat.md](strat.md) · [io.md](io.md) · [ADR-0008](../decisions/0008-bankroll-as-independent-sessions.md)

## Context

M13 answers SPEC §1's Phase 3 question: how do you maximize return and
confidence? Without the settings below, every seat bets 1 unit every round and
never runs out of money.

```toml
[betting]                # table limits, in units
min_bet = 1
max_bet = 12
dollars_per_unit = 25    # optional, display only
sit_out = false          # true: seats may bet nothing (FR-BET-015)

[bankroll]               # present: bankroll sessions; absent: unlimited funds
units = 200
session_rounds = 500

[[seats]]
strategy = "book_card"
bettor = { type = "flat", units = 5 }    # or just "flat"
```

The other bettors, with every setting at its default:

```toml
bettor = { type = "spread", units = 1, steps = [[2, 2], [3, 4], [4, 8], [5, 12]] }   # [true count, units]
bettor = { type = "kelly", fraction = 0.5, base_edge = -0.005, edge_per_count = 0.005 }
bettor = { type = "martingale", units = 1 }
bettor = { type = "trained", model = "FILE.json", fraction = 0.5 }   # model has no default
```

`units` is the bet to start from: the table minimum unless set. For `spread` it
is the bet below the first step. It does not scale the steps, so set `steps` too
when raising it. With `sit_out`, a spread with `units = 0` sits out below its first
step.

## Vocabulary

| Term | Means |
|---|---|
| Unit | The table minimum bet. All money inside the simulator is in units |
| Initial bet | What a seat bets before the deal, without later doubles, splits or insurance |
| Bettor | The part of a seat that chooses its initial bet, separate from its playing strategy |
| Sitting out | Betting nothing by choice, with the money to play. A ruined seat sits out too, but has no choice |
| Round at the table | One that a seat plays or sits out by choice. After ruin it is not at the table |
| Session | One bankroll played from its starting amount until it ends (`FR-BET-006`) |

---

## Requirements

### FR-BET-001 — Each seat's bettor chooses its initial bet within the table limits

**Status:** active
**Behavior:** Before each round's deal, a seat's bettor chooses that round's
initial bet, in whole units, or none where `FR-BET-015` allows it. The bettor is configured separately from the
playing strategy. Bets stay within the table limits, which are configurable
and default to 1 to 12 units. A seat with no bettor configured bets the table
minimum, 1 unit by default.

**Constraints:**
- A bettor decides from the bankroll, the counts and past results. It never
  sees a card that has not been shown. `FR-BET-011` is the one exception, and
  its bets come from the strategy, not from a bettor.
- A bettor asking for more than the table maximum or its bankroll
  allows bets the most whole units it can.
- An unknown bettor or setting is rejected at load. So is a flat bet outside
  the table limits.
- The simulator, the viewer and `bjsim.Env` place the same bets. In `Env` the
  agent only plays: its seat's bettor sets its bets. In Gymnasium it can choose them
  itself (`FR-RUN-021`).

---

### FR-BET-002 — Flat bettor bets the same amount every round

**Status:** active
**Behavior:** `flat` bets `units` every round, by default the table minimum. It
is the bettor of a seat that names none.

---

### FR-BET-003 — Spread bettor sizes its bet by the count

**Status:** active
**Behavior:** The bet follows a configurable spread over the Hi-Lo true count.
The default:

| True count | below +2 | +2 | +3 | +4 | +5 and above |
|---|---|---|---|---|---|
| Bet (units) | 1 | 2 | 4 | 8 | 12 |

**Constraints:**
- Hi-Lo is the only counting system.
- A step applies once the true count reaches it: 1.9 still bets 1 unit.
- A step above the table maximum bets the maximum, so one spread can be tried
  at several tables.
- A spread that bets less at a higher count, once its bets are moved into the
  table limits, is rejected at load.

---

### FR-BET-004 — Kelly bettor bets a fraction of the Kelly-optimal amount

**Status:** active
**Behavior:** The bet is a configurable fraction, one half by default, of the
Kelly bet for the current bankroll, with the edge estimated from the true
count.

**Constraints:**
- It needs a bankroll; a seat with unlimited funds is rejected at load.
- Kelly bet = bankroll × edge ÷ 1.32, the variance of one hand (SPEC
  §1.3's standard deviation, squared). Edge = −0.5% + 0.5% × true count, both
  numbers configurable, the second not below 0. The result is rounded down to
  whole units, and never below the table minimum. Where it may, it sits out instead
  when the edge is not positive (`FR-BET-015`).

**Notes:** With those values and a 200-unit bankroll, half Kelly stays at the
1-unit minimum until about true count +7, so the shipped example Kelly
experiment uses 1,000 units.

---

### FR-BET-005 — Martingale bettor doubles its bet after a loss

**Status:** active
**Behavior:** The bet doubles after a lost round, repeats after a push and
returns to its base after a win. Once doubling would pass the table maximum,
it bets the maximum until a win: 1, 2, 4, 8, 12, 12 at the default limits.

**Constraints:**
- Won, lost or pushed is judged on the round's total net, splits and
  insurance included.
- Every session starts again from the base bet.

**Acceptance:** With a fresh shoe every round, its return per initial bet is
that of flat bets.

**Notes:** Within a shoe it returns a few hundredths of a percent more per unit
bet than flat bets, at a far higher risk. Losing rounds take more low cards out,
so the raised bets meet slightly better counts.

---

### FR-BET-006 — A bankroll is played as many independent sessions

**Status:** active
**Behavior:** With a bankroll configured, a run plays many sessions. Each
starts with a fresh shuffle and a full bankroll, and ends after a set number
of rounds, or earlier when the player cannot cover the minimum bet. Starting
bankroll and session length default to 200 units and 500 rounds. With no
bankroll configured, funds are unlimited and there are no sessions.

**Constraints:**
- A session lies inside one chunk and is never cut off by its end. `rounds` and
  `chunk_rounds` must be multiples of the session length, or loading fails.
- All seats at a table start a session together. A ruined seat sits out, with
  no bet and no cards, until the table's session ends: at full length, or once
  every seat is ruined.

**Acceptance:**
- A seat whose bankroll falls below the table minimum plays no further round
  in that session, and starts the next one with a full bankroll.
- Every chunk of the same size plays the same number of sessions, however many
  seats go broke.
- An experiment without a bankroll gives the same results as before M13.

**Notes:** With a bankroll there is no net per shoe (`FR-STRAT-025`). Only seats
that were not ruined finish a shoe, so finished shoes would show a gain even in
a losing game.

**Depends on:** `FR-RUN-003`, `FR-RUN-004`
**Decision:** [ADR-0008](../decisions/0008-bankroll-as-independent-sessions.md)

---

### FR-BET-007 — A double, split or insurance bet the player cannot fund is not allowed

**Status:** active
**Behavior:** When what is left of the bankroll, after the bets already on the
table, does not cover the extra bet, doubling or splitting is not among the
seat's legal actions, and insurance is not offered. The strategy falls back as
it does when a table rule forbids the action.

**Acceptance:**
- A chart strategy with a `Dh` cell hits when it cannot fund the double.

**Notes:** Even money costs nothing extra, so it stays on offer. `oracle_shoe`
with `objective = "shoe"` plans for this (`FR-BET-011`).

**Depends on:** `FR-STRAT-002`

---

### FR-BET-008 — Settlement scales with the hand's bet

**Status:** active
**Behavior:** Every result in SPEC §5.3 scales with the seat's initial bet,
including the parts that are fixed amounts while every bet is 1 unit:
surrender, insurance and even money.

**Constraints:**
- Where a rule costs "one original bet" (`FR-ENGINE-005`), that is the seat's
  initial bet for the round, not 1 unit.

**Acceptance:**
- With the same cards and decisions, a round bet at 5 units nets five times
  the same round bet at 1 unit.

**Notes:** Mean net and its deviation are in units per round. Which values are
per initial bet is said where each is defined: `FR-BET-009`, the workbook sheets
(`FR-IO-008`) and the table columns (SPEC §9).

**Depends on:** `FR-ENGINE-005`

---

### FR-BET-009 — Results report risk of ruin, drawdown and return per initial bet

**Status:** active
**Behavior:** Per seat, a run reports its risk of ruin, drawdown, return per
initial bet, N0 and SCORE.

Definitions:

| Result | Means |
|---|---|
| Risk of ruin | Share of sessions that end with less than the table minimum left |
| Drawdown | A session's largest fall from an earlier bankroll peak |
| N0 | Variance ÷ mean² of the net per round: rounds until the expected win equals one standard deviation |
| SCORE | 1,000,000 ÷ N0 |

**Constraints:**
- Estimates carry confidence intervals (SPEC §1.3). For sessions, the
  independent sample is the session, not the round.
- Mean net, and so N0 and SCORE, is per round played, or per round at the table where
  seats may sit out (`FR-BET-016`). Rounds that a session misses after
  ruin do not count, so none of the three shows what ruin costs.
- Return per initial bet is total net over total initial bets, never an
  average of per-session returns, which early ruins would bias.
- N0 and SCORE are left blank when the mean net is not positive, a mean of
  zero up to rounding error included, and when every round won the same, which
  leaves no deviation to measure.
- Without a bankroll, risk of ruin and drawdown are not reported.
- They appear in the manifest, the `bjsim run` summary and the Python
  `summary`. With a bankroll the interval of the mean net uses sessions as its
  sample too.

**Acceptance:**
- For a player whose round can end in only four ways, simulated risk of ruin
  equals the exact answer within its error, flat and with doubling bets.
- Over a thousand or more small experiments, each interval holds the true
  value about 95% of the time.

**Notes:** Risk of ruin is per session. It says nothing about playing the same
bankroll for longer.

Without a bankroll, intervals treat rounds as independent. For an `oracle_shoe`
with `objective = "shoe"` they are wider than they need to be: in 1M six-deck
rounds, relative to its mean, about twice as wide as the interval of the net per
shoe.

**Interfaces:** the workbook sheets are `FR-IO-021`

---

### FR-BET-010 — Money can be shown in dollars per unit

**Status:** active
**Behavior:** An optional dollar value per unit makes displayed amounts appear
in dollars as well. It changes no simulated result.

The value is `dollars_per_unit` in `[betting]`. The `bjsim run` summary shows
dollars beside units, the Python `summary` gets `*_dollars` columns, and the
manifest records the value but keeps its amounts in units.

**Acceptance:** The same run with and without it gives the same seat results.

---

### FR-BET-011 — The oracle can choose its own bets

**Status:** active
**Behavior:** With `choose_bets = true`, off by default, an `oracle_shoe` seat
with the `shoe` objective chooses its bets as well as its plays, within the
table limits and its bankroll. Otherwise its seat's bettor sets the bets.

With a bankroll, the plan follows the seat's money, whether the oracle chooses
the bets or a flat bettor sets them. It ends with the most money possible at the
cut card, at the end of the session or when ruined, whichever comes first. It
accounts for doubles, splits and insurance the seat cannot fund
(`FR-BET-007`). It may insure in order to lose, or answer even money for less,
because more money does not always end better. A seat's own `insurance` setting
still decides its insurance.

**Constraints:**
- Flat bets remain the standard for comparing playing skill.
- The next shoe is unknown, so the plan does not value the money a session
  carries into it, nor avoid a ruin that costs nothing in this shoe.
- With a bankroll, `shoe` is rejected at load:
  - at a table with other seats, whose money the plan does not follow;
  - with a bettor other than `flat`, unless the oracle chooses the bets,
    because the plan must know every later bet;
  - with a `round_cost`.
- `choose_bets` is rejected with `objective = "round"`, and together with a
  `bettor`.
- When the oracle chooses its bets, `round_cost` is in units per round, not per
  unit bet.

**Acceptance:**
- Equals brute force over every bet and play on at least 1,000 random small
  shoes with unlimited funds, and on at least 1,000 with varied limits,
  bankrolls and session lengths.
- On committed fixture shoes it makes the profit the owner's example program
  finds with the same limits and bankroll. The example has no sessions, and is
  only comparable where its bankroll lasts to the cut card.
- The total is never below that of the flat-bet oracle on the same shoe.
- Results are identical for any thread count (`NFR-RUN-002`), and unchanged when
  the option is off.

**Depends on:** `FR-STRAT-025`
**Decision:** [ADR-0011](../decisions/0011-oracle-plans-over-exact-money.md)

---

### FR-BET-012 — A model predicts the next round's edge before the deal

**Status:** active
**Behavior:** From how many cards of each value are unseen, a trained model
predicts what the next round is worth per unit bet, and the variance of its result,
before any card of it is dealt. `python notebooks/train_bettor.py -o FILE` trains
one, and `strategies/trained_6d_s17_bets.json` comes with bjsim.

**Constraints:**
- Its inputs, rules check and header follow `FR-STRAT-028`. It is a file of its own
  (SPEC §6.8), so any player with the same rules can bet by it.
- The edge is learned from the exact value of the next round (`FR-IO-030`), not from
  results: one round's result is far too noisy to learn an edge from.
- That value assumes play and insurance as `perfect_counter`'s, with money for every
  double and split. A player that plays worse has a smaller edge than predicted and
  bets too much.
- The variance is that of the shipped trained player's results, doubles, splits and
  insurance included.

**Acceptance:** It explains at least 95% of the variance of the exact values of
5,000 round starts on held-out shoes, seed 169100001, at the lower end of the 95%
interval. For information, the same is measured at a table of seven: 1,500 round
starts, seed 169100007.

**Notes:** The shipped model (SHA-256 beginning `424654e4`) took the exam once, and
passed (± is the 95% interval): it explains 99.78% ± 0.05% at a table of one, and
99.83% ± 0.05% at a table of seven. A straight line in the true count explained 88.6%
on development shoes.

**Depends on:** `FR-IO-030`
**Decision:** [ADR-0016](../decisions/0016-trained-player-from-counter-evs.md), [ADR-0019](../decisions/0019-bets-from-a-learned-edge-and-variance.md)

---

### FR-BET-013 — A trained bettor sizes its bet from the predicted edge

**Status:** active
**Behavior:** `bettor = { type = "trained", model = FILE }` bets a configurable
fraction, one half by default, of the Kelly bet for the edge and variance predicted
by `FR-BET-012` and the current bankroll.

**Constraints:**
- As for `kelly` (`FR-BET-004`), it needs a bankroll, rounds down to whole units and
  never bets below the table minimum.
- It bets the minimum when the predicted edge is not positive, and when fewer cards
  are unseen than in all but the deepest shoes of its training. Where it may, it sits
  those rounds out instead (`FR-BET-015`).
- It sees only the cards already shown (`FR-BET-001`). A table with other rules
  than its model's is refused.
- Its model is recorded and checked like a player's (`FR-STRAT-030`).

**Acceptance:** Every bet of a run is the one the trainer script calculates from the
bets table.

**Depends on:** `FR-BET-012`
**Decision:** [ADR-0021](../decisions/0021-small-bankrolls-use-a-larger-kelly-fraction.md)

---

### FR-BET-014 — The trained player and bettor beat the count spread within a ruin limit

**Status:** active
**Behavior:** At equal table limits and bankroll, the trained player with the
trained bettor has a higher SCORE than the trained player with the default `spread`
(`FR-BET-003`), and goes broke in at most 5% of sessions. Its bankroll grows faster than with half
Kelly on the true count (`FR-BET-004`).

**Acceptance:** One seat, bets of 1 to 12 units, a 1,000-unit bankroll and sessions
of 500 rounds. `python notebooks/train_bettor.py --exam FILE --full` measures all of
these. Sizes and seeds were fixed before the shipped model was trained:

| | Rounds | Seed | Passes when |
|---|---|---|---|
| SCORE, trained bettor and spread | 200,000,000 each | 169200001 and 169200002 | The difference is above 0 by more than 3 standard errors |
| Risk of ruin, trained bettor | The first of those runs | | The upper end of its 95% interval is at most 5% |
| Growth: the mean over sessions of the logarithm of the last bankroll over the first, trained bettor and `kelly` | 100,000,000 each | From 169210000 and 169220000, one for each 10,000,000 | The difference is above 0 by more than 3 standard errors |
| Doubles and splits that the seat could not pay for: trained bettor with 1,000 and with 200 units, spread with 200 | 1,000,000 each | 169300001 to 169300003 | There are none |

For information, not to pass or fail:

| | Rounds | Seed |
|---|---|---|
| Trained player with `kelly`; `basic_computed` flat and with the spread; `illustrious_18` with the spread | 200,000,000 each | 169200003 to 169200006 |
| `perfect_counter` with the trained bettor | 20,000,000 | 169200007 |
| What the trained player gives up against a perfect counter with the same money | The runs with 1,000 and 200 units above | |

**Notes:** The owner set half Kelly, the 5% per session and SCORE as the measure, and
confirmed the bankroll, the session and the bet limits on 2026-12-27.

The shipped models (bets as in `FR-BET-012`, player as in `FR-STRAT-031`) took the
exam once, and passed (± is the 95% interval):

| | Result |
|---|---|
| SCORE | 46.3 ± 1.9, against 36.6 ± 1.7 with the spread: 9.7 better, 7.6 standard errors |
| Risk of ruin | None of 400,000 sessions. At most 0.001% |
| Growth per session | 0.926% ± 0.036%, against 0.565% ± 0.025% with `kelly`: 16.0 standard errors |
| Doubles and splits the seat could not pay for | None. The trained bets never left it with less than 7 more bets at hand; the spread did for 1,341 decisions |

All players of the exam, per 1,000 rounds, with 1,000 units and by the shipped models'
rules (six decks, dealer stands on soft 17, late surrender):

| Player | Bets | Net, units | Return per initial bet | Average bet | SD of a round | SCORE | Drawdown per session |
|---|---|---|---|---|---|---|---|
| Trained | Trained | +25.67 ± 0.52 | +1.238% ± 0.025% | 2.07 | 3.77 | 46.3 ± 1.9 | 89.2 ± 0.1 |
| Trained | Spread | +18.09 ± 0.41 | +1.138% ± 0.026% | 1.59 | 2.99 | 36.6 ± 1.7 | 68.8 ± 0.1 |
| Trained | `kelly` | +14.48 ± 0.36 | +0.959% ± 0.024% | 1.51 | 2.58 | 31.4 ± 1.6 | 60.8 ± 0.1 |
| `basic_computed` | Flat | −3.51 ± 0.16 | −0.351% ± 0.016% | 1.00 | 1.14 | none | 31.4 |
| `basic_computed` | Spread | +9.91 ± 0.39 | +0.625% ± 0.025% | 1.58 | 2.85 | 12.1 ± 1.0 | 67.7 ± 0.1 |
| `illustrious_18` | Spread | +12.73 ± 0.41 | +0.803% ± 0.026% | 1.59 | 2.94 | 18.7 ± 1.2 | 68.9 ± 0.1 |
| `perfect_counter` | Trained | +25.97 ± 1.66 | +1.249% ± 0.079% | 2.08 | 3.77 | 47.6 ± 6.1 | 89.1 ± 0.4 |

No session of any of them was ruined. Against a perfect counter with the same money,
the trained player gives up 0.000033 ± 0.000004 units per round with 1,000 units, all
of it where money was not short. With 200 units and the spread it gives up
0.000023 ± 0.000004, of which 0.0000006 where fewer than 7 more bets were at hand.

**The spread and `kelly` of this exam are the defaults, not tuned to this game.** Part
of the lead over them is only that. So the trained bets were compared again, after the
exam and on other seeds, with count bets that are tuned: `kelly` with the edge fitted
to these rules, and the spread with each step one count earlier. `python
notebooks/train_bettor.py --tuned FILE --full` does this. Fitted at 12,000 round starts
(seed 170000000), the edge at true counts of 0 and up is −0.27% + 0.67% × count; the
default assumes −0.5% + 0.5% × count. Sizes and seeds were fixed before the runs, and
there is nothing to pass:

| Each of the five bettors, with the trained player | Rounds | Seed |
|---|---|---|
| SCORE and the other results | 1,000,000,000 | 170200001 to 170200005 |
| Growth | 500,000,000 | From 170210000, 170211000 and so on to 170214000, one for each 10,000,000 |

It was run once, by the exam's rules and bankroll. Per 1,000 rounds, with 95% intervals:

| Bets | Net, units | Return per initial bet | Average bet | SCORE | Growth per session | SCORE of the trained bets above it | Their growth above it |
|---|---|---|---|---|---|---|---|
| Trained | +25.79 ± 0.23 | +1.243% ± 0.011% | 2.07 | 46.7 ± 0.8 | 0.932% ± 0.016% | | |
| Tuned `kelly` | +24.01 ± 0.23 | +1.170% ± 0.011% | 2.05 | 41.9 ± 0.8 | 0.865% ± 0.016% | 4.9 ± 1.2, 8.2 standard errors | 0.067% ± 0.023%, 5.8 standard errors |
| Spread, one count earlier | +24.86 ± 0.24 | +1.205% ± 0.012% | 2.06 | 41.6 ± 0.8 | 0.879% ± 0.017% | 5.1 ± 1.2, 8.7 standard errors | 0.053% ± 0.023%, 4.4 standard errors |
| Default `kelly` | +14.48 ± 0.16 | +0.958% ± 0.011% | 1.51 | 31.4 ± 0.7 | 0.562% ± 0.011% | 15.4 ± 1.1 | 0.371% ± 0.020% |
| Default spread | +17.28 ± 0.18 | +1.087% ± 0.012% | 1.59 | 33.4 ± 0.7 | 0.639% ± 0.013% | 13.3 ± 1.1 | 0.293% ± 0.021% |

No session was ruined. The trained bets are better than tuned count bets, but only
about a third of their SCORE lead over the defaults is due to the model; the rest is
had by tuning the count bets. The spread did better in the exam (36.6) than here by
3.4 standard errors, more than chance usually gives. 600,000,000 development rounds
gave 33.5, and their scatter agreed with the reported errors, so the exam's run
probably flattered the spread.

**With 200 units half Kelly hardly leaves the minimum bet.** In 50 million development
rounds with a quickly trained model, SCORE was 1.2 with the trained bets and 30.9 with the spread, which went broke
in 0.54% of sessions. That is a matter of the fraction, not of the trained bets: a
larger one suits a smaller bankroll. `python notebooks/train_bettor.py --fractions FILE
--full` measures some with the trained player alone at the table, under the models' rules
(six decks, dealer stands on soft 17, late surrender), bets of 1 to 12 units and sessions
of 500 rounds. Sizes and seeds were fixed before the runs, and there is nothing to pass:

| Each of the eight settings | Rounds | Seed |
|---|---|---|
| SCORE, risk of ruin and the other results | 1,000,000,000 | 180200001 to 180200008 |
| Losing sessions | 100,000,000 | From 180210000, 180211000 and so on to 180217000, one for each 10,000,000 |

It was run once. Net is per 1,000 rounds, with 95% intervals:

| Units | `fraction` | Net, units | Average bet | SCORE | Ruined sessions (upper end) | Losing sessions |
|---|---|---|---|---|---|---|
| 100 | 0.5 | −0.68 ± 0.07 | 1.01 | none | 0.0097% (0.0111%) | 50.47% ± 0.22% |
| 100 | 3 | +14.61 ± 0.17 | 1.56 | 30.2 ± 0.7 | 0.7245% (0.7363%) | 52.66% ± 0.22% |
| 200 | 0.5 | +1.45 ± 0.08 | 1.06 | 1.3 ± 0.1 | 0.0000% (0.0002%) | 49.49% ± 0.22% |
| 200 | 2.5 | +25.07 ± 0.24 | 2.07 | 44.0 ± 0.8 | 0.0143% (0.0161%) | 48.88% ± 0.22% |
| 500 | 1 | +25.75 ± 0.24 | 2.08 | 46.4 ± 0.8 | 0.0000% (0.0002%) | 45.57% ± 0.22% |
| 500 | 1.5 | +33.22 ± 0.30 | 2.59 | 48.4 ± 0.9 | 0.0000% (0.0002%) | 45.45% ± 0.22% |
| 1,000 | 0.5 | +25.88 ± 0.23 | 2.07 | 47.1 ± 0.9 | 0.0000% (0.0002%) | 44.55% ± 0.22% |
| 1,000 | 0.7 | +31.97 ± 0.29 | 2.50 | 48.2 ± 0.9 | 0.0000% (0.0002%) | 44.52% ± 0.22% |

A fraction above 1 bets more than is best for the growth of the bankroll. The guide says
[what that risks](../how-to-use.md#which-fraction-for-which-bankroll).

**Depends on:** `FR-BET-013`, `FR-STRAT-031`
**Decision:** [ADR-0021](../decisions/0021-small-bankrolls-use-a-larger-kelly-fraction.md)

---

### FR-BET-015 — A seat may sit out rounds where the table allows it

**Status:** active
**Behavior:** With `sit_out = true` in `[betting]`, off by default, a bettor may bet
nothing. Its seat then gets no cards and stakes nothing in that round, but sees the
cards dealt to the others, so its count stays right.

**Constraints:**
- With the option off, a run's rows and results are what they were without it.
- `kelly` and `trained` sit out when the edge they expect is not positive, and bet at
  least the minimum when it is. A `spread` with `units = 0` sits out below its first
  step, and needs steps of its own for the bets above. `flat`, `martingale` and any
  other spread never sit out.
- **At least one seat must always play**, or loading fails, with an error that says how
  to add one. If nobody bet, no cards would be dealt, the count would not move, and a
  seat waiting for a better one would wait for ever.
- Seats may sit out only while one that always plays can pay the minimum bet. Once
  those are ruined, every other seat bets at least the minimum until the session ends.
- A round sat out counts toward the length of the session, like any other.
- `oracle_shoe` with `objective = "shoe"` is refused beside a seat that may sit out: its
  plan must know who gets cards.

**Acceptance:**
- In every round at least one seat is dealt in, and every session ends, also when the
  seat that always plays is ruined first.
- Every seat that sits out has, at its next bet, the count of all cards shown meanwhile.
- Results are identical for any number of threads, and a round without a bet can be
  replayed.

**Notes:** On 2026-12-28 the owner asked for the option, off by default, in the simulator and
in the Python environment (`FR-RUN-022`). The rest is a recommendation, followed under the owner's
general go-ahead and not put to the owner point by point.

**Depends on:** `FR-BET-001`, `FR-BET-006`
**Decision:** [ADR-0022](../decisions/0022-sitting-out-needs-a-seat-that-always-plays.md)

---

### FR-BET-016 — Results tell rounds sat out from rounds played

**Status:** active
**Behavior:** Where seats may sit out, mean net, its deviation, N0 and SCORE are per
round **at the table**: a round sat out counts, with a net of 0. Every report also says
how many rounds were played and how many sat out, and what the net per round played was.

**Constraints:**
- A seat that waits for good rounds wins more in each round it plays, but needs more
  time for them. Per round at the table is the fair comparison with one that always
  bets.
- Return per initial bet and mean initial bet are still over the rounds with a bet.
- Reports do not change, and nothing is added to them, where seats may not sit out.
- A voluntary sit-out is never shown as a gap, and never the same as a ruin:

| Where | A seat that sat out by choice | A ruined seat |
|---|---|---|
| `bets` table | A row with `initial_bet` 0 and `net` 0 | No row |
| `hands` and `decisions` tables | No rows, for it had no hand | No rows |
| Events and event log | `BetPlaced` with an amount of 0 | The same; its bankroll tells |
| Manifest, per seat | `sit_out`: `rounds_played`, `rounds_sat_out`, `net_per_round_played` with its interval. `total_rounds` counts both | Its missed rounds are in no count |
| `bjsim run`, Python `summary`, workbook | The same numbers, and how often at each true count | |
| `bjsim replay` | `"sat_out": true` | Not marked |
| Visualizer | "Sits this round out", and a level line in the chart | "Ruined", and the line ends |

**Acceptance:** Results worked out from the `bets` rows alone equal the reported ones.

**Notes:** See [what sitting out is worth](#what-sitting-out-is-worth).

**Depends on:** `FR-BET-009`, `FR-BET-015`, `FR-IO-030`
**Decision:** [ADR-0022](../decisions/0022-sitting-out-needs-a-seat-that-always-plays.md)

#### What sitting out is worth

`python notebooks/train_bettor.py --sit-out FILE --full` plays the same bets with a bet in
every round and with sitting out. The trained player sits beside a `basic_computed` seat with
flat bets in both cases, under the models' rules, with bets of 1 to 12 units and sessions of 500 rounds.
The fractions are those the guide recommends, 0.5 at 200 units for contrast, and for sitting
out also 1.5 and 0.3, chosen from development runs. Sizes and seeds were fixed before the runs, and
there is nothing to pass:

| Each of the twelve settings | Rounds | Seed |
|---|---|---|
| Net, SCORE, risk of ruin and share played | 1,000,000,000 | 190200001 to 190200014, without 190200003 and 190200009 |
| Losing sessions | 200,000,000 | From 190210000 plus 1,000 for each setting, one for each 10,000,000 |

It was run once. Net is per 1,000 rounds, with 95% intervals. "Tuned" is `kelly` with the
edge fitted in `FR-BET-014`:

| Units | Bets, `fraction` | Sits out | Net at the table | Net of rounds played | Rounds played | Average bet | SCORE | Ruined sessions (upper end) | Losing sessions |
|---|---|---|---|---|---|---|---|---|---|
| 200 | Trained, 2.5 | no | +25.71 ± 0.24 | the same | 100% | 2.08 | 45.6 ± 0.9 | 0.0069% (0.0082%) | 48.94% ± 0.15% |
| 200 | Trained, 2.5 | yes | +24.17 ± 0.20 | +79.35 ± 0.67 | 30.5% | 3.74 | 55.4 ± 0.9 | 0.0002% (0.0005%) | 47.72% ± 0.15% |
| 200 | Trained, 1.5 | yes | +16.33 ± 0.14 | +53.61 ± 0.45 | 30.5% | 2.43 | 56.9 ± 1.0 | 0.0000% (0.0002%) | 46.70% ± 0.15% |
| 200 | Trained, 0.5 | no | +1.69 ± 0.08 | the same | 100% | 1.06 | 1.7 ± 0.2 | 0.0000% (0.0002%) | 49.21% ± 0.15% |
| 200 | Trained, 0.5 | yes | +5.57 ± 0.05 | +18.27 ± 0.17 | 30.5% | 1.15 | 47.1 ± 0.9 | 0.0000% (0.0002%) | 44.18% ± 0.15% |
| 1,000 | Trained, 0.5 | no | +26.42 ± 0.24 | the same | 100% | 2.08 | 48.6 ± 0.9 | 0.0000% (0.0002%) | 44.62% ± 0.15% |
| 1,000 | Trained, 0.5 | yes | +24.35 ± 0.20 | +79.90 ± 0.66 | 30.5% | 3.73 | 56.8 ± 0.9 | 0.0000% (0.0002%) | 43.77% ± 0.15% |
| 1,000 | Trained, 0.3 | yes | +16.34 ± 0.13 | +53.62 ± 0.43 | 30.5% | 2.40 | 58.8 ± 1.0 | 0.0000% (0.0002%) | 43.33% ± 0.15% |
| 200 | Tuned, 2.5 | no | +23.93 ± 0.24 | the same | 100% | 2.05 | 40.8 ± 0.8 | 0.0053% (0.0064%) | 49.33% ± 0.15% |
| 200 | Tuned, 2.5 | yes | +22.68 ± 0.20 | +75.69 ± 0.67 | 30.0% | 3.72 | 50.6 ± 0.9 | 0.0002% (0.0004%) | 48.00% ± 0.15% |
| 1,000 | Tuned, 0.5 | no | +24.41 ± 0.23 | the same | 100% | 2.06 | 42.9 ± 0.8 | 0.0000% (0.0002%) | 44.88% ± 0.15% |
| 1,000 | Tuned, 0.5 | yes | +22.74 ± 0.20 | +75.94 ± 0.66 | 30.0% | 3.71 | 51.4 ± 0.9 | 0.0000% (0.0002%) | 44.10% ± 0.15% |

Beside one other seat and at the recommended fractions, sitting out raises SCORE by 8 to 10
points and lowers the net per round at the table by 1.3 to 2.1 units per 1,000: there the
gain is only in smaller swings. Where the bets hardly leave the minimum, as with half Kelly
at 200 units, it raises the net too.

**How many others play decides whether it wins more.** A round watched uses fewer cards than
one played, so the poor stretches of a shoe last longer in rounds and good counts are a
smaller share of them. The more others play, the less that matters. `python
notebooks/train_bettor.py --table-sizes FILE --full` measures it with the same player, rules,
limits and sessions, beside 1, 3 or 5 of the flat `basic_computed` seats. It is a later run of its own, so
its rows for one other seat differ from those above by chance. Sizes and seeds were
fixed before the runs: 500,000,000 rounds for each row and case, seeds 195200001 to
195200012. It was run once, and there is nothing to pass. Net is per 1,000 rounds at the
table, with 95% intervals:

| Units, `fraction` | Other seats | Net, always betting | Net, sitting out | Difference | SCORE, always betting | SCORE, sitting out | Rounds played |
|---|---|---|---|---|---|---|---|
| 200, 2.5 | 1 | +25.60 ± 0.34 | +24.10 ± 0.29 | −1.51 ± 0.45 | 45.3 ± 1.2 | 55.0 ± 1.3 | 30.5% |
| 200, 2.5 | 3 | +25.91 ± 0.34 | +27.66 ± 0.31 | +1.75 ± 0.46 | 46.4 ± 1.2 | 63.7 ± 1.4 | 33.9% |
| 200, 2.5 | 5 | +26.26 ± 0.34 | +29.23 ± 0.32 | +2.97 ± 0.47 | 47.7 ± 1.2 | 68.4 ± 1.5 | 34.8% |
| 1,000, 0.5 | 1 | +26.28 ± 0.33 | +24.48 ± 0.28 | −1.80 ± 0.44 | 48.1 ± 1.2 | 57.4 ± 1.3 | 30.5% |
| 1,000, 0.5 | 3 | +26.59 ± 0.33 | +27.55 ± 0.30 | +0.96 ± 0.45 | 49.5 ± 1.2 | 64.4 ± 1.4 | 33.9% |
| 1,000, 0.5 | 5 | +27.31 ± 0.33 | +29.31 ± 0.31 | +2.01 ± 0.45 | 52.4 ± 1.3 | 70.4 ± 1.5 | 34.8% |

This is also why the study of ADR-0021 suggested more (46 to 72 with 1,000 units): it let the
cards of a skipped round be dealt as if the seat had played.

---

## Non-functional requirements

### NFR-BET-001 — Betting keeps chunks parallel, deterministic and replayable

**Status:** active
**Behavior:** With any bettor and bankroll, results are identical for any
thread count (`NFR-RUN-002`), and any round, its bets and bankroll included,
can be regenerated from its chunk alone (`FR-IO-005`).

**Decision:** [ADR-0008](../decisions/0008-bankroll-as-independent-sessions.md)

---

## Out of scope

- Learning bets from results alone ([ADR-0016](../decisions/0016-trained-player-from-counter-evs.md))
- Counting systems other than Hi-Lo
