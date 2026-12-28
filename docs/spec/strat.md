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
| `FR-STRAT-008` | ExploreStrategy: first play on the original hand random, then follows base | active |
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
| `NFR-STRAT-004` | EV calculator and generated charts are validated against simulation | active |
| `FR-STRAT-017` | Each seat can set insurance to never, always or a probability | active |
| `FR-STRAT-018` | explore scope is the first decision or every decision | active |
| `FR-STRAT-019` | random takes insurance half the time unless told otherwise | active |
| `FR-STRAT-020` | dealer_mimic follows the table's soft-17 rule unless told otherwise | active |
| `FR-STRAT-021` | noisy and explore can configure their base strategy | active |
| `FR-STRAT-022` | A chart used under rules it does not apply to gives a warning | active |
| `FR-STRAT-023` | Loading a chart reports the rows filled in by default | active |
| `FR-STRAT-024` | Illustrious 18: play deviates from basic strategy by the Hi-Lo true count | active |
| `FR-STRAT-025` | Whole-shoe oracle plays the best game for a known card order | active |
| `FR-STRAT-026` | Perfect counter plays by the exact composition of the unseen cards | active |
| `FR-STRAT-027` | A trainer script learns a player from the perfect counter's EVs | active |
| `FR-STRAT-028` | A trained model is one plain file that says what it was trained for | active |
| `FR-STRAT-029` | A trained model file plays as a strategy | active |
| `FR-STRAT-030` | A run records the model it played, and replays only with that one | active |
| `FR-STRAT-031` | The trained player plays almost as well as the perfect counter | active |

### FR-STRAT-001 — Strategy trait with decide/insurance/even_money/privileges/on_event

**Status:** active

One trait covers everything a player at a seat decides during a round: each
play, insurance and even money. A strategy sees only what the player could see,
and draws random numbers from a stream of its own seat.

A strategy that needs more must ask for it through its privileges: the hole
card, or the order of the shoe (`NFR-STRAT-003`). No other strategy can reach
them.

`on_event` is a hook for strategies that follow the event stream. No driver
calls it yet, and no built-in strategy needs it: the count and the unseen cards
come with every decision.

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

### FR-STRAT-008 — ExploreStrategy: first play on the original hand random, then follows base

**Status:** active

The first play on the original two cards is random, then the base strategy
plays, split hands included. `scope` can widen this (`FR-STRAT-018`). Insurance
and even money are always the base strategy's.

### FR-STRAT-009 — bjsim strategy show prints chart grid

**Status:** active

`bjsim strategy show <id|path>` prints the chart as a formatted terminal grid
with hard, soft, and pairs sections, each cell under its up-card.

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
Python lists the EVs behind every chart cell (`bjsim.chart_evs`).

Under ENHC the EVs include losing to a dealer blackjack, which beats every hand
asked to act, 21 included. With `enhc_lose = all` it takes every bet; with
`original_bet_only` it takes one, so a double or split gets its added bet back
(`FR-ENGINE-005`). Late surrender is never offered under ENHC.

Under US peek these EVs assume the peek found no dealer blackjack. Early
surrender is chosen before the peek, so its −0.5 is weighed against EVs that
include losing one bet to a dealer blackjack.

Split approximation: EV(one post-split hand) × 2. See D-003.

Composition is NOT updated on player draws (D-004). Player cache keys on
`(PlayerState, up_value)`.

### FR-STRAT-012 — `basic_computed` generates a total-dependent chart cached by rules hash

**Status:** active

The optimal total-dependent chart is computed from the table's rules when the
experiment is loaded, and played like any other chart. Seats, threads and sweep
points with the same rules share one computation (`NFR-STRAT-002`).

A hard total has one cell for several two-card hands. Each action's EV is
averaged over the hands played by that row, weighted by how often they are
dealt against the up-card; a pair that is split is left out, having its own row.

### FR-STRAT-013 — `strategy compute` CLI serializes computed chart to TOML

**Status:** active

