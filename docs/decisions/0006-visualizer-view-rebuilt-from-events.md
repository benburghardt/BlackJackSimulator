# ADR-0006 — The visualizer's view is rebuilt from game events, in Rust

**Status:** accepted
**Date:** 2026-12-15
**Requirements:** FR-VIZ-004, FR-VIZ-005

## Context

SPEC §15 says the Phase 2 visualizer will both drive a live table and replay
`events.jsonl` or `bjsim replay` output. A live table could be drawn by
reading the engine's state, but a replayed log has no engine behind it. The
frontend is vanilla TypeScript (ADR-0005) with no test framework, and the
view has to show exact hands, nets and the Hi-Lo count.

## Decision

What the viewer draws is `bj_sim::live::TableView`, a Rust reducer that is
fed `GameEvent`s one at a time and never reads `Table`. The Tauri shell sends
the serialized view after each step; the frontend only renders it.

## Alternatives considered

| Option | Why not |
|---|---|
| Read the live `Table` for each frame | Would not work for replayed logs, and `Table` keeps its round state private on purpose (architecture.md, `table` module) |
| Reducer in TypeScript | Testing it against the engine would need a JS test framework and fixtures exported from Rust; the hand-total, insurance and count rules would be written twice in two languages |

## Consequences

**Accepted costs:**
- The reducer repeats some engine rules (where a split card goes, hole-card
  visibility, recounting after a mid-round refill). It reuses `Hand`,
  `HiLoCounter` and `settle_insurance` where it can, and tests compare it to
  the engine's `RoundResult`, counter and shoe.
- Gaps in the event stream become view bugs. Two were fixed in
  `FR-ENGINE-006` while building it (a doubled surrender decision, and no
  `Settle` for even money).
- The whole view is cloned and serialized on every `step` call.

**Gained:**
- Log replay can reuse the view unchanged.
- The view is tested with `cargo test`, with no JS tooling.

**Revisit when:** Log replay needs a fact that is not in the events: extend
`GameEvent` rather than letting the view read engine state. Or if the
per-step clone and serialize of the view shows up as the bottleneck at the
fastest play speed.
