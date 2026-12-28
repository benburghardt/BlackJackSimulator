
# Specification Index

What the system must do. For how to use it, see the
[user guide](../how-to-use.md).

## Domains

| Domain     | Covers                                                                            | File                  | Next ID           |
| ---------- | --------------------------------------------------------------------------------- | --------------------- | ----------------- |
| `ENGINE` | Cards, shoe, hands, round state machine, rules, settlement, events                | [engine.md](engine.md) | `FR-ENGINE-013` |
| `STRAT`  | Strategy trait, chart loading, built-in strategies, EV calculator, oracles, trained players | [strat.md](strat.md)   | `FR-STRAT-032`  |
| `RUN`    | Experiment runner, parallelism, aggregation, sweeps, CLI, Python bindings         | [run.md](run.md)       | `FR-RUN-023`    |
| `IO`     | Parquet/CSV/Excel writers, per-round data output, event log, replay, summary workbook | [io.md](io.md)         | `FR-IO-031`     |
| `VIZ`    | Phase 2 desktop visualizer: live tables, replaying runs and event logs            | [viz.md](viz.md)       | `FR-VIZ-014`     |
| `BET`    | Bettors, table limits, bankroll sessions, risk results                              | [bet.md](bet.md)       | `FR-BET-017`     |

`FR-IO-027` to `FR-IO-029` were skipped and have never had a meaning.

## Status legend

| Status      | Meaning                                            |
| ----------- | -------------------------------------------------- |
| `draft`   | agreed in principle, not implemented               |
| `active`  | implemented and verified                           |
| `partial` | implemented, with a stated gap                     |
| `removed` | no longer required; kept so the ID is never reused |

## Requirement registry