`bjsim strategy compute --rules <rules.toml> -o <out.toml>` generates a
computed basic strategy chart and writes it as TOML. `-o` is short for
`--output`. Accepts both experiment config files and standalone rules files, with
or without a `[rules]` heading.

**Constraints:**
- Rules left out of either kind of file take the defaults of an experiment. A key
  that is no rule is an error.
- An experiment whose `[sweep]` varies a rule is refused with what to do instead,
  since it has several sets of rules. Any other sweep is no obstacle.

### FR-STRAT-014 — `strategy diff` CLI shows cell differences between two charts

**Status:** active

`bjsim strategy diff <a> <b> [--rules <rules.toml>]` loads two charts and
prints all cells that differ, organized by section (hard/soft/pairs). `--rules`
takes the files that `FR-STRAT-013` does.

### NFR-STRAT-002 — Memoized by (composition, dealer/player state); chart computed once per rules hash

**Status:** active

Dealer cache: `HashMap<(Composition, DealerState), DealerDist>`. Player cache:
`HashMap<(PlayerState, u8), f64>`. Chart computed once per rules hash via a
process-level `LazyLock<Mutex<HashMap>>`. The hash covers every rule that can
change the chart, `enhc_lose` included.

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

Asked about early surrender, it weighs giving up half a bet against what follows
a refusal: a dealer blackjack then costs the bet, less what insurance pays if the
seat will take it (`FR-STRAT-017`).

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

`noisy` and `explore` can wrap it. A wrapped oracle counts toward the limit, and
plans each round as if the wrapper added no random plays.

Insurance/even-money: taken exactly when the hole card gives the dealer BJ.

Privileges: `HOLE_CARD | SHOE_ORDER`. Context provided via `set_oracle_context`
before each decision call.

### NFR-STRAT-003 — Privilege wiring: populate hole_card for HOLE_CARD, pass context for SHOE_ORDER

**Status:** active

Whatever drives the table (a run, a replay or the visualizer) populates the
privileged view fields before each `decide()`/`insurance()`/`even_money()` call:

- `HOLE_CARD` or `SHOE_ORDER`: sets `view.hole_card = table.dealer_hole_card()`
- `SHOE_ORDER`: builds `OracleContext` from cloned table + strategies + RNGs,
  calls `set_oracle_context()` on the strategy

`SHOE_ORDER` implies `HOLE_CARD` data population (D-006).

### NFR-STRAT-004 — EV calculator and generated charts are validated against simulation

**Status:** active

The three validations of SPEC §7 run as statistical tests, at least as large
and as strict as given there. They are slow, so they are ignored by default.

**Constraints:**
- The `explore` comparison (SPEC §7, validation 3) covers every cell and every
  action, splits included: only the play on the original two cards is random,
  and the chart plays the hands after a split (`FR-STRAT-018`). A second,
  sharper test plays every action of every cell on the same shoes.
- With one or two decks, a few computed cells are not the best play or differ
  from the published chart, because drawn cards are not removed from the shoe
  ([ADR-0010](../decisions/0010-limits-of-the-ev-approximation.md)). The tests
  list each such cell, and any other fails them. One pair differs because a
  chart cannot say "surrender, else do not split" (`FR-STRAT-003`).
- Four to six decks have no exceptions. Eight decks differ from the published
  chart in one cell, a tie.

### FR-STRAT-017 — Each seat can set insurance to never, always or a probability

**Status:** active

A seat's insurance setting is `"never"`, `"always"` or `{ p = 0.x }` (SPEC
§6.5) and overrides what its strategy would do. Without it, every strategy
declines insurance except the oracles, `random` (`FR-STRAT-019`) and the
count-based strategies below.

Strategies that weigh declining early surrender against what follows count the
insurance the setting will take (`FR-STRAT-015`, `FR-STRAT-025`,
`FR-STRAT-026`).

It does not govern even money, and giving a seat both `insurance` and
`p_insurance` is an error at load.

### FR-STRAT-018 — explore scope is the first decision or every decision

**Status:** active

