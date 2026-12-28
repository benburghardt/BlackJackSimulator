# Architecture

## Shape

bjsim is a Rust workspace. `bj-core` implements a deterministic blackjack
round engine as a resumable state machine. `bj-strategy` provides the
`Strategy` trait, chart loading/compilation, and built-in strategies.
`bj-sim` provides the experiment runner with chunked parallelism and streaming
aggregation. `bj-io` provides Parquet/CSV writers for the hands, decisions and
bets tables, the Excel workbook, and the shared run-with-output path (`run`).
`bj-cli` provides the `bjsim` binary and `bj-py` the `bjsim` Python package;
both are thin layers over `bj_io::run` (and, for `Env`, `bj_sim::env`).
`bj-viz` is the Phase 2 Tauri visualizer, a thin layer over `bj_sim::replay`;
it is outside the default build ([ADR-0005](decisions/0005-tauri-visualizer-placement.md)).

```
┌──────────────────────┐  ┌────────────────────┐
│       bj-cli         │  │       bj-py        │
│  bjsim binary (clap) │  │  PyO3 + maturin    │
│  run, replay,        │  │  bjsim.run, Env    │
│  strategy show/      │  │  (python/bjsim/)   │
│  compute/diff,       │  │                    │
│  validate, bench     │  │                    │
└──────────┬───────────┘  └─────────┬──────────┘
           ├────────────────────────┘
           │
┌──────────▼───────────────────────────────────┐
│                  bj-io                       │
│                                              │
│  Arrow schemas (hands, decisions, bets)      │
│  Parquet writer (zstd)                       │
│  CSV writer                                  │
│  Excel summary writer (rust_xlsxwriter)      │
│  run (sweep points → dirs, manifests, xlsx)  │
└──────────┬───────────────────────────────────┘
           │
┌──────────▼───────────────────────────────────┐
│                  bj-sim                      │
│                                              │
│  ExperimentConfig ◄── TOML parser            │
│  sweep (TOML → one config per point)         │
│  env (AgentEnv: caller-driven seat)          │
│  betting (bettors, bankrolls, sessions)      │
│  resolve (strategy string → Box<dyn Strat>)  │
│  seed (SplitMix64 chunk derivation)          │
│  chunk (single-thread driver loop)           │
│  runner (rayon parallel dispatch + merge)    │
│  aggregator (Welford + Chan's parallel)      │
│  manifest (JSON output)                      │
│  rows (HandRow, DecisionRow, BetRow)         │
│  collector (RoundCollector)                  │
│  live, replay, event_log (one event at a     │
│    time, for the viewer and bjsim replay)    │
└──────────┬───────────────────────────────────┘
           │
┌──────────▼───────────────────────────────────┐
│               bj-strategy                    │
│                                              │
│  Strategy trait ─► ChartStrategy             │
│  CompiledChart ◄── loader (TOML)             │
│  DealerMimic, Random, Noisy, Explore         │
│  Illustrious 18, PerfectCounter (counting)   │
│  TrainedStrategy (a trained model)           │
│  OracleHole, OracleShoe                      │
│  ev (EV calculator), computed, basic_computed│
│  show (chart grid formatting)                │
│  Bettor trait ─► Flat, Spread, Kelly,        │
│                  Martingale, Trained         │
└──────────┬───────────────────────────────────┘
           │
┌──────────▼───────────────────────────────────┐
│                  bj-core                     │
│                                              │
│  Card ─► Shoe ─► Table (state machine)       │
│  Hand ─► AllowedActions ─► settle()          │
│  Rules    Observer    HiLoCounter            │
└──────────────────────────────────────────────┘
```

## Modules and boundaries

