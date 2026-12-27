# Implementation Decisions

Choices made when SPEC.md was ambiguous. Per §0: "choose the option that keeps
the engine deterministic, fast and observable, and record the decision here."

This file is append-only. Each entry records what the ambiguity was, what was
chosen, and why.

---

## D-001 — book_card DD interpretation (SPEC §6.3)

**Date:** 2026-12-11
**Context:** The book card uses `DD` without specifying fallback when doubling
isn't allowed. The card has no surrender cells.
**Decision:** `DD` on A-7 becomes `Ds` (double if allowed, otherwise stand).
Every other `DD` becomes `Dh` (double if allowed, otherwise hit). This matches
the spec's interpretation in §6.3.

## D-002 — book_card "8-3" row (SPEC §6.3)

**Date:** 2026-12-11
**Context:** The card labels one row "8-3". This could mean hard 8 through
hard 3, or specifically the hand 8+3=11.
**Decision:** Read as hard 5–8 (all hit). This matches the spec's
interpretation in §6.3.

## D-003 — Split EV approximation (§7)

**Date:** 2026-12-14
**Context:** Exact split EV requires modeling all resplit branches.
**Decision:** Approximate as EV(one post-split hand) × 2, no resplit modeling.
Matches standard basic strategy generators.
**ADR:** [0002-split-ev-approximation](decisions/0002-split-ev-approximation.md)

## D-004 — Composition model for basic strategy (§7)

**Date:** 2026-12-14
**Context:** EV calculations could track exact composition changes per player
draw, or use a fixed composition.
**Decision:** Fixed composition = full shoe − 3 visible cards (player's two +
dealer up). Not updated on player draws. Standard simplification used by
published generators.

## D-005 — Oracle context via Strategy trait method (§6.5–6.6)

**Date:** 2026-12-14
**Context:** `oracle_shoe` needs a full table clone + other-seat strategies +
RNGs to run recursive tree search. The context can't live in `DecisionView`
(bj-core can't depend on bj-strategy). Alternatives considered: `Box<dyn Any>`
(loses type safety), downcasting in the driver (couples bj-sim to concrete
types).
**Decision:** Add a default-noop `set_oracle_context(&mut self, ctx:
OracleContext)` method to the `Strategy` trait. `OracleContext` lives in
bj-strategy. The driver calls it before each decision for SHOE_ORDER
strategies. Non-oracle strategies ignore it via the default.

## D-006 — SHOE_ORDER implies HOLE_CARD (§6.6)

**Date:** 2026-12-14
**Context:** A strategy that knows the entire shoe order inherently knows the
dealer's hole card.
**Decision:** The driver populates `view.hole_card` for strategies with either
`HOLE_CARD` or `SHOE_ORDER` privilege. This avoids requiring oracle_shoe to
re-derive the hole card from the shoe position.

## D-007 — Sweep seeding and expansion (§8.1–8.2)

**Date:** 2026-12-14
**Context:** §8.2 names `hash(master_seed, config_hash, k)`; the implementation
used `hash(master_seed, k)`. Sweep points need distinct, replayable streams.
**Decision:** Seed by `config_id`; point 0 keeps the master seed. Expand at
the TOML level so every point stores its own config. Chosen by the owner.
**ADR:** [0004-sweep-expansion-and-seeding](decisions/0004-sweep-expansion-and-seeding.md)

## D-008 — Sweep enumeration order (§8.1)

**Date:** 2026-12-14
**Context:** §8.1 does not order sweep points. The TOML table's key order
depends on crate features.
**Decision:** Keys are sorted lexicographically; the last key varies fastest;
`config_id` is the position in that order. This is deterministic regardless
of how the TOML parser orders tables.

## D-009 — One workbook per sweep holds Sweep and Config only (§9.4)

**Date:** 2026-12-14
**Context:** §9.4 asks for "a single workbook for a whole sweep" but its other
sheets are per run (one seat set, one rule set).
**Decision:** The sweep workbook has `Sweep` (one row per point × seat) and
`Config` (the sweep TOML). Points skip the per-situation accumulators. A
point's detail can be had by running it as a plain experiment.

## D-010 — Env: agent declines insurance; rounds without an agent decision are skipped (§11)

**Date:** 2026-12-14
**Context:** §11 specifies `reset()` advancing "to the next NeedDecision for
the agent seat" and does not cover insurance or rounds that end at the deal.
**Decision:** Only play decisions are exposed; the agent declines insurance
and even money. `reset()` deals on past rounds that end before the agent acts
and accumulates them in `skipped_rounds`/`skipped_net`. `obs` is `None` when
`done`.

## D-011 — Shoe exhausted mid-round (§5.2)

**Date:** 2026-12-14
**Context:** §5.2 covers the cut card but not running out of cards; the engine
panicked with small shoes.
**Decision:** Reshuffle the discards into a new shoe and continue the round;
open a fresh shoe if every card is on the table. Chosen by the owner.
**ADR:** [0003-shoe-exhaustion-reshuffles-discards](decisions/0003-shoe-exhaustion-reshuffles-discards.md)

## D-012 — Event log written after the run, not by an observer (§5.4)

**Date:** 2026-12-14
**Context:** §5.4 describes a `JsonlEventLog` observer; §15 has the visualizer
replay `events.jsonl` or `bjsim replay` output.
**Decision:** `events.jsonl` is regenerated from the config once the run is
done, and the visualizer opens a run's manifest instead of `replay` output.
**ADR:** [0007-replay-by-regeneration](decisions/0007-replay-by-regeneration.md)

## D-013 — A split hand's start class is its original pair (§9.1)

**Date:** 2026-12-26
**Context:** §9.1 gives `start_class` as e.g. `P8` but does not say what a hand
made by a split starts as.
**Decision:** Every hand made by a split or resplit keeps the class of the pair
it came from. `p_card1` and `p_card2` are the hand's own cards. See `FR-IO-001`.

## D-014 — Excel takes one situation sample per seat-round (§8.3, §9.4)

**Date:** 2026-12-26
**Context:** A split seat has several hands in one round, and §8.3 does not say
how they enter the (start class × dealer up) accumulators.
**Decision:** Each seat-round is one sample, in the cell of the original two
cards, valued at the total net of all its hands without insurance. See
`FR-IO-011` and `FR-IO-012`.

## D-015 — `original_bet_only` caps the seat, on hand 0 (§4, §5.3)

**Date:** 2026-12-26
**Context:** §5.3 says only the original unit is lost to an ENHC dealer
blackjack, but not which split hand carries it or whether hands that already
busted count.
**Decision:** The cap is one original bet per seat and covers busted hands.
Hand 0 carries the loss and the others net 0. See `FR-ENGINE-005`.

## D-016 — `illustrious_18` compares the exact true count with its indices (§6.5)

**Date:** 2026-12-26
**Context:** The source of the indices has the player act when the true count
"equals or exceeds" the index, but does not say how to turn a fractional count
into a whole one. Flooring, truncating and rounding differ, most of all below 0.
The Wizard of Odds page that reprints the indices rounds 1.75 up to 2 in an
example, "to keep it simple", but gives no general rule.
**Decision:** Compare the simulator's unrounded true count. For whole-number
indices this is the same as flooring it, which later writers report as the usual
convention for them. A surrender or a split in basic strategy comes before any
deviation. See `FR-STRAT-024`.