| ID                 | Summary                                                                            | Status |
| ------------------ | ---------------------------------------------------------------------------------- | ------ |
| `FR-ENGINE-001`  | Cards stored as u8 rank codes, no suits                                            | active |
| `FR-ENGINE-002`  | Shoe with Fisher-Yates shuffle, cut card, and burn                                 | active |
| `FR-ENGINE-003`  | Hand evaluation: totals, soft, pair, blackjack, bust                               | active |
| `FR-ENGINE-004`  | Round engine is a resumable state machine                                          | active |
| `FR-ENGINE-005`  | Settlement follows payout rules per outcome                                        | active |
| `FR-ENGINE-006`  | Event stream emitted to Observer trait                                             | active |
| `FR-ENGINE-007`  | All table rules configurable via Rules struct                                      | active |
| `FR-ENGINE-008`  | Stacked shoe constructor for deterministic tests                                   | active |
| `FR-ENGINE-009`    | An exhausted shoe reshuffles its discards mid-round | active |
| `FR-ENGINE-010` | A player blackjack never gets a play decision | active |
| `FR-ENGINE-011` | Even money is offered only when the rules turn it on | active |
| `FR-ENGINE-012` | A play the table does not allow stops the run with an error | active |
| `NFR-ENGINE-001` | No heap allocation per round in hot path                                           | active |
| `NFR-ENGINE-002` | Table is Clone                                                                     | active |
| `FR-STRAT-001`   | Strategy trait with decide/insurance/even_money/privileges/on_event                | active |
| `FR-STRAT-002`   | Chart TOML format with hard/soft/pairs tables and cell codes                       | active |
| `FR-STRAT-003`   | Charts compile to flat lookup; no hashing in hot path                              | active |
| `FR-STRAT-004`   | book_card.toml transcription of SPEC §6.3                                         | active |
| `FR-STRAT-005`   | DealerMimic: hit below 17, never doubles/splits/surrenders                         | active |
| `FR-STRAT-006`   | RandomStrategy: uniform over legal actions                                         | active |
| `FR-STRAT-007`   | NoisyStrategy: error_rate probability of random other action                       | active |
| `FR-STRAT-008`   | ExploreStrategy: first play on the original hand random, then follows base         | active |
| `FR-STRAT-009`   | bjsim strategy show prints chart grid                                              | active |
| `NFR-STRAT-001`  | CloneBox enables `Box<dyn Strategy>` cloning for oracle look-ahead             | active |
| `FR-STRAT-010`   | EV calculator: exact dealer outcome distribution with S17/H17, peek conditioning   | active |
| `FR-STRAT-011`   | EV calculator: player action EVs (stand, hit, double, surrender, split)            | active |
| `FR-STRAT-012`   | `basic_computed` generates a total-dependent chart cached by rules hash          | active |
| `FR-STRAT-013`   | `strategy compute` CLI serializes computed chart to TOML                         | active |
| `FR-STRAT-014`   | `strategy diff` CLI shows cell differences between two charts                    | active |
| `NFR-STRAT-002`  | Memoized by (composition, dealer/player state); chart computed once per rules hash | active |
| `FR-STRAT-015`   | oracle_hole: sees hole card, picks highest-EV action per known dealer hand          | active |
| `FR-STRAT-016`   | oracle_shoe: brute-force tree search over own decisions via table cloning           | active |
| `NFR-STRAT-003`  | Privilege wiring: populate hole_card for HOLE_CARD, pass context for SHOE_ORDER    | active |
| `FR-RUN-001`     | ExperimentConfig parsed from TOML with experiment/rules/seats/output sections      | active |
| `FR-RUN-002`     | Strategy resolver maps config strings to Strategy instances                        | active |
| `FR-RUN-003`     | Deterministic chunk seeding via SplitMix64                                         | active |
| `FR-RUN-004`     | Single-chunk driver loop producing ChunkResult                                     | active |
| `FR-RUN-005`     | Welford streaming aggregation with parallel merge                                  | active |
| `FR-RUN-006`     | Rayon parallel runner with deterministic results                                   | active |
| `FR-RUN-007`     | Manifest output with timing, config echo, per-seat stats                           | active |
| `FR-RUN-008`     | CLI `run` subcommand with experiment file + optional overrides                   | active |
| `FR-RUN-009`       | Sweep expands to one resolved config per cartesian point | active |
| `FR-RUN-010`       | Each sweep point has its own random stream; point 0 keeps the master seed | active |
| `FR-RUN-011`       | Sweep output: a directory per point, an index, one workbook | active |
| `FR-RUN-012`       | Python `bjsim.run` returns a RunResult | active |
| `FR-RUN-013`       | Python `bjsim.Env` steps one caller-driven seat through the engine | active |
| `FR-RUN-014`       | SPEC §14 experiments ship and run end to end | active |
| `NFR-RUN-001`    | ≥1M seat-rounds/sec per core throughput                                           | active |
| `NFR-RUN-002`    | Identical results regardless of thread count                                       | active |
| `FR-IO-001`      | Hands table Parquet/CSV writer with SPEC §9.1 schema                              | active |
| `FR-IO-002`      | Decisions table Parquet/CSV writer with SPEC §9.2 schema                          | active |
| `FR-IO-003`      | Output config parsing (hands/decisions/sample_every)                               | active |
| `FR-IO-004`      | sample_every gating — only write 1-of-N rounds                                    | active |
| `FR-IO-005`      | Replay command regenerates any round from seed                                     | active |
| `FR-IO-006`      | Chunk-level file output (part-NNNNNN.parquet)                                                        | active |
| `FR-IO-007`      | book_action reference column from book_card chart                                  | active |
| `FR-IO-008`      | Excel summary workbook writer with all §9.4 sheets                                | active |
| `FR-IO-009`      | Overview sheet with per-seat statistics and outcome rates                          | active |
| `FR-IO-010`      | Compare sheet with pairwise return differences and CIs                             | active |
| `FR-IO-011`      | `EV_seat<i>_<strategy>` sheet with green–red conditional formatting | active |
| `FR-IO-012`      | `ActionEV_s<i>_<strategy>` sheet for explore seats | active |
| `FR-IO-013`      | Count_buckets sheet with return by true-count bucket                               | active |
| `FR-IO-014`      | Config sheet with manifest and resolved config                                     | active |
| `FR-IO-015`        | Sweep sheet: one row per sweep point and seat | active |
| `FR-IO-016`        | Event log: the first N rounds' events as events.jsonl | active |
| `NFR-IO-001`     | Zero overhead when output is "none"                                                | active |
| `NFR-IO-002`     | Zero overhead when excel_summary is false                                          | active |
| `FR-VIZ-001`       | Visualizer plays a live table from an experiment config | active |
| `FR-VIZ-002`       | Step advances the table by one game event | active |
| `FR-VIZ-003`       | Play runs steps continuously at an adjustable speed | active |
| `FR-VIZ-004`       | Table view is drawn from the event stream alone | active |
| `FR-VIZ-005`       | View shows the Hi-Lo running count, true count and cards remaining | active |
| `FR-VIZ-006`       | Viewer steps back one event and jumps to any round | active |
| `FR-VIZ-007`       | Viewer replays a finished run or an event log | active |
| `NFR-VIZ-001`      | The simulator builds and tests without Tauri | active |
| `NFR-STRAT-004` | EV calculator and generated charts are validated against simulation | active |
| `FR-STRAT-017` | Each seat can set insurance to never, always or a probability | active |
| `FR-STRAT-018` | explore scope is the first decision or every decision | active |
| `FR-STRAT-019` | random takes insurance half the time unless told otherwise | active |
| `FR-STRAT-020` | dealer_mimic follows the table's soft-17 rule unless told otherwise | active |
| `FR-STRAT-021` | noisy and explore can configure their base strategy | active |
| `FR-STRAT-022` | A chart used under rules it does not apply to gives a warning | active |
| `FR-STRAT-023` | Loading a chart reports the rows filled in by default | active |
| `FR-STRAT-024` | Illustrious 18: play deviates from basic strategy by the Hi-Lo true count | active |
| `FR-STRAT-025` | Whole-shoe oracle plays the best game for a known card order | active |
| `FR-STRAT-026` | Perfect counter plays by the exact composition of the unseen cards | active |
| `FR-STRAT-027` | A trainer script learns a player from the perfect counter's EVs | active |
| `FR-STRAT-028` | A trained model is one plain file that says what it was trained for | active |
| `FR-STRAT-029` | A trained model file plays as a strategy | active |
| `FR-STRAT-030` | A run records the model it played, and replays only with that one | active |
| `FR-STRAT-031` | The trained player plays almost as well as the perfect counter | active |
| `NFR-RUN-003` | Simulated returns match published house edges | active |
| `FR-RUN-015` | `bjsim validate` checks an experiment without simulating | active |
| `FR-RUN-016` | `bjsim bench` reports rounds per second | active |
| `FR-RUN-017` | Python offers a Gymnasium environment for playing decisions | active |
| `FR-RUN-018` | An example Python notebook loads and explores a run's output | active |
| `FR-RUN-019` | The manifest names the git commit of the simulator | active |
| `FR-RUN-020` | Long runs show their progress in a terminal | active |
| `FR-RUN-021` | A Gymnasium agent can choose its bets | active |
| `FR-RUN-022` | A Gymnasium agent can sit out rounds | active |
| `FR-IO-017` | basic_action records what basic_computed would do | active |
| `FR-IO-018` | Overview reports agreement with basic_computed | active |
| `FR-IO-019` | Output tables record bets and sessions | active |
| `FR-IO-020` | Output supports imitating, discovering and beating basic strategy | active |
| `FR-IO-021` | Excel summary reports betting and bankroll results | active |
| `FR-IO-022` | Decisions can carry the perfect counter's EV per action | active |
| `FR-IO-023` | Hands and decisions rows carry run_id | active |
| `FR-IO-024` | A run writes only to a directory that holds no other run | active |
| `FR-IO-025` | The manifest holds every setting, and identifies the files its seats read | active |
| `FR-IO-026` | The manifest counts the rows and files of each table | active |
| `FR-IO-030` | A bets table has one row per bet, recorded before the deal | active |
| `FR-BET-001` | Each seat's bettor chooses its initial bet within the table limits | active |
| `FR-BET-002` | Flat bettor bets the same amount every round | active |
| `FR-BET-003` | Spread bettor sizes its bet by the count | active |
| `FR-BET-004` | Kelly bettor bets a fraction of the Kelly-optimal amount | active |
| `FR-BET-005` | Martingale bettor doubles its bet after a loss | active |
| `FR-BET-006` | A bankroll is played as many independent sessions | active |
| `FR-BET-007` | A double, split or insurance bet the player cannot fund is not allowed | active |
| `FR-BET-008` | Settlement scales with the hand's bet | active |
| `FR-BET-009` | Results report risk of ruin, drawdown and return per initial bet | active |
| `FR-BET-010` | Money can be shown in dollars per unit | active |
| `FR-BET-011` | The oracle can choose its own bets | active |
| `FR-BET-012` | A model predicts the next round's edge before the deal | active |
| `FR-BET-013` | A trained bettor sizes its bet from the predicted edge | active |
| `FR-BET-014` | The trained player and bettor beat the count spread within a ruin limit | active |
| `FR-BET-015` | A seat may sit out rounds where the table allows it | active |
| `FR-BET-016` | Results tell rounds sat out from rounds played | active |
| `NFR-BET-001` | Betting keeps chunks parallel, deterministic and replayable | active |
| `FR-VIZ-008` | Viewer shows the strategy chart with the current cell highlighted | active |
| `FR-VIZ-009` | Viewer shows bets and bankrolls | active |
| `FR-VIZ-010` | Viewer charts the bankroll over time | active |
| `FR-VIZ-011` | Viewer shows the insurance result | active |
| `FR-VIZ-012` | Experiments naming charts by relative path open in the viewer | active |
| `FR-VIZ-013` | Event log keeps earlier events after stepping back | active |

