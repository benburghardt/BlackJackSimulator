# Run Specification

**Domain code:** `RUN`
**Owns:** Experiment runner, chunking, parallelism, streaming aggregation, sweeps, CLI, Python bindings.
**Related:** [SPEC.md](../../SPEC.md) §8–11

## Context

The runner orchestrates simulations: it reads experiment configs, splits work
into deterministic chunks, runs them in parallel via rayon, streams aggregates,
and writes output. The CLI and Python bindings are thin interfaces over this
machinery.

## Functional requirements

### FR-RUN-001 — ExperimentConfig parsed from TOML with experiment/rules/seats/output sections

**Status:** active

`ExperimentConfig` is parsed from a TOML file with `[experiment]`, `[rules]`,
`[[seats]]`, and `[output]` sections. Missing rules fields default from
`Rules::default()`. Seat count is derived from the `[[seats]]` array length.
Seat params may be given flat beside `strategy` or as the SPEC §8.1 inline
table `params = { ... }`. A file with a `[sweep]` section is expanded first
(`FR-RUN-009`); parsing it directly is an error.

**Constraints:**
- An unknown section, or an unknown key in `[experiment]`, `[rules]`,
  `[output]`, `[betting]` or `[bankroll]`, is rejected by name: ignoring it
  would run another experiment than the one written down. Seat options follow `FR-RUN-002`.
- `seats` in `[rules]` can be left out, and otherwise must equal the number of
  `[[seats]]` entries (SPEC §4).

**Acceptance:** Valid TOML parses; invalid configs produce clear errors.

### FR-RUN-002 — Strategy resolver maps config strings to Strategy instances

**Status:** active

`resolve_strategy()` maps a seat config's strategy string + params to a
`Box<dyn Strategy>`:

- `"book_card"` → `ChartStrategy` from `book_card()`
- `"basic_computed"` → `ChartStrategy` from the chart computed for the rules
- Path ending `.toml` → `ChartStrategy` from `load_chart_file()`
- Path ending `.json` → `TrainedStrategy` from a model file (`FR-STRAT-029`)
- `"dealer_mimic"` → `DealerMimic` (reads `hit_soft_17` from params)
- `"random"` → `RandomStrategy` (reads `p_insurance` from params)
- `"noisy"` → `NoisyStrategy` (requires `base`; reads `error_rate`)
- `"explore"` → `ExploreStrategy` (requires `base`; reads `scope`)
- `"illustrious_18"` → `IllustriousStrategy` over the computed chart
- `"perfect_counter"` → `PerfectCounterStrategy`
- `"oracle_hole"` → `OracleHoleStrategy` (reads `mode`)
- `"oracle_shoe"` → `OracleShoeStrategy` (reads `objective`, `round_cost` and `choose_bets`)

Any seat can also give `insurance` (`FR-STRAT-017`), beside its strategy's own
params and not inside `base_params`. The agent seat of `FR-RUN-013` cannot.

`noisy` and `explore` pass the table `base_params` to their base strategy
(`FR-STRAT-021`): `{ base = "random", base_params = { p_insurance = 0.2 } }`.

An option that the strategy does not read is rejected by name, in `base_params`
too. The message says where a misplaced option belongs, or lists the options
the strategy takes.

**Acceptance:** All built-in names resolve; an unknown name gives an
error that lists the known ones; `.toml` path resolves, and a missing file is named.

### FR-RUN-003 — Deterministic chunk seeding via SplitMix64

**Status:** active

Each chunk's seed is hashed from the master seed and the chunk index. From it
come a random stream for the shoe and one per seat for its strategy.

**Constraints:**
- Runs with different master seeds, however close, share no chunks, so their
  results can be combined.

**Acceptance:** Known test vectors match; same seed → same output; many runs
with adjacent seeds have no stream in common.

**Decision:** [ADR-0014](../decisions/0014-chunk-seeds-hash-the-master-seed.md)

### FR-RUN-004 — Single-chunk driver loop producing ChunkResult

**Status:** active

`run_chunk()` creates a fresh `Table`, shuffles, runs N rounds, drives the
state machine with strategy decisions, and accumulates per-seat results into
`SeatAccumulator`s.

**Acceptance:** 1000 rounds produce correct structure and counts.

### FR-RUN-005 — Welford streaming aggregation with parallel merge

**Status:** active

