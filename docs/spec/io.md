# I/O Specification

**Domain code:** `IO`
**Owns:** Parquet/CSV writers, Excel summary workbook, per-round data output, event log, replay command.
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

### FR-IO-001 — Hands table Parquet/CSV writer with SPEC §9.1 schema

**Status:** active

`bj-io` writes one row per player hand (split hands each get a row) matching
SPEC §9.1 schema: 36 columns, starting with `config_id` (the sweep point), including player cards, dealer cards, start class,
actions, outcome, net, and count state at round start.

**Constraints:**
- `insured` and `insurance_net` are set on the original hand (`hand_idx` 0)
  only, so `net + insurance_net` summed over a seat's rows is its round net.
- `start_class` is the seat's starting situation: every hand made by a split,
  or by a resplit, has the class of the pair it came from (`P8`), while
  `p_card1` and `p_card2` are its own cards. The result of splitting is the
  sum of `net` over the seat's rows for the round.
- `actions`, `first_action` and `book_first_action` cover play decisions only,
  never insurance or even-money answers. Declining early surrender is not a
  play either: only an early surrender that was taken is recorded.
- `first_action` and `book_first_action` use the play codes of `FR-IO-002`, or
  9 when the hand made no play decision: a blackjack, a hand ended by the
  dealer's blackjack, or a split hand that stood by itself. `actions` is then
  empty.

**Acceptance:** Parquet roundtrips through arrow reader; CSV is human-readable.

### FR-IO-002 — Decisions table Parquet/CSV writer with SPEC §9.2 schema

**Status:** active

`bj-io` writes one row per decision point matching SPEC §9.2 schema: 25 columns,
starting with `config_id` (the sweep point), including hand state, allowed actions, chosen action, book reference action,
remaining shoe composition, and final net labels.

**Constraints:**
- `action`, `book_action` and `basic_action` share one set of codes: 0 hit,
  1 stand, 2 double, 3 split, 4 surrender, 5 insurance declined, 6 insurance
  taken, 7 even money declined, 8 even money taken. Codes 5–8 occur only on
  insurance and even-money rows, which have `allowed_mask` 0.
- There `book_action` and `basic_action` are always "declined" (5 or 7):
  neither chart takes either bet. They are never 9, because a hand that made no
  play decision has no play row.
- `config_id`, `chunk_id`, `round_in_chunk`, `seat`, `hand_idx` and
  `decision_idx` identify a row. `decision_idx` counts all of a hand's
  decisions in order, so after an insurance answer the first play is 1. A
  declined early surrender has no row and takes no `decision_idx`.
- `hand_net` is the net of the one hand in the row's `hand_idx`. On a split row
  (`action` 3) that is only one of the hands the split made, so the value of
  splitting is not in it. `round_seat_net` is the seat's total for the round:
  all its hands and insurance.
- **Bias with early surrender:** under US peek, against an ace or ten, surrender
  rows are not comparable with hit, stand, double and split rows. An early
  surrender is recorded whether or not the dealer turns out to have blackjack;
  any other play is recorded only in rounds where the dealer has none, because a
  declined offer has no row. Averaging outcomes per action makes the other plays
  look better than they are, and would teach a model not to surrender hands that
  it should. Late surrender and ENHC are not affected.
- Decisions made at a table with a seat that sees the hole card or the shoe
  (`oracle_hole`, `oracle_shoe`, or a strategy based on one) are not suitable as
  training data for a realistic player, not even those of the other seats. The
  cards such a seat draws, which later decisions see in the composition and the
  count, depend on the hole card.

**Acceptance:** Parquet schema matches; `remaining_by_rank` is `FixedSizeList(UInt16, 10)`.

### FR-IO-003 — Output config parsing (hands/decisions/sample_every)

**Status:** active

`OutputConfig` in `bj-sim` parses `[output]` TOML section with `hands`, `decisions`
(format: `"parquet"`/`"csv"`/`"both"`/`"none"`), `sample_every` (default 1),
`excel_summary` (bool, default false), and `events_jsonl_rounds` (default 0,
`FR-IO-016`).

