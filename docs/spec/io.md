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

`bj-io` writes one row per player hand (split hands each get a row) with the
columns of SPEC §9.1, where each is explained.

**Constraints:**
- `insured` and `insurance_net` are set on the original hand (`hand_idx` 0)
  only, so `net + insurance_net` summed over a seat's rows is its round net.
- `start_class` is the seat's starting situation: every hand made by a split,
  or by a resplit, has the class of the pair it came from (`P8`), while
  `p_card1` and `p_card2` are its own cards. The result of splitting is the
  sum of `net` over the seat's rows for the round.
- `actions`, `first_action` and `book_first_action` cover play decisions only,
  never insurance or even-money answers. Declining early surrender is not a
  play either; it has a row in the decisions table.
- `first_action` and `book_first_action` are 9 when the hand made no play
  decision: a blackjack, a hand ended by the dealer's blackjack, or a split hand
  that stood by itself. `actions` is then empty.
- `table_sees_hidden` marks rows from a table with a seat that sees the hole card
  or the shoe, as in the decisions table (`FR-IO-002`). An `oracle_shoe` that
  chooses its bets (`FR-BET-011`) sets `initial_bet` by the cards to come, so not
  even the feature columns of such rows may be learned from.

**Acceptance:** The Parquet and CSV files of a run hold the same values, and the
columns, their order and their roles are those of SPEC §9.1.

### FR-IO-002 — Decisions table Parquet/CSV writer with SPEC §9.2 schema

**Status:** active

`bj-io` writes one row per decision point with the columns of SPEC §9.2, where
each is explained.

**Constraints:**
- `action`, `book_action` and `basic_action` share one set of codes, listed in
  SPEC §9.2, and `allowed_mask` has a bit for each.
- On insurance and even-money rows `book_action` and `basic_action` are always
  "declined" (5 or 7): neither chart takes either bet. They are never 9, because
  a hand that made no play decision has no play row.
- `run_id`, `config_id`, `chunk_id`, `round_in_chunk`, `seat` and
  `decision_idx` identify a row.
- Decisions made at a table with a seat that sees the hole card or the shoe
  (`oracle_hole`, `oracle_shoe`, or a strategy based on one) are not suitable as
  training data for a realistic player, not even those of the other seats. The
  cards such a seat draws, which later decisions see in the composition and the
  count, depend on the hole card. `table_sees_hidden` marks them.

**Acceptance:** The Parquet and CSV files of a run hold the same values, and the
columns, their order and their roles are those of SPEC §9.2.

**Decision:** [ADR-0013](../decisions/0013-learning-from-the-decisions-table.md)

### FR-IO-003 — Output config parsing (hands/decisions/sample_every)

**Status:** active

`OutputConfig` in `bj-sim` parses `[output]` TOML section with `hands`, `decisions`,
and `bets` (`FR-IO-030`; format: `"parquet"`/`"csv"`/`"both"`/`"none"`),
`round_ev` (bool, default false, `FR-IO-030`), `sample_every` (default 1),
`excel_summary` (bool, default false), `events_jsonl_rounds` (default 0,
`FR-IO-016`), and `counter_ev` (bool, default false, `FR-IO-022`).

**Acceptance:** Invalid format strings produce clear errors; sample_every=0 rejected.

### FR-IO-004 — sample_every gating — only write 1-of-N rounds

**Status:** active

When `sample_every > 1`, only rounds where `round_idx % sample_every == 0` are
collected and written. All other rounds run with zero collector overhead.

**Acceptance:** sample_every=5, 100 rounds → 20 hand rows.

### FR-IO-005 — Replay command regenerates any round from seed

**Status:** active

`bjsim replay --run DIR --chunk K --round R [--events]` reads `manifest.json`,
takes the resolved config (`FR-IO-025`, including any run overrides), recreates the
Table/RNGs from seed derivation (using the manifest's `config_id` for a sweep
point, whose `DIR` is its `point-NNN` directory),
plays rounds 0..=R, and prints the target round's result as JSON. With `--events`,
all game events of the target round are printed too, including a shuffle just
before it.

**Constraints:**
- A chunk or round outside the run is rejected, naming the last valid index.
  With a bankroll a chunk can end early (`FR-BET-006`), so its last round is
  known only after playing it.
