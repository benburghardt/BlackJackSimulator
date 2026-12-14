# ADR-0003 — An exhausted shoe reshuffles its discards mid-round

**Status:** accepted
**Date:** 2026-12-14
**Requirements:** FR-ENGINE-009

## Context

SPEC §5.2 says that reaching the cut card finishes the round, with a reshuffle
before the next one. It does not say what happens when a round needs more
cards than remain behind the cut card. With 1 deck at 0.75 penetration only 13
cards remain, and a round with splits can use them all. Before this decision
`Table::deal_card` panicked ("shoe is empty"). `rule_sensitivity.toml`
(SPEC §14.2, which includes 1 deck) crashed within 200k rounds. AGENTS.md
forbids panics in the public API for reachable states.

## Decision

When the shoe runs dry mid-round, the discard tray (every card of the shoe not
on the table) is shuffled into a new shoe and the round continues, as a casino
does. The shuffle is seeded from the exhausted shoe's card order, not from the
caller's RNG. The cut card goes to the front, so the next round starts with a
normal full shuffle. The Hi-Lo count restarts from the visible table cards.
If every card is on the table, a fresh shoe of `decks` decks is opened.

## Alternatives considered

| Option | Why not |
|---|---|
| Return a `BjError` and lower penetration for small shoes | Makes exhaustion rarer, not impossible. A long run can still die hours in, and SPEC §14.2 asks for 1-deck results. |
| Defer: drop decks = 1 from `rule_sensitivity` | Leaves the panic in place and drops a spec'd experiment. |
| Draw the reshuffle from the caller's shoe RNG | The table doesn't own that RNG (ADR-0001). Threading it into `deal_card` would change the RNG stream, and so every existing result. |
| Reject rule sets where exhaustion is possible | Worst-case card use with splits exceeds any small shoe, so this would ban 1–2 deck play outright. |

## Consequences

**Accepted costs:**
- The refill order is a deterministic function of the old shoe order, not an
  independent draw. It is statistically indistinguishable for simulation
  purposes, but it is not the caller's RNG.
- The rare path allocates (one `Vec` of table cards). The hot path is unchanged
  and `NFR-ENGINE-001` still holds.
- The fresh-shoe fallback briefly puts more than `decks` decks in play. That
  only happens when every card is already on the table.

**Gained:**
- No reachable panic on small shoes. Runs that never exhaust the shoe are
  bit-identical to before.
- `Table` stays `Clone`, and oracle look-ahead stays deterministic across a
  refill.

**Revisit when:** a continuous shuffling machine or Phase 2 visual replay
needs the discard tray as an explicit, displayable object.
