# bjsim: Blackjack Strategy Simulator Specification

**Owner:** Ben Burghardt
**Status:** M1–M16 built (Section 13)
**Audience:** Claude Code (implementer) and future contributors

---

## 0. How to use this document (for Claude Code)

- Milestones M1–M16 are built. The owner approved M11–M15 on 2026-12-26: they finished Phases 1 and 2, built Phase 3, and prepared data for Phase 4. The owner approved M16, the trained player, after that ([ADR-0016](docs/decisions/0016-trained-player-from-counter-evs.md)). Build nothing beyond them without the owner's approval.
- Sections 1–12 were written for Phase 1. For M11–M16, `docs/spec/` holds the requirements and wins where the two differ.
- Work through the milestones in **Section 13** in order. Each milestone ends with passing tests and a short summary of what changed.
- When this spec is ambiguous, choose the option that keeps the engine **deterministic, fast and observable**, and record the decision in `docs/DECISIONS.md`.
- Never trade correctness for speed. A wrong blackjack rule invalidates every result built on top of it.

---

## 1. Project overview

bjsim is a high-throughput blackjack simulator. Its purpose is to measure, with statistical confidence, how player decisions and table rules affect results.

| Phase | Focus | Status |
|---|---|---|
| **1** | Simulation engine, rule configuration, playing strategies, data output (Parquet/CSV + Excel summary). **Question answered: which situations and decisions improve your odds?** All bets are flat. | Built (M1–M8); corrections and missing options in M11–M12 |
| 2 | Visual display (Tauri desktop app) that plays and replays rounds | Built (M9–M10, M15) |
| 3 | Betting strategies (count-based spreads, progressions, Kelly). **Question answered: how do you maximize return and confidence?** | Built (M13); workbook sheets and table columns in M14 |
| 4 | Machine learning: models and reinforcement-learning agents trained on simulation data and run live inside the engine | Data and a Gymnasium environment built (M14); a trained player with trained bets built (M16) |

### 1.1 Phase 1 goals
1. Simulate 10M–100M+ rounds per run on a normal desktop in minutes.
2. Make every common table rule configurable.
3. Support many playing strategies at once (one per seat), defined as editable chart files or as Rust code.
4. Write raw per-hand and per-decision data in a format that is ready for ML work.
5. Produce an Excel summary with confidence intervals so two strategies can be compared directly.
6. Make results fully reproducible from a seed.

### 1.2 Phase 1 non-goals
These bounded Phase 1 only. M12 adds count-based play and M13 variable bets.

- No variable betting. Every seat bets **1 unit** every round.
- No count-based changes to play. Counts are **recorded**, not acted on.
- No GUI. The engine does, however, emit a game-event stream that Phase 2 will consume (Section 5.4).
- No continuous shuffling machine. Penetration and burn cards are supported (Section 4).

### 1.3 Why the scale matters
A single blackjack hand has a standard deviation of about **1.15 units**. The standard error of the mean return is 1.15/√N:

| Rounds (N) | 95% CI half-width on return |
|---|---|
| 100k | ±0.71% |
| 1M | ±0.23% |
| 10M | ±0.07% |
| 100M | ±0.02% |

House edges for sensible strategies are 0.3–2%. Small differences, such as a chart shortcut or a 1% mistake rate, need **10M+ rounds** to resolve. All summary output must report confidence intervals so that differences smaller than the noise are not mistaken for real effects.

---

## 2. Technology stack

| Concern | Choice | Notes |
|---|---|---|
| Language | **Rust** (stable, 2021 edition or later) | Engine, strategies, I/O, CLI |
| Python interop | **PyO3 + maturin** | `bjsim` Python package for notebooks and ML (Section 11) |
| Parallelism | `rayon` | Work split into deterministic chunks (Section 8.2) |
| RNG | `rand` + `rand_xoshiro` (Xoshiro256++) or `rand_pcg` | Seedable, fast, cloneable (the oracle needs cloning) |
| Config | `serde` + `toml` | Experiment and chart files |
| Columnar output | `arrow` + `parquet` crates | zstd compression, one file per chunk |
| CSV | `csv` crate | Optional mirror of the raw tables |
| Excel | `rust_xlsxwriter` | Summary workbook only |
| CLI | `clap` (derive) | A plain progress line on stderr for long runs (`FR-RUN-020`) |
| Errors | `thiserror` (libs), `anyhow` (bin) | |
| Testing | built-in tests, `proptest` | Section 12 |

### 2.1 Cargo workspace layout
```
bjsim/
├── Cargo.toml                 # workspace
├── SPEC.md
├── docs/DECISIONS.md
├── crates/
│   ├── bj-core/               # cards, shoe, rules, hand evaluation, round state machine, events
│   ├── bj-strategy/           # Strategy trait, chart loader, built-in strategies, EV calculator, oracles
│   ├── bj-sim/                # experiment runner, chunking, parallelism, streaming aggregators, replay, JSONL event log
│   ├── bj-io/                 # Parquet/CSV writers, Excel summary writer
│   ├── bj-cli/                # `bjsim` binary
│   ├── bj-py/                 # PyO3 bindings (maturin)
│   └── bj-viz/                # visualizer (Section 15)
├── strategies/                # chart files (TOML) and trained models (JSON)
│   ├── book_card.toml         # transcription of the provided card (Section 6.3)
│   └── ...
├── experiments/               # example experiment configs
└── notebooks/                 # example notebook, analysis scripts
```

---

## 3. Domain model

### 3.1 Cards
- Store a card as a `u8` rank code `0..=12` (A, 2–10, J, Q, K). Suits are not stored. They do not affect play, and Phase 2 can assign them randomly for display.
- `value()` gives A=1 (soft logic is handled separately), 2–9 face value, and 10/J/Q/K = 10.
- Raw output stores **rank values**: A=1, 2–9, and 10 for all ten-value cards. Note: no strategy or count system in scope needs to tell J/Q/K apart. If one ever does, the u8 rank is already available.

### 3.2 Shoe
- `num_decks × 52` cards. Fisher–Yates shuffle with the seat-independent "shoe RNG".
- Track `cards_dealt`, `cards_remaining`, and per-rank remaining counts (needed by the true count, the EV calculator and the oracles).
- **Cut card:** when `cards_dealt >= penetration × total`, finish the current round, then reshuffle before the next one.
- **Burn:** `burn_cards` cards are discarded face down after each shuffle. Discarded cards are counted as dealt but **not** included in the running count, since they are unseen.
- **Test hook:** `Shoe::from_order(Vec<u8>)` builds a stacked shoe for deterministic scenario tests. This is required (Section 12).

