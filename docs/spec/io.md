# I/O Specification

**Domain code:** `IO`
**Owns:** Parquet/CSV writers, Excel summary workbook, per-round data output, replay command.
**Related:** [SPEC.md](../../SPEC.md) §9, §13 M4–M5

## Context

M4 adds per-hand and per-decision data output for analysis and ML training.
Output is written per-chunk as partitioned files. A replay command regenerates
any single round from the original seed.

M5 adds an Excel summary workbook (`summary.xlsx`) with per-seat statistics,
pairwise comparisons, situation EV grids, count-bucket analysis, and config
dump. Accumulation uses streaming Welford aggregators merged across chunks,
gated behind `excel_summary = true` for zero overhead when disabled.

## Functional requirements

### FR-IO-001 — Hands table Parquet/CSV writer

`bj-io` writes one row per player hand (split hands each get a row) matching
SPEC §9.1 schema: 35 columns including player cards, dealer cards, start class,
actions, outcome, net, and count state at round start.

**Acceptance:** Parquet roundtrips through arrow reader; CSV is human-readable.

### FR-IO-002 — Decisions table Parquet/CSV writer

`bj-io` writes one row per decision point matching SPEC §9.2 schema: 24 columns
including hand state, allowed actions, chosen action, book reference action,
remaining shoe composition, and final net labels.

**Acceptance:** Parquet schema matches; `remaining_by_rank` is `FixedSizeList(UInt16, 10)`.

### FR-IO-003 — Output config parsing

`OutputConfig` in `bj-sim` parses `[output]` TOML section with `hands`, `decisions`
(format: `"parquet"`/`"csv"`/`"both"`/`"none"`), `sample_every` (default 1),
`excel_summary` (bool, default false), and `events_jsonl_rounds` (future, parsed
but ignored).

**Acceptance:** Invalid format strings produce clear errors; sample_every=0 rejected.

### FR-IO-004 — sample_every gating

When `sample_every > 1`, only rounds where `round_idx % sample_every == 0` are
collected and written. All other rounds run with zero collector overhead.

**Acceptance:** sample_every=5, 100 rounds → 20 hand rows.

### FR-IO-005 — Replay command

`bjsim replay --run DIR --chunk K --round R [--events]` reads `manifest.json`,
extracts the stored config TOML, recreates the Table/RNGs from seed derivation,
plays rounds 0..=R, and prints the target round's result as JSON. With `--events`,
an `EventLog` captures all game events for the target round.

**Acceptance:** Replayed round result is deterministic (matches original run).

### FR-IO-006 — Chunk-level file output

Each chunk writes its own output file: `hands/part-{chunk_idx:06}.parquet` and
`decisions/part-{chunk_idx:06}.parquet` (or `.csv`). This is Hive-compatible
partitioning for tools like polars `read_parquet("hands/")`.

**Acceptance:** `ls hands/` shows one file per chunk.

### FR-IO-007 — book_action reference column

Each decision row includes `book_action`: what `book_card` chart would choose in
the same state. Computed via `CompiledChart::lookup().resolve()` with the same
view/allowed state.

**Acceptance:** Column matches direct chart lookup for every decision.

### FR-IO-008 — Excel summary workbook

When `excel_summary = true` in `[output]`, `bj-io` produces `summary.xlsx` in the
output directory with seven sheets (§9.4): Overview, Compare, EV_by_situation (per seat),
Action_EV (explore seats only), Count_buckets, Sweep (stub for M8), Config.

**Acceptance:** Workbook opens in Excel/LibreOffice with all sheets present and correct data.

### FR-IO-009 — Overview sheet

Per-seat statistics: rounds, hands, wagered, mean net, return/initial bet, return/unit
wagered, std dev, 95% CI, outcome rates (win/loss/push/blackjack/bust/surrender/dealer BJ),
double/split frequency, insurance taken/won, book agreement rate.

**Acceptance:** Overview numbers match manifest JSON.

### FR-IO-010 — Compare sheet

Pairwise return difference (A−B) for each seat pair, with CI. "Not significant" when
CI contains zero.

**Acceptance:** Two-seat experiment shows comparison row; significance matches CI bounds.

### FR-IO-011 — EV_by_situation sheet

Grid of mean net by (start_class × dealer_up), one sheet per seat. Green–red
conditional formatting centered on 0.

**Acceptance:** Grid layout matches chart card; formatting visible in Excel.

### FR-IO-012 — Action_EV sheet

Per-(situation, action) mean net for explore seats only. Not generated for non-explore seats.

**Acceptance:** Only present when an explore seat exists; EV values are per-action.

### FR-IO-013 — Count_buckets sheet

Return by integer true-count bucket per strategy.

**Acceptance:** TC=0 bucket has the most samples; positive TC buckets show improved return.

### FR-IO-014 — Config sheet

Text dump of manifest JSON and resolved config TOML.

**Acceptance:** Both full text bodies are present and readable.

## Non-functional requirements

### NFR-IO-001 — Zero overhead when output is "none"

When `output.hands = "none"` and `output.decisions = "none"`, no `RoundCollector`
is created and the chunk loop runs the same code path as M3. The `Option` check
compiles to a branch-free path.

**Acceptance:** Performance matches M3 baseline when output is disabled.

### NFR-IO-002 — Zero overhead when excel_summary is false

All M5 accumulation (`ExcelAccumulator`, outcome counters) is gated behind
`if excel_summary { ... }`. When false, no accumulators are created and the chunk
loop runs the same code path as M4.

**Acceptance:** Performance matches M4 baseline when excel is disabled.

## Crate architecture

```
bj-core  ←  bj-strategy  ←  bj-sim  ←  bj-io  ←  bj-cli
```

- **bj-sim**: Row structs (`HandRow`, `DecisionRow`), `RoundCollector`, `OutputConfig`, `ExcelAccumulator`
- **bj-io**: Arrow schema, Parquet writer (zstd), CSV writer, Excel summary writer
- **bj-cli**: Output directory setup, chunk writer callback, Excel writing, replay command

No circular dependencies. `run_experiment()` accepts a `ChunkWriterFn` callback
so bj-sim doesn't depend on bj-io.

## Out of scope (M5)

- `basic_computed` agreement column in Overview — M6
- Sweep sheet population — M8
