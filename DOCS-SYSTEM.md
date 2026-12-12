# Documentation System

How this documentation set works. Read once, then follow the rules.

## Five rules

1. **Maps, not mirrors.** If a reader could learn it by reading the code, don't
   write it down. Document intent, constraints, boundaries, and location —
   never method signatures or file inventories.
2. **One fact, one place.** If a detail appears in two files, one of them is
   already wrong. Cross-reference by ID instead of copying.
3. **IDs are permanent.** Once assigned, an ID is never reused, renumbered, or
   deleted. Retired requirements get `status: removed`, not a gap in the
   sequence.
4. **Degrade gracefully.** The minimum valid setup is `README.md` +
   `docs/spec/index.md`. Add files when a project earns them, not upfront.
5. **Update on completion.** Docs change when a feature lands, not
   continuously. A work item is not done until its durable knowledge has been
   promoted into the permanent docs.

## File map

| File | Answers | Changes when |
|---|---|---|
| `README.md` | What is this, how do I run it? | Setup or scope changes |
| `AGENTS.md` | Where does everything live, what are the rules? | Structure or conventions change |
| `docs/architecture.md` | How is the system shaped, and why? | Boundaries move |
| `docs/interfaces.md` | What is the front/back contract? | An endpoint changes |
| `docs/spec/index.md` | What IDs exist, what routes exist? | A requirement or route is added |
| `docs/spec/<domain>.md` | What must this capability do? | Behavior changes |
| `docs/decisions/NNNN-*.md` | Why did we choose this? | Never — append-only |
| `docs/gotchas.md` | What surprised us? | Something costs >30 min to diagnose |
| `docs/work/*.md` | What is in flight right now? | Constantly; deleted on completion |

## ID conventions

| Prefix | Meaning | Example |
|---|---|---|
| `FR-<DOMAIN>-<NNN>` | Functional requirement | `FR-ENGINE-003` |
| `NFR-<DOMAIN>-<NNN>` | Non-functional requirement | `NFR-ENGINE-001` |
| `ADR-<NNNN>` | Architecture decision record | `ADR-0001` |
| `GOT-<NNN>` | Gotcha entry | `GOT-012` |
| `WRK-<NNNN>` | Work item | `WRK-0042` |

Domains are short uppercase capability names (`ENGINE`, `STRAT`, `RUN`).
Register every domain in `docs/spec/index.md` before using it.

## The traceability chain

This is the mechanism that replaces a hand-maintained method inventory. The
code points back at the docs, so the links move with refactors instead of
going stale.

```
docs/spec/engine.md        ### FR-ENGINE-003
docs/interfaces.md         bjsim run  →  FR-RUN-001
crates/bj-core/src/...     // [FR-ENGINE-003]
crates/bj-core/tests/...   #[test] fn fr_engine_003_...
git commit                 feat(core): hand evaluation [FR-ENGINE-003]
```

Then a single command answers "where does this behavior live?":

```bash
grep -rn "\[FR-ENGINE-003\]" .
```

**Tag format is load-bearing.** Always `[FR-ENGINE-003]` with square brackets, so
grep never matches prose that merely mentions the ID. Tag the smallest
meaningful unit — a function or a block, not a whole file. One tag per
implementation site; do not tag every line that participates.

## What does NOT belong in these docs

- Function signatures, parameter lists, return types — the code has these
- File-by-file or method-by-method inventories — this is the failure mode this
  system exists to avoid
- Anything a type system, schema, or test already enforces
- Tutorials for the language, framework, or tooling
- Changelogs of doc edits — git has these

## Maintenance contract

When a feature lands:

1. Spec updated or new `FR-` IDs added, with status set
2. `docs/interfaces.md` updated if any endpoint changed
3. Implementation tagged with its IDs
4. Tests named with their IDs
5. Work item's durable content promoted (decisions → ADR, surprises →
   gotchas), then the work item file deleted

If a doc is wrong, fixing it takes priority over adding to it.