- An older manifest holds the config only as written, and replays with today's
  defaults. If one has changed since the run, replay can give other rounds than
  it recorded. M12 changed several, such as even money (`FR-ENGINE-011`) and
  insurance for `random` (`FR-STRAT-019`).
- A folder without a manifest is reported as such: its run may not have finished.
- The manifest says how chunk seeds were derived. A run from before that changed
  (ADR-0014) is refused with a message, since replay would deal other cards. Its
  `events.jsonl` still opens in the viewer.

**Acceptance:** A replayed round has the result the original run recorded, for
every strategy, oracles included.

**Decision:** [ADR-0007](../decisions/0007-replay-by-regeneration.md)

### FR-IO-006 — Chunk-level file output (part-NNNNNN.parquet)

**Status:** active

Each chunk writes its own file per table and format:
`part-{chunk_idx:06}.parquet` in `hands/`, `decisions/` and `bets/`, or `.csv`
files in `hands_csv/`, `decisions_csv/` and `bets_csv/`.

**Constraints:**
- A directory holds files of one format, so `pandas.read_parquet("hands/")`
  works when both formats are written.
- A sweep's points each have their own directories. In Python,
  `RunResult.hands_files`, `decisions_files` and `bets_files` list the files of all points.

**Acceptance:** With both formats on, each table's two directories have one file
per chunk and each reads as one dataset.

### FR-IO-007 — book_action reference column from book_card chart

**Status:** active

Each decision row includes `book_action`: what `book_card` chart would choose in
the same state, computed by the same chart lookup that plays a chart seat. On insurance and even-money rows it is always "declined":
the card never takes either.

**Acceptance:** Column matches direct chart lookup for every decision.

### FR-IO-008 — Excel summary workbook writer with all §9.4 sheets

**Status:** active

When `excel_summary = true` in `[output]`, `bj-io` produces `summary.xlsx` in the
output directory with the sheets of §9.4: Overview, Betting (`FR-IO-021`),
Compare, `EV_seat<i>_<strategy>` (one per seat), `ActionEV_s<i>_<strategy>`
(explore seats only),
Count_buckets, Sweep (`FR-IO-015`), Config.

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

Pairwise difference in return per initial bet (A−B) for each seat pair, with a
95% CI. "Not significant" when the CI contains zero.

**Constraints:**
- Seats at one table win and lose against the same dealer, so the CI takes in
  how their results move together. It also counts the spread of their bets.
- With a bankroll the samples are sessions instead of rounds, as in
  `FR-BET-009`.

**Acceptance:** With equal bets the CI is that of the paired differences;
significance matches the CI bounds.

### FR-IO-011 — `EV_seat<i>_<strategy>` sheet with green–red conditional formatting

**Status:** active

Grid of mean net per initial bet by (start_class × dealer_up), one sheet per seat. Green–red
conditional formatting centered on 0. Each seat-round is one sample, in the
cell of the seat's two dealt cards; a split counts there with the total net of
all its hands. Insurance is left out. A second grid beside the first, in the
same layout, holds the number of samples in each cell.

**Acceptance:** Grid layout matches chart card; formatting visible in Excel;
means and sample counts match the `hands` rows.

### FR-IO-012 — `ActionEV_s<i>_<strategy>` sheet for explore seats

**Status:** active

Per-(situation, action) mean net per initial bet for explore seats only, with
its 95% CI and number of samples, the best action, and whether the plays of
`book_card`, `basic_computed` and the seat's own base chart match it. Not
generated for non-explore seats. Samples are those of `FR-IO-011`, by the seat's
first play decision, so split EVs appear in the pair rows. Rounds in which the
seat made no play count only where it declined early surrender.

**Constraints:**
- Early surrender is chosen before the peek, while the other actions are only
  played when the dealer has no blackjack. Where early surrender was offered,
  the other actions' EVs therefore include their share of the rounds a dealer
  blackjack ended, so all are over the same rounds. "Decline Surrender" is the
  mean result of declining, whatever was played next. The CIs take in the
  uncertainty of that share.
- A best action is only called clear when every legal action has at least 100
  samples and the CI of the best lies above all others. Otherwise it is marked
  as unclear, with the reason. A chart's play matches only a clear best action,
  and fails to match once some action's CI lies above its own.
