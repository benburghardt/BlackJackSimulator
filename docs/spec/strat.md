# Strategy Specification

**Domain code:** `STRAT`
**Owns:** Strategy trait, chart loading and compilation, built-in strategies, EV calculator, oracles.
**Related:** [SPEC.md](../../SPEC.md) §6–7

## Context

Strategies define how each seat plays. They range from simple chart lookups to
oracles with full knowledge of the shoe. All strategies implement a common
trait so the engine is agnostic to their complexity. Chart strategies are
defined as TOML files and compiled to flat lookup tables at load time.

## Requirements

| ID | Summary | Status |
|---|---|---|
| `FR-STRAT-001` | Strategy trait with decide/insurance/even_money/privileges/on_event | active |
| `FR-STRAT-002` | Chart TOML format with hard/soft/pairs tables and cell codes | active |
| `FR-STRAT-003` | Charts compile to flat lookup; no hashing in hot path | active |
| `FR-STRAT-004` | book_card.toml transcription of SPEC §6.3 | active |
| `FR-STRAT-005` | DealerMimic: hit below 17, never doubles/splits/surrenders | active |
| `FR-STRAT-006` | RandomStrategy: uniform over legal actions | active |
| `FR-STRAT-007` | NoisyStrategy: error_rate probability of random other action | active |
| `FR-STRAT-008` | ExploreStrategy: first decision random, then follows base | active |
| `FR-STRAT-009` | bjsim strategy show prints chart grid | active |
| `NFR-STRAT-001` | CloneBox enables Box<dyn Strategy> cloning for oracle look-ahead | active |
| `FR-STRAT-010` | EV calculator: exact dealer outcome distribution with S17/H17, peek conditioning | active |
| `FR-STRAT-011` | EV calculator: player action EVs (stand, hit, double, surrender, split) | active |
| `FR-STRAT-012` | `basic_computed` generates a total-dependent chart cached by rules hash | active |
| `FR-STRAT-013` | `strategy compute` CLI serializes computed chart to TOML | active |
| `FR-STRAT-014` | `strategy diff` CLI shows cell differences between two charts | active |
| `NFR-STRAT-002` | Memoized by (composition, dealer/player state); chart computed once per rules hash | active |
| `FR-STRAT-015` | oracle_hole: sees hole card, picks highest-EV action per known dealer hand | active |
| `FR-STRAT-016` | oracle_shoe: brute-force tree search over own decisions via table cloning | active |
| `NFR-STRAT-003` | Privilege wiring: populate hole_card for HOLE_CARD, pass context for SHOE_ORDER | active |

### FR-STRAT-001 — Strategy trait with decide/insurance/even_money/privileges/on_event

**Status:** active

```rust
pub trait Strategy: Send + CloneBox {
    fn id(&self) -> &str;
    fn decide(&mut self, view: &DecisionView, rng: &mut SeatRng) -> Action;
    fn insurance(&mut self, view: &InsuranceView, rng: &mut SeatRng) -> bool;
    fn even_money(&mut self, view: &InsuranceView, rng: &mut SeatRng) -> bool;
    fn privileges(&self) -> Privileges;
    fn on_event(&mut self, event: &GameEvent);
}
```

`SeatRng` is `Xoshiro256PlusPlus`. Each seat gets its own RNG stream. The
`CloneStrategy` trait enables `Clone for Box<dyn Strategy>` via manual blanket
impl (no extra crate).

`Privileges` is a bitflag struct with `NONE`, `HOLE_CARD`, and `SHOE_ORDER`
variants. Privileged fields in `DecisionView` are populated only when
requested.

### FR-STRAT-002 — Chart TOML format with hard/soft/pairs tables and cell codes

**Status:** active

Charts have three sections: `[hard]` (rows 4–21), `[soft]` (rows 12–21), and
`[pairs]` (rows "A", "2"–"10"). Each row is an array of 10 cell codes
corresponding to dealer up-cards 2–T, A.

Cell codes: `H` (hit), `S` (stand), `Dh`/`D` (double else hit), `Ds` (double
else stand), `P` (split), `Ph` (split if DAS else hit), `Rh` (surrender else
hit), `Rs` (surrender else stand), `Rp` (surrender else split else hit).

Codes are resolved against `AllowedActions` at decide() time, handling rule
variations without per-rule pre-compilation.

### FR-STRAT-003 — Charts compile to flat lookup; no hashing in hot path

**Status:** active

`CompiledChart` stores flat arrays: `hard[18][10]`, `soft[10][10]`,
`pairs[10][10]`. Lookup order: pair table first (if pair, splitting allowed,
and cell is a split code), then soft table, then hard table. No hashing or
maps in the hot path.

A pair the table will not let split (the split limit, or no resplitting aces)
is played by its total: 9-9 stands as hard 18. `Rp` still surrenders first if
that is allowed. Seats and the `book_card` reference columns share this lookup.

Missing rows default to: Stand on hard 17+ and soft 19+, Hit otherwise.

### FR-STRAT-004 — book_card.toml transcription of SPEC §6.3

**Status:** active

Exact transcription of the card from SPEC §6.3, embedded via `include_str!`.
The `book_card()` convenience function compiles the chart from the embedded
TOML. Verified cell-for-cell by the transcription test.

### FR-STRAT-005 — DealerMimic: hit below 17, never doubles/splits/surrenders

**Status:** active

Hit below 17, stand on 17+. Respects `hit_soft_17` parameter. Never doubles,
splits, surrenders, or takes insurance.

### FR-STRAT-006 — RandomStrategy: uniform over legal actions

**Status:** active

