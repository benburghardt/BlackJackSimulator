# Viz Specification

**Domain code:** `VIZ`
**Owns:** The Phase 2 desktop visualizer: playing live tables, finished runs and event logs, and drawing them.
**Related:** [SPEC.md](../../SPEC.md) §5.1, §5.4, §15 · [architecture.md](../architecture.md) · [ADR-0005](../decisions/0005-tauri-visualizer-placement.md) · [ADR-0006](../decisions/0006-visualizer-view-rebuilt-from-events.md) · [ADR-0007](../decisions/0007-replay-by-regeneration.md) · [ADR-0012](../decisions/0012-chart-cells-from-events-and-seat-charts.md) · [ADR-0015](../decisions/0015-bankrolls-from-session-start-events.md)

## Context

The visualizer is a Tauri desktop app that links the engine directly and
drives `Table` through the same state machine the simulator uses
(`FR-ENGINE-004`), so what it shows is what the simulator computes. M9 covers
live stepping; M10 adds replaying finished runs and event logs, and moving
backwards or straight to a round. M15 adds the strategy chart, bets and
bankrolls.

## Vocabulary

| Term | Means |
|---|---|
| Step | Advancing the display by exactly one `GameEvent` |
| Live table | A table being played now from an experiment config, as opposed to a recording |
| Recording | A finished run (its `manifest.json`) or an event log (`events.jsonl`): rounds that end |
| Address | A round's chunk and its index in that chunk, both from 0: `chunk_id` and `round_in_chunk` in the output tables |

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
- An invalid file is reported in the app, not by a crash. That includes a
  table the simulator would refuse to run (`FR-STRAT-016`).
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
outcome and net once settled. Each seat is labelled with its strategy. The
dealer's hole card is face down until it is revealed.

**Constraints:**
- The view's state is rebuilt only from `GameEvent`s, never by reading engine
  internals, so an event log is drawn by the same code as a live table
  (`FR-VIZ-007`).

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

### FR-VIZ-006 — Viewer steps back one event and jumps to any round

**Status:** active
**Behavior:** Step back undoes the last event, across round and chunk
boundaries, until the start. Go to shows a round, given its address, from its
first card. Both work on live tables and recordings, and play continues from
wherever they land.

**Constraints:**
- The view after moving back or jumping, count and cards remaining included, is
  the one that stepping forward to the same position shows.
- Rounds are shown by the same address they are jumped to by, so a row in the
  `hands` or `decisions` table can be looked up as it is written.
- A round that does not exist is reported and the position is kept. On a live
  table, go to reaches chunk 0 up to the run's chunk size; rounds past that are
  in no run (`FR-VIZ-001`).

**Depends on:** `FR-VIZ-002`, `FR-VIZ-004`
**Decision:** [ADR-0007](../decisions/0007-replay-by-regeneration.md)

---

### FR-VIZ-007 — Viewer replays a finished run or an event log

**Status:** active
**Behavior:** Opening a run's `manifest.json` plays that run's rounds, chunk by
chunk, as they were simulated. Opening an `events.jsonl` (`FR-IO-016`) plays
the rounds in it. Both stop at their last event and say so.

**Constraints:**
- A sweep is replayed one point at a time, from the manifest in the point's
  directory.
- Each chunk is a fresh table, so the view starts empty at a chunk's first
  event, and shuffles are counted from there.
- A damaged or unsupported file is reported on opening, with the line at fault
  for a log, and whatever was open stays open. That includes a log with values
  no table could produce, such as a card for a hand already over 21.

**Acceptance:**
- A run's event log and its manifest show the same view after every event. An
  amount can differ in its last floating-point digit, which writing it as text
  can change.
- Every round replayed from a run, oracle seats included, has the nets its
  `hands` rows recorded.

**Depends on:** `FR-IO-005`, `FR-IO-016`, `FR-VIZ-004`
**Decision:** [ADR-0007](../decisions/0007-replay-by-regeneration.md)

---

### FR-VIZ-008 — Viewer shows the strategy chart with the current cell highlighted

**Status:** active
**Behavior:** When a seat that plays from a chart decides, its full chart
is shown with the cell used highlighted. The chart shown follows the play, or
stays on a seat the user picks.

**Constraints:**
- A seat without a chart shows "no chart", and a play that departs
  from the highlighted cell is marked as a departure.
- The highlight and the departure mark can be read without color.
- `noisy` and `explore` show the chart of the strategy they wrap, and
  `illustrious_18` its basic strategy chart, so their errors, random plays and
  deviations are departures.
- The cell is the one the engine's own lookup reads (`FR-STRAT-003`): a pair
  that is not split highlights its total.
- The cell comes from events, the rules and the seat's chart, never from the
  strategy (`FR-VIZ-004`). An event log from before logs held charts
  (`FR-IO-016`) says that its charts are unknown.
- Declining early surrender has no event of its own. A seat that declines it
  against its chart is marked at the hand's first play. If the dealer turns out
  to have blackjack there is no such play, and the departure is not shown.

**Acceptance:**
- For every play, under each surrender rule and through wrappers, the cell and
  the chart's action equal those of the view the engine gave the strategy.
- A seat that plays a chart directly never departs from it.
- An event log shows the same charts, cells and departures as its run.