- The base chart's column is empty when the base strategy has no chart.
- A first play is worth what the plays after it make of it. When the seat's scope
  is `all`, or its base does not go on like basic strategy, nothing is ranked or
  matched, and the sheet gives the reason. Bases that pass are `book_card`,
  `basic_computed`, `illustrious_18`, `perfect_counter`, and chart files that hit
  and stand on the same totals as `basic_computed`.
- The actions of a cell can be compared because an explore seat picks its first
  play at random. The sheet says so.

**Depends on:** `FR-IO-011`

**Acceptance:** Only present when an explore seat exists. EVs under early
surrender equal those under late surrender adjusted for the chance of a dealer
blackjack. EVs, CIs and sample counts match the `hands` rows.

### FR-IO-013 — Count_buckets sheet with return by true-count bucket

**Status:** active

Return per initial bet and mean initial bet by integer true-count bucket, per
strategy. Buckets run from −10 to +10;
the end buckets hold everything beyond them.

**Acceptance:** TC=0 bucket has the most samples; positive TC buckets show improved return.

### FR-IO-014 — Config sheet with manifest and resolved config

**Status:** active

Text dump of the manifest JSON, the config TOML as run, and the resolved config
TOML (`FR-IO-025`).

**Acceptance:** All full text bodies are present and readable.

### FR-IO-015 — Sweep sheet: one row per sweep point and seat

**Status:** active

The `Sweep` sheet has one row per (point, seat): `config_id`, a column per
swept key holding that point's value, then strategy, rounds, return per initial
bet, return per unit wagered, std dev, 95% CI of the return per initial bet,
whether it excludes 0, mean initial bet, SCORE, risk of ruin and mean drawdown.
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

**Status:** active

From the tables alone, a reader can tell what each seat bet, which session a
round belongs to and the bankroll it was played with.

**Constraints:**
- A declined early surrender has a row with a code of its own. Every action
  offered then appears in all rounds in which it was offered, whether or not the
  dealer turned out to have blackjack, and averages per action are comparable.
- Without a bankroll the session and bankroll columns are null.

**Acceptance:**
- Within a session, `bankroll_start` plus the round's net is the next round's
  `bankroll_start`, and every session starts with the configured bankroll.
- Dealer blackjacks are as frequent after a declined offer as after a taken one.

**Depends on:** `FR-BET-001`, `FR-BET-006`

### FR-IO-020 — Output supports imitating, discovering and beating basic strategy

**Status:** active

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
- Training tables have no seat that sees the hole card or the shoe
  (`FR-IO-002`).
- No feature column says anything about the hole card or the cards to come
  beyond the composition of the unseen cards.
- `out_return` is the net that followed from a decision, per initial bet. For a
  split it covers every hand the split made.
- `action_prob` is the chance the seat's strategy had of choosing the action it
  took. Recording it draws no random numbers.
- `fold` splits a run into fold 0 for validation and 1–9 for training. Rounds of
  one shoe, or of one session with a bankroll, share a fold, so no cards are on
  both sides.
- Runs with different master seeds share no rounds (`FR-RUN-003`), so they can be
  combined, or one can validate another, and their folds hold together too.
- **Runs that are combined must have different seeds.** Two runs with one seed
  deal the same cards. With a bankroll these can be in different folds, because
  sessions end at different shoes, and then validation data repeats training data.

**Acceptance:** First proof: a strategy learned from outcomes alone matches
`basic_computed` on at least 95% of decisions, and every miss is a near-tie.

How this is measured:
- Decisions are counted as often as they come up when `basic_computed` plays,
  so common situations weigh more than rare ones.
- A miss is a near-tie when the EV calculator (`FR-STRAT-011`) puts the two
  actions within 0.01 units of each other, per initial bet. At that size,
  missing 5% of decisions costs at most 0.0005 units per decision.

**Notes:** Two earlier runs of 200M rounds matched 99.6% and 99.8%, but the second
missed one decision by more than 0.01 units: splitting sixes made by an earlier
split, against a two. The method then changed to value a split the same before and after an earlier
one. A pilot of 400M rounds, with the calculator's EV gaps, gave the size.

