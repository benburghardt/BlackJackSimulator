# Viz Specification

**Domain code:** `VIZ`
**Owns:** The Phase 2 desktop visualizer: driving a live table and drawing it.
**Related:** [SPEC.md](../../SPEC.md) §5.1, §5.4, §15 · [architecture.md](../architecture.md) · [ADR-0005](../decisions/0005-tauri-visualizer-placement.md) · [ADR-0006](../decisions/0006-visualizer-view-rebuilt-from-events.md)

## Context

The visualizer is a Tauri desktop app that links the engine directly and
drives `Table` through the same state machine the simulator uses
(`FR-ENGINE-004`), so what it shows is what the simulator computes. M9 covers
live stepping only; replaying event logs and strategy overlays are later
milestones (see Out of scope).

## Vocabulary

| Term | Means |
|---|---|
| Step | Advancing the display by exactly one `GameEvent` |
| Live table | A table being played now from an experiment config, as opposed to a replayed log |

---

## Requirements

### FR-VIZ-001 — Visualizer plays a live table from an experiment config

**Status:** active
**Behavior:** Opening an experiment TOML starts a table with that file's rules
and seats. Every seat is played by its configured strategy, through the same
engine and strategy code the simulator uses.

**Constraints:**
- Rounds are reproducible: the table is seeded the way chunk 0 of a run with
  the file's seed is, so round R matches `bjsim replay --chunk 0 --round R`
  for every R below the run's chunk size.
- An invalid file is reported in the app, not by a crash.
- A file with a `[sweep]` section is rejected with a message saying a sweep
  describes many tables and the viewer shows one. (A sweep has no single set
  of rules to draw; showing one of its points can come later.)

**Acceptance:**
- The same file and seed produce the same event sequence on every open.
- Each round's per-seat nets equal those of the matching `bjsim replay` round.

**Depends on:** `FR-ENGINE-004`, `FR-RUN-001`, `FR-RUN-002`

---

### FR-VIZ-002 — Step advances the table by one game event

**Status:** active
**Behavior:** Each step shows exactly one more `GameEvent`: a card dealt, a
decision, a settlement, and so on. Stepping past a round's end begins the next
round, reshuffling first when the cut card has been reached.

**Acceptance:**
- Stepping through a round yields the same events, in the same order, as the
  engine emits for that round.

**Depends on:** `FR-ENGINE-006`

---

### FR-VIZ-003 — Play runs steps continuously at an adjustable speed

**Status:** active
**Behavior:** Play advances steps on a timer until paused. The speed can be
changed while playing. Pause stops after the current step, and stepping
manually works from a paused state.

---

### FR-VIZ-004 — Table view is drawn from the event stream alone

**Status:** active
**Behavior:** The view shows the dealer's cards, each seat's hands (split
hands separately), each hand's total, the decisions taken, and each hand's
outcome and net once settled. The dealer's hole card is face down until it is
revealed.

**Constraints:**
- The view's state is rebuilt only from `GameEvent`s, never by reading engine
  internals, so a replayed event log can later be drawn by the same code
  (SPEC §15).

**Acceptance:**
- Rebuilding state from a round's events gives the same hands, totals and
  nets as the engine's `RoundResult`, including split and surrender rounds.

**Decision:** [ADR-0006](../decisions/0006-visualizer-view-rebuilt-from-events.md)

---

### FR-VIZ-005 — View shows the Hi-Lo running count, true count and cards remaining

**Status:** active
**Behavior:** Alongside the table, the view shows the Hi-Lo running count,
the true count and the number of cards left in the shoe, as a player at the
table would know them.

**Constraints:**
- The values equal the engine's own (`HiLoCounter`, shoe), including after a
  shuffle, a burn, and a shoe refilled mid-round (`FR-ENGINE-009`).
- A face-down hole card has left the shoe but is not counted until revealed.
- Rebuilt from events like the rest of the view (`FR-VIZ-004`).

**Acceptance:**
- Whenever every emitted event has been applied, the view's running count and
  cards remaining equal the engine's, on a shoe deep enough to refill mid-round.

**Depends on:** `FR-VIZ-004`, `FR-ENGINE-009`

---

## Non-functional requirements

### NFR-VIZ-001 — The simulator builds and tests without Tauri

**Status:** active
**Behavior:** Building, testing and linting the simulator crates does not
compile Tauri or need a webview runtime.

**Decision:** [ADR-0005](../decisions/0005-tauri-visualizer-placement.md)

---

## Out of scope

- Writing `events.jsonl` (`events_jsonl_rounds`) and replaying logs or
  `bjsim replay` output: a later Phase 2 milestone
- Per-seat strategy overlays highlighting the chart cell used: a later Phase 2
  milestone
- Bets other than 1 unit, and bankroll display: Phase 3

