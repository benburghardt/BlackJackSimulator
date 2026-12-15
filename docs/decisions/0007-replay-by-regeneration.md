# ADR-0007 — Replay regenerates rounds from the config; an event log is a self-contained export

**Status:** accepted
**Date:** 2026-12-14
**Requirements:** FR-IO-005, FR-IO-016, FR-VIZ-006, FR-VIZ-007

## Context

SPEC §15 says the visualizer will replay `events.jsonl` or `bjsim replay`
output. Neither was usable: `events_jsonl_rounds` was parsed and ignored, and
`replay` printed one round's events as debug text. `replay` also had its own
copy of the round loop, which had drifted from the simulator's: it never gave
strategies their privileges, so it panicked on runs with an `oracle_shoe` seat.
Any round of a run can be regenerated from its manifest (ADR-0004). A viewer
also wants to go backwards, which neither `Table` nor `TableView` can do.

## Decision

`bj_sim::replay::RunReplay` regenerates a run's rounds by driving `LiveTable`,
and is the only code that does so: `bjsim replay`, the event-log writer and the
visualizer all use it. The visualizer opens a run's `manifest.json` directly
rather than reading `bjsim replay` output. `events.jsonl` is written after the
run from regenerated rounds, and starts with a header line holding the format
version, rules and seat strategies. Going backwards restores a checkpoint
(one every 100 rounds) and replays forward from it.

## Alternatives considered

| Option | Why not |
|---|---|
| Record the log with an observer during the run (SPEC §5.4's `JsonlEventLog`) | The chunk loop passes a no-op observer; threading a real one through it touches the hot path and needs the chunks' output put back in order, for events that regenerate exactly |
| Have the viewer read `bjsim replay` output | One round's events start mid-shoe, so the Hi-Lo count and cards remaining (`FR-VIZ-005`) could not be rebuilt from them |
| A log of events only, with rules read from the manifest beside it | The view needs the deck count and hole-card rule; a log moved away from its run could not be drawn |
| Make events reversible | Every event would need an undo in the view, and the engine would still not go back |
| Keep every event played so far | A chunk can hold millions of rounds |

## Consequences

**Accepted costs:**
- Logged rounds are simulated twice. Logs are meant for small runs.
- Jumping to a round plays its chunk from the nearest checkpoint, or from the
  chunk's start the first time. Slow strategies in large chunks make that wait
  noticeable.
- A manifest replays with the current engine, so a run made before an engine
  change may not replay as recorded. A log is unaffected.
- The viewer loads a log whole, and checks it, before showing anything.
- The log's format now depends on how `GameEvent` and `Rules` serialize;
  changing either in a way old logs cannot be read means raising the version.

**Gained:**
- Logging costs the simulation loop nothing.
- Oracle runs replay, and the copies of the loop can no longer drift apart.

**Revisit when:** Logs of millions of rounds are wanted, or the engine becomes
able to play a round that its config and seed do not determine (for example, a
human at the table).
