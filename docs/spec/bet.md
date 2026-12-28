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
```

`units` is the bet to start from: the table minimum unless set. For `spread` it
is the bet below the first step. It does not scale the steps, so set `steps` too
when raising it.

## Vocabulary

| Term | Means |
|---|---|
| Unit | The table minimum bet. All money inside the simulator is in units |
| Initial bet | What a seat bets before the deal, without later doubles, splits or insurance |
| Bettor | The part of a seat that chooses its initial bet, separate from its playing strategy |
| Session | One bankroll played from its starting amount until it ends (`FR-BET-006`) |

---

## Requirements

### FR-BET-001 — Each seat's bettor chooses its initial bet within the table limits

**Status:** active
**Behavior:** Before each round's deal, a seat's bettor chooses that round's
initial bet, in whole units. The bettor is configured separately from the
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
  agent only plays: its seat's bettor sets its bets.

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
  whole units, and never below the table minimum.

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

**Status:** draft
**Behavior:** From how many cards of each value are unseen, a trained model
predicts what the next round is worth per unit bet to the player that will play it
(`FR-STRAT-029`), before any card of it is dealt.

**Constraints:**
- Its inputs, rules check and file follow `FR-STRAT-028`.
- It is learned from the exact value of the next round, not from results: one
  round's result is far too noisy to learn an edge from.

**Acceptance:** It explains at least 95% of the variance of the exact values of
5,000 round starts on held-out shoes, seed 169100001, at the lower end of the 95%
interval. For information, the same is measured at a table of seven: 1,500 round
starts, seed 169100007.

**Notes:** A study before M16 explained 98.1% with a linear and 99.8% with a squared
regression, against 88.8% for the true count.

**Depends on:** `FR-IO-030`
**Decision:** [ADR-0016](../decisions/0016-trained-player-from-counter-evs.md)

---

### FR-BET-013 — A trained bettor sizes its bet from the predicted edge

**Status:** draft
**Behavior:** The bet is a configurable fraction, one half by default, of the Kelly
bet for the predicted edge of `FR-BET-012` and the current bankroll.

**Constraints:**
- As for `kelly` (`FR-BET-004`), it needs a bankroll, uses the same variance and
  rounding, and never bets below the table minimum.
- It sees only the cards already shown (`FR-BET-001`). A table with other rules
  than its model's is refused.

**Depends on:** `FR-BET-012`

---

### FR-BET-014 — The trained player and bettor beat the count spread within a ruin limit

**Status:** draft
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

**Notes:** The owner set half Kelly, the 5% per session and SCORE as the measure.
The bankroll, the session and the bet limits are proposed, not yet confirmed by the
owner. The first two are those of the shipped half-Kelly experiment.

A study with unlimited funds had SCORE 47 against 35. It did not test a bankroll.

**Depends on:** `FR-BET-013`, `FR-STRAT-031`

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
