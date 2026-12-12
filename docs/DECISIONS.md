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
