# Strategy Specification

**Domain code:** `STRAT`
**Owns:** Strategy trait, chart loading and compilation, built-in strategies, EV calculator, oracles.
**Related:** [SPEC.md](../../SPEC.md) §6–7

## Context

Strategies define how each seat plays. They range from simple chart lookups to
oracles with full knowledge of the shoe. All strategies implement a common
trait so the engine is agnostic to their complexity. Chart strategies are
defined as TOML files and compiled to flat lookup tables at load time.

Requirements will be written when M2 implementation begins.

## Out of scope

- Count-based play deviations — Phase 3
- ML-trained policies — Phase 4