`scope = "all"` randomizes every play of the round. The data for discovering
basic strategy uses it (`FR-IO-020`).

`scope = "first_decision"`, the default, randomizes only the first
play on the original two cards, then follows `base`, on split hands too. This
matches the one sample per round that `ActionEV_s<i>_<strategy>` takes (D-014).

### FR-STRAT-019 — random takes insurance half the time unless told otherwise

**Status:** active

`p_insurance` defaults to 0.5 in an experiment file (SPEC §6.5).

### FR-STRAT-020 — dealer_mimic follows the table's soft-17 rule unless told otherwise

**Status:** active

`hit_soft_17` defaults to the table's `dealer_hits_soft_17` (SPEC §6.5).

### FR-STRAT-021 — noisy and explore can configure their base strategy

**Status:** active

Parameters for the base strategy of `noisy` or `explore` can be given in the
experiment file and reach it.

### FR-STRAT-022 — A chart used under rules it does not apply to gives a warning

**Status:** active

A chart file's `applies_to` (SPEC §6.2) is compared with the active rules, and
each mismatch gives a warning naming the rule and both values. The run
continues.

### FR-STRAT-023 — Loading a chart reports the rows filled in by default

**Status:** active

When a chart file leaves rows out, the user is told which rows took the
defaults of `FR-STRAT-003`.

### FR-STRAT-024 — Illustrious 18: play deviates from basic strategy by the Hi-Lo true count

**Status:** active

Plays basic strategy except for the 18 published Hi-Lo deviations known as the
Illustrious 18, each applied when the true count reaches its index. One of the
18 is taking insurance.

**Constraints:**
- The indices are transcribed from Schlesinger's *Blackjack Attack*, cited
  beside them. Under rules they do not cover, the strategy still runs, with a
  warning.
- Uses only the count a player at the table would have.
- The strategy is `illustrious_18`. Its basic strategy is `basic_computed` for
  the rules in play.
- A deviation is played when the unrounded true count of `FR-ENGINE-002` equals
  or exceeds its index, or, for the five hands that basic strategy stands on,
  when it is below. With whole-number indices this is the same as flooring the
  count (D-016).
- Where basic strategy surrenders or splits, that comes first.
- Even money follows the insurance index: at a 3:2 payout it is the same bet.
- The indices cover 4 to 6 decks, S17, double after split and a dealer who
  peeks. The sources give the same numbers for 4 and for 6 decks.

**Acceptance:** Each deviation has a test on either side of its index.

**Notes:** The gain over `basic_computed` per round at flat bets, with six decks,
late surrender, double after split, 75% penetration and one seat (standard
errors in brackets). It is about a quarter of what `FR-STRAT-026` gains.

| | From play | From insurance | Total |
|---|---|---|---|
| S17 | 0.00056 (0.00002) | 0.00012 (0.00001) | 0.00067 (0.00002) |
| H17, not covered | 0.00044 (0.00002) | 0.00012 (0.00001) | 0.00056 (0.00002) |

These are expected values from about 345,000 rounds. Under S17, the results of
400 million rounds for each strategy agree: 0.00070 (0.00008). Both measurements
are ignored release tests.

**Depends on:** `FR-STRAT-012`

### FR-STRAT-025 — Whole-shoe oracle plays the best game for a known card order

**Status:** active

**Owner's intent:** an oracle that knows every card in the shoe and its order,
and plays the theoretically perfect game for that arrangement. It serves as
the ceiling other strategies are compared with, and as a source of ML
training data.

`oracle_shoe` (`FR-STRAT-016`) takes an `objective`:

- `"round"` (the default): the best net for the current round.
- `"shoe"`: the best total net for its seat from the current position to the
  cut card. An optional `round_cost` (default 0) is subtracted for each round
  played. At the right cost, about the average it then achieves, this finds
  the plan with the highest average per round.

**Constraints:**
- `shoe` is the headline oracle in comparisons, by the owner's choice,
  including the shipped value-of-information experiments (`FR-RUN-014`).
