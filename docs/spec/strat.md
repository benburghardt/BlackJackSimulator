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

### FR-STRAT-001 Strategy trait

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

### FR-STRAT-002 Chart TOML format

Charts have three sections: `[hard]` (rows 4–21), `[soft]` (rows 12–21), and
`[pairs]` (rows "A", "2"–"10"). Each row is an array of 10 cell codes
corresponding to dealer up-cards 2–T, A.

Cell codes: `H` (hit), `S` (stand), `Dh`/`D` (double else hit), `Ds` (double
else stand), `P` (split), `Ph` (split if DAS else hit), `Rh` (surrender else
hit), `Rs` (surrender else stand), `Rp` (surrender else split else hit).

Codes are resolved against `AllowedActions` at decide() time, handling rule
variations without per-rule pre-compilation.

### FR-STRAT-003 Compiled chart lookup

`CompiledChart` stores flat arrays: `hard[18][10]`, `soft[10][10]`,
`pairs[10][10]`. Lookup order: pair table first (if pair, splitting allowed,
and cell is a split code), then soft table, then hard table. No hashing or
maps in the hot path.

Missing rows default to: Stand on hard 17+ and soft 19+, Hit otherwise.

### FR-STRAT-004 book_card.toml

Exact transcription of the card from SPEC §6.3, embedded via `include_str!`.
The `book_card()` convenience function compiles the chart from the embedded
TOML. Verified cell-for-cell by the transcription test.

### FR-STRAT-005 DealerMimic

Hit below 17, stand on 17+. Respects `hit_soft_17` parameter. Never doubles,
splits, surrenders, or takes insurance.

### FR-STRAT-006 RandomStrategy

Uniform over legal actions. Insurance/even-money with configurable
`p_insurance` probability (default 0.5).

### FR-STRAT-007 NoisyStrategy

Wraps a base strategy. With `error_rate` probability, picks a uniformly
random *other* legal action instead of the base action.

### FR-STRAT-008 ExploreStrategy

First decision of each hand is random (detected via `num_cards == 2`), then
follows the base strategy. Stateless — no per-hand tracking needed.

### FR-STRAT-009 bjsim strategy show

`bjsim strategy show <id|path>` prints the chart as a formatted terminal grid
with hard, soft, and pairs sections.

### NFR-STRAT-001 CloneBox

Manual blanket impl: `CloneStrategy` trait with `clone_box() -> Box<dyn
Strategy>`, then `impl Clone for Box<dyn Strategy>`. Enables oracle strategies
to clone the table including seated strategies.

## Out of scope

- Count-based play deviations — Phase 3
- ML-trained policies — Phase 4
- EV calculator, `basic_computed`, oracles — M6/M7
