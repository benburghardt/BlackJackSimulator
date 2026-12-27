# ADR-0013 — The decisions table links decisions and marks what a model may see

**Status:** accepted
**Date:** 2026-12-27
**Requirements:** FR-IO-002, FR-IO-019, FR-IO-020, FR-IO-022

## Context

The tables are meant for training models outside the simulator, first to find
basic strategy from outcomes and then to beat it. Their formats change once, in
M14. A learner needs to know which decision follows from which, what each one
earned, how likely the policy was to choose it, and which columns it must not
look at. A split makes this harder: one decision is followed by two hands.

The owner approved recommended defaults for what the requirements left open.

## Decision

- **Links form a tree.** `decision_idx` orders a seat's decisions in a round and
  `prev_decision_idx` names the one each follows from. Both hands of a split
  point to the split.
- **Rewards sit where they are settled.** `out_reward` is what came in after a
  decision and before the next ones, and `out_return` adds the returns of
  everything that follows. The first decision's return is therefore the seat's
  whole round, and a split's covers every hand it made. Both are per initial bet,
  so rounds with different bets can be averaged.
- **Every kind of decision is a row of the same shape.** Insurance, even money
  and an offer of early surrender have their own `decision_kind` and action
  codes, and `allowed_mask` has one bit per code. Declining early surrender is
  code 10, since 9 already means "no play" in the hands table.
- **Each column has a role**, stored in the Parquet file. Outcome columns of the
  decisions table also start with `out_`, which CSV readers can use.
- **Folds follow what rounds share.** `fold` (0–9) is drawn from the seed per
  shoe, or per session when there is a bankroll. By convention fold 0 is for
  validation. This holds within a run and across runs with different seeds. Runs
  with one seed deal the same cards, possibly in different folds, so data to be
  pooled needs different seeds.

## Alternatives considered

| Option | Why not |
|---|---|
| Only the round's total on each row | Cannot be worked backwards: an early play would be judged by the random plays after it, and one split hand by the luck of the other |
| Next state stored in the row | Repeats most columns, and a split has two next states |
| Rewards in units | A count spread would make rounds at high counts weigh more in every average |
| One fold per chunk, sound even for runs with one seed | A small run has few chunks, so often no validation data |
| Folds by row or by round | Rounds of one shoe share its cards, and rounds of one session its bankroll, so validation data would resemble training data too closely |
| Roles in the documentation only | A script could not select features without a copied list |

## Consequences

**Accepted costs:**
- Files from before M14 have other columns and codes and cannot be combined
  with new ones.
- A split's value has to be summed over two following decisions.

**Gained:**
- Working backwards from outcomes needs only `out_reward` and the links.
- `action_prob` allows off-policy estimates without knowing the policy.

**Revisit when:** bets become decisions to learn. The bet is a feature here, and
has no row or probability of its own.