- `shoe` is the ceiling per shoe, not strictly per round, so results report
  both net per round and net per shoe. A shoe cut short by the end of a chunk
  is left out of the per-shoe figure, and with a bankroll there is none
  (`FR-BET-006`).
- For `shoe`, quote the confidence interval per shoe. The one per round treats
  rounds as independent, but the plan trades the rounds of a shoe against each
  other.
- A round that ends at or past the cut ends the plan: the next shoe is unknown.
  So does one that runs out of cards and reshuffles (`FR-ENGINE-009`), though
  the oracle foresees the refilled cards for the rest of that round.
- The plan is kept for the shoe, and solved again if play is not where the
  plan expected.
- An unknown objective is rejected at load. So is `shoe` at a table with a
  `random`, `noisy` or `explore` seat, or any other whose answers do not follow
  from its view alone, such as one with `insurance = { p = 0.x }`. The oracle's
  own seat counts: `noisy` or `explore` around a `shoe` oracle is rejected too.
  The limit of one oracle per table stays.
- `round_cost` is 0 or more, and is rejected without `shoe`.
- With unlimited funds and bets it does not choose itself, the plan counts every
  round's bet as equal, so its nets and `round_cost` are per unit bet, and
  changing the bet mid-shoe does not spoil it.
- Choosing its own bets, and playing `shoe` from a bankroll, are `FR-BET-011`,
  which also says which tables with a bankroll are rejected. `round` looks ahead
  with the seats' real bets and funds and is allowed at any of them.
- Under either objective, the look-ahead gives other seats the same view they
  get in play, hole card included for a seat allowed to see it.
- The look-ahead asks the oracle's own seat about insurance and even money too,
  so a seat that overrides its oracle's answer (`FR-STRAT-017`) is planned for
  as it will play.

**Acceptance:**
- Equals brute force on at least 1,000 random small shoes.
- Equals the owner's example program, at a fixed 1-unit bet, on committed
  fixture shoes.
- Heads-up with no `round_cost`, the `shoe` total is never below `round`'s on
  the same shoe.
- Results are identical for any thread count (`NFR-RUN-002`).

**Depends on:** `FR-STRAT-016`
**Decision:** [ADR-0009](../decisions/0009-oracle-shoe-objective-and-counter-split-ev.md),
with prototype results

### FR-STRAT-026 — Perfect counter plays by the exact composition of the unseen cards

**Status:** active

**Owner's intent:** the theoretical best a card counter can do. It knows the
exact composition of every card it has not seen, but no future card and not
the dealer's face-down card, and plays by probability.

`perfect_counter` picks the legal action with the highest expected value given
the unseen composition: the undealt cards, the burn cards and the hidden hole
card together (`FR-ENGINE-002`).

**Constraints:**
- Each card drawn while evaluating is removed from the composition. After a
  peek, both the player's draws and the dealer's hand are conditioned on the
  dealer not having blackjack. Early surrender is weighed before the peek,
  where declining it keeps the right to a worthwhile insurance bet, or to
  whatever the seat's own setting does instead (`FR-STRAT-017`).
- It takes insurance exactly when the chance of a ten is above 1/3, and even
  money when (1 − p) × blackjack payout is below 1, where p is the chance of a
  dealer blackjack.
- Split EV is exact, resplits included, for a fixed way of playing the hands
  after the split. It ignores that later hands can adapt to cards seen in
  earlier ones, so it slightly undervalues splitting. Play itself is
  re-evaluated at every decision.
- It has its own EV calculation. The `basic_computed` one keeps the
  composition fixed (D-003, D-004) and stays as it is.
- The fixed play after a split is the better of splitting again whenever
  possible and never doing so.
- Only affordable actions are valued (`FR-BET-007`). When the funds may not
  cover every later split and double, the split's value is that of the best
  fixed play they do cover, which slightly undervalues it.
- ENHC is supported. A dealer blackjack counts as losing every bet, or one bet
  for the seat under `original_bet_only`.
- The decision view tells it how many hands its seat holds, which limits
  further splits.
- The EV of every legal action is available to other code, for training labels
  (`FR-IO-020`).
