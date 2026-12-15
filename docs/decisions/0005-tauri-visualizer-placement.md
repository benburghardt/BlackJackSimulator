# ADR-0005 — The visualizer is a Tauri 2 app with a vanilla TypeScript frontend, kept out of the simulator build

**Status:** accepted
**Date:** 2026-12-14
**Requirements:** FR-VIZ-001, NFR-VIZ-001

## Context

SPEC §15 calls for a Tauri visualizer that links `bj-core` directly. Tauri
pulls in a large dependency tree and needs a webview runtime (WebView2 on
Windows), none of which the simulator needs. The documented commands use
`cargo test --workspace` and `cargo clippy --workspace`, and `--workspace`
builds every member regardless of `default-members`.

## Decision

The visualizer is the crate `crates/bj-viz`: a Tauri 2 shell with a vanilla
TypeScript + Vite frontend (npm deps: `typescript`, `vite`,
`@tauri-apps/api`). It is a workspace member left out of `default-members`,
and the documented simulator commands use `--workspace --exclude bj-viz`.
The logic that drives a live table lives in `bj-sim` as plain Rust, so it is
tested with the simulator and `bj-viz` stays a thin shell.

## Alternatives considered

| Option | Why not |
|---|---|
| Svelte or React frontend | More dependencies for a single screen whose state is a short list of hands |
| Separate project outside the workspace | Its own `Cargo.lock` could drift from the workspace's versions of the engine's dependencies |
| Workspace member built by default | Every simulator test and lint run would compile Tauri and need WebView2 |

## Consequences

**Accepted costs:**
- `--workspace` alone now builds Tauri; the documented commands must carry
  `--exclude bj-viz`, and `bj-viz` gets its own lint command.
- A Node toolchain is needed to build the visualizer (not the simulator).

**Gained:**
- Simulator build and test times are unchanged.
- One lockfile for every crate that links the engine.

**Revisit when:** The frontend grows past one screen (for example, replay
browsing plus overlays), at which point a framework may pay for itself.
