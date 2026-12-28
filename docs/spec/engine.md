# Engine Specification

**Domain code:** `ENGINE`
**Owns:** Core simulation — cards, shoe, hands, the round state machine, settlement, table rules, and game events.
**Related:** [SPEC.md](../../SPEC.md) §3–5 · [ADR-0001](../decisions/0001-state-machine-round-engine.md)

## Context

The engine is the foundation everything else builds on. It must be correct
(a wrong blackjack rule invalidates every result), deterministic (same seed →
same output), and fast enough that 100M rounds finish in minutes. It is a
library crate (`bj-core`) with no I/O or strategy logic — those live in
separate crates that depend on it.

## Vocabulary

| Term | Means |
|---|---|
| Shoe | The dealing container: `num_decks × 52` cards, shuffled together |
| Cut card | A penetration marker; when reached mid-round, the round finishes and the next round reshuffles |
| Soft hand | A hand where an ace is counted as 11 without busting |
| Pair | Exactly two cards of equal **value** (K-Q counts as 10-10) |
| Blackjack | Two cards totalling 21 on the original deal, **not** after a split |
| US peek | Dealer checks for blackjack when showing A or 10, before players act |
| ENHC | European No Hole Card — dealer takes the second card after players act |

---

## Requirements

### FR-ENGINE-001 — Cards stored as u8 rank codes, no suits

**Status:** active
**Behavior:** A card is a `u8` rank code 0–12 (A, 2–10, J, Q, K). Suits are
not stored. `value()` returns A=1, 2–9 face value, 10/J/Q/K=10. Raw output
stores rank values: A=1, 2–9, and 10 for all ten-value cards.

**Constraints:**
- No strategy or count system in Phase 1 scope needs to distinguish J/Q/K.
- The u8 rank is available if a future phase needs it.

---

### FR-ENGINE-002 — Shoe with Fisher-Yates shuffle, cut card, and burn

**Status:** active
**Behavior:** The shoe contains `num_decks × 52` cards, shuffled with
Fisher-Yates using the shoe RNG. It tracks `cards_dealt`, `cards_remaining`,
and per-rank remaining counts. When `cards_dealt >= penetration × total`, the
current round finishes, then the shoe reshuffles before the next round. After
each shuffle, `burn_cards` cards are discarded face-down — counted as dealt
but not included in the running count (unseen).

The composition given to strategies, the decisions table and `Env` counts what
a player at the table has not seen: the undealt cards, the burn cards, and the
US-peek hole card until it is turned up. Only privileged strategies learn the
hole card, through `NFR-STRAT-003`.

**Acceptance:**
- Per-rank remaining counts always equal the full shoe minus the face-up cards
  dealt since the last shuffle.
- `cards_remaining` and the true count's decks use the undealt cards only, so
  they exclude the burn cards and the hole card.
- Cut card mid-round: round completes, next round starts with a fresh shuffle.
- Running out of cards entirely mid-round: see `FR-ENGINE-009`.
- Burn cards reduce `cards_remaining` but do not affect running count.

---

### FR-ENGINE-003 — Hand evaluation: totals, soft, pair, blackjack, bust

**Status:** active
**Behavior:** Derived values on a hand: `hard_total`, `best_total` (highest
non-busting total), `is_soft` (an ace counted as 11 without busting),
`is_pair` (exactly 2 cards of equal value), `is_blackjack` (2 cards totalling
21 and not a split hand), `is_bust` (best total > 21).

**Acceptance:**
- K-Q is a pair (both value 10).
- A-10 on original deal is blackjack; A-10 after split is not.
- A-6 is soft 17; A-6-5 is hard 12.

---

### FR-ENGINE-004 — Round engine is a resumable state machine

**Status:** active
**Behavior:** The round engine is a state machine that yields `Step` variants:
`NeedDecision`, `NeedInsurance`, `NeedEvenMoney` or `RoundComplete`. An external driver loop
calls `begin_round()` and repeatedly calls `apply(decision)`. The engine never
calls into strategies directly.

**Constraints:**
- Required by the Python step/Gym API (Phase 4), the Phase 2 visualizer, and
  the oracle look-ahead.
- Round sequence follows SPEC.md §5.2 exactly: shuffle check → deal → early
  surrender → insurance/even money → peek → late surrender → player actions →
  dealer draw → settle.