- When the unseen cards run out while evaluating, the hand stands as it is. The
  engine would reshuffle the discards (`FR-ENGINE-009`), so values near the end
  of a very deep shoe are approximate.

**Acceptance:**
- Non-pair EVs match the published
  [six-deck S17 table](https://wizardofodds.com/games/blackjack/appendix/9/6ds17r4/)
  within 0.00001.
- Split EVs equal enumeration of the same fixed policy within 1e-9 on tiny
  shoes.
- Swapping the hidden hole card with an undealt card never changes a decision.
- Insurance follows the rule above on either side of 1/3.

**Notes:** The gain over `basic_computed`, in expectation per round, with six
decks, late surrender, double after split, 75% penetration and one seat (about
345,000 rounds each, standard errors in brackets):

| | From play | From insurance |
|---|---|---|
| S17 | 0.00219 (0.00003) | 0.00023 (0.00001) |
| H17 | 0.00207 (0.00003) | 0.00023 (0.00001) |

At flat bets that is too small to see in ordinary run lengths (SPEC §1.3), so
the ignored release tests compare the two strategies' EVs decision by decision.
They also measure speed: about 3,500 rounds per second on one thread at best,
and 1,000–2,500 while other builds shared the machine.

It is a costly neighbor for `oracle_shoe`, whose look-ahead asks it again on
every line it tries. On a shared machine, six decks and H17, a table of the two
played about 70 rounds per second under `round` and 35–55 under `shoe`. With
`book_card` in its place it played about 12,000 and 1,700–4,200.

The published split columns come from another approximation. Where splitting is
the right play they agree within 0.001.

**Decision:** [ADR-0009](../decisions/0009-oracle-shoe-objective-and-counter-split-ev.md)

### FR-STRAT-027 — A trainer script learns a player from the perfect counter's EVs

**Status:** active

**Owner's intent:** a model that takes "the history of the shoe (like perfect
counting oracle) and the current state" and decides on hit, surrender, insurance,
double and split better than the book.

`notebooks/train_player.py` simulates its own training rounds through `bjsim`,
learns what each action is worth, checks the result on other shoes, and writes one
model file (`FR-STRAT-028`).

**Constraints:**
- It learns the EVs of `FR-STRAT-026` for every legal action and insurance, never
  which action another player chose.
- Its inputs are what a player at the table has seen: the hand, the up-card and
  how many cards of each value are unseen.
- Training, checking and the final exam (`FR-STRAT-031`) use different seeds, so
  they share no shoe.
- An action seen too rarely in some hand to be learned is left out of the file,
  not guessed.
- The same size and seeds give the same model, up to rounding error.
- It needs only the packages that the `parquet` extra installs.

**Acceptance:** A small training run writes a file that loads, and the simulator
plays the action the script's own calculation picks, on every decision of a run.

**Depends on:** `FR-IO-022`
**Decision:** [ADR-0016](../decisions/0016-trained-player-from-counter-evs.md)

### FR-STRAT-028 — A trained model is one plain file that says what it was trained for

**Status:** active

The model is a JSON text file, explained in SPEC §6.7. It holds the version of the
format and of the inputs, all table rules it was trained for, the learned numbers,
and how it was trained: seeds, sizes, simulator commit and the result on held-out
shoes.

**Constraints:**
- Loading a model never runs code from it.
- A file whose name does not end in `.json` is refused, a bettor's model too: runs
  find the files to record by it (`FR-IO-025`).
- Loading checks the whole file. Each of these is an error that names the file and
  what is wrong: another format or input version, an unknown or missing field, a
  hand that is missing, given twice or impossible, a wrong number of weights, a
  number that is missing or not finite, more `min_unseen` cards than a full shoe
  has, and a variance that is not above 0 for a full shoe.
- How it was trained is information for people. It never changes play.

**Acceptance:** Each error above has a test.

### FR-STRAT-029 — A trained model file plays as a strategy

**Status:** active