### 3.3 Hands
```rust
struct Hand {
    cards: SmallVec<[u8; 8]>,
    bet: f32,                 // units (1.0 base; 2.0 after a double)
    is_split_hand: bool,
    split_depth: u8,
    from_split_aces: bool,
    doubled: bool,
    surrendered: bool,
    stood: bool,
}
```
Derived values: `hard_total`, `best_total`, `is_soft` (an ace counted as 11 without busting), `is_pair` (exactly 2 cards of equal **value**, so K-Q counts as 10-10), `is_blackjack` (2 cards totalling 21 and **not** a split hand), `is_bust`.

### 3.4 Actions
`Hit`, `Stand`, `Double`, `Split`, `Surrender`, plus the round-level decisions `TakeInsurance(bool)` and `TakeEvenMoney(bool)`.

The engine computes an `allowed_actions` bitmask for every decision from the rules and hand state. A strategy may only return an allowed action. If it returns an illegal one, that is a **bug**: the run stops with an error naming the strategy, the hand and the action, in debug and release builds alike (`FR-ENGINE-012`, ADR-0017). A chart cell asking for an action that is not available is not a bug: its fallback code applies first (Section 6.2).

---

## 4. Table rules configuration

All rules live in a `Rules` struct, loaded from the `[rules]` section of the experiment TOML. **Bold** marks the default.

| Key | Type | Options / default | Notes |
|---|---|---|---|
| `decks` | int | 1–8, **6** | |
| `dealer_hits_soft_17` | bool | **false** (S17) | |
| `blackjack_payout` | float | **1.5** (3:2), 1.2 (6:5), 1.0 | |
| `penetration` | float | 0.5–0.95, **0.75** | Fraction dealt before the cut card |
| `burn_cards` | int | **1** | |
| `seats` | int | 1–7 | Must equal the length of `[[seats]]` |
| `hole_card` | enum | **`us_peek`**, `enhc` | US: the dealer peeks for blackjack when showing A or 10. ENHC: the dealer takes the second card after the players act. |
| `enhc_lose` | enum | **`all`**, `original_bet_only` | ENHC only: whether doubled and split bets are lost to a dealer blackjack |
| `insurance_offered` | bool | **true** | Pays 2:1; offered when the dealer shows an ace (US peek) |
| `even_money_offered` | bool | **false** | Decided by the owner on 2026-12-26 (`FR-ENGINE-011`) |
| `surrender` | enum | **`none`**, `late`, `early_all`, `early_except_ace` | Late: allowed only after the dealer peeks without blackjack. Early: allowed before the peek. |
| `double_on` | enum | **`any_two`**, `nine_to_eleven`, `ten_eleven` | Hard totals only for the restricted options |
| `double_after_split` | bool | **true** | |
| `max_split_hands` | int | **4** | 1 means splitting is not allowed |
| `resplit_aces` | bool | **false** | |
| `hit_split_aces` | bool | **false** | When false, split aces get exactly one card each and stand automatically, except that with `resplit_aces` a second ace may be split again or stood on |
| `dealer_plays_if_all_resolved` | bool | **false** | When every player hand has busted, surrendered or had blackjack, the dealer does not draw. This affects how fast cards leave the shoe. |

Validation errors must be clear, for example "`double_on = ten_eleven` together with a chart that doubles soft hands". Chart cells that cannot be played under the active rules are a **warning** and use the fallback, not an error.

---

## 5. Round engine

### 5.1 Architecture requirement: a resumable state machine
The engine **must not** be a deep chain of calls into strategies. It is a state machine:

```rust
enum Step {
    NeedDecision { seat: usize, hand_idx: usize, view: DecisionView },
    NeedInsurance { seat: usize, view: InsuranceView },
    NeedEvenMoney { seat: usize, view: InsuranceView },
    RoundComplete(RoundResult),
}
impl Table {
    fn begin_round(&mut self) -> Step;
    fn apply(&mut self, decision: Decision) -> Step;
}
```

A thin driver loop asks each seat's `Strategy` for its decision. This design is required by:
- the **Python step/Gym API** for Phase 4 (an external agent supplies decisions),
- the **Phase 2 visualizer** (pause and step through rounds),
- the **full-shoe oracle** (clone the table and play out alternatives, Section 6.6).

`Table` must be `Clone`. It must be cheap to clone apart from the shoe vector, which should be copy-on-write or sized so cloning it is fast.

### 5.2 Round sequence
1. If the cut card has been reached, shuffle and burn. Emit `Shuffle`.
2. Each active seat bets 1 unit.
3. Deal: one card to each seat, left to right; the dealer's up-card; a second card to each seat; then the dealer's hole card (US peek). Under ENHC the dealer takes no second card yet.
4. **Early surrender** window, if enabled.
5. **Insurance / even money** when the dealer shows an ace and the rules offer it.
6. **Peek** (US): if the dealer has blackjack, settle every hand immediately and the round ends.
7. **Late surrender** window, if enabled. It is offered only as the first decision on a two-card, unsplit hand.
8. Players act seat by seat, hand by hand. Split hands are played left to right: deal the second card to the first split hand, play it out, then the next. Doubling takes exactly one card and the hand ends. Split aces follow `hit_split_aces` and `resplit_aces`.
9. Dealer: reveal the hole card (or draw it under ENHC), then draw following S17 or H17. Skip drawing when `dealer_plays_if_all_resolved` is false and no player hand is still live.
10. Settle (Section 5.3), update counts, emit events, return `RoundResult`.

### 5.3 Settlement (per hand, in units)
| Outcome | Net |
|---|---|
| Player blackjack, dealer no blackjack | `+blackjack_payout × bet` |
| Both blackjack | 0 |
| Dealer blackjack, player no blackjack | `−bet` (ENHC with `original_bet_only`: only the original 1 unit is lost) |
| Surrender | `−0.5 × original bet` |
| Player bust | `−bet` (even if the dealer also busts) |
| Dealer bust | `+bet` |
| Higher total wins | ±bet |
| Equal totals | 0 |
| Insurance | Separate side bet of 0.5 units: +1.0 if the dealer has blackjack, else −0.5. Recorded in its own column **and** included in the seat's round net. |
| Even money | +1 unit, and the hand ends |