**Depends on:** `FR-VIZ-004`, `FR-STRAT-003`, `FR-ENGINE-006`
**Decision:** [ADR-0012](../decisions/0012-chart-cells-from-events-and-seat-charts.md)

---

### FR-VIZ-009 — Viewer shows bets and bankrolls

**Status:** active
**Behavior:** Each hand shows its bet, and each seat its bankroll. A doubled
hand shows twice its bet, a split hand its own, and an insured seat its
insurance bet. With a bankroll, the session and its round are shown too.

**Constraints:**
- Drawn from the event stream like the rest of the view (`FR-VIZ-004`), so
  bets and bankrolls must be in the events. An event log that carries them
  needs a new format version ([ADR-0007](../decisions/0007-replay-by-regeneration.md)).
- Amounts can also be shown in dollars (`FR-BET-010`).
- A bankroll changes when a round ends, so during a round it includes the bets
  on the table.
- A seat with less than the minimum bet left is marked as ruined, and sits out
  until the next session (`FR-BET-006`).
- A seat that sits out by choice says so, and is not marked as ruined (`FR-BET-016`).
- The session and the full bankrolls show from a chunk's first screen, before
  the first card.
- With unlimited funds, a seat shows what it has won since the chunk began.
  Each chunk is a separate table. A log that does not say whether there was a
  bankroll (`FR-IO-016`) shows the same, and says so.

**Acceptance:**
- After every round, a seat's bankroll equals the one the run kept, to the
  tenth of a unit it is rounded to, in a run and in its event log.
- Each hand's bet equals the engine's.

**Depends on:** `FR-BET-001`, `FR-BET-006`, `FR-IO-016`
**Decision:** [ADR-0015](../decisions/0015-bankrolls-from-session-start-events.md)

---

### FR-VIZ-010 — Viewer charts the bankroll over time

**Status:** active
**Behavior:** A chart shows a seat's bankroll over the rounds played. The user
picks the seat, and with a bankroll either the whole chunk or its latest
session.

**Constraints:**
- It covers the chunk being played, up to the last round that is over. Sessions
  are numbered as beside the table, and a session in its first round is already
  the latest one.
- Its values can be read out with the mouse or the arrow keys.
- Each session is a line of its own, starting at the full bankroll. A ruined
  seat's line ends there, and the rounds it sits out are marked. Both can be
  read without color. The line of a seat that sits out by choice goes on, level.
- With unlimited funds it shows what the seat has won since the chunk began, as
  one line.
- A line longer than the drawing is wide is thinned, keeping its highest and
  lowest points.
- When there are too many sessions to tell apart, their boundaries are left out
  and the number of sessions is still given.

**Acceptance:**
- Moving back or jumping shows the same chart as stepping forward to the same
  position.

**Depends on:** `FR-VIZ-009`
**Decision:** [ADR-0015](../decisions/0015-bankrolls-from-session-start-events.md)

---

### FR-VIZ-011 — Viewer shows the insurance result

**Status:** active
**Behavior:** Once insurance settles, the seat shows what it won or lost, not
only whether it was taken. It settles when the dealer peeks.

**Acceptance:**
- A seat's hand results and insurance result add up to its round net.

---

### FR-VIZ-012 — Experiments naming charts by relative path open in the viewer

**Status:** active
**Behavior:** A seat whose strategy is a chart file given by relative path
plays the same chart in the viewer as under `bjsim run`.

**Constraints:**
- `bjsim run` starts such a path in the folder it is run from. The viewer is
  seldom started there, and is not told where an opened file is. It looks in
  its own folder and then in each folder above that.
- If none has the chart, the viewer says where it looked and asks for the folder
  `bjsim` is run in. It then looks only there. It does the same if the file it
  found is not the one a run played from (`FR-IO-025`). For a file named by its full
  path it only says what is wrong, since another folder would not help.
- The chart file in use is shown by its full path, since another folder can hold
  a different chart under the same relative path.
- This covers experiments and manifests, and a chart that is the base of `noisy`
  or `explore`, and the files of trained models, a bettor's
  included (`FR-STRAT-029`, `FR-BET-013`). An event log holds its charts (`FR-IO-016`).

**Acceptance:**
- An experiment or manifest with relative chart paths plays the same rounds as
  one with full paths.

**Depends on:** `FR-VIZ-001`, `FR-RUN-002`

---

### FR-VIZ-013 — Event log keeps earlier events after stepping back

**Status:** active
**Behavior:** After stepping back, including just after a jump, the event log
lists the events leading up to the position shown.

**Constraints:**
- It lists the last 200 events. After a jump to another chunk it starts at that
  chunk's first event, since those before it were not played.

**Acceptance:**
- Moving back or jumping lists the same events as stepping forward to the same
  position, within a chunk.

**Depends on:** `FR-VIZ-006`

---

## Non-functional requirements

### NFR-VIZ-001 — The simulator builds and tests without Tauri

**Status:** active
**Behavior:** Building, testing and linting the simulator crates does not
compile Tauri or need a webview runtime.

**Decision:** [ADR-0005](../decisions/0005-tauri-visualizer-placement.md)

---

## Out of scope

- Human play at the table
- Animation
- An installer