## Command map

| Command                                         | Purpose                               | Requirements     |
| ----------------------------------------------- | ------------------------------------- | ---------------- |
| `bjsim run <experiment.toml>`                 | Run a simulation or sweep             | `FR-RUN-008`, `FR-RUN-009`..`011`, `FR-RUN-020`, `FR-IO-016` |
| `bjsim replay --run DIR --chunk K --round R`  | Replay a specific round               | `FR-IO-005`    |
| `bjsim strategy show <id\|path>`               | Print a strategy chart                | `FR-STRAT-009` |
| `bjsim strategy compute --rules <rules.toml>` | Generate basic strategy chart         | `FR-STRAT-013` |
| `bjsim strategy diff <a> <b>`                 | Show cells that differ between charts | `FR-STRAT-014` |
| `bjsim validate <experiment.toml>`            | Check an experiment without simulating | `FR-RUN-015` |
| `bjsim bench [--strategy id]`                 | Measure rounds per second | `FR-RUN-016` |
| `bjsim.run(path, rounds=, seed=, threads=, out=, progress=)` (Python) | Run from a notebook          | `FR-RUN-012`   |
| `bjsim.Env(rules=, seats=, seed=, betting=, bankroll=)` (Python)   | Step an agent seat (`reset`/`step`)   | `FR-RUN-013`   |
| `gymnasium.make("bjsim/Blackjack-v0")` (Python, after `import bjsim.gym`) | Train an agent on playing decisions, and with `choose_bets=True` on bets | `FR-RUN-017`, `FR-RUN-021`, `FR-RUN-022` |
| `python notebooks/train_player.py -o MODEL` / `--exam MODEL` | Train a player, or test one | `FR-STRAT-027`, `FR-STRAT-031` |
| `python notebooks/train_bettor.py -o MODEL` / `--exam MODEL` / `--tuned MODEL` / `--fractions MODEL` / `--sit-out MODEL` / `--table-sizes MODEL` | Train a bettor, test it, or compare its bets | `FR-BET-012`, `FR-BET-014`, `FR-BET-016` |
| `cargo tauri dev` (in `crates/bj-viz`)        | Visualizer: play a live table, a run or an event log | `FR-VIZ-001`..`013` |