### 5.4 Event stream (for Phase 2 and debugging)
The engine emits typed `GameEvent`s to a `&mut dyn Observer` with no allocation in the hot path, one for everything a person at the table would see happen (`FR-ENGINE-006`).

The driver loop fills the tables and aggregates from the decisions and the round result, not from events. `--events 1000` writes the first 1,000 rounds' events to `events.jsonl`, regenerated after the run (D-012), and the Phase 2 visualizer replays this log.

---

## 6. Strategies

### 6.1 Strategy trait
The original outline. The trait has gained methods since, for example for the oracles and for the charts the visualizer shows, and nothing calls `on_event` yet (`FR-STRAT-001`).

```rust
pub trait Strategy: Send + CloneBox {
    fn id(&self) -> &str;
    fn decide(&mut self, view: &DecisionView, rng: &mut SeatRng) -> Action;
    fn insurance(&mut self, view: &InsuranceView, rng: &mut SeatRng) -> bool { false }
    fn even_money(&mut self, view: &InsuranceView, rng: &mut SeatRng) -> bool { false }
    fn privileges(&self) -> Privileges { Privileges::NONE }   // HOLE_CARD, SHOE_ORDER
    fn on_event(&mut self, _e: &GameEvent) {}                  // for stateful strategies (future counting)
}
```

`DecisionView` includes the player's cards and totals, `is_soft`, `is_pair`, `num_cards`, `is_split_hand`, `split_depth`, the seat's number of hands, the dealer up-card, `allowed_actions`, cards remaining, the per-rank remaining counts, and the running and true counts.

**Privileged fields** are `hole_card: Option<u8>` and a `table_snapshot` used for oracle look-ahead. They are populated **only** when `privileges()` asks for them. This makes it structurally impossible for a normal strategy to cheat.

Every seat has its **own RNG stream**, derived from the chunk seed and the seat index. As a result, adding a random seat does not change the cards or decisions of any other seat, and oracle look-ahead can clone seat RNGs to replay exactly.

### 6.2 Chart strategies (file-defined)
Chart files are TOML with three tables: `hard` (rows 4–21), `soft` (12–21) and `pairs` (2-2 … A-A). The columns are dealer up-cards `2,3,4,5,6,7,8,9,T,A`.

**Cell codes:**

| Code | Meaning |
|---|---|
| `H` | Hit |
| `S` | Stand |
| `D` / `Dh` | Double if allowed, otherwise hit |
| `Ds` | Double if allowed, otherwise stand |
| `P` | Split |
| `Ph` | Split if double-after-split is allowed, otherwise hit |
| `Rh` / `Rs` / `Rp` | Surrender if allowed, otherwise hit / stand / split |

**Lookup order:** if the hand is a pair, splitting is allowed and the pair cell is a split code (`P`/`Ph`/`Rp`), use it. Otherwise, use the pair cell's non-split meaning, or fall through to the soft or hard table: a soft hand uses `soft[total]`, any other hand uses `hard[total]`. Rows missing from a file default to Stand on hard 17+ and soft 19+, and Hit otherwise. The loader reports which defaults it used.

Charts are compiled at load time into a flat lookup table (`[state][upcard] -> u8`) so the hot path does no hashing.

Charts can be **rule-scoped**. A file may say `applies_to = { dealer_hits_soft_17 = false, double_after_split = false }`, and the runner warns if the active rules don't match.

### 6.3 `book_card`: transcription of the provided card
This is the exact chart from the card Ben supplied, kept as printed, with no corrections. The card has no surrender cells and no instructions for when doubling isn't allowed. **Interpretation** (record it in `DECISIONS.md`): `DD` on A-7 becomes `Ds`; every other `DD` becomes `Dh`. The card's "8-3" row is read as **hard 5–8**. Hard 17–21 stands, and soft 12 (A-A that cannot be split) hits.

Dealer up-card: `2 3 4 5 6 7 8 9 T A`

| Hand | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | T | A |
|---|---|---|---|---|---|---|---|---|---|---|
| Hard 5–8 | H | H | H | H | H | H | H | H | H | H |
| Hard 9 | H | D | D | D | D | H | H | H | H | H |
| Hard 10 | D | D | D | D | D | D | D | D | H | H |
| Hard 11 | D | D | D | D | D | D | D | D | D | D |
| Hard 12 | H | H | S | S | S | H | H | H | H | H |
| Hard 13–16 | S | S | S | S | S | H | H | H | H | H |
| Hard 17+ | S | S | S | S | S | S | S | S | S | S |
| A-2 to A-6 | H | H | D | D | D | H | H | H | H | H |
| A-7 | S | Ds | Ds | Ds | Ds | S | S | H | H | H |
| A-8, A-9 | S | S | S | S | S | S | S | S | S | S |
| 2-2, 3-3 | H | H | P | P | P | P | H | H | H | H |
| 4-4 | H | H | H | H | H | H | H | H | H | H |
| 5-5 | D | D | D | D | D | D | D | D | H | H |
| 6-6 | P | P | P | P | P | H | H | H | H | H |
| 7-7 | P | P | P | P | P | H | H | H | H | H |
| 8-8 | P | P | P | P | P | P | P | P | P | P |
| 9-9 | P | P | P | P | P | S | P | P | S | S |
| T-T | S | S | S | S | S | S | S | S | S | S |
| A-A | P | P | P | P | P | P | P | P | P | P |

**Note:** this card is a simplified mix of rule sets. Most cells match S17 with no double-after-split, but 6-6 vs 2 is the double-after-split play and 11 vs A is the H17 play. Measuring the cost of these simplifications against `basic_computed` is one of the first experiments (Section 14).

### 6.4 `basic_computed`: generated basic strategy
For any `Rules`, generate a total-dependent basic strategy chart using the EV calculator (Section 7) and save it as a chart TOML (`bjsim strategy compute --rules … -o out.toml`). At run start it is cached by rules hash, so every rule set in a sweep uses its own correct chart.

### 6.5 Built-in code strategies