| Module | Owns | May import | Must not |
|---|---|---|---|
| `card` | `Card(u8)` newtype, rank constants, value/hi-lo | nothing | depend on game logic |
| `hand` | `Hand` struct, derived evaluators | `card` | know about rules or the shoe |
| `shoe` | Shuffle, deal, cut card, burn, remaining counts | `card` | know about hands or rules |
| `rules` | `Rules` struct, config enums, validation | `error` | know about game state |
| `action` | `Action`, `Decision`, `AllowedActions::compute()` | `hand`, `rules` | know about the shoe or table |
| `settle` | Pure settlement functions | `hand`, `rules`, `event` | mutate any state |
| `event` | `GameEvent`, `Observer` trait, `Outcome` | `card`, `action` | know about Table internals |
| `view` | `DecisionView`, `InsuranceView` | `card`, `action` | mutate anything |
| `counts` | `HiLoCounter` | `card` | know about hands or the shoe |
| `table` | The state machine: `Table`, `Step`, round flow | everything above | expose `RoundPhase` or `SeatState` |
| `error` | `BjError` | nothing | know about game types |

**Why this split:** Each module has a single responsibility with minimal
coupling. `table` is the integration point; everything below it is testable in
isolation. The `Observer` trait is passed as a parameter, not stored in
`Table`, so `Table` stays `Clone` for oracle look-ahead.

### bj-strategy modules

| Module | Owns | May import | Must not |
|---|---|---|---|
| `strategy` | `Strategy` trait, `CloneStrategy`, `Privileges`, `SeatRng` | `bj-core::{action, event, view}` | know about chart internals |
| `cell` | `CellCode` enum, parse, resolve | `bj-core::action` | know about charts or strategies |
| `chart` | `CompiledChart`, lookup, `ChartStrategy` | `cell`, `strategy`, `bj-core::{action, view}` | know about TOML or file I/O |
| `loader` | TOML parsing, compilation, `book_card()` | `cell`, `chart`, `bj-core::Rules` | know about game state |
| `dealer_mimic` | Hit-below-17 strategy | `strategy`, `bj-core::{action, view}` | know about charts |
| `random` | Uniform random strategy | `strategy`, `bj-core::action` | know about charts |
| `noisy` | Error-rate wrapper strategy | `strategy`, `random` | know about charts |
| `insurance` | A seat's insurance setting over any strategy | `strategy` | answer even money |
| `explore` | Random plays within a scope, base strategy otherwise | `strategy`, `random` | know about charts |
| `show` | Chart grid formatting | `chart` | mutate anything |
| `ev` | EV calculator: composition, dealer dist, player EVs | `cell`, `bj-core::rules` | know about charts or file I/O |
| `computed` | `compute_basic_chart()` from rules | `ev`, `chart`, `cell`, `bj-core::rules` | know about strategies or file I/O |
| `basic_computed` | `BasicComputedStrategy` wrapping `ChartStrategy` | `computed`, `chart`, `strategy` | know about file I/O |
| `counter_ev` | Exact action EVs from the unseen composition, splits included | `insurance`, `bj-core::{action, rules, view}` | share EV code with `ev` (ADR-0009) |
| `round_ev` | `RoundEv`: what the next round is worth to the perfect counter before its deal | `counter_ev`, `bj-core::rules` | know about tables |
| `trained_bettor` | `BetModel`: a bet model file's fields, checks and predictions; the `TrainedBettor` over it | `trained`, `bettor`, `bj-core::rules` | read files, know JSON, or know how hands are played |
| `bettor` | `Bettor` trait, `BetView`, `BetLimits`, the flat, spread, Kelly and Martingale bettors | nothing | know how hands are played or cards still to come |
| `illustrious` | `IllustriousStrategy`: the Illustrious 18 indices over a basic strategy chart | `chart`, `strategy`, `bj-core::{action, rules, view}` | ask for privileges, or read more of the shoe than the count |
| `oracle_hole` | `OracleHoleStrategy`: the best play against the dealer's two cards | `ev`, `insurance`, `strategy`, `bj-core::{action, rules, view}` | read the order of the shoe |
| `oracle_shoe` | `OracleShoeStrategy`: per-round search, and playing the plans below | `shoe_plan`, `money_plan`, `strategy` | know about bettors |
| `shoe_plan` | The oracle's look-ahead, and its plan for unlimited funds, over shoe position | `strategy`, `bettor`, `bj-core::Table` | follow a bankroll |
| `money_plan` | The oracle's plan for a bankroll, over position, rounds left and money (ADR-0011) | `shoe_plan` | plan for a table with other seats |
| `perfect_counter` | `PerfectCounterStrategy` | `counter_ev`, `strategy` | ask for privileges |
| `trained` | `TrainedModel`: a model file's fields, their checks and its action values; `TrainedStrategy` over a basic strategy chart | `chart`, `strategy`, `bj-core::{action, rules, view}` | read files, know JSON, or ask for privileges |

