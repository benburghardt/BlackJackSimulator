# AGENTS.md

<!--
Where to look and what the rules are. Keep under 150 lines.
-->

## What this is

A high-throughput blackjack strategy simulator. Rust workspace, no frameworks.

Read [DOCS-SYSTEM.md](DOCS-SYSTEM.md) once before your first change.

## Repo map

```
crates/
  bj-core/       Cards, shoe, rules, hand evaluation, round state machine, events
  bj-strategy/   Strategy trait, chart loading, built-in strategies, EV calculator, basic_computed
  bj-sim/        Experiment runner: config, seeding, chunked simulation, rayon parallelism, Welford aggregation, Excel accumulators, manifest
  bj-io/         Parquet/CSV writers, Excel summary workbook, run-with-output path shared by CLI and Python
  bj-cli/        `bjsim` binary (clap CLI)
  bj-py/         `bjsim` Python package (PyO3 + maturin); Python API in python/bjsim/
  bj-viz/        Phase 2 visualizer: Tauri shell (src/) + vanilla TS frontend (ui/); table logic is bj-sim::live and bj-sim::replay
strategies/      Chart files (TOML; book_card.toml is the reference card) and trained models (JSON, written by a script)
notebooks/       Example notebook, and the scripts that learn from simulated rounds
experiments/     Experiment config files (TOML)
notebooks/       Example notebook, and the script that finds basic strategy from recorded outcomes
notebooks/       Example notebook, and the script that finds basic strategy
docs/            Documentation set
  how-to-use.md  User guide
  spec/          Requirements by domain
  decisions/     Architecture decision records
```

## Where to look

| I need to know… | Read |
|---|---|
| How a user runs it and reads the output | `docs/how-to-use.md` |
| What the system must do | `docs/spec/index.md`, then the domain file |
| Full project specification | `SPEC.md` |
| Why a technology was chosen | `docs/decisions/` |
| How the system is shaped | `docs/architecture.md` |
| Spec ambiguity resolutions | `docs/DECISIONS.md` |
| What a specific function does | the code — it is not documented elsewhere |

## Finding an implementation

Requirements are tagged in the code. To locate any behavior:

```bash
grep -rn "\[FR-ENGINE-003\]" crates/
```

## Conventions

**Requirement tags.** Tag implementations with `// [FR-XXXX-NNN]` on the
function or block that satisfies them. Square brackets are required. Tag the
smallest meaningful unit, once per site.

**Tests.** Scenario tests covering a requirement are grouped and named to
indicate the behavior they verify. Use `#[test]` with descriptive names.

**Commits.** `<type>(<scope>): <summary> [<IDs>]`
Example: `feat(engine): add settlement logic [FR-ENGINE-005]`

**Naming.** Files: `snake_case`. Types: `PascalCase`. Functions: `snake_case`.
Constants: `UPPER_SNAKE_CASE`.

**Dependency direction.** `bj-strategy → bj-core`. `bj-sim → bj-strategy`.
`bj-io → bj-sim`. `bj-cli → bj-io`. `bj-py → bj-io`. `bj-viz → bj-sim`. Core has no upstream dependencies
beyond std and the listed Cargo deps.

**Errors.** Domain code returns `BjError` via `thiserror`. No panics in the
public API except on debug assertions for impossible states.

## Commands

```bash
cargo test --workspace --exclude bj-viz            # run all tests
cargo test --release --workspace --exclude bj-viz -- --ignored  # statistical validation, published charts and throughput; about 20 minutes, needs --release
cargo clippy --workspace --exclude bj-viz          # lint
cargo build --release                              # release build (default members: no Tauri)

# Visualizer (needs Node and the Tauri CLI; ADR-0005)
npm --prefix crates/bj-viz/ui install
npm --prefix crates/bj-viz/ui run typecheck
cargo clippy -p bj-viz
cd crates/bj-viz && cargo tauri dev

# Python bindings (from the repo root; .venv is git-ignored)
python -m venv .venv && .venv/Scripts/python -m pip install maturin pandas
.venv/Scripts/python -m pip install -e "crates/bj-py[parquet,gym,notebook]"    # extras are optional; tests that need a missing one are skipped
.venv/Scripts/python -m unittest discover -s crates/bj-py/tests   # the trainer's tests need the parquet extra
```

`--workspace` builds every member, `bj-viz` included, so always pass
`--exclude bj-viz` for simulator work (`NFR-VIZ-001`). The visualizer's table
logic is tested in `bj-sim` (`live`, `replay`, `event_log`); `bj-viz` itself has no Rust tests.
Run its typecheck and `cargo clippy -p bj-viz` after changing it.

`cargo test --workspace` does not exercise `bj-py` (a cdylib has no Rust test
harness here); run the Python tests after changing it or `bj_io::run`.

Run `clippy` before considering any change complete.

## Rules

- Do not add dependencies without flagging it first.
- Do not commit `.env` or anything containing secrets.
- All money values are `f64` units, where 1 unit is the table minimum bet. Never assume a bet is 1.
- `Table` must remain `Clone` — required by oracle strategies.
- Never edit a model in `strategies/` by hand. Make it again with `train_player.py --full`, commit it,
  then examine it on new seeds (`FR-STRAT-031`).
- No heap allocation in the round hot path (`SmallVec`, not `Vec`, for per-hand data).

## Documentation contract

A change is not complete until:

1. New or changed behavior is reflected in `docs/spec/<domain>.md`, and in
   `docs/how-to-use.md` when a user can see it
2. Implementation and tests carry their requirement tags
3. Any decision made along the way is recorded as an ADR
4. `cargo clippy --workspace --exclude bj-viz` passes with no warnings
   (and `cargo clippy -p bj-viz` when the visualizer changed)