| ID | Behavior | Parameters |
|---|---|---|
| a path ending in `.toml` | Any chart file (Section 6.2) | |
| `book_card` | The chart in `strategies/book_card.toml`, built into the program | |
| `basic_computed` | Generated chart for the active rules | |
| `dealer_mimic` | Hit below 17, stand on 17+. Never doubles, splits, surrenders or takes insurance. | `hit_soft_17` (default: same as the table rule) |
| `noisy` | Wraps a base strategy. With probability `error_rate`, it picks a uniformly random **other** legal action instead of the base action. | `base`, `base_params` (a table of the base strategy's own parameters), `error_rate` (sweepable, e.g. 0.01–0.20) |
| `random` | Uniform over legal actions. Insurance with probability `p_insurance`. | `p_insurance` (default 0.5) |
| `explore` | At a seat's **first** decision on its original two cards, takes a uniformly random legal action, then follows `base`, on split hands too. Scope `all` randomizes every play. Produces unbiased per-situation, per-action EV estimates, so basic strategy can be checked empirically. | `base`, `base_params`, `scope` = `first_decision` (default) \| `all` |
| `oracle_hole` | Sees the dealer's hole card. Picks the action with the highest EV given the dealer's full two-card hand (Section 7). Takes insurance exactly when the dealer has blackjack (with US peek this affects only the insurance decision). | `mode` = `approx` \| `exact` |
| `oracle_shoe` | Knows the exact order of the remaining shoe. Searches its own decision tree and picks the line with the best **realized** result for its seat this round (Section 6.6), or over the shoe (`FR-STRAT-025`). | `objective` = `round` (default) \| `shoe`, `round_cost` (default 0, `shoe` only), `choose_bets` (default false, `shoe` only, `FR-BET-011`) |
| a path ending in `.json` | A trained model (Section 6.7) | |
| `illustrious_18` | Basic strategy for the active rules, except for the 18 Hi-Lo deviations of Schlesinger's Illustrious 18, insurance among them (`FR-STRAT-024`). | |
| `perfect_counter` | Knows the exact composition of the unseen cards, but no future card and not the hole card. Picks the action with the highest EV, and insures exactly when more than a third of the unseen cards are tens (`FR-STRAT-026`). | |

Insurance defaults to never for every strategy except the oracles, `illustrious_18`, `perfect_counter`, trained models and `random`. `noisy` and `explore` go by their base. Every strategy can override it with `insurance = "never" | "always" | {p = 0.x}`.

### 6.6 `oracle_shoe` details
- The seat receives a `table_snapshot` (a clone of the `Table`, including other seats' strategies and RNG states).
- For each legal action, it clones the snapshot, applies the action, and recursively explores its own later decisions. Each leaf is played to `RoundComplete` using the **real** strategies for the other seats and the dealer. It chooses the action whose best continuation gives the highest net for its seat. Ties are broken by the order `Stand > Hit > Double > Split > Surrender`, so results stay deterministic.
- It takes insurance exactly when the dealer has blackjack.
- **Constraint:** at most **one** `oracle_shoe` per table, because nested oracles would recurse without end. The loader rejects configs that break this.
- **Side effects:** because the oracle changes which cards later seats receive, output must report the **other seats' results at oracle tables separately**, which lets the "oracle's impact on the table" be measured.
- **Performance:** expect roughly 10–1,000× slower than chart strategies. A benchmark is required. Add memoization keyed by (shoe position, hand state) if needed.

### 6.7 Trained models
A path ending in `.json` is a trained model (`FR-STRAT-028`, `FR-STRAT-029`): what each action is worth, as a function of the unseen cards. `notebooks/train_player.py` writes it.

| Field | Holds |
|---|---|
| `format`, `format_version` | `"bjsim-player"`, 1 |
| `feature_version` | 1: the terms below |
| `name` | The strategy id: lower-case letters, digits, `_` and `-`, at most 40 |
| `rules` | Every key of Section 4. All but `seats` must equal the table's |
| `min_unseen` | The number of unseen cards that all but the deepest 0.1% of the training had. With fewer, `basic_computed` plays. At most a full shoe |
| `insurance` | Weights of the value of taking insurance |
| `hands` | One entry for each hard total 4–21 and soft total 12–21 (`total`, `soft`) against each up-card (`up`, ace 1): weights for `hit`, `stand` and `double`, or `null` where there was too little data |
| `splits` | One entry for each `pair` value 1–10 against each `up`: weights for `split`, or `null` |
| `training` | Anything about how it was made. Not read |

A value, in initial bets, is the sum of 66 **terms** times their weights. With *u* the unseen cards of a value (ace 1, tens 10) and *n* all unseen cards, the inputs are *x*₁…*x*₉ = 10 (*u*/*n* − 1/13) for aces to nines, and *x*₁₀ = 52/*n*. The share of tens follows from the others. The terms are 1, then *x*₁…*x*₁₀, then the products *x*ᵢ*x*ⱼ with *i* ≤ *j*, ordered by *i*, then *j*. Surrender is worth −0.5. Ties go in the order Stand > Hit > Double > Split > Surrender.

If any legal action has no weights, `basic_computed` makes the decision.

### 6.8 Trained bettors
`bettor = { type = "trained", model = "FILE.json" }` bets by a model of the next round (`FR-BET-012`, `FR-BET-013`). `notebooks/train_bettor.py` writes the file. Its header, `min_unseen` and `training` are as in Section 6.7, with `format` `"bjsim-bettor"`, and it has two more fields:

| Field | Holds |
|---|---|
| `edge` | Weights of the round's expected net |
| `variance` | Weights of the variance of its net. Must be above 0 for a full shoe |

Both are per unit of the initial bet, and sums over the 66 terms of Section 6.7 for the cards unseen before the deal, the burned one among them. The edge assumes a player that plays and insures as `perfect_counter` does and can pay for every double and split. The bet is `fraction` × bankroll × edge ÷ variance, rounded down to whole units and moved into the table limits. If the edge is not positive or fewer than `min_unseen` cards are unseen, it is the table minimum, or nothing where the seat may sit out (`FR-BET-015`).

---

## 7. EV calculator (`bj-strategy::ev`)

This component is used by `basic_computed`, `oracle_hole` and validation.

- **Dealer outcome distribution:** recursive and exact for a given remaining-shoe composition and dealer starting cards (up-card only, or up + hole). It respects S17/H17 and peek conditioning: under US peek, when the dealer shows A or T, the distribution is conditioned on the dealer **not** having blackjack.
- **Player EVs:** for stand, hit (recursive), double (one card, 2×), surrender, and split (approximation allowed: EV of one post-split hand × number of hands, respecting DAS, resplit and split-ace rules).
- **Basic-strategy convention:** composition = full shoe minus the player's first two cards and the dealer's up-card (total-dependent). Cards the player draws later are not removed from the dealer's composition. Document every approximation in `DECISIONS.md`.
- **Caching:** memoize by (composition hash, dealer state, player state). `oracle_hole` in `approx` mode uses the start-of-shoe composition so the cache can be reused. `exact` mode uses the live remaining composition.
- **Validation (required):**
  1. For S17 and H17 at 1, 2, 6 and 8 decks, the analytic dealer bust probability per up-card must match simulated rates within 3 standard errors over at least 10M rounds.
  2. Generated charts for common rule sets must match published basic-strategy charts. Ben will supply reference charts as fixtures, or Claude Code should transcribe them from a reputable source and cite it in the test file.
  3. In an `explore` run, the action chosen by `basic_computed` in each cell must not be beaten by another action by more than 3 standard errors.

---

## 8. Experiment runner (`bj-sim`)

### 8.1 Experiment config (TOML)
```toml
[experiment]
name = "book_vs_computed_6d_s17"
rounds = 50_000_000          # rounds per table configuration
seed = 20261211
threads = 0                   # 0 = all cores
chunk_rounds = 250_000        # determinism unit (see 8.2)

[rules]
decks = 6
dealer_hits_soft_17 = false
blackjack_payout = 1.5
penetration = 0.75
surrender = "late"
double_after_split = true

[[seats]]
strategy = "book_card"

[[seats]]
strategy = "basic_computed"

[[seats]]
strategy = "noisy"
params = { base = "basic_computed", error_rate = 0.05 }

[output]
dir = "runs/{name}/{timestamp}"
hands = "parquet"            # parquet | csv | both | none
decisions = "parquet"        # parquet | csv | both | none
sample_every = 1             # write 1 of every N rounds (aggregates always use all rounds)
bets = "none"                # parquet | csv | both | none
counter_ev = false           # add the perfect counter's EV of each action to decisions; slow
round_ev = false             # add the perfect counter's EV of the next round to bets; very slow
excel_summary = true
events_jsonl_rounds = 0

[betting]                     # optional, like [bankroll]: docs/spec/bet.md
sit_out = false              # true: bettors may sit rounds out

[sweep]                       # optional: cartesian product over rules.*, betting.*, bankroll.* and seats[i].params.* keys
"rules.decks" = [1, 2, 6, 8]
"rules.dealer_hits_soft_17" = [false, true]
"seats[2].params.error_rate" = [0.01, 0.02, 0.05, 0.10]
```

### 8.2 Determinism and parallelism
- Work is divided into chunks of `chunk_rounds` rounds. Chunk *k* gets its seed by hashing the point's master seed and *k* with SplitMix64 ([ADR-0014](docs/decisions/0014-chunk-seeds-hash-the-master-seed.md)). Each sweep point has a master seed of its own. Each chunk starts with a fresh shuffle.
- Chunks run on a rayon pool. **Results are identical for a given seed regardless of thread count.** A test is required.
- Every row stores `chunk_id` and `round_in_chunk`, so any single round can be regenerated exactly with `bjsim replay --run <dir> --chunk k --round r --events`.

### 8.3 Streaming aggregation
Aggregates are computed **during** the run, not by reading the output back, so summaries cover all rounds even when `sample_every > 1` or raw output is off. Use per-chunk accumulators (Welford mean/variance, counts) merged at the end. They are keyed by:
- seat/strategy,
- starting situation (hand class × dealer up-card, where hand class is the chart row: hard *n*, soft *n* or pair),
- (situation × first action) for `explore` seats,
- true-count bucket (integers −10…+10, clamped) by seat. This is recorded for Phase 3, and it already shows how a strategy's edge changes with the count.

### 8.4 Run manifest
Each run directory contains `manifest.json` with the full resolved config, the config as run (overrides applied), git commit, software version, seed, start and end time, throughput, row counts and each seat's results. Any round of the run can be replayed from the manifest and the chart and model files it names, which it identifies by their SHA-256.

---

## 9. Output

### 9.1 `hands` table: one row per player hand (split hands each get their own row)

This section and §9.2 are where the columns are explained. Each has a **role**,
which Parquet files repeat in the field's `bjsim.role` metadata:

| Role | Means |
|---|---|
| key | Identifies or groups rows |
| feature | Known to the player at that point: before the deal in `hands`, at the decision in `decisions` |
| action | What the seat did, and by which policy |
| reference | What another player would do, or thinks of the actions. A target to learn from, not an input |
| outcome | Known only later, or never shown to the player. Never an input |

Money is in units unless a column says "per initial bet". Cards are values: ace 1, ten-value cards 10. "Null" is an empty cell in CSV.

| Column | Type | Role | Notes |
|---|---|---|---|
| `run_id`, `config_id` | string/u32 | key | `config_id` identifies the sweep point |
| `chunk_id`, `shoe_id` | u32 | key | `shoe_id` counts within the chunk |
| `session_in_chunk`, `round_in_session` | u32 | key | Bankroll session within the chunk, and the round within it. Null without a bankroll |
| `round_in_chunk` | u32 | key | |
| `seat`, `hand_idx` | u8 | key | `hand_idx` 0 is the original hand |
| `fold` | u8 | key | 0–9, for splitting one run, or runs with different seeds: see `FR-IO-020` |
| `table_sees_hidden` | bool | key | True if any seat at the table sees the hole card or the shoe. Leave such rows out of training data: even `initial_bet` can then depend on the cards to come (`FR-IO-001`) |
| `strategy_id` | string | action | |
| `initial_bet` | f32 | feature | The seat's bet before the deal |
| `bankroll_start` | f64 | feature | The seat's money before that bet. Null without a bankroll |
| `rc_start`, `tc_start` | i16/f32 | feature | Hi-Lo running count and true count at round start |
| `cards_remaining_start`, `penetration_start` | u16/f32 | feature | |
| `seats_active` | u8 | feature | Seats dealt in. A seat that sits out has no row |
| `split_depth` | u8 | outcome | 0 for a hand that was never split |
| `p_card1`, `p_card2` | u8 | outcome | Starting cards for this hand (after a split, the split card plus its new card) |
| `p_cards` | list\<u8\> | outcome | All cards (CSV: `"10,6,5"`) |
| `p_final_total`, `p_soft_final` | u8/bool | outcome | |
| `dealer_up`, `dealer_hole` | u8 | outcome | |
| `dealer_cards` | list\<u8\> | outcome | |
| `dealer_final_total`, `dealer_bust`, `dealer_bj` | u8/bool/bool | outcome | |
| `start_class` | string | outcome | e.g. `H16`, `S18`, `P8` (pair of 8s), `BJ` |
| `actions` | string | outcome | e.g. `"P"`, `"HHS"`, `"D"`; one letter per play |
| `first_action`, `book_first_action` | u8 | outcome | Action codes (§9.2): the first play, and what `book_card` would have played instead. 9 if the hand made no play |
| `doubled`, `surrendered`, `is_bj` | bool | outcome | |
| `insured`, `insurance_net` | bool/f32 | outcome | Original hand only |
| `bet`, `net` | f32 | outcome | Of this hand: `bet` includes a double |
| `outcome` | u8 | outcome | 0 win, 1 loss, 2 push, 3 blackjack win, 4 surrender, 5 bust, 6 loss to a dealer blackjack |

### 9.2 `decisions` table: one row per decision (the main ML table)

Action codes: 0 hit, 1 stand, 2 double, 3 split, 4 surrender, 5 insurance declined, 6 insurance taken, 7 even money declined, 8 even money taken, 10 early surrender declined. 9 is only used in `hands`.

| Column | Type | Role | Notes |
|---|---|---|---|
| `run_id`, `config_id`, `chunk_id`, `shoe_id`, `session_in_chunk`, `round_in_chunk`, `seat` | as in `hands` | key | |
| `decision_idx` | u8 | key | Order of the seat's decisions in the round, from 0. With the columns before it, identifies a row |
| `prev_decision_idx` | u8 | key | The decision this one follows from: the last one on this hand, or the split that made it. Null for the first |
| `hand_idx` | u8 | key | The hand decided on, as in `hands`. A split keeps its own index and the new hand gets the next one |
| `fold` | u8 | key | As in `hands` |
| `table_sees_hidden` | bool | key | As in `hands`. Leave such rows out of training data (`FR-IO-002`) |
| `decision_kind` | string | feature | `play`, `insurance`, `even_money` or `early_surrender` (the offer before the peek) |
| `p_total`, `p_soft`, `p_pair`, `p_num_cards` | u8/bool/bool/u8 | feature | The hand |
| `p_cards` | list\<u8\> | feature | |
| `is_split_hand`, `split_depth` | bool/u8 | feature | |
| `num_hands` | u8 | feature | Hands the seat holds at this point |
| `dealer_up` | u8 | feature | |
| `allowed_mask` | u16 | feature | Bit *k* is set when the action with code *k* is legal |
| `initial_bet`, `bankroll_start` | f32/f64 | feature | As in `hands` |
| `extra_bets` | f32 | feature | Money left beside the bets on the table, in initial bets. Null without a bankroll |
| `rc`, `tc`, `cards_remaining` | i16/f32/u16 | feature | At the time of the decision |
| `remaining_by_rank` | fixed list\<u16\>[10] | feature | Unseen cards by value, ace first. The burn card and a face-down hole card count as unseen |
| `strategy_id` | string | action | The policy, together with the seat's `params` in the manifest |
| `action` | u8 | action | |
| `action_prob` | f32 | action | The chance the policy had of choosing `action` here. 1 for a strategy that does not choose at random |
| `book_action`, `basic_action` | u8 | reference | What each reference chart would do in this state |
| `ev_hit`, `ev_stand`, `ev_double`, `ev_split`, `ev_surrender` | f32 | reference | The perfect counter's EV, per initial bet. Null for an illegal action, and in every row unless `counter_ev` is on (`FR-IO-022`) |
| `ev_decline`, `ev_take` | f32 | reference | The same for the answers to the other kinds of decision |
| `out_reward` | f32 | outcome | What was settled after this decision and before any that follows from it, per initial bet |
| `out_return` | f32 | outcome | `out_reward` plus the `out_return` of every decision that follows from this one. A split's covers every hand it made |
| `out_terminal` | bool | outcome | No decision follows from this one |
| `out_round_done` | bool | outcome | This was the seat's last decision of the round |
| `out_hand_net` | f32 | outcome | Final net of the hand at `hand_idx`; for a split, only one of the hands it made |
| `out_seat_net` | f32 | outcome | Seat's total net for the round, including splits and insurance |

### 9.3 Files
- `runs/<name>/<ts>/hands/part-<chunk>.parquet` (zstd), and likewise `decisions/` and `bets/`. With `csv` selected, a `.csv` file per chunk in `hands_csv/`, `decisions_csv/` and `bets_csv/`.
- Size: a million rounds of one seat take about 18 MB of Parquet for `hands` and 29 MB for `decisions`, or about 10 times that as CSV. `counter_ev` adds about 20 MB. Small chunks cost some space: 10,000 rounds each instead of 100,000 add about 10%. Use `sample_every` or turn `decisions` off for very large sweeps.

### 9.4 Excel summary (`summary.xlsx`)
Generated from the streaming aggregates. One workbook per run, and a single workbook for a whole sweep.

| Sheet | Contents |
|---|---|
| `Overview` | Per seat and strategy: rounds, hands, total wagered, net, **return per initial bet** and **return per unit wagered**, standard deviation, 95% CI, win/push/loss/blackjack/bust/surrender rates, double and split frequencies, agreement rate with `book_card` and `basic_computed` |
| `Betting` | Per seat: mean initial bet, return per initial bet, N0, SCORE, and the bankroll sessions' risk of ruin and drawdown, with CIs. Where seats may sit out, also the rounds played and sat out (`FR-BET-016`) |
| `Compare` | Pairwise differences in return per initial bet between seats, with CIs. A cell shows "not significant" when the CI includes 0. |
| `EV_seat<i>_<strategy>` | **A grid in the card's own layout** (rows = hand classes, columns = 2…A) of mean net and n for each cell, with green–red conditional formatting. |
| `ActionEV_s<i>_<strategy>` | For `explore` seats, the EV ± CI of each action in each cell, the best action, and whether it matches each chart. This is the empirical basic-strategy check. |
| `Count_buckets` | Return per initial bet and mean bet by true-count bucket per strategy, and rounds sat out where seats may. |
| `Sweep` | One row per sweep point: varied parameters and the key metrics per seat. |
| `Config` | The resolved manifest. |

Charts in Excel are optional. The tables come first.

### 9.5 `bets` table: one row per bet
What a seat knew when it bet, and how the round went (`FR-IO-030`). Written to `bets/` and `bets_csv/` with `bets = "parquet" | "csv" | "both"`; about 17 MB of Parquet for a million rounds of one seat. Roles and units are as in §9.1.

| Column | Type | Role | Notes |
|---|---|---|---|
| `run_id`, `config_id`, `chunk_id`, `shoe_id`, `session_in_chunk`, `round_in_session`, `round_in_chunk`, `seat` | as in `hands` | key | `chunk_id`, `round_in_chunk` and `seat` identify a row, and join it to the other tables |
| `fold` | u8 | key | As in `hands` |
| `table_sees_hidden` | bool | key | As in `hands` |
| `min_bet`, `max_bet` | u32 | feature | The table limits |
| `bankroll_start` | f64 | feature | The seat's money before the bet. Null without a bankroll |
| `rounds_left` | u32 | feature | Rounds the session can still last, this one included. Null without a bankroll |
| `rc_start`, `tc_start`, `cards_remaining_start`, `penetration_start` | as in `hands` | feature | |
| `remaining_by_rank` | fixed list\<u16\>[10] | feature | Unseen cards by value before the deal, ace first. The burn card counts as unseen |
| `seats_active` | u8 | feature | Seats that bet more than 0 |
| `strategy_id` | string | action | Who plays the round. The bettor is in the manifest's `params` |
| `initial_bet` | f32 | action | The bet. 0 for a round sat out by choice (`FR-BET-015`) |
| `round_ev` | f32 | reference | What the round is worth to the perfect counter before its deal, per initial bet. Null unless `round_ev` is on |
| `net` | f32 | outcome | The seat's net of the round, with splits, doubles and insurance |

---

## 10. CLI (`bjsim`)
```
bjsim run <experiment.toml> [--rounds N] [--seed S] [--threads T] [--out DIR] [--events N] [--no-progress]
bjsim replay --run DIR --chunk K --round R [--events]
bjsim strategy show <id|path>                 # print the chart grid
bjsim strategy compute --rules <rules.toml> -o chart.toml
bjsim strategy diff <a> <b> [--rules …]       # cells that differ
bjsim validate <experiment.toml>              # config and rule/chart consistency check, no simulation
bjsim bench [--strategy id]                   # rounds per second
```

---

## 11. Python bindings (`bj-py`)

Built with maturin and installed with `pip install -e crates/bj-py`.

```python
import bjsim
res = bjsim.run("experiments/card_vs_computed.toml", rounds=10_000_000)  # -> RunResult
res.summary            # pandas DataFrame (Overview)
res.hands_path         # path to the Parquet directory

env = bjsim.Env(rules={...}, seats=[{"strategy": "agent"}, {"strategy": "book_card"}], seed=1)
obs = env.reset()                # advances to the next NeedDecision for the "agent" seat
obs, reward, done, info = env.step(action)
```

Phase 1 only needs to show that `Env` works using the state machine from Section 5.1. `bjsim.gym` puts the same seat behind the Gymnasium API (`FR-RUN-017`), where it can also choose its bets (`FR-RUN-021`).

---

## 12. Testing requirements

1. **Scenario tests with stacked shoes** (`Shoe::from_order`), at least one per rule in Section 4 and one per row of Section 5.3. Examples:
   - Split aces get one card each, and A+T after a split pays 1:1, not blackjack.
   - ENHC with `enhc_lose = all`: a doubled hand loses 2 units to a dealer blackjack.
   - Late surrender is not offered when the dealer has peeked a blackjack.
   - The cut card is reached mid-round: the round finishes and the next round reshuffles.
   - Under H17 the dealer hits A-6 and stands on A-7.
   - `max_split_hands` is respected; the hand is played by total once the limit is reached.
2. **Property tests** (`proptest`): card conservation (dealt + remaining = total); per-rank counts never negative; a seat's round net is within [−8, +8] units with the default rules (the bound depends on the rules); no illegal action is ever applied.
3. **Determinism:** identical output hashes for 1, 4 and 16 threads with the same seed.
4. **Chart transcription:** `book_card.toml` reproduces Section 6.3 cell for cell.
5. **Statistical checks** (`#[ignore]`, run by hand; AGENTS.md has the command): EV calculator vs simulation (Section 7), and returns within expected ranges. Rough sanity anchors for basic strategy: 6 decks, S17, DAS, 3:2, late surrender ≈ −0.3% to −0.4%; H17 costs about 0.2% more; 6:5 blackjack costs about 1.4% more. Claude Code should check these against a published house-edge calculator and tighten the tolerances.
6. **Benchmarks** (timed tests and `bjsim bench`): rounds per second per core for `book_card` with output off and with Parquet on, `oracle_hole`, and `oracle_shoe`.

### 12.1 Performance targets
- Chart strategies, raw output off: **≥ 1M seat-rounds/sec per core**.
- With `hands` + `decisions` Parquet on: limited by disk and encoding; target ≥ 300k seat-rounds/sec in total on 8 cores. Measured on 2026-12-27 with one `book_card` seat on one thread: about 370k with `decisions` alone, 380k with `hands` alone and 230k with both. Both together were about 260k before M14 widened the tables.
- 100M rounds × 3 seats with output off in under about 2 minutes on an 8-core desktop.
- No heap allocation per round in the hot path (use `SmallVec` and reusable buffers). Verify with a counting allocator in a test.

---

## 13. Milestones

| # | Deliverable | Done when |
|---|---|---|
| M1 | `bj-core`: cards, shoe, rules, hands, round state machine, settlement, events | All scenario and property tests from Section 12 pass |
| M2 | Strategy trait, chart loader and compiler, `book_card.toml`, `dealer_mimic`, `random`, `noisy`, `explore` | Transcription test passes; `bjsim strategy show` works |
| M3 | Runner: chunking, rayon, seeds, streaming aggregators, manifest, CLI `run` | Determinism test passes; benchmark meets the output-off target |
| M4 | Parquet/CSV writers for `hands` and `decisions`; `replay` | A notebook loads the output with polars or pandas |
| M5 | Excel summary (all sheets in Section 9.4) | Example run produces a readable workbook |
| M6 | EV calculator, `basic_computed`, `strategy compute/diff` | Validation in Section 7 passes |
| M7 | `oracle_hole`, `oracle_shoe` | Benchmarks recorded; oracle constraints enforced |
| M8 | Sweeps, `bj-py` (`run` + minimal `Env`), example experiments (Section 14) | Each example runs end to end |
| M9 | Phase 2 visualizer, live stepping: `bj-viz` Tauri app driving a `Table` from an experiment config (Section 15) | The app steps, plays and pauses a live table; `docs/spec/viz.md` requirements are active |
| M10 | Phase 2 replay: `events.jsonl`, and the visualizer replaying a run's manifest or an event log, stepping back and jumping to a round (Section 15) | A run and its event log replay identically in the app, and every replayed round matches the run's recorded rows |
| M11 | Correctness: fix known data and rules bugs; replace the placeholder statistical tests | `FR-ENGINE-010`, `NFR-STRAT-004` and `NFR-RUN-003` are active, and the fixed requirements have tests |
| M12 | Strategies: the missing Section 6 options and defaults, a real `basic_action` and `basic_computed` agreement, `validate` and `bench`, the Illustrious 18, the whole-shoe oracle and the perfect counter | `FR-ENGINE-011`, `FR-STRAT-017`..`026`, `FR-RUN-015`..`016` and `FR-IO-017`..`018` are active |
| M13 | Betting and funds: bettors, table limits, bankroll sessions, risk results | Every `BET` requirement is active |
| M14 | History and ML data: Excel summary, Parquet tables (declined early surrenders included), example notebook, Gymnasium environment | `FR-IO-019`..`024` and `FR-RUN-017`..`019` are active, first proof included |
| M15 | Visualizer: strategy chart, bets, bankroll and bankroll chart, small fixes | `FR-VIZ-008`..`013` are active |
| M16 | A trained player, in five steps: (1) a trainer for plays, (2) playing its model, (3) a table of bets, (4) a model of the next round's edge and bets sized from it, (5) tests with a bankroll | (1–2) `FR-STRAT-027`..`031`, (3) `FR-IO-030`, (4) `FR-BET-012`..`013` and (5) `FR-BET-014` are active |

M14 follows M13 because the table formats should change once, after the betting design is settled. Results from before the M11 fixes may change, and old runs need not stay replayable.

---

## 14. First experiments (ship these as `experiments/*.toml`)

1. **Card vs computed:** `book_card` vs `basic_computed` under the card's apparent rules (6D, S17, no DAS, no surrender) and under common casino rules. This measures what the card's simplifications cost.
2. **Rule sensitivity:** a `basic_computed` sweep over decks {1, 2, 6, 8} × S17/H17 × 3:2/6:5 × surrender {none, late} × DAS on/off. Answers which rules matter most.
3. **Mistake curve:** `noisy(basic_computed)` with error_rate ∈ {0, 0.01, 0.02, 0.05, 0.10, 0.20}.
4. **Beginner strategies:** `dealer_mimic` vs `random` vs `book_card`.
5. **Value of information:** `basic_computed` vs `oracle_hole` vs `oracle_shoe` (headline objective: `shoe`, `FR-STRAT-025`), each alone at the table, plus one table with an `oracle_shoe` and two `book_card` seats to measure its effect on the other players.
6. **Empirical basic strategy:** `explore(basic_computed)` over 100M+ rounds. The `ActionEV_s<i>_<strategy>` sheet should reproduce the computed chart.
7. **Seat position:** 7 seats all on `basic_computed`. Returns per seat should be equal within the CI (a correctness check).

---

## 15. Later phases

The original design constraints on Phase 1, with what has since been built.

**Phase 2: visual display (Tauri).** Built as M9, M10 and M15 (`docs/spec/viz.md`). The original outline: the Tauri backend will link `bj-core` directly and drive `Table` through the state machine in Section 5.1. It will step, pause, run at variable speed, and replay `events.jsonl` or `bjsim replay` output. It will show per-seat strategy overlays, such as highlighting the chart cell being used. Phase 1 requirement: the event stream and `replay` must contain enough information to draw any round exactly.

**Phase 3: betting strategies.** Built as M13 (`docs/spec/bet.md`); count-based play deviations are in M12. The original outline: a new `BetStrategy` trait (`fn bet(&mut self, ctx: &BetContext) -> f32`) that receives the bankroll, counts and history. Count-based play deviations would also come here (the `on_event` hook already exists). Output adds bankroll paths, risk of ruin, N0, SCORE and Kelly fractions. Phase 1 requirement: the bet is a field on `Hand`, not hard-coded to 1 outside the default bettor, and counts are already recorded.

**Phase 4: machine learning.** M14 delivers the data and a Gymnasium environment for playing decisions. The first proof is discovering basic strategy from outcomes; the owner's longer-term goal is to perform better than basic strategy. M16 trains a player on the perfect counter's EVs and plays it as a strategy ([ADR-0016](docs/decisions/0016-trained-player-from-counter-evs.md)), and sizes its bets from a model of the next round's edge. The original outline: train on the `decisions` table (supervised and offline RL), plus online RL through `bjsim.Env`. Trained policies will be loaded back as strategies, either through ONNX (`ort` crate) or as small custom Rust models (M16 chose the second). Phase 1 requirement: `decisions` includes the full state, legal-action mask, reference actions and outcome labels, and `Env` runs on the same engine code.

---

## 16. Confirmed assumptions

Confirmed by the owner on 2026-12-26.

1. The card's "8-3" row means hard 5–8.
2. Insurance is a separate 0.5-unit side bet, included in the seat's round net and reported separately.
3. "Return" in headline metrics means net per **initial** bet (the standard house-edge definition). Return per unit actually wagered is also reported.
4. Counting system: Hi-Lo only. Running count and true count are recorded.
5. Suits are not modeled.