### bj-sim modules

| Module | Owns | May import | Must not |
|---|---|---|---|
| `error` | `SimError` enum | `bj-core::BjError`, `bj-strategy::loader::ChartLoadError` | know about game state |
| `config` | `ExperimentConfig`, TOML parsing, validation | `bj-core::Rules`, `bj-strategy::BetLimits`, `error` | resolve strategies, or know about the runner |
| `resolve` | Strategy and bettor resolver: string+params → `Box<dyn Strategy>`, `Box<dyn Bettor>` | `bj-strategy::*`, `config`, `error` | know about chunks or aggregation |
| `model_file` | Reads the JSON of a trained model, of plays or bets | `bj-strategy::{trained, trained_bettor}`, `error` | know about tables or play |
| `resolved` | An experiment with every default filled in, the defaults of strategy options, and the files seats read with their hashes | `config`, `resolve`, `sha256`, `error` | run anything |
| `sha256` | SHA-256 of a byte slice | nothing | know what is hashed |
| `progress` | `Progress`: rounds played so far, readable from another thread | nothing | show anything |
| `seed` | Seeds of points and chunks, a chunk's random streams, and folds | `bj-strategy::SeatRng` | know about game types |
| `aggregator` | `WelfordAccumulator`, `SeatAccumulator`, merge, CI, betting results as `Estimate`s | nothing | know about game types |
| `excel_aggregator` | `ExcelAccumulator`: per-situation, per-TC-bucket, per-action Welford accumulators | `aggregator` | know about I/O or CLI |
| `betting` | `Betting`: every seat's bettor, bankroll and session at one table | `bj-core::Table`, `bj-strategy::bettor`, `config`, `resolve`, `aggregator` | play hands |
| `chunk` | `run_chunk()` single-thread driver loop | `bj-core::Table`, `bj-strategy::Strategy`, `betting`, `seed`, `aggregator`, `collector` | know about rayon or config |
| `runner` | `run_experiment()` rayon dispatch + merge | `chunk`, `config`, `resolve`, `aggregator`, `collector` | know about I/O or CLI |
| `bench` | Times one strategy on one thread | `config`, `runner` | know about CLI |
| `manifest` | `Manifest` struct, JSON serialization, stored configs | `config`, `resolved`, `runner`, `aggregator`, `seed` | mutate anything |
| `rows` | `HandRow`, `DecisionRow`, `BetRow`, helper fns | `bj-core::action`, `bj-core::event` | know about I/O formats |
| `collector` | `RoundCollector`: accumulates rows per chunk | `rows`, `reference`, `seed`, `bj-strategy::{counter_ev, round_ev}`, `bj-core::{table, view}` | know about Parquet or file I/O |
| `reference` | `ReferenceCharts`: what `book_card` and `basic_computed` would do | `bj-strategy::chart`, `resolve` | know about rows or aggregation |
| `sweep` | Expands `[sweep]` into per-point TOML + `ExperimentConfig`; applies run overrides | `config`, `error` | run anything |
| `env` | `AgentEnv`: one caller-driven seat, others played by their strategies | `bj-core::Table`, `betting`, `resolve`, `seed`, `collector`, `rows` | know about Python |
| `balance` | What each seat had after every round of a chunk, and the line drawn of it | `live` | hold the view's state |
| `live` | `LiveTable` (a table played one event at a time) and `TableView` (what a viewer draws, rebuilt from events) | `bj-core`, `betting`, `chunk::wire_privileges`, `config`, `resolve`, `seed` | know about Tauri; read engine state for `TableView` |
| `replay` | `RunReplay` (a run's rounds regenerated in order) and `Player` (forwards, backwards and jumps over a live table, a run or a log) | `live`, `balance`, `event_log`, `manifest`, `config`, `resolve` | know about Tauri; drive `Table` itself |
| `event_log` | The `events.jsonl` format: writing, parsing, checking | `live`, `replay`, `config` | know where the file is stored |

### bj-io modules

| Module | Owns | May import | Must not |
|---|---|---|---|
| `error` | `IoError` enum | `arrow`, `parquet`, `csv`, `std::io` | know about game types |
| `schema` | Each table's columns: name, role, and how to read the value from a row | `bj-sim::rows`, `arrow` | write files |
| `parquet_writer` | `write_hands_parquet()`, `write_decisions_parquet()`, `write_bets_parquet()` | `schema`, `arrow`, `parquet` | know about config or the runner |
| `csv_writer` | `write_hands_csv()`, `write_decisions_csv()`, `write_bets_csv()` | `schema`, `csv` | know about Parquet |
| `excel_writer` | `write_summary()`: Excel workbook of a run; `write_sweep_summary()` | `bj-sim::aggregator`, `bj-sim::excel_aggregator`, `bj-sim::manifest`, `rust_xlsxwriter` | know about config or the runner |
| `tables` | Writes a point's part files and counts them; tells which are missing | writers above, `bj-sim::manifest` | read rows |
| `progress` | The progress line: when to show it and what it says | `bj-sim::progress` | know about terminals or Python |
| `run` | Check an experiment file, and run it end to end: expand, simulate each point, write rows/manifests/`sweep.json`/workbook | `bj-sim::{sweep, runner, manifest}`, writers above | parse CLI args or touch Python |

### bj-py

`src/lib.rs` converts values and releases the GIL. The public API (`run`,
`RunResult`, `Env`) and the pandas dependency live in `python/bjsim/__init__.py`.
Rules and seats cross the boundary as JSON strings so no Python↔serde bridge
crate is needed. `python/bjsim/gym.py` turns the features of `AgentEnv` into
Gymnasium observations; nothing else imports `gymnasium`.

Training is outside the package: `notebooks/train_player.py` and `train_bettor.py`
use it like any user and write model files. The models' terms are therefore
calculated in two places, the first of these and `bj-strategy::trained`, and tests
compare every decision and every bet of a run.
Changing a term means a new `feature_version` (SPEC §6.7).

### bj-viz

`src/main.rs` holds one `Player` (from `bj_sim::replay`) behind the Tauri
commands `open`, `step`, `back`, `goto` and `balance_chart`. The frontend in `ui/` (vanilla
TypeScript + Vite) renders the frame each command returns and owns only the
play timer. The strategy chart and the event list are panels in the right-hand
column, and the bankroll chart lies under the table. It is fetched when a round
has ended, not with every frame.

The webview hands over a file's name and text, never its location. That is why
relative chart paths are searched for, from the app's folder upwards, or in a
folder the user gives (`FR-VIZ-012`).

Decisions: [ADR-0001](decisions/0001-state-machine-round-engine.md), [ADR-0002](decisions/0002-split-ev-approximation.md), [ADR-0003](decisions/0003-shoe-exhaustion-reshuffles-discards.md), [ADR-0004](decisions/0004-sweep-expansion-and-seeding.md), [ADR-0005](decisions/0005-tauri-visualizer-placement.md), [ADR-0006](decisions/0006-visualizer-view-rebuilt-from-events.md), [ADR-0007](decisions/0007-replay-by-regeneration.md), [ADR-0008](decisions/0008-bankroll-as-independent-sessions.md), [ADR-0009](decisions/0009-oracle-shoe-objective-and-counter-split-ev.md), [ADR-0010](decisions/0010-limits-of-the-ev-approximation.md), [ADR-0011](decisions/0011-oracle-plans-over-exact-money.md), [ADR-0012](decisions/0012-chart-cells-from-events-and-seat-charts.md), [ADR-0013](decisions/0013-learning-from-the-decisions-table.md), [ADR-0014](decisions/0014-chunk-seeds-hash-the-master-seed.md), [ADR-0015](decisions/0015-bankrolls-from-session-start-events.md), [ADR-0016](decisions/0016-trained-player-from-counter-evs.md), [ADR-0017](decisions/0017-illegal-plays-stop-the-run.md), [ADR-0018](decisions/0018-manifest-records-settings-files-and-rows.md), [ADR-0019](decisions/0019-bets-from-a-learned-edge-and-variance.md), [ADR-0020](decisions/0020-a-session-is-the-episode-when-an-agent-bets.md), [ADR-0021](decisions/0021-small-bankrolls-use-a-larger-kelly-fraction.md), [ADR-0022](decisions/0022-sitting-out-needs-a-seat-that-always-plays.md)

## Key flows

### Round lifecycle

1. Caller checks `needs_shuffle()` and calls `shuffle_and_burn(rng, obs)` if needed
2. `begin_round_with(stakes, obs)` takes each seat's bet and funds
   (`begin_round(obs)` is one unit from unlimited funds), resets state, deals initial cards (seat-dealer-seat-dealer),
   then advances to early surrender / insurance / peek as applicable
3. Caller receives a `Step` variant and calls `apply(decision, obs)` in a loop
4. The engine handles hit/stand/double/split/surrender, advances through seats
   and hands, then plays the dealer and settles
5. `Step::RoundComplete(RoundResult)` is returned with per-seat nets

**Non-obvious:** The dealer hole card leaves the shoe when it is dealt, but it stays
among the unseen cards and out of the Hi-Lo count until it is revealed (after peek or at dealer
play). Under ENHC, the dealer's second card is not dealt until after all
players act.

Requirements: `FR-ENGINE-004`, `FR-ENGINE-005`, `FR-ENGINE-006`

### Betting and sessions

Every driver (`run_chunk`, `LiveTable`, `AgentEnv`) deals through `Betting`:

1. `shuffle_if_due` shuffles when the cut card is out or a new session starts,
   which also refills the bankrolls and tells the bettors
2. `plan_round` shows a whole-shoe oracle the table and its money, and keeps the
   bet if it chooses one. `AgentEnv` skips this: it takes no oracle. If its agent
   chooses its bets, it asks here, showing what a bettor would see (`FR-RUN-021`)
3. `begin_round` asks the bettor of every seat that has not chosen its bet, moves
   the bets into the table limits and the bankroll, and deals. A ruined seat gets
   an empty stake: no hands, no cards. One that sits out by choice gets the same, but
   with its bankroll on it, which is how everything downstream tells the two apart
4. `round_ended` settles the bankrolls and reports whether the session is over

The engine holds each seat's bet and what is left behind it during a round, so
the table copies oracles look ahead with know what a seat can afford.

**Non-obvious:** A chunk ends when `scheduled_rounds()` reaches its length, not
after a number of deals. When every seat is ruined that count jumps to the end
of the session, which keeps the number of sessions per chunk fixed
([ADR-0008](decisions/0008-bankroll-as-independent-sessions.md)).

**Non-obvious:** A round without cards never happens: `Betting` refuses a table where
nobody always plays, and lets seats sit out only while such a seat has money
([ADR-0022](decisions/0022-sitting-out-needs-a-seat-that-always-plays.md)). An agent
that chooses its bets counts as one that may sit out.

**Non-obvious:** `SeatAccumulator::net` holds rounds played. Reports go through
`table_net()` and `table_rounds()`, which add those sat out.

**Non-obvious:** Bankrolls are rounded to a tenth of a unit after each round,
the finest amount a 6:5 payout on whole units gives. Otherwise float error
could ruin a seat with exactly the minimum bet left.

**Non-obvious:** With a bankroll the session, not the round, is the sample
behind every confidence interval, because one session's rounds share their
money. Return per initial bet is a ratio of totals, with a delta-method
interval; risk of ruin is a share, with a Wilson interval.

**Non-obvious:** An agent that bets and goes broke at a shared table is done, but
the other seats are not. `AgentEnv` plays them on to the session's end when the next
one is asked for, so that its shoes stay those of a run.

Requirements: `FR-BET-001`..`FR-BET-009`, `FR-BET-011`, `FR-BET-015`, `FR-BET-016`, `NFR-BET-001`, `FR-RUN-021`, `FR-RUN-022`

### Split flow

1. `do_split()` moves the second card to a new hand; both hands have 1 card
2. `enter_play()` detects 1-card hands and deals a second card before asking
   for decisions
3. Split aces with `!hit_split_aces` get one card each and auto-stand, unless
   that card is an ace that `resplit_aces` lets them split again
4. `AllowedActions::compute()` enforces DAS, resplit limits, and ace rules

Requirements: `FR-ENGINE-007` (split rules are configurable)

### Experiment execution

1. `bj_io::run::run_experiment_file()` (called by the CLI and Python) hands the
   file text and overrides to `expand_sweep()`, which yields one point (plain
   run) or the cartesian product, each with its own TOML and `config_id`
2. For each point, sequentially: `run_experiment()` resolves strategies,
   calculates the chunk layout and builds a rayon pool; the point seed is
   derived from the run seed and `config_id`
3. Each thread resolves its own strategies, then takes chunks in order until
   none are left. For each chunk, `run_chunk()` creates a fresh Table + shoe RNG + per-seat RNGs from deterministic seed derivation,
   runs N rounds, returns `ChunkResult` with per-seat Welford accumulators
4. Results are merged via Chan's parallel Welford formula strictly in chunk
   order; a chunk that finishes early waits for the ones before it
5. `Manifest::build()` computes timing and per-seat statistics; `run` writes it
   to the point directory (`point-NNN/` for a sweep), then `sweep.json` and the
   workbook once all points finish

When output is enabled, each chunk also creates a `RoundCollector` that
captures `HandRow`, `DecisionRow` and `BetRow` data during the round loop. After the
chunk completes, a callback writes the rows to Parquet/CSV files. The callback
is built by `bj_io::run`, keeping `bj-sim` independent of I/O format details.

**Non-obvious:** Strategies are resolved per thread because `Box<dyn Strategy>`
is `Send + Clone` but not `Sync`. Each chunk's strategies are independent
clones.

**Non-obvious:** Merging order matters. Floating-point sums depend on it, so
merging in completion order would change the last digits from run to run
(`NFR-RUN-002`).

**Non-obvious:** The manifest stores the point's re-serialized TOML (overrides
applied, `[sweep]` removed), not the original file, whose comments are not kept,
and the same with every default filled in, which is what replays (`FR-IO-025`).