**Acceptance:**
- A round can be driven step-by-step with externally supplied decisions.
- The state machine never panics on a legal decision sequence.

**Decision:** [ADR-0001](../decisions/0001-state-machine-round-engine.md)

---

### FR-ENGINE-005 — Settlement follows payout rules per outcome

**Status:** active
**Behavior:** Each hand settles according to SPEC.md §5.3: player blackjack
pays `blackjack_payout × bet`, surrender loses half the original bet, player
bust always loses, and equal totals push. Insurance is a separate side bet of
half the initial bet paying 2:1, recorded separately and included in seat net.
Even money pays the initial bet and ends the hand. Every amount scales with the
seat's bet (`FR-BET-008`).

**Constraints:**
- ENHC with `enhc_lose = original_bet_only`: a dealer blackjack costs the seat
  one original bet in total, even after splits and doubles and even if hands
  have busted. The first hand carries that loss; the others net 0. If the only
  hands left are busted, the dealer still takes a second card when it decides
  this. It applies to a two-card dealer blackjack only: a dealer who draws to
  21, or otherwise wins, beats each hand for its own bet.
- Player bust loses even if the dealer also busts.
- ENHC: a player blackjack against an ace or ten is settled only after the
  dealer's second card, even when no other hand is live, because a dealer
  blackjack turns it into a push.

**Acceptance:**
- One scenario test per row of SPEC.md §5.3.
- ENHC `original_bet_only` refunds the extra wagers on doubled and split hands.

---

### FR-ENGINE-006 — Event stream emitted to Observer trait

**Status:** active
**Behavior:** The engine emits typed `GameEvent` values to a `&mut dyn Observer`
during play: every shuffle, burn, bet, card, offer, decision, peek, split and
settlement. The visualizer and `bjsim replay` read them. A run's tables and
statistics do not: the driver loop records those from the views and the round
result.

**Constraints:**
- No allocation in the hot path for event emission.
- Events must contain enough information to replay any round visually (Phase 2).
- `BetPlaced` comes before the round's first `Deal`, with an amount of 0 for a
  seat sitting out. A bet of 1 unit has no event, so a table without betting
  options emits what it did before bets existed.
- `SessionStart` is the one event the engine does not send. It comes from the
  code that keeps the bankrolls, before the bets of a session's first round
  (`FR-VIZ-009`).
- A play decision's event carries the actions that were allowed, as the bitmask
  of `AllowedActions` (`FR-VIZ-008`).
- Each decision emits exactly one decision event, except that declining early
  surrender emits none, and every settled hand,
  including one settled by even money, emits exactly one `Settle`.

---

### FR-ENGINE-007 — All table rules configurable via Rules struct

**Status:** active
**Behavior:** Every rule in SPEC.md §4 is a field on the `Rules` struct, loaded
from the `[rules]` section of an experiment TOML. Defaults match the bold
values in §4.

**Constraints:**
- Validation errors must be clear (e.g., incompatible rule combinations).
- Chart cells that can't be played under active rules produce a warning and use
  the fallback, not an error.
- The restricted `double_on` options count hard totals only: A-8 is a soft 19,
  not a nine.
- Split aces that may be resplit but not hit are offered Stand or Split on a
  second ace. Any other second card, or an ace at the hand limit, stands
  without a decision.

**Acceptance:**
- Each rule variant has at least one scenario test exercising it.
- Loading a TOML with all defaults produces the expected `Rules` struct.

---

### FR-ENGINE-008 — Stacked shoe constructor for deterministic tests

**Status:** active
**Behavior:** `Shoe::from_order(Vec<u8>)` builds a shoe with a predetermined
card order, dealing from the front. Its cut card is at the end unless placed
with `with_cut`. Used exclusively in tests.

**Acceptance:**
- Cards dealt from a stacked shoe match the input order exactly.

---

### FR-ENGINE-009 — An exhausted shoe reshuffles its discards mid-round

**Status:** active
**Behavior:** If a round needs a card after the last one is dealt (possible
with few decks and deep penetration), the discards (every card of the shoe
not on the table this round, including an unrevealed hole card) are
shuffled into a new shoe and the round continues. If every card is on the
table, a fresh shoe of `decks` decks is opened instead. The next round starts
with a normal full shuffle.