Uniform over legal actions. Insurance/even-money with configurable
`p_insurance` probability (default 0.5).

### FR-STRAT-007 — NoisyStrategy: error_rate probability of random other action

**Status:** active

Wraps a base strategy. With `error_rate` probability, picks a uniformly
random *other* legal action instead of the base action.

### FR-STRAT-008 — ExploreStrategy: first decision random, then follows base

**Status:** active

First decision of each hand is random (detected via `num_cards == 2`), then
follows the base strategy. Stateless — no per-hand tracking needed.

### FR-STRAT-009 — bjsim strategy show prints chart grid

**Status:** active

`bjsim strategy show <id|path>` prints the chart as a formatted terminal grid
with hard, soft, and pairs sections.

### NFR-STRAT-001 — CloneBox enables `Box<dyn Strategy>` cloning for oracle look-ahead

**Status:** active

Manual blanket impl: `CloneStrategy` trait with `clone_box() -> Box<dyn
Strategy>`, then `impl Clone for Box<dyn Strategy>`. Enables oracle strategies
to clone the table including seated strategies.

### FR-STRAT-010 — EV calculator: exact dealer outcome distribution with S17/H17, peek conditioning

**Status:** active

Exact dealer outcome probabilities for all final totals (17–21, bust). Supports
S17 and H17. Peek conditioning: when the dealer has shown Ace (or 10) and
peeked for BJ, the hole card value that would make BJ is excluded and
probabilities renormalized.

Memoized by `(Composition, DealerState)` so oracle strategies with different
compositions get separate cache entries.

### FR-STRAT-011 — EV calculator: player action EVs (stand, hit, double, surrender, split)

**Status:** active

Computes optimal EV for each player action: stand, hit, double, surrender,
split. Hit uses recursive optimal play (choose best of stand/hit at each
draw). Double draws exactly one card at 2× stakes. Surrender = −0.5.

Under US peek these EVs assume the peek found no dealer blackjack. Early
surrender is chosen before the peek, so its −0.5 is weighed against EVs that
include losing one bet to a dealer blackjack.

Split approximation: EV(one post-split hand) × 2. See D-003.

Composition is NOT updated on player draws (D-004). Player cache keys on
`(PlayerState, up_value)`.

### FR-STRAT-012 — `basic_computed` generates a total-dependent chart cached by rules hash

**Status:** active

`BasicComputedStrategy` computes the optimal total-dependent chart from rules
at construction time, then delegates to a `ChartStrategy`. Process-level cache
keyed by rules hash avoids recomputation across threads.

### FR-STRAT-013 — `strategy compute` CLI serializes computed chart to TOML

**Status:** active

`bjsim strategy compute --rules <rules.toml> -o <out.toml>` generates a
computed basic strategy chart and writes it as TOML. Accepts both experiment
config files and standalone rules files.

### FR-STRAT-014 — `strategy diff` CLI shows cell differences between two charts

**Status:** active

`bjsim strategy diff <a> <b> [--rules <rules.toml>]` loads two charts and
prints all cells that differ, organized by section (hard/soft/pairs).

### NFR-STRAT-002 — Memoized by (composition, dealer/player state); chart computed once per rules hash

**Status:** active

Dealer cache: `HashMap<(Composition, DealerState), DealerDist>`. Player cache:
`HashMap<(PlayerState, u8), f64>`. Chart computed once per rules hash via a
process-level `LazyLock<Mutex<HashMap>>`.

### FR-STRAT-015 — oracle_hole: sees hole card, picks highest-EV action per known dealer hand

**Status:** active

Sees the dealer's hole card. For each decision, builds the dealer outcome
distribution from the known two-card dealer hand via `dealer_dist_known_hole`,
then evaluates all allowed actions using the existing EV functions and picks the
highest. Two modes:

- **Approx**: uses start-of-shoe composition minus visible cards. Cacheable.
- **Exact**: uses live `remaining_by_value` from the view, minus the hole card,
  which that visible composition still counts as unseen (`FR-ENGINE-002`).

Insurance/even-money: accepts exactly when the hole card reveals dealer BJ.

When the hole card is `None` (ENHC rules — no hole card dealt yet), falls back
to probabilistic `dealer_dist` with peek conditioning, like basic strategy.

Privileges: `HOLE_CARD`.

### FR-STRAT-016 — oracle_shoe: brute-force tree search over own decisions via table cloning

**Status:** active

Knows the entire remaining shoe order. For each decision, clones the
table + all strategies + seat RNGs, then searches all legal actions recursively.
At the oracle's own subsequent decision points: searches all actions. At other
seats: uses their real strategies. Returns the action with the highest net.

Tie-break order: Stand > Hit > Double > Split > Surrender. At most one
oracle_shoe per table (enforced by the config loader; nested oracles would
recurse without bound).

Insurance/even-money: checks the hole card for dealer BJ (available via
table clone).

Privileges: `HOLE_CARD | SHOE_ORDER`. Context provided via `set_oracle_context`
before each decision call.

### NFR-STRAT-003 — Privilege wiring: populate hole_card for HOLE_CARD, pass context for SHOE_ORDER

**Status:** active

The driver loop in `chunk.rs` populates privileged view fields before each
`decide()`/`insurance()`/`even_money()` call:

- `HOLE_CARD` or `SHOE_ORDER`: sets `view.hole_card = table.dealer_hole_card()`
- `SHOE_ORDER`: builds `OracleContext` from cloned table + strategies + RNGs,
  calls `set_oracle_context()` on the strategy

`SHOE_ORDER` implies `HOLE_CARD` data population (D-006).

## Out of scope

- Count-based play deviations — Phase 3
- ML-trained policies — Phase 4