Met on 2026-12-27 by `notebooks/discover_basic_strategy.py --full`, run
once on new seeds with its size and seeds fixed beforehand: from 2 billion random rounds it
matched 99.94% of the decisions of 10M rounds, insurance included. The one state
missed was soft 15 against a four, hitting instead of doubling, which costs 0.004
units. Hit, stand, double and surrender are valued per total and up-card and splits
per pair and up-card, whatever else is legal, as in a chart. Fewer rounds match
nearly as many decisions but can miss a rare one by more. An independent reviewer's
run of 300M rounds on other new seeds (424242000, exam 777000111) matched 99.85%,
with every miss at 0.005 units or less.

**Depends on:** `FR-STRAT-018`, `FR-IO-017`, `FR-IO-019`
**Decision:** [ADR-0013](../decisions/0013-learning-from-the-decisions-table.md)

### FR-IO-021 — Excel summary reports betting and bankroll results

**Status:** active

`summary.xlsx` has a `Betting` sheet with the results of `FR-BET-009` per seat:
mean initial bet, return per initial bet, N0 and SCORE, and with a bankroll the
number and mean length of the sessions, risk of ruin and mean drawdown. Each
result has its 95% CI. Results that do not apply are empty cells.

**Constraints:**
- With `dollars_per_unit` set, the mean net, mean bet and mean drawdown are also
  shown in dollars (`FR-BET-010`).
- `Sweep` has the main ones for each point (`FR-IO-015`).

**Acceptance:** The sheet's numbers match the manifest.

**Depends on:** `FR-IO-008`, `FR-BET-009`

### FR-IO-022 — Decisions can carry the perfect counter's EV per action

**Status:** active

With `counter_ev = true` in `[output]`, each decision row also holds the perfect
counter's EV for every legal action, as training labels. It is off by default
because it is slow (`FR-STRAT-026`).

**Constraints:**
- The columns are always there, and null when the option is off.
- At an early surrender offer, `ev_decline` is the EV of the best play that
  follows.
- The option needs the decisions table: without it, loading fails.

**Acceptance:** Exactly the legal actions have a value, and a `perfect_counter`
seat always takes the action with the highest.

**Depends on:** `FR-STRAT-026`

### FR-IO-023 — Hands and decisions rows carry run_id

**Status:** active

Rows from different runs can be told apart once combined: `run_id` is the same
in a run's manifest and in all its rows. The points of a sweep share it and
differ in `config_id`.

**Acceptance:** Two runs of one file have different ids, each found in its
manifests, its `sweep.json` and every row.

**Notes:** Two runs of one experiment differ in `run_id`, so it is left out
when checking that results are identical (`NFR-RUN-002`).

### FR-IO-030 — A bets table has one row per bet, recorded before the deal

**Status:** active

With `bets` set in `[output]`, a run writes one row for each seat and round with
what the seat knew when it bet: the unseen cards by value, the counts, its
bankroll and the table limits, and then the bet and the round's result. SPEC §9.5
lists the columns.

**Constraints:**
- Rounds without a decision, such as a dealer blackjack, have a row too. The
  decisions table lacks them, so edges measured from it are biased.
- A ruined seat places no bets, so it has no rows for the rest of its session. Its
  last row shows the ruin: `bankroll_start` plus `net` is less than `min_bet`.
- A seat that sits out by choice (`FR-BET-015`) has a row with a bet and a net of 0.
- Columns have roles, and rows carry the same keys and `fold` as the other tables
  (`FR-IO-020`), so they can be joined.
- `round_ev = true` adds the exact value of the round about to be dealt, for
  training `FR-BET-012`: what the perfect counter expects to win per initial bet,
  insurance included, if it can pay for every double and split. It is off by
  default because it is slow, about half a second of one core per row, so it goes
  with a high `sample_every`. It needs `bets`, a dealer who checks for blackjack,
  and no early surrender.

**Acceptance:** Every row agrees with the rows of the other tables for its round,
bets and results of all rows add up to the run's, and `round_ev` agrees with the
perfect counter's results.

**Depends on:** `FR-IO-019`

## Non-functional requirements

### NFR-IO-001 — Zero overhead when output is "none"

**Status:** active

When `hands`, `decisions` and `bets` in `[output]` are all `"none"`, no `RoundCollector`
is created and the chunk loop runs the same code path as M3. The `Option` check
compiles to a branch-free path.

**Acceptance:** Performance matches M3 baseline when output is disabled.