The path of a model file, ending in `.json`, can be given wherever the path of a
chart file can: as a seat's strategy or a `base`, in an experiment, in Python and in
the visualizer. The seat takes the legal action the model values highest, and
insurance when the model gives it a positive value.

**Constraints:**
- A table whose rules differ from the model's is refused, naming each rule that
  differs. Only the number of seats may differ.
- It sees only what `FR-STRAT-026` sees, and asks for no privileges.
- Where the model has no value for some legal action, or fewer cards are unseen
  than it was trained on, the whole decision is `basic_computed`'s.
- Results are identical for any thread count (`NFR-RUN-002`), and rounds allocate
  no memory (`NFR-ENGINE-001`).
- The name in the file is the seat's strategy id. It cannot be that of a built-in
  strategy.
- An `explore` seat's first plays are ranked over it (`FR-IO-012`) only if, on a
  fresh shoe, it hits and stands as `basic_computed` does, close plays aside.
- `bjsim bench` times it under its own rules, and `bjsim strategy show` prints what
  it was trained for.
- With a bankroll it values actions as if later bets could be funded, which
  slightly misjudges splits and doubles that leave little money.

**Depends on:** `FR-STRAT-028`

### FR-STRAT-030 — A run records the model it played, and replays only with that one

**Status:** active

A model file, a wrapped strategy's or a bettor's too, is one of the files that
`FR-IO-025` identifies in the manifest and checks before a replay.

**Acceptance:** After a run, editing its player's or its bettor's model file makes the
replay fail, in `bjsim replay` and in the visualizer.

**Depends on:** `FR-IO-025`
**Related:** `FR-RUN-007`, `FR-IO-005`

### FR-STRAT-031 — The trained player plays almost as well as the perfect counter

**Status:** active

A trained model for six decks, S17, late surrender, double after split and 75%
penetration comes with bjsim, as `strategies/trained_6d_s17.json`. `python
notebooks/train_player.py --full` makes it again.

**Acceptance:** `python notebooks/train_player.py --exam FILE --full` measures all of
these. Its sizes and seeds were fixed before the model was trained:

| | Measured | Rounds | Seed | Passes when |
|---|---|---|---|---|
| Gap closed | On the decisions `basic_computed` meets: the share of the EV its plays give up against `perfect_counter` that the model's plays win back | 1,000,000 | 169000001 | At least 95% |
| Loss on its own path | On the decisions the model meets: the EV it gives up per round against `perfect_counter`, insurance included | 1,000,000 | 169000002 | At most 0.0002 units |
| Results | The mean net at flat bets, less that of `basic_computed` | 100,000,000 each | 169000003 and 169000004 | Above 0 by more than 3 standard errors |

**Constraints:**
- The exam's seeds are used for nothing else. A model changed after its exam needs
  new ones.
- The first two are judged with the whole 95% interval, which takes chunks as the
  sample.

**Notes:** The shipped model (SHA-256 beginning `932bfd70`) took the exam once, and
passed (± is the 95% interval):

| | Result |
|---|---|
| Gap closed | 99.867% ± 0.014% |
| Loss on its own path | 0.0000039 ± 0.0000004 units per round |
| Results | −0.000882 per round, against −0.003572 for `basic_computed` (seed 169000004): 0.00269 ± 0.00032 better, 16.6 standard errors |

At flat bets it still loses to the house, only less than the book does.

A larger run after the exam, with 1,000,000,000 rounds each for the trained player
(seed 170300001) and `basic_computed` (170300002), narrows down the results:
−0.001133 ± 0.000071 against −0.003588 ± 0.000071 per round, 0.00246 ± 0.00010
better. The exam's difference was a little high, but within its interval.

**Depends on:** `FR-STRAT-027`, `FR-STRAT-029`

## Out of scope

- Bet sizing: domain `BET`, see [bet.md](bet.md)
- Counting systems other than Hi-Lo
- Models that learn from results alone, or by copying another player
  ([ADR-0016](../decisions/0016-trained-player-from-counter-evs.md))
- A shipped model for other rules than those of `FR-STRAT-031`
