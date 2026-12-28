# ADR-0017 — An illegal play stops the run

**Status:** accepted
**Date:** 2026-12-27
**Requirements:** FR-ENGINE-012

## Context

SPEC §3.4 calls an illegal action returned by a strategy a bug. It first asked for
a panic in debug builds, and to "log and apply the fallback" in release. That
fallback was never built: release builds, which play all real runs, left the
check out, and a faulty strategy could give wrong results unnoticed.

## Decision

The run stops with an error in every build. It names the strategy, the hand, the
action and the round, and nothing is played instead. SPEC §3.4 now says so. No
requirement had recorded the fallback, so none is retired.

The driver loops check each play before they apply it, because only they know the
strategy. The engine also refuses an illegal answer, by panicking, as a last
line of defense for callers that did not check.

## Alternatives considered

| Option | Why not |
|---|---|
| Log and apply the fallback, as first specified | The results would be those of another strategy, and a log line is easily missed. It hides the fault it reports |
| Check only when a run starts, or a sample of rounds | A fault can depend on rare hands |
| Return an error from the engine's `apply` | Every caller would handle an error that only a bug causes, and it could not name the strategy |

## Consequences

**Accepted costs:**
- One comparison for each play.
- A fault in a rare hand ends a long run, and its results so far are lost.
- An oracle's look-ahead has no way to return an error, so it unwinds to the
  driver loop, which returns the error.

**Gained:**
- A finished run is one in which every play was legal.