**Acceptance:** Invalid format strings produce clear errors; sample_every=0 rejected.

### FR-IO-004 — sample_every gating — only write 1-of-N rounds

**Status:** active

When `sample_every > 1`, only rounds where `round_idx % sample_every == 0` are
collected and written. All other rounds run with zero collector overhead.

**Acceptance:** sample_every=5, 100 rounds → 20 hand rows.

### FR-IO-005 — Replay command regenerates any round from seed

**Status:** active

`bjsim replay --run DIR --chunk K --round R [--events]` reads `manifest.json`,
extracts the stored config TOML (including any run overrides), recreates the
Table/RNGs from seed derivation (using the manifest's `config_id` for a sweep
point, whose `DIR` is its `point-NNN` directory),
plays rounds 0..=R, and prints the target round's result as JSON. With `--events`,
all game events of the target round are printed too, including a shuffle just
before it.

**Constraints:**
- A chunk or round outside the run is rejected, naming the last valid index.
  With a bankroll a chunk can end early (`FR-BET-006`), so its last round is
  known only after playing it.
- The manifest stores the config as written, without the defaults that filled
  the rest. If a default has changed since the run, replay can give other
  rounds than it recorded. M12 changed several, such as even money
  (`FR-ENGINE-011`) and insurance for `random` (`FR-STRAT-019`), so this
  applies to runs from before it.

**Acceptance:** A replayed round has the result the original run recorded, for
every strategy, oracles included.

**Decision:** [ADR-0007](../decisions/0007-replay-by-regeneration.md)

### FR-IO-006 — Chunk-level file output (part-NNN.parquet)

**Status:** active

Each chunk writes its own output file: `hands/part-{chunk_idx:06}.parquet` and
`decisions/part-{chunk_idx:06}.parquet` (or `.csv`). This is Hive-compatible
partitioning for tools like polars `read_parquet("hands/")`.

**Acceptance:** `ls hands/` shows one file per chunk.

### FR-IO-007 — book_action reference column from book_card chart

**Status:** active

Each decision row includes `book_action`: what `book_card` chart would choose in
the same state, computed by the same chart lookup that plays a chart seat. On insurance and even-money rows it is always "declined":
the card never takes either.

**Acceptance:** Column matches direct chart lookup for every decision.

### FR-IO-008 — Excel summary workbook writer with all §9.4 sheets

**Status:** active

When `excel_summary = true` in `[output]`, `bj-io` produces `summary.xlsx` in the
output directory with seven sheets (§9.4): Overview, Compare, EV_by_situation (per seat),
Action_EV (explore seats only), Count_buckets, Sweep (`FR-IO-015`), Config.

**Acceptance:** Workbook opens in Excel/LibreOffice with all sheets present and correct data.

### FR-IO-009 — Overview sheet with per-seat statistics and outcome rates

**Status:** active

Per-seat statistics: rounds, hands, wagered, mean net, return/initial bet, return/unit
wagered, std dev, 95% CI, outcome rates (win/loss/push/blackjack/bust/surrender/dealer BJ),
double/split frequency, insurance taken/won, book agreement rate, and net per
completed shoe with its 95% CI (`FR-STRAT-025`). Agreement
compares the first play of each hand; hands without one are left out.

**Acceptance:** Overview numbers match manifest JSON.

### FR-IO-010 — Compare sheet with pairwise return differences and CIs

**Status:** active

Pairwise return difference (A−B) for each seat pair, with CI. "Not significant" when
CI contains zero.

**Acceptance:** Two-seat experiment shows comparison row; significance matches CI bounds.

### FR-IO-011 — EV_by_situation sheet with green–red conditional formatting

**Status:** active

Grid of mean net by (start_class × dealer_up), one sheet per seat. Green–red
conditional formatting centered on 0. Each seat-round is one sample, in the
cell of the seat's two dealt cards; a split counts there with the total net of
all its hands. Insurance is left out.

**Acceptance:** Grid layout matches chart card; formatting visible in Excel.

### FR-IO-012 — Action_EV sheet for explore seats

**Status:** active