**Constraints:**
- Deterministic without consuming the caller's shoe RNG: runs that never
  exhaust the shoe give identical results to before this requirement.
- The Hi-Lo count restarts from the cards visible on the table, and a
  `Shuffle` event is emitted.
- A stacked test shoe that runs out is a test bug and still panics.

**Acceptance:**
- 1 deck, 0.9 penetration, 7 seats splitting and hitting everything: every
  round completes.
- After the next full shuffle, shoes are dealt to the configured cut card again.
- After a refill, per-value remaining counts equal the full shoe minus the
  face-up cards on the table.

**Decision:** [ADR-0003](../decisions/0003-shoe-exhaustion-reshuffles-discards.md)

---

### FR-ENGINE-010 — A player blackjack never gets a play decision

**Status:** active
**Behavior:** A player dealt a blackjack is never asked to hit, stand, double,
split or surrender, early surrender included. The hand waits for settlement: a
push if the dealer also has blackjack, otherwise the blackjack payout.

**Constraints:**
- When the dealer has blackjack under US peek, the default, the round already
  ends at the peek and nobody plays (`FR-ENGINE-004`, SPEC §5.2 step 6).
- Insurance and even money are side bets, not plays, and are still offered.

**Acceptance:**
- With a strategy that always hits, doubles or surrenders, every player
  blackjack keeps two cards and settles as a blackjack win or a push.

---

### FR-ENGINE-011 — Even money is offered only when the rules turn it on

**Status:** active
**Behavior:** `even_money_offered` defaults to false. A player blackjack against
an ace is then offered insurance, like any other hand.

**Depends on:** `FR-ENGINE-007`

---

### FR-ENGINE-012 — A play the table does not allow stops the run with an error

**Status:** active
**Behavior:** A strategy that chooses an action the rules do not allow for the
hand is faulty. The run stops, in release builds too, and the error names the
strategy and its seat, the action, the hand, the dealer's up card, the actions
allowed, and the chunk and round. No play is put in its place.

**Constraints:**
- A chart's fallback codes, and standing where a chart hits split aces that may
  not be hit, are settled by the strategy before this. They are not errors.
- For a play in an oracle's look-ahead, the round is the one in which the oracle
  looked ahead.
- This covers early surrender, the other seats' plays in an oracle's look-ahead,
  live tables, replays and the other seats of `Env`.
- Insurance and even money are answered with yes or no, which is always legal.
  The engine refuses an answer of another kind.
- The chunks under way are finished, no new one is started, and the error is that
  of the first faulty chunk, whatever the number of threads. Row files written
  until then stay, without a manifest.

**Acceptance:** A strategy that doubles a three-card hand stops a run with the
same message for any number of threads, and no built-in strategy does so under any
rules.

**Decision:** [ADR-0017](../decisions/0017-illegal-plays-stop-the-run.md)

---

### NFR-ENGINE-001 — No heap allocation per round in hot path

**Status:** active
**Behavior:** The round loop uses `SmallVec` and reusable buffers. No heap
allocation occurs during a round, with one exception: refilling an exhausted
shoe mid-round (`FR-ENGINE-009`) allocates. That needs few decks, many seats or
deep penetration. Verified with a counting allocator in a test, on shoes that do
not run out.

This covers the engine, the driver and the strategies that look a play up or
draw it at random, `illustrious_18` included. `perfect_counter`, `oracle_hole`
and `oracle_shoe` allocate working memory while they calculate a decision.

---

### NFR-ENGINE-002 — Table is Clone

**Status:** active
**Behavior:** `Table` implements `Clone`. Cloning is cheap apart from the shoe
vector, which should be copy-on-write or sized so cloning is fast. Required by
the oracle strategies that clone the table to explore alternatives.

---

## Out of scope

- Strategy logic — lives in `STRAT` domain
- I/O and output formats — lives in `RUN` domain
- Choosing bets, and bankrolls: domain `BET`, see [bet.md](bet.md)
- Continuous shuffling machine — not planned
- A setting that costs one bet in total when the dealer beats both hands of a
  split. Each hand loses its own bet (SPEC §5.3); the owner decided on
  2026-12-26 that this is the only rule