`WelfordAccumulator` tracks count/mean/M2 with `push(x)` and `merge(other)`
(Chan's parallel algorithm). `SeatAccumulator` wraps one Welford for net, plus
round/hand/wagered totals.

**Acceptance:** Merge of two halves equals single-pass result.

### FR-RUN-006 — Rayon parallel runner with deterministic results

**Status:** active

A run is split into chunks that threads take in order until none are left.
Their results are merged strictly in chunk order, whichever thread finishes
first, so the totals agree to the last digit (`NFR-RUN-002`).

**Acceptance:** Determinism test passes (1 thread vs 4 threads identical).

### FR-RUN-007 — Manifest output with timing, config echo, per-seat stats

**Status:** active

`Manifest` JSON includes: experiment name, seed, rounds, chunk_size, threads
used, start/end time (ISO 8601), wall_clock_secs, throughput
(seat-rounds/sec), `run_id` (`FR-IO-023`), git commit (`FR-RUN-019`), per-seat
summary (strategy_id, params, mean_net, std_dev,
ci_95_lower, ci_95_upper, total_rounds, total_hands, and the completed shoes
with the mean and 95% CI of a shoe's net, `FR-STRAT-025`, and the betting
results of `FR-BET-009`), software version, every setting (`FR-IO-025`) and the
rows written (`FR-IO-026`).

**Acceptance:** Manifest serializes to valid JSON with all fields.

### FR-RUN-008 — CLI `run` subcommand with experiment file + optional overrides

**Status:** active

`bjsim run <experiment.toml> [--rounds N] [--seed S] [--threads T] [--out DIR]
[--events N] [--no-progress]` runs the experiment (every point, for a sweep) and prints the manifest — or,
for a sweep, the sweep index (`FR-RUN-011`) — to stdout and a per-seat summary
to stderr. Overrides apply to every sweep point and are written into each
point's stored config, so `replay` sees them. When `--out` is given but the file
asks for no output, a note says that nothing was written.

**Acceptance:** CLI runs and produces expected output.

### FR-RUN-009 — Sweep expands to one resolved config per cartesian point

**Status:** active

A `[sweep]` table maps keys to non-empty arrays of values. Each key is
`rules.<field>`, `betting.<field>`, `bankroll.<field>` or
`seats[<i>].params.<name>`; anything else (including
`rules.seats`, an out-of-range seat, or an unknown rules field) is rejected
before any simulation. The run covers the full cartesian product. Keys are
enumerated in lexicographic order with the last key varying fastest, and a
point's `config_id` is its position in that order.

**Constraints:**
- Each point is a complete config in its own right: if any point is invalid
  (e.g. `decks = 9`), the error names the point and its values. So does an error
  that stops a point while it plays.
- A seat param the seat's strategy does not read is an error (`FR-RUN-002`).
- At most 100,000 points.

**Acceptance:**
- `decks = [1, 2]` × `dealer_hits_soft_17 = [false, true, false]` gives 6
  points in the documented order.
- Seat params are swept whichever param form the seat uses.

**Decision:** [ADR-0004](../decisions/0004-sweep-expansion-and-seeding.md)

### FR-RUN-010 — Each sweep point has its own random stream; point 0 keeps the master seed

**Status:** active

A point's streams derive from the master seed and its `config_id`. Point 0
uses the master seed unchanged, so a run without a sweep, which is always
point 0, equals point 0 of a sweep.

**Acceptance:**
- A plain run equals point 0 of a sweep whose point 0 has the same config.
- Two points with identical configs produce different results.
- `replay` of any point reproduces its recorded rows.

**Decision:** [ADR-0004](../decisions/0004-sweep-expansion-and-seeding.md)

### FR-RUN-011 — Sweep output: a directory per point, an index, one workbook

**Status:** active

A sweep writes each point's `manifest.json` and rows to
`<run dir>/point-NNN/`, a `sweep.json` index at the top (per point: params,
directory, per-seat results) with the run's `run_id`, and, with `excel_summary`, one `summary.xlsx`
for the whole sweep (`FR-IO-015`). Every row of its tables carries its `config_id`, and
each point's manifest records `config_id` and the swept values. A run without
a sweep keeps the single-directory layout.

**Acceptance:** A 2×2 sweep produces `point-000`…`point-003`, each with a
manifest and rows, plus `sweep.json` and `summary.xlsx`.

### FR-RUN-012 — Python `bjsim.run` returns a RunResult

**Status:** active

`bjsim.run(path, rounds=, seed=, threads=, out=, progress=)` runs an experiment
file, with or without a sweep, with the same overrides as the CLI. The result exposes
`summary` (a pandas DataFrame, one row per point × seat, with a column per
swept key), `run_id`, `hands_path`/`decisions_path`/`bets_path`,
`hands_files`/`decisions_files`/`bets_files` (`FR-IO-006`), `output_dir`, `summary_path`,
`manifest` and `points`. The GIL is released while simulating.
`bjsim.columns(table, role=)` lists the columns of a table (`FR-IO-020`).

**Acceptance:** Summary row counts and swept-value columns match the
experiment; paths exist when rows were written and are `None` otherwise.

### FR-RUN-013 — Python `bjsim.Env` steps one caller-driven seat through the engine

**Status:** active

`bjsim.Env(rules=, seats=, seed=, betting=, bankroll=)` seats exactly one `"agent"` among
ordinary strategies. `reset()` deals until the agent has a decision and
returns its observation (the kind of decision, cards, total, soft/pair flags, dealer up-card, legal
actions, counts, shoe composition). `step(action)` takes a letter or code and
returns `(obs, reward, done, info)`; `reward` is the agent's round net, given
when `done`. It runs on the same state machine as the simulator (`FR-ENGINE-004`).

**Constraints:**
- The agent declines insurance and even money; only play decisions are exposed.
- An early surrender offer is asked before the hand's first play, and marked by
  its kind. Any play but surrender declines it.
- Rounds that end before the agent acts are counted in `skipped_rounds` /
  `skipped_net`, not returned as episodes.
- A strategy that sees the hole card or the shoe, on its own or as the base of
  another, cannot share a table with the agent: how many cards it draws would
  tell the agent about the hole card.
- Same seed, same actions → same trajectory.
- `betting` and `bankroll` are the tables of `bet.md`. Rounds the agent sits
  out, ruined, are played without it and not counted as skipped. A `reset()`
  in mid-round returns that round's bets.

**Acceptance:** Illegal actions and malformed configs raise `ValueError`;
episodes always terminate.

### FR-RUN-014 — SPEC §14 experiments ship and run end to end

**Status:** active

`experiments/` holds the seven first experiments of SPEC §14. Value of
information (§14.5) is four files in `experiments/value_of_information/`,
because seat strategies are not sweepable. `experiments/betting/` compares the
bettors of `bet.md`: three files for the count spread, one per playing strategy,
one for half Kelly, one for Martingale, one for the oracle that chooses its
bets (`FR-BET-011`), two for the trained bettor (`FR-BET-013`), one of them with a
small bankroll, and one for sitting out (`FR-BET-015`).
`experiments/trained_player.toml` sets the trained player against basic strategy
(`FR-STRAT-029`).

**Acceptance:** Every file under `experiments/` runs to completion with
reduced rounds.

### FR-RUN-015 — `bjsim validate` checks an experiment without simulating

**Status:** active

`bjsim validate <experiment.toml>` reports configuration errors and
rule/chart mismatches (SPEC §10) and plays no rounds.

**Constraints:**
- It rejects exactly what `bjsim run` would reject, with the same message.
  A run makes the same check on every sweep point before it plays or writes
  anything. Trouble writing the output only shows in a run.
- Warnings do not make it fail.
- It shows the chart warnings of `FR-STRAT-022` and `FR-STRAT-023`, and cells
  the active rules cannot play (`FR-ENGINE-007`). A run shows them too.

### FR-RUN-016 — `bjsim bench` reports rounds per second

**Status:** active

`bjsim bench [--strategy id]` measures and prints rounds per second (SPEC
§10).

**Constraints:**
- One seat on one thread with no output, under the rules of the `NFR-RUN-001`
  test. The strategy is `book_card` unless given, and takes no parameters.
- The run grows until it takes long enough to time, since strategies differ in
  speed by a factor of a thousand.

### FR-RUN-017 — Python offers a Gymnasium environment for playing decisions

**Status:** active

A trainer that speaks the Gymnasium API can play one seat, choosing its plays
and whether to take insurance (`bjsim.gym`). Its seat's bettor sets the bets, unless
the agent is to choose them (`FR-RUN-021`).

**Constraints:**
- It plays on the same engine and under the same limits as `FR-RUN-013`,
  except that insurance and even money are the agent's decisions. `bjsim.Env`
  itself keeps declining them.
- Every observation comes with a mask of the legal actions, and an
  illegal action raises an error.
- Observations are the feature columns of the decisions table and actions are its
  action codes (SPEC §9.2), so a model trained on recorded decisions can play
  here. A null is shown as -1.
- An early surrender offer is a decision of its own kind, with its own two
  actions.
- Nothing about the hole card or the cards to come is shown before the round
  ends.
- A round is an episode. The reward is its net per initial bet, given at the end.
  Rounds that end before the agent is asked are reported at the next `reset`.
- `gymnasium` is an optional extra: `bjsim` installs and runs without it.

**Acceptance:**
- The environment meets what Gymnasium's environment checker checks, tested
  with legal actions. The stock checker picks actions without looking at a
  mask, so it can hit the illegal-action error.
- Given the answers a run recorded, it shows the run's rows and pays what they
  paid.
- Random legal plays return what the `random` strategy does.

**Notes:** `random` surrenders early as often as it picks any other play, not half
the time, so the two differ under those rules.

**Depends on:** `FR-RUN-013`, `FR-IO-020`

### FR-RUN-021 — A Gymnasium agent can choose its bets

**Status:** active

With `choose_bets=True`, off by default, the environment of `FR-RUN-017` asks the
agent for a bet before every deal, and then for its plays as before.

**Constraints:**
- With the option off, the environment is what it was without it.
- A bet is a whole number of units within the table limits and the bankroll. The mask
  covers bets and plays, and an illegal bet raises an error. So does an action that is
  not an integer.
- At a bet the agent sees what a bettor may know (`FR-BET-001`), the session's
  remaining rounds and the limits. Nothing tells of the round to come.
- Money and sessions are the simulator's own (`FR-BET-006`..`008`). The option turns
  a bankroll on, with the default size and session length unless they are given, and
  the seat cannot have a bettor too.
- An episode is a session. A step's reward is the net, in units, of the round it
  ends, so an episode's rewards add up to the session's net. Every round is in it,
  also those without a play decision.
- The session's last round and ruin both terminate the episode; it is never
  truncated. `info` tells them apart, and has the bankroll at every step.
- Consecutive episodes of one seed are the sessions of a run's chunk 0, as long as
  none is given up halfway.

**Acceptance:**
- It meets Gymnasium's environment checker as `FR-RUN-017` does, and runs in
  vectorized environments.
- Given the bets and answers a run recorded, it shows the rows of the run's bets and
  decisions tables and pays exactly what they paid, ruins and a second seat included.
- Spaces, observations, rewards and infos without the option match those recorded
  before it existed.

**Notes:** On 2026-12-27 the owner confirmed that the session's last round terminates
the episode, and that the reward is in plain units, with log growth left to a wrapper.
The other constraints follow ADR-0020's recommendations under the owner's general
go-ahead; they were not put to the owner one by one.

**Depends on:** `FR-RUN-017`, `FR-BET-006`, `FR-IO-030`
**Decision:** [ADR-0020](../decisions/0020-a-session-is-the-episode-when-an-agent-bets.md)

### FR-RUN-022 — A Gymnasium agent can sit out rounds

**Status:** active

With `betting={"sit_out": True}`, a bet of 0 is legal for the agent of `FR-RUN-021`, by
the rules of `FR-BET-015`. The others play the round, and its reward is 0.

**Constraints:**
- The action is `BET + 0`. The spaces are the same with and without the option.
- The mask has it only when sitting out is allowed. So the agent needs another seat that
  always plays, and must bet once those seats are ruined.
- A round sat out is a step of the episode and uses up one of the session's rounds, so an
  agent that only watches still reaches the end.
- Without `choose_bets`, and in `bjsim.Env`, the seat's bettor sits out. Those rounds are
  passed over like rounds without a decision, and counted apart in `sat_out_rounds`. A
  bettor that sits out a million rounds in a row gives an error instead of a hang.

**Acceptance:** It meets Gymnasium's environment checker. Whatever an agent does, its
episodes end, and rounds sat out leave its bankroll as it was.

**Notes:** The owner asked for the option, off by default, in this environment too. The
other points are recommendations under the owner's general go-ahead.

**Depends on:** `FR-RUN-021`, `FR-BET-015`
**Decision:** [ADR-0022](../decisions/0022-sitting-out-needs-a-seat-that-always-plays.md)

### FR-RUN-018 — An example Python notebook loads and explores a run's output

**Status:** active

`notebooks/explore_a_run.ipynb` shows a run's results by strategy and by true
count, and the bankroll through its sessions. It runs from a fresh install of the
package with its optional extras (`notebook`): `pyarrow` to read Parquet, Jupyter
to run it and `matplotlib` to draw. It is committed without output.

It carries the first proof (`FR-IO-020`) by averaging outcomes per
situation, without a trained model. It works back from the last play of a
hand to the first, so that an early play is judged by the best later plays.
The method is in `notebooks/discover_basic_strategy.py`, which also runs the
proof at full size.

**Depends on:** `FR-IO-019`, `FR-IO-020`

**Notes:** Averaging the final result of random hands directly would give the
wrong chart: it judges a hit by the random plays that follow it, which makes
hitting look worse than it is.

### FR-RUN-019 — The manifest names the git commit of the simulator

**Status:** active

The manifest records the git commit `bjsim` was built from (SPEC §8.4), with
`-dirty` if a tracked source file differed from it, or `unknown`.

**Constraints:**
- The commit is looked up when `bj-io` is built. Without git, outside a
  repository, or for a copy of the sources inside another repository, the build
  still works and the commit is `unknown`.

**Acceptance:** A build from a commit names it, and a build from an exported
copy says `unknown`.

**Depends on:** `FR-RUN-007`

### FR-RUN-020 — Long runs show their progress in a terminal

**Status:** active

`bjsim run` keeps one line on stderr with the percentage done, the rounds per
second and an estimate of the time left. For a sweep these cover all points, and
the line says which one is running. It is updated once a second and removed when
a point ends.

**Constraints:**
- Nothing is shown in the first two seconds, when stderr is not a terminal, or
  with `--no-progress`. stdout is the same either way.
- Python shows nothing unless asked with `progress=True`, which writes the line to
  `sys.stderr` whatever that is, so that notebooks can show it.
- Playing never waits for the line: when the terminal takes no output, such as while
  text is selected in a Windows console, the point goes on without it, and so does
  the rest of the run. Other messages do wait, such as the one with which the
  command starts each point of a sweep.
- Rounds per second are rounds of the table, as in `--rounds`, not seat-rounds. A
  bankroll session that ends early counts as played in full.

**Acceptance:** A piped run has no progress on stderr and only the manifest on
stdout. The rounds counted at the end are the rounds of the run.

**Related:** `FR-RUN-008`, `FR-RUN-012`

## Non-functional requirements

### NFR-RUN-001 — ≥1M seat-rounds/sec per core throughput

**Status:** active

Single-threaded with `book_card` strategy, 6-deck shoe, 1M rounds.

### NFR-RUN-002 — Identical results regardless of thread count

**Status:** active

The same config gives bit-identical results at 1, 4 and 16 threads: every
per-seat statistic and every Excel accumulator (`FR-IO-008`).

### NFR-RUN-003 — Simulated returns match published house edges

**Status:** active

`basic_computed` returns the house edge that a published calculator, cited in
the test, gives for basic strategy: for 6 decks with S17, H17, late surrender,
6:5, resplit aces and ENHC, and for 1, 2 and 8 decks.

**Constraints:**
- With a fresh shoe every round, the simulated edge is within 3 standard errors
  of the published "continuous shuffler" figure, plus the correction the source
  itself makes from its exact figure, for composition-dependent play, to
  total-dependent basic strategy. It applies one correction per deck count
  whatever the other rules, so its figure is not known more closely than that.
- Dealing a normal shoe to a cut card, the comparison is with the published
  cut-card figure, and the tolerance adds half the published cut-card effect,
  because the source does not say where its cut card is.

## Out of scope

- Sweeping `[experiment]`, `[output]` or a seat's strategy name
- Vectorized environments of our own. Gymnasium's wrappers do that (`FR-RUN-021`)
- Training a model, and playing a trained one: domain `STRAT`, see
  [strat.md](strat.md)
- Bettors and bankroll: domain `BET`, see [bet.md](bet.md)

**Note:** Parquet/CSV output and replay are in domain `IO`, see [io.md](io.md).
