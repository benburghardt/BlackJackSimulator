# ADR-0018 — The manifest records settings, files and row counts

**Status:** accepted
**Date:** 2026-12-27
**Requirements:** FR-IO-025, FR-IO-026, FR-IO-005, FR-VIZ-007

## Context

Replay plays a run again from its manifest
([ADR-0007](0007-replay-by-regeneration.md)). The manifest held the experiment as
written, so a default that changed later changed what an old run replayed, which
happened in M12. It named chart files by path only. And nothing told whether the
files of a table were all there.

## Decision

The manifest holds the experiment a second time with every default filled in, in
the shape of an experiment file, and replay reads it through the same parser. The
text as written stays, to show what the user chose.

The defaults of strategy options are constants used both to resolve a strategy
and to fill in the config. A test goes through every option of every strategy, so
that a new one cannot be left out unnoticed.

Files that strategies read are identified by SHA-256, and replay refuses one that
differs. One function finds them for recording, checking and the viewer's search:
any setting of a seat, however deep, that ends in `.toml` or `.json`. A strategy or
bettor that reads such a file needs nothing more. The hash is written out in `bj-sim`, tested
against published values, instead of adding a dependency.

Rows are recorded per table, and files and bytes per format. That finds deleted,
missing and cut-off files without reading them.

## Alternatives considered

| Option | Why not |
|---|---|
| Replace the original text by the resolved config | It would no longer show which settings were chosen |
| Copy chart files into the manifest | A strategy's file can be large, and the hash is enough to tell whether it is the same |
| Warn about a changed file and replay | The rounds would not be those of the run |
| A list of all part files with their rows | A long run has thousands, and the manifest is printed and put in the workbook |
| Hash the row files | Reading all output again would slow down runs and every use of `RunResult` |

## Consequences

**Accepted costs:**
- The manifest is longer.
- A chart file with only its line ends or comments changed is refused too.
- A row file changed without changing its size is not noticed.

**Gained:**
- Changing a default no longer affects runs recorded from now on.