Per-(situation, action) mean net for explore seats only. Not generated for non-explore seats.
Samples are those of `FR-IO-011`, by the seat's first play decision, so split
EVs appear in the pair rows, per initial bet like every other action's. Rounds
in which the seat made no play have no sample here.

**Constraints:**
- Where early surrender is offered under US peek, its samples are taken before
  the peek, while every other action's come only from rounds in which the dealer
  had no blackjack. Against an ace or ten the two are not directly comparable.

**Depends on:** `FR-IO-011`

**Acceptance:** Only present when an explore seat exists; EV values are per-action.

### FR-IO-013 — Count_buckets sheet with return by true-count bucket

**Status:** active

Return by integer true-count bucket per strategy. Buckets run from −10 to +10;
the end buckets hold everything beyond them.

**Acceptance:** TC=0 bucket has the most samples; positive TC buckets show improved return.

### FR-IO-014 — Config sheet with manifest and resolved config

**Status:** active

Text dump of manifest JSON and resolved config TOML.

**Acceptance:** Both full text bodies are present and readable.

### FR-IO-015 — Sweep sheet: one row per sweep point and seat

**Status:** active

The `Sweep` sheet has one row per (point, seat): `config_id`, a column per
swept key holding that point's value, then strategy, rounds, return per initial
bet, return per unit wagered, std dev, 95% CI, and whether the CI excludes 0.
A plain run's workbook shows its single point. A sweep writes one workbook for
the whole sweep containing `Sweep` and `Config` (the sweep's TOML); the
per-situation sheets belong to single runs.

**Acceptance:** A 6-point sweep with one seat has 6 data rows whose swept-value
column matches the sweep values.

**Decision:** [D-009](../DECISIONS.md)

### FR-IO-016 — Event log: the first N rounds' events as events.jsonl

**Status:** active

With `events_jsonl_rounds = N` in `[output]`, or `bjsim run --events N`, a run
writes every event of its first N rounds (all of them if it has fewer) to
`events.jsonl` beside its manifest. A sweep writes one per point. Meant for
small N: a round takes a few kilobytes.

**Constraints:**
- The file can be replayed without the run that wrote it: its first line holds
  a format version, the rules, each seat's strategy and the chart it plays from
  (null without one, `FR-VIZ-008`); every other line is one event with its chunk
  and round.
- Logs written before charts were added still open.
- Version 2 can hold `BetPlaced`, and version 3, written for a run with a
  bankroll, `SessionStart`, before the first card of every chunk. A run without betting options still writes version
  1, which older viewers read.
- The first line also holds the dollar value of a unit, if there is one. A
  version 2 log without that field is from before `SessionStart`, and does not
  say whether there was a bankroll.
- Asking for events alone is enough to create the output directory.
- The simulation loop does no extra work for it.

**Acceptance:** Reading a log back gives the events the run's rounds emit, in
order. An amount can differ in its last floating-point digit.

**Depends on:** `FR-ENGINE-006`, `FR-IO-005`
**Decision:** [ADR-0007](../decisions/0007-replay-by-regeneration.md), [ADR-0015](../decisions/0015-bankrolls-from-session-start-events.md)

### FR-IO-017 — basic_action records what basic_computed would do

**Status:** active

Each decision row's `basic_action` is what `basic_computed` would choose in
that state under the run's rules.

**Acceptance:** Where the two charts differ, the columns differ.

**Depends on:** `FR-STRAT-012`

### FR-IO-018 — Overview reports agreement with basic_computed

**Status:** active

Overview shows each seat's agreement rate with `basic_computed` beside its
agreement with `book_card` (SPEC §9.4).

**Depends on:** `FR-STRAT-012`

### FR-IO-019 — Output tables record bets and sessions

**Status:** draft

From the tables alone, a reader can tell what each seat bet, which session a
round belongs to and the bankroll it was played with.

**Constraints:**
- The table formats change once, in M14, after the betting design (`BET`) is
  settled. Column names and types are pending until then.
- The same change gives a declined early surrender a row with a code of its own,
  which removes the bias described in `FR-IO-002`.

**Depends on:** `FR-BET-001`, `FR-BET-006`

### FR-IO-020 — Output supports imitating, discovering and beating basic strategy

**Status:** draft

The output is enough, without rerunning the simulator, to train a model
outside it for each of three goals:

- **Imitate** basic strategy: each state is paired with the action
  `basic_computed` takes (`FR-IO-017`).
- **Discover** basic strategy: states are paired with explored legal actions
  and their outcomes, without reading a reference action.
- **Beat** basic strategy: each state carries the running count, true count
  and remaining composition.

**Constraints:**
- The data for discovery comes from an `explore` seat with `scope = "all"`, so
  no outcome depends on a reference strategy.
- With early surrender under US peek, averaging recorded outcomes gives a wrong
  chart against an ace or ten (the bias in `FR-IO-002`). Until declined offers
  are recorded (`FR-IO-019`), discovery needs rules without early surrender.
- Training tables have no seat that sees the hole card or the shoe
  (`FR-IO-002`).

**Acceptance:** First proof: a strategy learned from outcomes alone matches
`basic_computed` on at least 95% of decisions, and every miss is a near-tie.

How this is measured:
- Decisions are counted as often as they come up when `basic_computed` plays,
  so common situations weigh more than rare ones.
- A miss is a near-tie when the EV calculator (`FR-STRAT-011`) puts the two
  actions within 0.01 units of each other, per initial bet. At that size,
  missing 5% of decisions costs at most 0.0005 units per decision.

**Depends on:** `FR-STRAT-018`, `FR-IO-017`

### FR-IO-021 — Excel summary reports betting and bankroll results

**Status:** draft

`summary.xlsx` shows the results of `FR-BET-009` per seat.

**Depends on:** `FR-IO-008`, `FR-BET-009`

### FR-IO-022 — Decisions can carry the perfect counter's EV per action

**Status:** draft

As an option, off by default, each decision row also holds the perfect
counter's EV for every legal action, as training labels. It is off by default
because it is slow (`FR-STRAT-026`).

**Depends on:** `FR-STRAT-026`

### FR-IO-023 — Hands and decisions rows carry run_id

**Status:** draft

Rows from different runs can be told apart once combined: `run_id` is the same
in a run's manifest and in all its rows.

**Notes:** Two runs of one experiment differ in `run_id`, so it is left out
when checking that results are identical (`NFR-RUN-002`).

## Non-functional requirements

### NFR-IO-001 — Zero overhead when output is "none"

**Status:** active

When `output.hands = "none"` and `output.decisions = "none"`, no `RoundCollector`
is created and the chunk loop runs the same code path as M3. The `Option` check
compiles to a branch-free path.

**Acceptance:** Performance matches M3 baseline when output is disabled.

### NFR-IO-002 — Zero overhead when excel_summary is false

**Status:** active

All M5 accumulation (`ExcelAccumulator`, outcome counters) is gated behind
`if excel_summary { ... }`. When false, no accumulators are created and the chunk
loop runs the same code path as M4.

**Acceptance:** Performance matches M4 baseline when excel is disabled.

## Crate architecture

```
bj-core  ←  bj-strategy  ←  bj-sim  ←  bj-io  ←  bj-cli
                                               ←  bj-py
```

- **bj-sim**: Row structs (`HandRow`, `DecisionRow`), `RoundCollector`, `OutputConfig`, `ExcelAccumulator`, round regeneration (`replay`), the event-log format (`event_log`, also read by `bj-viz`)
- **bj-io**: Arrow schema, Parquet writer (zstd), CSV writer, Excel summary writer
- **bj-io** `run`: output directory setup, chunk writer callback, manifests, sweep layout, Excel writing — shared by the CLI and Python
- **bj-cli**: argument parsing, printing

No circular dependencies. `run_experiment()` accepts a `ChunkWriterFn` callback
so bj-sim doesn't depend on bj-io.

## Out of scope

- Per-situation sheets (EV_by_situation, Action_EV, Count_buckets) for sweep
  points — run a single point as a plain experiment for that detail
- Training a model, or loading one back into the simulator
