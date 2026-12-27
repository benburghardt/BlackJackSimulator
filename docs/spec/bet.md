# Betting Specification

**Domain code:** `BET`
**Owns:** How much each seat bets, the bankroll it bets from, sessions, and the risk results they produce.
**Related:** [SPEC.md](../../SPEC.md) §13, §15 · [engine.md](engine.md) · [strat.md](strat.md) · [io.md](io.md) · [ADR-0008](../decisions/0008-bankroll-as-independent-sessions.md)

## Context

Until M13 every seat bets 1 unit every round and has no bankroll. M13 answers
SPEC §1's Phase 3 question: how do you maximize return and confidence? Nothing
in this domain is built yet; every requirement below is `draft`.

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

**Status:** draft
**Behavior:** Before each round's deal, a seat's bettor chooses that round's
initial bet. The bettor is configured separately from the playing strategy.
Bets stay within the table limits, which are configurable and default to 1 to
12 units.

**Constraints:**
- A bettor decides from the bankroll, the counts and past results. It never
  sees a card that has not been shown.

---

### FR-BET-002 — Flat bettor bets the same amount every round

**Status:** draft

---

### FR-BET-003 — Spread bettor sizes its bet by the count

**Status:** draft
**Behavior:** The bet follows a configurable spread over the Hi-Lo true count.

**Constraints:**
- Hi-Lo is the only counting system.

**Notes:** Default spread: `<TBD — ask owner>`.

---

### FR-BET-004 — Kelly bettor bets a fraction of the Kelly-optimal amount

**Status:** draft
**Behavior:** The bet is a configurable fraction of the Kelly bet for the
current bankroll and the estimated edge.

**Notes:** Default fraction, and where the edge estimate comes from:
`<TBD — ask owner>`.

---

### FR-BET-005 — Martingale bettor doubles its bet after a loss

**Status:** draft
**Behavior:** The bet doubles after a lost round and returns to its base after
a win.

**Notes:** What it does after a push, and when the next doubling would pass
the table maximum or the bankroll: `<TBD — ask owner>`.

---

### FR-BET-006 — A bankroll is played as many independent sessions

**Status:** draft
**Behavior:** A session starts with a fresh bankroll and ends after a set
number of rounds, or earlier when the player cannot cover the minimum bet. A
run plays many sessions. Starting bankroll and session length are
configurable and default to 200 units and 500 rounds.

**Constraints:**
- A session lies inside one chunk: no bankroll carries from one chunk to the
  next.

**Acceptance:**
- A session whose bankroll falls below the table minimum plays no further round.

**Depends on:** `FR-RUN-003`, `FR-RUN-004`
**Decision:** [ADR-0008](../decisions/0008-bankroll-as-independent-sessions.md)

---

### FR-BET-007 — A double or split the player cannot fund is not allowed

**Status:** draft
**Behavior:** When what is left of the bankroll, after the bets already on the
table, does not cover the extra bet, doubling or splitting is not among the
seat's legal actions. The strategy falls back as it does when a table rule
forbids the action.

**Acceptance:**
- A chart strategy with a `Dh` cell hits when it cannot fund the double.

**Depends on:** `FR-STRAT-002`

---

### FR-BET-008 — Settlement scales with the hand's bet

**Status:** draft
**Behavior:** Every result in SPEC §5.3 scales with the seat's initial bet,
including the parts that are fixed amounts while every bet is 1 unit:
surrender, insurance and even money.

**Constraints:**
- Where a rule costs "one original bet" (`FR-ENGINE-005`), that is the seat's
  initial bet for the round, not 1 unit.

**Acceptance:**
- With the same cards and decisions, a round bet at 5 units nets five times
  the same round bet at 1 unit.

**Depends on:** `FR-ENGINE-005`

---

### FR-BET-009 — Results report risk of ruin, drawdown and return per initial bet

**Status:** draft
**Behavior:** Per seat, a run reports its risk of ruin, its drawdown and its
return per initial bet.

**Constraints:**
- Estimates carry confidence intervals (SPEC §1.3).
- Return per initial bet is total net over total initial bets. It equals mean
  net per round only when every bet is 1 unit.

**Notes:** Working definitions, to be confirmed by the owner: risk of ruin is
the share of sessions that end because the minimum bet cannot be covered;
drawdown is a session's largest fall from an earlier bankroll peak.

**Interfaces:** the workbook sheets are `FR-IO-021`

---

### FR-BET-010 — Money can be shown in dollars per unit

**Status:** draft
**Behavior:** An optional dollar value per unit makes displayed amounts appear
in dollars as well. It changes no simulated result.

---

## Non-functional requirements

### NFR-BET-001 — Betting keeps chunks parallel, deterministic and replayable

**Status:** draft
**Behavior:** With any bettor and bankroll, results are identical for any
thread count (`NFR-RUN-002`), and any round, its bets and bankroll included,
can be regenerated from its chunk alone (`FR-IO-005`).

**Decision:** [ADR-0008](../decisions/0008-bankroll-as-independent-sessions.md)

---

## Out of scope

- Bet sizing by a trained model: later than M15
- Counting systems other than Hi-Lo

## Open questions

All for the owner, before M13 starts:

- Does an experiment that configures no bankroll play with an unlimited one?
  Suggested: yes. With the 200-unit default always on, a few doubles and
  splits would be refused, which would slightly change plain strategy
  comparisons.
- After a ruin, does the seat start its next session at once, or sit out the
  rest of the session length? Sitting out changes the cards other seats get;
  restarting at once makes seats' sessions start at different times.
- What happens to a session still unfinished when its chunk ends? Counting it
  as survived would understate risk of ruin.
- Does each session start with a fresh shuffle, or continue the current shoe?
- Can insurance be taken when the 0.5-bet stake cannot be funded? The scope
  names only doubles and splits.
- Must bets be whole units? This matters for Kelly.
- SPEC §15 also listed N0, SCORE and Kelly fractions as output. The approved
  scope does not name them. Are they wanted in M13?