**Non-obvious:** A failed chunk, by an illegal play or a write error, stops the
handing out of chunks, and the error of the lowest chunk is reported. An oracle's
look-ahead cannot return an error, so it panics, and the runner turns that into
one (`FR-ENGINE-012`).

Requirements: `FR-RUN-003`, `FR-RUN-004`, `FR-RUN-006`, `FR-RUN-009`..`FR-RUN-011`

### Visualizer step

1. Opening a file builds a `Player` with an empty `TableView` and a source of
   events: a `RunReplay` for an experiment or a manifest, or a parsed log. A
   `RunReplay` holds a `LiveTable` seeded as the current chunk of the run
2. `step(n)` takes `n` events from the source. When a `LiveTable`'s queue is
   empty, it moves the engine one `Step` (shuffle if needed and begin a round,
   or ask a seat's strategy and `apply`), which queues every event that step
   emitted
3. Each event is applied to `TableView`; the view and the events go to the UI.
   The seats' charts went there once, on opening; the view only names a cell
4. Stepping back or jumping restores a checkpoint of the source and the view,
   taken every 100 rounds, and steps forward from there. A checkpoint also holds
   the 200 events before it, so the event list is whole again after the move

**Non-obvious:** An experiment opened in the viewer deals chunk 0 without end,
while the same experiment's manifest moves on to chunk 1 when the chunk is
over, as the run did.

**Non-obvious:** `TableView` never reads the engine. It reconstructs hands
from events alone (a `Split` is placed using the split decision just before
it), so the same code draws an event log. Under US peek the hole
card is face down until `HoleCardRevealed`; under ENHC the `DealerHole` deal
comes after play and is face up. The view's count follows the engine's rules
from events too: a face-down hole card leaves the shoe at once but is counted
at reveal, and a mid-round `Shuffle` (shoe refill) restarts the count from the
cards visible on the table.

**Non-obvious:** A chart is fixed for a table, like the rules, so it is given to
`TableView` when it is made. The strategy says which chart it plays
(`Strategy::chart`, which wrappers forward) and an event log's header holds it.
The cell of each play is then worked out from the cards and the allowed actions
in the `PlayerDecision` event
([ADR-0012](decisions/0012-chart-cells-from-events-and-seat-charts.md)).

**Non-obvious:** Bankrolls are not read from `Betting`. A `SessionStart` event
gives the starting amount, and the view adds up each round's nets from there
([ADR-0015](decisions/0015-bankrolls-from-session-start-events.md)). The
history behind the bankroll chart is in `Player`, not in the view or its
checkpoints, and is cut back when the position moves back.

Requirements: `FR-VIZ-001`, `FR-VIZ-002`, `FR-VIZ-004`..`FR-VIZ-013`, `FR-IO-016`

## Data model

| Type | Represents | Key invariant |
|---|---|---|
| `Card(u8)` | A rank code 0–12 | `value()` returns 1–10; no suit |
| `Hand` | A player or dealer hand | Cards are stored inline, with room for the longest hand a player can hold (20) |
| `Shoe` | The dealing container | `remaining_by_value` counts unseen cards: undealt, burned, and a face-down hole card |
| `Table` | A table with rules, shoe, seats | `RoundPhase` is private; callers see only `Step` |
| `Rules` | All configurable table rules | `validate()` rejects incompatible combinations |

### Invariants

- `remaining_by_value[v]` decrements when a card is dealt or turned face up, not on
  `burn()` or for the face-down hole card (both are unseen).
- A shoe that runs dry mid-round is refilled from the discards, never left
  empty (`FR-ENGINE-009`).
- A natural 21 after a split is not blackjack.
- Player bust always loses, even if the dealer also busts.
- `Table` is `Clone` at all times (no `Rc`, no closures stored).

## Cross-cutting concerns

| Concern | Approach | Lives in |
|---|---|---|
| Determinism | Caller-owned RNG (Xoshiro256++), passed to shuffle | `table::shuffle_and_burn` |
| Event emission | `&mut dyn Observer` passed to `begin_round`/`apply` | `event.rs` |
| Counting | `HiLoCounter` updated on each visible card deal | `counts.rs`, driven by `table.rs` |
| No-alloc hot path | Inline `SmallVec` storage for hands, views and results, reusable buffers | `hand.rs`, `view.rs`, `table.rs` |
| Validation | `Rules::validate()` at construction time | `rules.rs` |

## Known debt

| Item | Why it exists | Revisit when |
|---|---|---|
| `shoe::fill()` has a double-clear pattern | The first fill adds one card of each rank per deck and the second replaces it with all four | Next refactor of shoe internals |