### NFR-IO-002 — Zero overhead when excel_summary is false

**Status:** active

All M5 accumulation (`ExcelAccumulator`, outcome counters) is gated behind
`if excel_summary { ... }`. When false, no accumulators are created and the chunk
loop runs the same code path as M4.

**Acceptance:** Performance matches M4 baseline when excel is disabled.

### FR-IO-024 — A run writes only to a directory that holds no other run

**Status:** active

A run refuses to start when its output directory already holds a manifest, a sweep
index, a workbook, an event log or row files, of a finished run or an interrupted
one. The error names the directory and says to choose another or to empty it.
Nothing has been simulated or written by then, and no option overrides it.

**Constraints:**
- Files a run would not write, and empty directories, do not count.
- Existing files are never deleted or overwritten.
- `RunResult` lists the row files of its own run: it raises an error if the
  directory was emptied and used for another since.

**Acceptance:** A plain run or a sweep, after either kind in the same directory,
fails and leaves every file as it was. The CLI and Python give the same error.

**Notes:** Rows of an earlier run with more chunks would otherwise stay beside the
new ones and be read as part of them.

**Related:** `FR-IO-006`, `FR-IO-023`

### FR-IO-025 — The manifest holds every setting, and identifies the files its seats read

**Status:** active

Beside the config as run, `manifest.json` has `resolved_config`: the same
experiment with every default filled in, down to the options of wrapped
strategies and of bettors. Replay and the viewer play from it, so a default that
changes later does not change an old run. `strategy_files` lists each file a
seat's strategy or bettor reads, with its size and SHA-256.

**Constraints:**
- Replay and the viewer refuse a file whose contents differ from the recorded
  ones, comments and line ends included, and name it.
- Manifests without these fields open as before: with today's defaults, and
  without a check of the files.
- `random` with an `insurance` option may not have `p_insurance`, so that default
  is not recorded there, although it still decides on even money.
- The built-in charts are part of the simulator and are identified by its commit
  (`FR-RUN-019`), not here.

**Acceptance:** Every option of every strategy that has a default is in
`resolved_config`, and an experiment read back from it plays the same rounds.

**Decision:** [ADR-0018](../decisions/0018-manifest-records-settings-files-and-rows.md)

### FR-IO-026 — The manifest counts the rows and files of each table

**Status:** active

`tables` in the manifest has, for `hands`, `decisions` and `bets` when written, the rows
and, for each format, the number of part files and their size in bytes.

**Constraints:**
- `RunResult` raises an error when files of the table it is asked for are missing
  or of another size, or when there are more than the run wrote. It checks the format whose files it lists.
- `bjsim replay` warns and goes on, since it does not read the tables.
- Sizes are compared, not contents. Manifests without `tables` are not checked.
- Rows per part file are not listed; a Parquet file holds its own count.

**Acceptance:** The counts match the rows read back from the files. Deleting or
cutting short a part file is reported, with the folder and what is missing.

**Decision:** [ADR-0018](../decisions/0018-manifest-records-settings-files-and-rows.md)

**Related:** `FR-IO-006`, `FR-RUN-012`

## Crate architecture

```
bj-core  ←  bj-strategy  ←  bj-sim  ←  bj-io  ←  bj-cli
                                               ←  bj-py
```

- **bj-sim**: Row structs (`HandRow`, `DecisionRow`, `BetRow`), `RoundCollector`, `OutputConfig`, `ExcelAccumulator`, round regeneration (`replay`), the event-log format (`event_log`, also read by `bj-viz`)
- **bj-io**: The tables' columns with their roles, Parquet writer (zstd), CSV writer, Excel summary writer
- **bj-io** `run`: output directory setup, chunk writer callback, manifests, sweep layout, Excel writing — shared by the CLI and Python
- **bj-cli**: argument parsing, printing

No circular dependencies. `run_experiment()` accepts a `ChunkWriterFn` callback
so bj-sim doesn't depend on bj-io.

## Out of scope

- Per-situation sheets (`EV_seat<i>_<strategy>`, `ActionEV_s<i>_<strategy>`,
  Count_buckets) for sweep
  points — run a single point as a plain experiment for that detail
- Training a model, or loading one back into the simulator: domain `STRAT`, see
  [strat.md](strat.md)
