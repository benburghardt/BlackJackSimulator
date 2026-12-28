# How to use bjsim

bjsim plays blackjack on the computer, millions of rounds at a time, to measure
how much a way of playing, a table rule or a betting plan wins or loses. This
guide covers everything it can do and how to read what comes out. You need to
know the basic game of blackjack, but no programming to run experiments. The
Python chapters assume a little Python.

**Contents**

1. [Words used here](#1-words-used-here)
2. [Install](#2-install)
3. [Your first run](#3-your-first-run)
4. [Which experiment answers my question?](#4-which-experiment-answers-my-question)
5. [Write your own experiment](#5-write-your-own-experiment)
6. [Playing strategies](#6-playing-strategies)
7. [Your own strategy chart](#7-your-own-strategy-chart)
8. [Bets and bankrolls](#8-bets-and-bankrolls)
9. [Sweeps: one experiment, many settings](#9-sweeps-one-experiment-many-settings)
10. [Check, time and replay](#10-check-time-and-replay)
11. [What a run writes](#11-what-a-run-writes)
12. [Read the results](#12-read-the-results)
13. [The hands and decisions tables](#13-the-hands-and-decisions-tables)
14. [Python: run and analyze](#14-python-run-and-analyze)
15. [Python: play a seat yourself, or train an agent](#15-python-play-a-seat-yourself-or-train-an-agent)
16. [The notebook and the learning script](#16-the-notebook-and-the-learning-script)
17. [Train a player and its bets](#17-train-a-player-and-its-bets)
18. [The visualizer](#18-the-visualizer)
19. [Troubleshooting](#19-troubleshooting)
20. [What it does not do](#20-what-it-does-not-do)

## 1. Words used here

**Unit.** All money is counted in units. One unit is the smallest bet at the
table unless you change the limits.

**Up-card, hole card.** The dealer's face-up and face-down cards.

**Hard and soft.** A hand is *soft* when it has an ace that can count as 11
without going over 21. A-6 is soft 17, 10-7 is hard 17.

**Shoe, penetration, cut card.** The *shoe* holds the shuffled decks.
*Penetration* is the share of it that is dealt before a reshuffle: 0.75 means
three quarters. The *cut card* marks that point.

**Running count and true count.** bjsim counts cards with the *Hi-Lo* system:
each 2 to 6 seen is +1, each ten, jack, queen, king or ace is −1, and 7 to 9 do
not count. The sum is the *running count*. Divided by the decks still to be
dealt it is the *true count*. A high one means that many high cards are left,
which favors the player.

**EV (expected value).** The average result of a bet or a play if it were
repeated forever, in units. An EV of −0.005 per unit bet is a loss of half a
unit per 100 units bet. A run estimates it by the average of its rounds.

**Confidence interval (CI).** The range that the true value probably lies in.
Luck moves every average, and a 95% interval says by how much: over many
experiments, 95% of such intervals hold the true value. More rounds make it
narrower, four times as many for half the width. When an interval includes 0,
the run has not shown whether the true value is a gain or a loss.

**Initial bet.** The bet before the deal, without later doubles, splits or
insurance. *Return per initial bet* is what is usually called the player's edge;
the house edge is the same number with the opposite sign.

**Session.** One bankroll played from its starting amount until a set number of
rounds is over or the money is gone.

**Risk of ruin.** The share of sessions that go broke.

**Drawdown.** The largest fall of a bankroll from an earlier high point within a
session.

**Standard deviation.** How far single results typically lie from their average.
A round of blackjack has one of a little over one unit for each unit bet: far
more than the player's edge, which is why it takes so many rounds to see it.

**N0.** How many rounds it takes until the expected win is as large as one
standard deviation of luck. Smaller is better. Only a winning player has one.

**SCORE.** 1,000,000 divided by N0, so larger is better. It puts betting plans
with different bet sizes and risk on one scale.

**Chunk.** Runs are cut into chunks of rounds so that all processor cores can
work at once. Each chunk begins with a fresh shuffle. You mostly meet chunks as
part of a round's address: chunk 3, round 120.

**Seed.** The number that all shuffles and random choices follow from. The same
experiment with the same seed gives the same results, on any number of cores.

## 2. Install

### Windows

This is the system bjsim is developed on.

1. Install [Git](https://git-scm.com/) and Rust from
   [rustup.rs](https://rustup.rs/). Rust asks for the Visual Studio C++ Build
   Tools if they are missing; accept that.
2. In a new PowerShell window, get the code and build it. The first build takes
   some minutes.

   ```bash
   git clone https://github.com/benburghardt/BlackJackSimulator.git
   cd BlackJackSimulator
   cargo install --path crates/bj-cli --locked
   ```

   Commands in this guide work the same in PowerShell and in a Unix shell.

   The last line puts the `bjsim` command on your path. Repeat the last line after
   updating the code.
3. Check it:

   ```bash
   bjsim --help
   ```

If you would rather not install the command, write
`cargo run --release --bin bjsim --` wherever this guide says `bjsim`. Do not
leave out `--release`: without it bjsim is many times slower.

Run every command in this guide from the repository's folder. Paths in
experiment files start from the folder you are in.

### Python (optional)

For notebooks, analysis and training. Needs [Python](https://www.python.org/)
3.9 or later, and Rust as above.

```bash
python -m venv .venv
.venv/Scripts/python -m pip install -e "crates/bj-py[parquet,gym,notebook]"
```

The words in brackets are optional extras:

| Extra | For |
|---|---|
| `parquet` | Reading the `hands`, `decisions` and `bets` tables |
| `gym` | `bjsim.gym`, the Gymnasium environment |
| `notebook` | The notebook in `notebooks/`, with Jupyter and matplotlib |

Run Python as `.venv/Scripts/python`. Repeat the install line after updating the
code, since it compiles the simulator into the package.

### Visualizer (optional)

Needs [Node.js](https://nodejs.org/) 18 or later, Rust 1.92 or later, and the
Tauri command:

```bash
cargo install tauri-cli --version "^2" --locked
npm --prefix crates/bj-viz/ui install
```

[Chapter 18](#18-the-visualizer) says how to start it.

### Linux and macOS

Not tested. The same steps should work, with `.venv/bin/python` in place of
`.venv/Scripts/python`. On Linux the visualizer also needs the
[system packages that Tauri lists](https://v2.tauri.app/start/prerequisites/).

## 3. Your first run

An *experiment* is a text file that says which rules, players and output you
want. Several come with bjsim, in `experiments/`. Check one, then run it with
fewer rounds than it asks for:

```bash
bjsim validate experiments/example.toml
bjsim run experiments/example.toml --rounds 200000 --out runs/first
```

It takes about a second and ends with a summary like this:

```
  Seat 0 (book_card): mean_net=-0.012125, 95% CI [-0.017190, -0.007060]
    per shoe (7152 shoes): mean_net=-0.3412, 95% CI [-0.4832, -0.1993]
    per initial bet (mean 1.000): -1.212%, 95% CI [-1.719%, -0.706%]
  Seat 1 (dealer_mimic): mean_net=-0.059357, 95% CI [-0.063645, -0.055070]
    per shoe (7152 shoes): mean_net=-1.6624, 95% CI [-1.7829, -1.5419]
    per initial bet (mean 1.000): -5.936%, 95% CI [-6.365%, -5.507%]
```

Two players sat at one table. Seat 0 played from a strategy card and lost about
1.2% of each bet. Seat 1 copied the dealer and lost about 5.9%. The brackets
show how far luck may have moved each number. The two ranges are far apart, so
copying the dealer really is worse. With 200,000 rounds you cannot say much more
precisely than that; use more rounds for small differences.

The same results, and more, are now in `runs/first`. Open
`runs/first/summary.xlsx` in Excel or LibreOffice. To run it again, name another
folder: one that holds a run is never written over.

The options of `bjsim run` replace what the file says, for this run only:

| Option | Meaning |
|---|---|
| `--rounds N` | Rounds to play, for each point of a [sweep](#9-sweeps-one-experiment-many-settings) |
| `--seed S` | The seed |
| `--threads T` | Processor threads; 0 uses all cores. It never changes the results |
| `--out DIR` | The output folder. It must not hold a run already. What is written there is up to the file's [`[output]`](#output) section; without one, nothing is |
| `--events N` | Also write what happened in the first N rounds to `events.jsonl`, for the visualizer |
| `--no-progress` | Do not show the progress of a long run |

A run of more than a few seconds shows how far it is, how many rounds it plays
per second and about how long is left:

```text
point 3/12, 21%, 2,450,000 rounds/s, 1m 20s left
```

The line goes away when the run, or a sweep's point, is done. It is only shown in
a terminal, so it never ends up in a file.

The command also prints the full results as JSON. For a program of your own,
read them from `manifest.json` in the output folder, which has the same content
(`sweep.json` for a sweep). In a Unix shell `bjsim run ... > results.json` works
too, and still shows the summary. In PowerShell such a file gets an encoding, or
a mark at its start, that many programs cannot read, Python's `json.load`
included.

## 4. Which experiment answers my question?

| Question | Use |
|---|---|
| How good is this strategy card? | `experiments/card_vs_computed.toml`, or [your own chart](#7-your-own-strategy-chart) at a table with `basic_computed` |
| What is the right play for my table's rules? | `bjsim strategy compute` ([chapter 7](#7-your-own-strategy-chart)) |
| Which table rules cost me most? | `experiments/rule_sensitivity.toml` |
| How much do my mistakes cost? | `experiments/mistake_curve.toml` |
| How bad are simple habits, such as copying the dealer? | `experiments/beginner_strategies.toml` |
| Is the best play in the chart really the best? | `experiments/empirical_basic.toml` |
| Does it matter where I sit? | `experiments/seat_position.toml` |
| What is it worth to know the hole card, or the whole shoe? | The files in `experiments/value_of_information/` |
| Does a player who knows the shoe change what the others get? | `experiments/value_of_information/oracle_shoe_with_neighbours.toml` |
| Does counting cards beat the game? | `experiments/betting/spread_illustrious_18.toml`, and `spread_basic_computed.toml` and `spread_perfect_counter.toml` beside it |
| Is Kelly betting better than a count spread? | `experiments/betting/half_kelly.toml` |
| Does doubling after a loss work? | `experiments/betting/martingale.toml` |
| How much could a player who sees every card win by betting on it? | `experiments/betting/oracle_chosen_bets.toml` |
| Does a player trained by a program beat basic strategy? | `experiments/trained_player.toml` |
| Can a program also learn when to bet more? | `experiments/betting/trained_bets.toml`, and [chapter 17](#17-train-a-player-and-its-bets) |
| How should I bet with a small bankroll? | `experiments/betting/trained_bets_200_units.toml`, and [which fraction to use](#which-fraction-for-which-bankroll) |
| What is it worth to sit out the bad rounds? | `experiments/betting/sit_out.toml`, and [sitting rounds out](#sitting-rounds-out) |
| How likely am I to go broke? | Any experiment with a `[bankroll]` ([chapter 8](#8-bets-and-bankrolls)) |
| Can a program learn to play from data? | [Chapter 16](#16-the-notebook-and-the-learning-script) |

The files say how they are set up in their first lines. Their full sizes are
meant for firm answers: up to a billion rounds per setting. Try them smaller
first:

```bash
bjsim run experiments/mistake_curve.toml --rounds 1000000 --out runs/mistakes
```

`oracle_shoe` and `perfect_counter` calculate far more per round than the
others. Start those with 10,000 to 100,000 rounds. In experiments with a
bankroll the rounds must be a multiple of the session length, 500 by default.

## 5. Write your own experiment

Save this as `my_table.toml` in the repository's folder:

```toml
# my_table.toml
[experiment]
name = "my_table"
rounds = 500_000
seed = 1

[rules]
decks = 6
dealer_hits_soft_17 = true
surrender = "late"

[[seats]]
strategy = "basic_computed"

[[seats]]
strategy = "noisy"
base = "basic_computed"
error_rate = 0.05

[output]
hands = "parquet"
decisions = "parquet"
excel_summary = true
```

```bash
bjsim run my_table.toml --out runs/my_table
```

The file format is [TOML](https://toml.io/). Underscores in numbers are only for
reading. Everything you leave out has a default, except `name`, `rounds`, `seed`
and at least one seat. A misspelled key is an error, never ignored.

### `[experiment]`

| Key | Default | Meaning |
|---|---|---|
| `name` | required | Used in the output folder and the results |
| `rounds` | required | Rounds to play. Every seat plays each of them |
| `seed` | required | Any whole number from 0 up |
| `chunk_rounds` | 10,000 | Rounds per chunk. Part of the setup: changing it changes the shuffles. Use 100,000 or more for long runs that write tables, to get fewer files |
| `threads` | 0 | Processor threads; 0 uses all cores |

### `[rules]`

[SPEC.md](../SPEC.md) §4 defines each rule. In short:

| Key | Default | Other values | Meaning |
|---|---|---|---|
| `decks` | 6 | 1 to 8 | Decks in the shoe |
| `dealer_hits_soft_17` | false | true | Whether the dealer draws on soft 17. `false` is often called S17, `true` H17 |
| `blackjack_payout` | 1.5 | 1.2, 1.0 | What a blackjack pays per unit: 3:2, 6:5 or even |
| `penetration` | 0.75 | 0.5 to 0.95 | Share of the shoe dealt before a reshuffle |
| `burn_cards` | 1 | a whole number | Cards put aside unseen after a shuffle |
| `seats` | the number of `[[seats]]` | 1 to 7 | Best left out. If given, it must match |
| `hole_card` | `"us_peek"` | `"enhc"` | US: the dealer takes a hole card and checks for blackjack before you play. ENHC (European): the dealer's second card comes after you have played |
| `enhc_lose` | `"all"` | `"original_bet_only"` | With `enhc`: whether a dealer blackjack also takes the bets added by doubling and splitting |
| `insurance_offered` | true | false | Insurance when the dealer shows an ace. Never offered with `hole_card = "enhc"` |
| `even_money_offered` | false | true | Offer a player with a blackjack a sure win of one bet against an ace, instead of insurance |
| `surrender` | `"none"` | `"late"`, `"early_all"`, `"early_except_ace"` | Giving up half the bet on the first two cards. Late: after the dealer has checked for blackjack. Early: before, against any up-card or any but an ace |
| `double_on` | `"any_two"` | `"nine_to_eleven"`, `"ten_eleven"` | Which hands may double. The last two count hard totals only |
| `double_after_split` | true | false | Often called DAS |
| `max_split_hands` | 4 | 1 to 4 | Most hands one seat can split into. 1 forbids splitting |
| `resplit_aces` | false | true | Split again when a split ace gets another ace |
| `hit_split_aces` | false | true | When false, a split ace gets one card and stands |
| `dealer_plays_if_all_resolved` | false | true | Whether the dealer still draws when no player is waiting for the result. It only changes how fast cards are used |

### `[[seats]]`

One block for each player, up to seven. Seats are numbered from 0 in the output,
in the order of the file. The visualizer numbers them from 1.

| Key | Meaning |
|---|---|
| `strategy` | How the seat plays: a name from [chapter 6](#6-playing-strategies), or the path of a chart file |
| `bettor` | How it bets ([chapter 8](#8-bets-and-bankrolls)). The table minimum if left out |
| `insurance` | `"never"`, `"always"`, or `{ p = 0.3 }` for 30% of the time. If left out, the strategy decides. It does not cover even money |

A strategy's own options go beside these, as `error_rate` does above. You can
also collect all of them in one table; the two forms mean the same:

```toml
# my_seat_params.toml
[experiment]
name = "seat_params"
rounds = 100_000
seed = 1

[[seats]]
strategy = "noisy"
params = { base = "basic_computed", error_rate = 0.05, insurance = "never" }
```

Players at one table affect each other a little, because they take cards from
the same shoe. To measure one strategy cleanly, give it a table of its own.

### `[betting]` and `[bankroll]`

See [chapter 8](#8-bets-and-bankrolls).

### `[output]`

Without this section a run only prints its results.

| Key | Default | Meaning |
|---|---|---|
| `dir` | `runs/{name}/{timestamp}` | The output folder. `{name}` and `{timestamp}` are filled in |
| `excel_summary` | false | Write `summary.xlsx` |
| `hands` | `"none"` | One row per hand: `"parquet"`, `"csv"`, `"both"` or `"none"` |
| `decisions` | `"none"` | One row per decision, same choices |
| `bets` | `"none"` | One row per bet, same choices |
| `sample_every` | 1 | Write only every Nth round to the tables. The summary always uses all rounds |
| `events_jsonl_rounds` | 0 | Like `--events` |
| `counter_ev` | false | Add what a perfect card counter expects from each action to `decisions`. Slow |
| `round_ev` | false | Add what a perfect card counter expects of the round about to be dealt to `bets`. Very slow: use a `sample_every` of 20 or more. Not with `hole_card = "enhc"` or early surrender |

*Parquet* is a compact table format that Python reads quickly. *CSV* opens
anywhere but is about ten times as large; [SPEC.md](../SPEC.md) §9.3 has sizes.
A spreadsheet holds about a million rows, so use Parquet and Python for anything
big.

### `[sweep]`

See [chapter 9](#9-sweeps-one-experiment-many-settings).

## 6. Playing strategies

| `strategy` | Plays |
|---|---|
| `book_card` | A printed strategy card, copied into [strategies/book_card.toml](../strategies/book_card.toml). Its rules are not quite those of any table |
| `basic_computed` | Basic strategy: the best play by total and up-card, calculated for the table's rules. The usual yardstick |
| a path such as `"strategies/my_chart.toml"` | [Your own chart](#7-your-own-strategy-chart) |
| `"strategies/trained_6d_s17.json"`, or the path of another trained model | A player that learned what each play is worth for the cards it has not seen. Almost as good as `perfect_counter`, and nearly as fast as a chart. Only for [the rules it was trained for](#a-trained-player) |
| `dealer_mimic` | Like the dealer: hits below 17, never doubles, splits or surrenders |
| `random` | Any legal play, at random |
| `noisy` | Another strategy, with mistakes |
| `explore` | Tries random plays, to measure what each one is worth |
| `illustrious_18` | Basic strategy, changed in 18 known situations by the true count, insurance among them. What a good human card counter does |
| `perfect_counter` | The best play for the exact cards it has not seen. The most that counting can do. Slow |
| `oracle_hole` | Sees the dealer's hole card. No honest player can play this |
| `oracle_shoe` | Knows the order of all cards to come. The limit of what is possible. Slow |

Without a seat's `insurance` setting, `random`, `illustrious_18`,
`perfect_counter`, trained models and the oracles may take insurance. `explore` answers as its
base does. `noisy` does too, but gives the opposite answer at its `error_rate`,
so it insures now and then whatever its base. Set `insurance = "never"` to stop
that. The other strategies and charts never insure.

### Their options

| Strategy | Option | Default | Meaning |
|---|---|---|---|
| `dealer_mimic` | `hit_soft_17` | the table's rule | Whether it draws on soft 17 |
| `random` | `p_insurance` | 0.5 | How often it takes insurance or even money. Not together with `insurance` |
| `noisy` | `base` | required | The strategy to follow |
| | `error_rate` | 0 | How often, from 0 to 1, it plays some other legal action instead |
| | `base_params` | none | The base strategy's own options, as a table |
| `explore` | `base` | required | The strategy that takes over after the random play |
| | `scope` | `"first_decision"` | `"first_decision"`: only the first play on the original two cards is random. `"all"`: every play is |
| | `base_params` | none | As for `noisy` |
| `oracle_hole` | `mode` | `"approx"` | `"approx"` assumes a fresh shoe, `"exact"` uses the cards that are left |
| `oracle_shoe` | `objective` | `"round"` | `"round"`: win the most this round. `"shoe"`: win the most until the reshuffle, even if a round costs something |
| | `round_cost` | 0 | With `"shoe"`: count each round played as costing this much, to favor the average per round |
| | `choose_bets` | false | With `"shoe"`: pick the bets too, within the table limits. Not together with `bettor` |

To measure which first play is best, give `explore` a base that plays well, such
as `basic_computed`, and leave `scope` alone, as
`experiments/empirical_basic.toml` does. A first play is worth only what the plays
after it make of it: before a player who goes on at random, standing on 13
against a seven looks better than hitting, which is wrong. A poor base or
`scope = "all"` is for showing a model every kind of situation
([a training set](#a-training-set)).

A noisy player that follows a dealer mimic, and an explorer that never stops:

```toml
# my_wrappers.toml
[experiment]
name = "wrappers"
rounds = 100_000
seed = 1

[[seats]]
strategy = "noisy"
base = "dealer_mimic"
base_params = { hit_soft_17 = true }
error_rate = 0.02

[[seats]]
strategy = "explore"
base = "random"
scope = "all"

[output]
excel_summary = true
```

Limits of `oracle_shoe`: only one may sit at a table. With `objective = "shoe"`
the other seats must play predictably, so no `random`, `noisy` or `explore`, and
no `insurance = { p = ... }`, and with `sit_out = true` no bettor that
may [sit out](#sitting-rounds-out). `round_cost` and `choose_bets` are errors without
`objective = "shoe"`.
With a bankroll as well, it must be alone, with flat bets or `choose_bets`, and
without `round_cost`.

An oracle also changes the cards the others get. Its neighbors' results are not
those of a normal table.

### A trained player

`strategies/trained_6d_s17.json` comes with bjsim. It plays one set of rules, and
a table with any other rules is refused with a list of what differs:

```toml
# my_trained.toml
[experiment]
name = "trained"
rounds = 1_000_000
seed = 1

[rules]
decks = 6
dealer_hits_soft_17 = false
surrender = "late"
double_after_split = true
penetration = 0.75

[[seats]]
strategy = "strategies/trained_6d_s17.json"

[[seats]]
strategy = "basic_computed"

[output]
excel_summary = true
```

Rules you leave out have their [defaults](#rules), which are the model's too. The
number of seats is up to you. The model chooses plays and insurance. It does not
choose bets: give the seat a [bettor](#bettors) for that, such as the
[trained one](#play-them) that comes with it. At flat bets it loses
about 0.11% of a bet per round, where basic strategy loses 0.36% (each ± 0.01%). In
the rare hands it saw too little of in training, and in the last cards of a very deep
shoe, it plays basic strategy.

`bjsim strategy show strategies/trained_6d_s17.json` prints its rules and how it was
trained. It has no chart to show, since its play changes with every card.
`bjsim replay` and the visualizer refuse a run if the file has changed since
([more](#in-the-manifest)). [Train a player](#train-a-player)
explains how to make your own.

## 7. Your own strategy chart

Look at a chart, calculate one, and compare two:

```bash
bjsim strategy show book_card
bjsim strategy compute --rules experiments/example.toml -o computed.toml
bjsim strategy show computed.toml
bjsim strategy diff book_card basic_computed --rules experiments/example.toml
```

- `show` takes `book_card` or a chart file. Rows are your hand, columns the
  dealer's up-card, 2 to T (ten) and A.
- `compute` writes the best chart for a set of rules to the file named by `-o`
  (or `--output`). `--rules` takes an experiment file, or a file with only the
  rules that differ from the [defaults](#rules), such as the one line
  `decks = 2`, with or without `[rules]` above it. An experiment that sweeps over
  rules has no single answer, so it is refused.
- `diff` lists the cells that differ, as `hard 16  vs T: H → Rh`. Either side is
  `book_card`, `basic_computed` or a chart file. `--rules` is needed for
  `basic_computed`, and takes the same files.

With one or two decks a few computed cells are slightly off the best play; see
[ADR-0010](decisions/0010-limits-of-the-ev-approximation.md).

To write your own, copy `strategies/book_card.toml` or a computed chart and
change cells, or start small:

```toml
# my_chart.toml
[meta]
id = "never_bust"
name = "Never risk a bust"
applies_to = { decks = 6 }

[hard]
#      2    3    4    5    6    7    8    9    T    A
"12" = ["S", "S", "S", "S", "S", "S", "S", "S", "S", "S"]
"13" = ["S", "S", "S", "S", "S", "S", "S", "S", "S", "S"]
"14" = ["S", "S", "S", "S", "S", "S", "S", "S", "S", "S"]
"15" = ["S", "S", "S", "S", "S", "S", "S", "S", "S", "S"]
"16" = ["S", "S", "S", "S", "S", "S", "S", "S", "S", "S"]

[pairs]
"A" = ["P", "P", "P", "P", "P", "P", "P", "P", "P", "P"]
"8" = ["P", "P", "P", "P", "P", "P", "P", "P", "P", "P"]
```

```toml
# my_chart_test.toml
[experiment]
name = "my_chart_test"
rounds = 500_000
seed = 1

[[seats]]
strategy = "my_chart.toml"

[[seats]]
strategy = "basic_computed"

[output]
excel_summary = true
```

```bash
bjsim validate my_chart_test.toml
bjsim run my_chart_test.toml --out runs/my_chart
```

- `[hard]` has rows `"4"` to `"21"`, `[soft]` rows `"12"` to `"21"` by total
  (A-6 is `"17"`; `"12"` is a pair of aces that cannot be split), `[pairs]` rows
  `"A"` and `"2"` to `"10"`. Every row has ten cells.
- Rows you leave out stand on hard 17 and up and soft 19 and up, and hit
  otherwise. A missing pair is played by its total. bjsim tells you which rows
  it filled in.
- `applies_to` names the rules the chart is meant for, and is optional. Other
  rules at the table give a warning; the run goes on.

| Cell | Play |
|---|---|
| `H`, `S` | Hit, stand |
| `Dh` (or `D`), `Ds` | Double; if that is not allowed, hit or stand |
| `P` | Split |
| `Ph` | Split if the table allows doubling after a split, otherwise hit |
| `Rh`, `Rs`, `Rp` | Surrender; if that is not allowed, hit, stand or split |

## 8. Bets and bankrolls

Without any of this, each seat bets one unit per round from unlimited money.

```toml
# my_bankroll.toml
[experiment]
name = "my_bankroll"
rounds = 1_000_000
seed = 1

[betting]
min_bet = 1
max_bet = 12
dollars_per_unit = 10

[bankroll]
units = 200
session_rounds = 500

[[seats]]
strategy = "illustrious_18"
bettor = "spread"

[output]
hands = "parquet"
excel_summary = true
```

```bash
bjsim run my_bankroll.toml --out runs/my_bankroll
```

| Section | Key | Default | Meaning |
|---|---|---|---|
| `[betting]` | `min_bet`, `max_bet` | 1, 12 | The table limits, in units |
| | `dollars_per_unit` | none | Show amounts in dollars too. It changes no result |
| | `sit_out` | false | Let bettors [sit rounds out](#sitting-rounds-out) |
| `[bankroll]` | `units` | 200 | Each seat's money at the start of a session |
| | `session_rounds` | 500 | The most rounds a session lasts |

An empty `[bankroll]` section turns sessions on with the defaults. Each session
starts with a fresh shuffle and the full amount, so one run gives thousands of
sessions to average over. `rounds` and `chunk_rounds` must be multiples of
`session_rounds`. A seat that cannot pay the minimum bet is *ruined* and sits
out until the session ends. A seat that cannot pay for a double, split or
insurance does not get to choose it. Ruin can be studied most cleanly with one
seat per table.

### Bettors

| `bettor` | Bets |
|---|---|
| `"flat"` | The same every round |
| `"spread"` | More when the true count is high. By default 1 unit, then 2, 4, 8 and 12 units from a true count of 2, 3, 4 and 5 |
| `"kelly"` | A share of the bankroll that grows with the estimated edge. Needs `[bankroll]` |
| `"martingale"` | Doubles after each loss, up to the table maximum, and starts over after a win |
| `{ type = "trained", model = "FILE.json" }` | A share of the bankroll, as `kelly` does, but by the edge that a trained model expects of the next round. Needs `[bankroll]` and a model for the table's rules |

A name alone uses the defaults. To change settings, use a table with `type`:

```toml
# my_bettors.toml
[experiment]
name = "my_bettors"
rounds = 100_000
seed = 1

[rules]
surrender = "late"

[bankroll]
units = 1000

[[seats]]
strategy = "basic_computed"
bettor = { type = "flat", units = 5 }

[[seats]]
strategy = "illustrious_18"
bettor = { type = "spread", units = 1, steps = [[1, 2], [2, 6], [3, 12]] }

[[seats]]
strategy = "illustrious_18"
bettor = { type = "kelly", fraction = 0.5, base_edge = -0.005, edge_per_count = 0.005 }

[[seats]]
strategy = "basic_computed"
bettor = { type = "martingale", units = 1 }

[[seats]]
strategy = "strategies/trained_6d_s17.json"
bettor = { type = "trained", model = "strategies/trained_6d_s17_bets.json", fraction = 0.5 }
```

- `units` is the bet to start from: the table minimum if left out. Bets are
  always whole units.
- `steps` are pairs of true count and bet. A step applies from exactly that
  count on, and bets may not fall as the count rises. `units` does not scale the
  steps, so `units = 5` alone is an error: the first default step would lower the
  bet to 2. Give your own `steps` with it.
- `kelly` takes the edge to be `base_edge` plus `edge_per_count` for each true
  count, and bets `fraction` of the full Kelly bet, rounded down. The values above
  are the defaults. `fraction` must be above 0 and `edge_per_count` not negative.
  With 200 units half Kelly hardly ever leaves the minimum bet.
- `trained` also bets `fraction` of the full Kelly bet, one half if left out.
  [Choose it by the bankroll](#which-fraction-for-which-bankroll). Its
  model knows how many cards of each value are left, not only the count.
  `strategies/trained_6d_s17_bets.json` comes with bjsim, for the same rules as
  [the trained player](#a-trained-player). It assumes a player that plays about as
  well as `perfect_counter`: with a weaker one it bets too much.

The formulas and definitions are in [bet.md](spec/bet.md).

### Which fraction for which bankroll

One half suits about 1,000 units. With 100 or 200, half Kelly nearly always bets the
minimum, so the trained bets need a larger `fraction`. The trained player, alone at a
table with six decks, late surrender and a dealer who stands on soft 17, bets of 1 to 12
units, sessions of 500 rounds:

| Starting units | `fraction` | Net per 1,000 rounds | SCORE | Ruined sessions | Losing sessions |
|---|---|---|---|---|---|
| 100 | 0.5 | −0.7 | none | 0.01% | 50% |
| 100 | **3** | +14.6 | 30.2 | 0.72% | 53% |
| 200 | 0.5 | +1.4 | 1.3 | none seen | 49% |
| 200 | **2.5** | +25.1 | 44.0 | 0.01% | 49% |
| 500 | **1** | +25.8 | 46.4 | none seen | 46% |
| 500 | 1.5 | +33.2 | 48.4 | none seen | 45% |
| 1,000 | **0.5** | +25.9 | 47.1 | none seen | 45% |
| 1,000 | 0.7 | +32.0 | 48.2 | none seen | 45% |

The fractions in bold are the ones to start with. The other two of 500 and 1,000 units win
more units at larger swings. [FR-BET-014](spec/bet.md) has the intervals.

Net is per 1,000 rounds played: rounds that a session misses after ruin do not count.
SCORE leaves ruin out too, so [read it beside the ruined sessions](#with-a-bankroll).

**These numbers fit only** those rules, limits, one seat and that length of session. They
are simulated, and no way to earn money: see [chapter 17](#17-train-a-player-and-its-bets).

- **A fraction above 1 is risky on purpose.** Full Kelly, a fraction of 1, is about what
  makes a bankroll grow fastest. More than that wins more units in one session, with
  larger swings, and makes the bankroll grow more slowly or shrink in the long run.
- **Do not take a fraction to a larger bankroll.** 2.5 is for 200 units. With 1,000 it is
  far too bold.
- **Playing on with the same money raises the risk of ruin quickly.** The table is for
  one session. With `fraction = 2.5`, 200 units and the same rules, 0.01% of bankrolls
  were ruined after 500 rounds. In runs with longer sessions it was 0.28% (95% interval
  0.25% to 0.31%) after 1,000, 2.90% (2.76% to 3.05%) after 2,000 and 12.62% (12.21% to
  13.03%) after 4,000.

`experiments/betting/trained_bets_200_units.toml` plays 200 units with two fractions and
with the count spread.

### Sitting rounds out

A card counter has to bet the minimum in all the rounds where the casino has the edge.
With `sit_out = true` in `[betting]` a seat may bet nothing instead. It gets no cards, but
sees those of the others, so it goes on counting. The option is off by default.

```toml
# my_sit_out.toml
[experiment]
name = "my_sit_out"
rounds = 1_000_000
seed = 1

[rules]
surrender = "late"

[betting]
sit_out = true

[bankroll]
units = 200

[[seats]]
strategy = "strategies/trained_6d_s17.json"
bettor = { type = "trained", model = "strategies/trained_6d_s17_bets.json", fraction = 2.5 }

[[seats]]
strategy = "basic_computed"        # flat bets: always plays
```

- **At least one seat must always play**, or the file is refused: with nobody betting, no
  cards are dealt and the count never changes. A seat with flat bets does it. If all such
  seats are ruined, the others have to bet until the session ends.
- `kelly` and `trained` sit out when they expect no edge. For `spread`, `units = 0` sits
  out below the first step: `{ type = "spread", units = 0, steps = [[1, 1], [2, 4], [3, 12]] }`.
  Every other bettor plays all rounds.
- **Mean net, N0 and SCORE are per round at the table**, rounds sat out included, because
  they take time too. So you can compare them with a seat that always bets. The results
  also say how many rounds were played and the net of those. That number is higher only
  because the waiting is left out of it.

What it is worth, for the trained player and bettor beside one other seat, with the rules
above:

| Starting units | `fraction` | Sits out | Net per 1,000 rounds at the table | Rounds played | SCORE | Losing sessions |
|---|---|---|---|---|---|---|
| 200 | 2.5 | no | +25.7 | 100% | 45.6 | 49% |
| 200 | 2.5 | yes | +24.2 | 30% | 55.4 | 48% |
| 200 | 1.5 | yes | +16.3 | 30% | 56.9 | 47% |
| 1,000 | 0.5 | no | +26.4 | 100% | 48.6 | 45% |
| 1,000 | 0.5 | yes | +24.4 | 30% | 56.8 | 44% |

Here sitting out makes the swings smaller but wins slightly less. That depends on how many
others play, because the bad stretches of a shoe last longer when fewer players use up its
cards. With 200 units, `fraction = 2.5` and always betting against sitting out, a separate
test gave these nets per 1,000 rounds at the table:

| Other seats | Always betting | Sitting out |
|---|---|---|
| 1 | +25.6 | +24.1 |
| 3 | +25.9 | +27.7 |
| 5 | +26.3 | +29.2 |

It also wins more, even beside one other seat, where the bets otherwise hardly leave the
minimum, as at 200 units with `fraction = 0.5`.
The recommended fractions [stay the same](#which-fraction-for-which-bankroll); a smaller one is
calmer and wins less. [FR-BET-016](spec/bet.md#what-sitting-out-is-worth) has the intervals and
the same test for a tuned count.

**This is simulated, and not a way to make money.** Many casinos do not let players sit out
rounds or join in the middle of a shoe. Where they do, a player who only bets when the
count is high draws attention, and can be asked to leave. Nobody here plays a hand wrong,
loses count or tires.

## 9. Sweeps: one experiment, many settings

A `[sweep]` section runs the experiment once for every combination of the values
you list:

```toml
# my_sweep.toml
[experiment]
name = "my_sweep"
rounds = 500_000
seed = 1

[[seats]]
strategy = "noisy"
base = "basic_computed"
error_rate = 0.0

[output]
excel_summary = true

[sweep]
"rules.blackjack_payout" = [1.5, 1.2]
"seats[0].params.error_rate" = [0.0, 0.05, 0.10]
```

```bash
bjsim run my_sweep.toml --out runs/my_sweep
```

That is 2 × 3 = 6 *points*. Quote the keys. They can be:

| Key | Sweeps |
|---|---|
| `rules.<rule>` | Any rule except `seats` |
| `betting.<key>`, `bankroll.<key>` | Any key of those sections |
| `seats[0].params.<option>` | Any option of that seat, `bettor` and `insurance` included. Always written with `params`, even if the seat has none |

`strategy` itself cannot be swept: put strategies in different seats or files.

The output folder gets a folder for each point, `point-000` and so on, a
`sweep.json` that lists them, and one `summary.xlsx` whose `Sweep` sheet has a
row for each point and seat. The other sheets belong to single runs: for that
detail, run the setting you want as an experiment of its own.

`Significant` in that sheet says whether a point's own return differs from zero.
It says nothing about differences between points.

Each point plays its own cards. [Chapter 14](#compare-two-strategies) shows how
sure you can be of the difference between two separate results. With many
points, expect some differences by luck: of 100 comparisons with no real
difference, about 5 look significant.

## 10. Check, time and replay

**Check** an experiment without playing. This finds every error a run would stop
at, except an output folder that is already in use, and warns about charts that
do not fit the rules:

```bash
bjsim validate experiments/rule_sensitivity.toml
```

**Time** a strategy, on one thread for about two seconds:

```bash
bjsim bench --strategy illustrious_18
```

It takes a strategy name, a chart file or a trained model, `book_card` if you name
none. A model is timed under its own rules, all others under the default ones
with late surrender. `noisy`
and `explore` cannot be timed, as they need a base strategy. Divide the rounds
you want by the rounds per second and by your number of cores for a first guess
at a run's length.

**Replay** one round of a finished run, card by card:

```bash
bjsim replay --run runs/first --chunk 0 --round 5 --events
```

The result is printed as JSON; `--events` adds everything that happened. Chunk
and round are the columns `chunk_id` and `round_in_chunk` of the tables, both
from 0. For a sweep, name the point's folder, such as `runs/my_sweep/point-003`.
The round is played again from the run's `manifest.json`, so tables are not
needed, but a chart file or trained model that the run used must still be there,
unchanged. If table files are missing, a warning says so.

In the event list, `Card(n)` is a code: 0 is an ace, 1 a two and so on, up to 9
for a ten, 10 jack, 11 queen and 12 king. The JSON has ordinary values, with 10
for all of those and 1 for an ace.

**Keep the first rounds** in a file for the visualizer or your own program:

```bash
bjsim run experiments/example.toml --rounds 100000 --events 1000 --out runs/with_events
```

`events.jsonl` has one line for each event. Its first line describes the table.

## 11. What a run writes

| File | What it is |
|---|---|
| `summary.xlsx` | The results as a workbook. Start here |
| `manifest.json` | The whole experiment as it was run, version, seed, times, and the main results of each seat. Keep it: a round can be replayed from it. [More below](#in-the-manifest) |
| `hands/`, `hands_csv/` | The hands table, one file per chunk |
| `decisions/`, `decisions_csv/` | The decisions table, one file per chunk |
| `bets/`, `bets_csv/` | The bets table, one file per chunk |
| `events.jsonl` | The first rounds, event by event |
| `point-NNN/`, `sweep.json` | For a sweep: each point's folder, and the list of points |

Folders are never overwritten. To use one again, empty it first.

The manifest is written last. A folder with table files but no `manifest.json` is
from a run that was stopped or failed: delete it and run again.

### In the manifest

Most names explain themselves. These are for checking and repeating a run:

| Field | Meaning |
|---|---|
| `config_toml` | The experiment as you gave it, with the options of the command |
| `resolved_config` | The same with every setting you left out filled in. Replay uses it, so a run stays the same if a later version has other defaults. One is left out: how often a `random` seat with an `insurance` setting takes even money, which is half the time |
| `strategy_files` | The chart files and trained models the seats used, for plays and bets, with their size and SHA-256. `Get-FileHash` in PowerShell and `sha256sum` elsewhere show whether you still have the same file |
| `tables` | For each table the rows, and for each format the number of files and their bytes |
| `git_commit`, `software_version` | The simulator that played it |

## 12. Read the results

### The number to look at

*Return per initial bet* is the one to compare: −0.5% means losing half a unit
per 100 units of starting bets. For flat bets of one unit it equals the mean net
per round. When bets differ, the mean net also depends on how much was bet.

Then look at its confidence interval before believing it. A result is about as
sure as the interval is narrow. With flat bets the 95% interval is roughly
±0.23% after 1 million rounds and ±0.07% after 10 million ([SPEC.md](../SPEC.md)
§1.3), and typical differences between sensible strategies are smaller than 1%.

### The workbook, sheet by sheet

**Overview** has a row per seat.

| Columns | Meaning |
|---|---|
| Rounds, Hands, Wagered | A split makes more than one hand per round. Wagered includes doubles and splits |
| Mean Net, 95% CI Lower/Upper | Average units won per round, and its interval. The interval is not that of the returns beside it |
| Return/Initial Bet, Return/Unit Wagered | Per unit of starting bets, and per unit of all money bet. The interval of the first is in the Betting sheet |
| Std Dev | How much one round typically varies |
| Win Rate to Dealer BJ Loss Rate | How hands ended, as shares of all hands. They add up to 100%, so Loss Rate leaves out busts and losses to a dealer blackjack, which have columns of their own |
| Double Freq, Split Freq | Shares of hands |
| Insurance Taken, Insurance Won | How many times |
| Book Agreement, basic_computed Agreement | How often the first play of a hand was what that chart says |
| Shoes, Mean Net/Shoe and its interval | The result per whole shoe. Always 0 with a bankroll, where it is not measured. For `oracle_shoe` with `objective = "shoe"`, this is the interval to quote |

**Betting** has a row per seat: return per initial bet, N0, SCORE, and with a
bankroll the number and mean length of sessions, risk of ruin and mean drawdown,
each with its interval. With `dollars_per_unit` there are dollar columns. Empty
cells have these meanings:

- N0 and SCORE are both empty: the seat lost.
- N0 has a value but no upper end (`none` in the printed summary), and SCORE
  starts at 0: the seat won in this run, but the run has not shown that it wins
  at all. Do not rely on either number yet.
- The session columns are empty: there was no bankroll.

Where seats may [sit rounds out](#sitting-rounds-out), there are also the rounds played and
sat out, their share, and the net per round played. All other results per round, in every
sheet, are per round at the table.

For example, `my_bankroll.toml` in [chapter 8](#8-bets-and-bankrolls) gave this
row:

| Return/Initial Bet | its interval | N0 | its interval | SCORE | Risk of Ruin | its interval | Mean Drawdown |
|---|---|---|---|---|---|---|---|
| 0.0076 | 0.0040 to 0.0113 | 60,465 | 27,615 to 223,379 | 16.5 | 0.50% | 0.27% to 0.92% | 69.6 |

The player won 0.76% of what was bet. The interval leaves out 0, so this player
really has an edge, but it may be anything from 0.4% to 1.1%. It takes about
60,000 rounds until the expected win is as large as one standard deviation of
luck, and perhaps four times that. In one session of 500 rounds with 200 units,
about one in 200 players went broke, and the money fell by 70 units from
its high point on average.

**Compare** has a row for each pair of seats: the difference in return per
initial bet, A minus B, its interval, and whether it is significant, meaning
that the interval leaves out 0. Seats at one table face the same dealer, and the
interval takes that into account. Do not work it out from the two seats' own
intervals. With one seat the sheet is empty.

**EV_seat0_book_card** and so on, one per seat: the average result per initial
bet for each starting hand (rows) and up-card (columns), red for losses and
green for wins. `Overall` takes a row's up-cards together. `H16` is hard 16,
`S18` soft 18, `P8` a pair of eights, `BJ` a blackjack. It shows how good a
*situation* is, not which play is best. The second grid, to the right, has the
number of rounds behind each cell (`N 2` …). With few rounds a cell says little:
its 95% interval is about ±2.3 ÷ √N units.

**ActionEV_s0_…** appears for `explore` seats only: for each starting hand and
up-card, the average result of each first play (`Hit EV` …), its 95% interval
(`Hit CI±` …, so the EV give or take this) and the number of rounds behind it
(`Hit N` …). Then come:

- `Best Action`: the play with the highest EV. A question mark after it means
  that the run cannot tell yet.
- `Best Is Clear`: `Yes`, or why not. `Not ranked` means that the seat goes on
  too badly after its first play for that play's result to say anything about
  good play ([chapter 6](#their-options)). The columns beside it are then empty.
  `intervals overlap` means that another play may be as good, and `few samples`
  that a legal play was made fewer than 100 times. Play more rounds to settle
  it. Some plays are so close that even many millions do not.
- `Matches Book Card`, `Matches Basic Computed`, `Matches Base Chart`: whether
  that chart's play is the best one. `No` means that another play did clearly
  better, `Unclear` that the run cannot tell. The base chart is the one the
  seat's `base` plays from, and its column is empty for a base without a chart,
  such as `perfect_counter`.

With early surrender, `Decline Surrender` is the result of turning the offer down,
whatever was played next.

These are results of the plays the seat actually made, each followed by its base
strategy. They can be compared within a row because an `explore` seat picks its
first play at random. The highest EV is still only the best play for someone who
goes on like the base, so do not read one off a row that is not ranked.
Splitting the results of any other seat by its plays, for example from `hands`,
compares hands that were chosen for a reason. With hundreds of rows, a rare `No`
between two close plays can be luck.

**Count_buckets** has the average result per initial bet, its interval (±), the
number of rounds and the mean bet by the true count at the start of the round,
rounded to the nearest whole number. The first and last rows, −10 and +10,
include everything beyond.

**Sweep** has a row for each sweep point and seat: the swept values, then the
results. Its `95% CI` columns are for the return per initial bet, unlike those of
Overview. `Significant` means that the return differs from zero, not that it
differs from the other points'. A single run has just its own row.

**Config** holds the manifest, the experiment file, and its
[`resolved_config`](#in-the-manifest), as text.

### With a bankroll

- Risk of ruin is for one session of the length you set. Playing the same money
  for longer is riskier.
- Ruin needs many sessions to measure. If none of 2,000 was ruined, the true
  risk may still be up to about 0.2%, as the interval says.
- A plan that wins more per round can still go broke more often. SCORE weighs
  the win against the swings, whatever money you have. It says nothing about how
  likely *you* are to go broke: that is the risk of ruin, for your bankroll and
  session.

## 13. The hands and decisions tables

`hands` has one row per player hand; a split hand gives several. `decisions` has
one row per question a player was asked. A third table, `bets`, has one row per
player and round, with what was known before the deal: use it to study betting.
[SPEC.md](../SPEC.md) §9.1, §9.2 and §9.5 describe every column. The ones you will
use most:

| Column | Table | Meaning |
|---|---|---|
| `chunk_id`, `round_in_chunk`, `seat` | all | Which round and player. Together they name one player's round |
| `config_id` | all | The sweep point |
| `session_in_chunk`, `round_in_session` | all; the second not in `decisions` | The session, and the round within it. Empty without a bankroll |
| `net`, `insurance_net` | `hands` | Units won by the hand, and by insurance. Insurance is on the first hand only |
| `initial_bet`, `bankroll_start` | all | Known before the deal |
| `tc_start` | `hands` | True count before the deal |
| `start_class`, `actions`, `outcome` | `hands` | The starting hand, the plays as letters (`"HHS"`), how it ended |
| `p_total`, `p_soft`, `p_pair`, `dealer_up` | `decisions` | The situation |
| `tc`, `remaining_by_rank` | `decisions` | The true count now, and the unseen cards by value, ace first |
| `allowed_mask` | `decisions` | The legal actions |
| `action`, `action_prob` | `decisions` | What was done, and how likely the strategy was to do it |
| `basic_action`, `book_action` | `decisions` | What the two charts would do |
| `out_reward`, `out_return` | `decisions` | What the decision paid at once, and with everything after it, per initial bet |
| `initial_bet`, `net` | `bets` | The bet, and what the round won or lost in all, insurance included |
| `bankroll_start`, `rounds_left`, `remaining_by_rank`, `tc_start` | `bets` | What a bettor may go by: its money, the session's remaining rounds, the unseen cards, the true count |

A ruined player has no rows in `bets` until the next session. One who
[sat out](#sitting-rounds-out) by choice has a row with a bet of 0, and none in the other
tables. The chunk, round and
seat columns join the three tables.

**A round's result is the sum of its rows:** add `net` and `insurance_net` over
all rows with the same chunk, round and seat. Counting rows as rounds is wrong
wherever there are splits.

**Cards** are values: 1 for an ace, 10 for any ten or face card.

**Action codes**

| Code | Action | Code | Action |
|---|---|---|---|
| 0 | hit | 5 / 6 | insurance declined / taken |
| 1 | stand | 7 / 8 | even money declined / taken |
| 2 | double | 9 | no play was made (only in `hands`) |
| 3 | split | 10 | early surrender declined |
| 4 | surrender | | |

An action with code *k* is legal when bit *k* of `allowed_mask` is set:
`mask >> k & 1`.

**Outcome codes:** 0 win, 1 loss, 2 push, 3 blackjack win, 4 surrender, 5 bust,
6 loss to a dealer blackjack.

### Which columns a model may see

Each column has a role:

| Role | Use |
|---|---|
| key | To find and group rows, not as an input |
| feature | The player knew it at that moment. **The only columns a model that is to play may use as inputs** |
| action | What the seat did |
| reference | What another player would do, or expects. Something to learn from, not an input |
| outcome | Known only afterwards, or never. Never an input. In `decisions` they start with `out_` |

A model that reads an outcome column looks brilliant in tests and cannot play.
Ask for the columns by role: `bjsim.columns("decisions", role="feature")`.
Parquet files carry the roles too.

Three rules for clean training data:

1. **Leave out rows where `table_sees_hidden` is true.** An oracle sat at that
   table, and even its neighbors' cards then depend on cards nobody should know.
2. **Use `fold` to split the data:** fold 0 to test, folds 1 to 9 to train.
   Rounds of one shoe or session are always in one fold. Splitting at random
   puts the same cards on both sides.
3. **Combine runs only if their seeds differ.** Two runs with one seed deal the
   same cards. Combining them adds no information, and `fold` does not keep them
   apart.

[ADR-0013](decisions/0013-learning-from-the-decisions-table.md) explains how
decisions of a round are linked.

## 14. Python: run and analyze

Start Python from the repository's folder with `.venv/Scripts/python`, or save
an example to a file and run that.

```python
import bjsim

res = bjsim.run("experiments/mistake_curve.toml", rounds=200_000, out="runs/py_mistakes")
print(res.summary[["seats[0].params.error_rate", "return_per_initial_bet",
                   "return_per_initial_bet_ci_95_lower", "return_per_initial_bet_ci_95_upper"]].T)
```

`bjsim.run(path, rounds=, seed=, threads=, out=, progress=)` takes the same
replacements as the command. `progress=True` shows how far a long run is. As there,
`out` must be a new or empty folder, so change the name, or delete the folder,
before you run an example again. For events, set `events_jsonl_rounds` in the file.
It returns a result with:

| Attribute | Meaning |
|---|---|
| `summary` | A pandas table with one row per sweep point and seat. Swept values are columns |
| `manifest` | The manifest as a dict, of the first point for a sweep |
| `points` | A dict for each point: `config_id`, `params`, `output_dir`, `manifest` |
| `name`, `run_id`, `is_sweep`, `keys` | The experiment's name, the run's id, whether it was a sweep, and its swept keys |
| `output_dir`, `summary_path` | The folder and the workbook, or `None` |
| `hands_files`, `decisions_files`, `bets_files` | Every file of a table, for all points. An error if some are missing or cut short |
| `hands_path`, `decisions_path`, `bets_path` | The table's folder; for a sweep, the folder of the whole run. `None` if it was not written |

The columns of `summary`, in units unless their name ends in `_dollars`:

| Column | Meaning |
|---|---|
| `config_id`, the swept keys, `seat`, `strategy_id` | Which result it is |
| `rounds`, `hands`, `shoes`, `sessions` | How much was played |
| `mean_net`, `std_dev`, `ci_95_lower`, `ci_95_upper` | Net per round of `rounds`: those missed after ruin do not count, those [sat out](#sitting-rounds-out) by choice do. The two plain `ci_95` columns belong to `mean_net` only |
| `rounds_played`, `rounds_sat_out`, `net_per_round_played` | Only with `sit_out = true`: how `rounds` divides, and the net of the rounds played, with its interval in `net_per_round_played_ci_95_lower` and `net_per_round_played_ci_95_upper` |
| `mean_net_per_shoe`, `mean_initial_bet` | As in the workbook |
| `return_per_initial_bet`, `n0`, `score`, `risk_of_ruin`, `mean_drawdown` | Each with an interval of its own, such as `n0_ci_95_lower` and `n0_ci_95_upper`. Missing as in the [Betting sheet](#the-workbook-sheet-by-sheet) |
| `mean_net_dollars`, `mean_initial_bet_dollars`, `mean_drawdown_dollars` | Only with `dollars_per_unit` |

There are three more helpers: `bjsim.columns(table, role=None)` lists column
names, `bjsim.chart_evs(rules)` gives the calculated EV of each play in each
chart cell, and `bjsim.ACTIONS` has the letters of codes 0 to 4.

```python
import bjsim

evs = bjsim.chart_evs({"surrender": "late"})
print(evs[(evs.p_total == 16) & ~evs.p_soft & ~evs.p_pair & (evs.dealer_up == 10)])
```

This shows how close hitting, standing and surrendering 16 against a ten are.

### Compare two strategies

Seat both at one table, as `my_table.toml` in
[chapter 5](#5-write-your-own-experiment) does, and compare them round by round.
Both face the same dealer cards, which removes some of the luck:

```python
import pandas as pd
import bjsim

run = bjsim.run("my_table.toml", out="runs/compare")
hands = pd.read_parquet(run.hands_path)
hands["total"] = hands["net"] + hands["insurance_net"].fillna(0)
rounds = hands.pivot_table(index=["chunk_id", "round_in_chunk"], columns="seat", values="total", aggfunc="sum")

diff = rounds[0] - rounds[1]
error = 1.96 * diff.std() / len(diff) ** 0.5
print(f"seat 0 wins {diff.mean():+.4f} units per round more than seat 1, 95% CI ±{error:.4f}")
```

The `Compare` sheet has the same answer. For seats with different bets, use the
sheet: it compares returns per initial bet.

Two strategies in separate runs need different seeds. The difference of their
returns then has the interval ±√(a² + b²), where a and b are half the widths of
the two intervals.

### Results by true count

```python
import numpy as np
import pandas as pd
import bjsim

run = bjsim.run("my_bankroll.toml", out="runs/by_count")
hands = pd.read_parquet(run.hands_path)
hands["total"] = hands["net"] + hands["insurance_net"].fillna(0)
rounds = hands.groupby(["seat", "chunk_id", "round_in_chunk"]).agg(
    net=("total", "sum"), bet=("initial_bet", "first"), tc=("tc_start", "first"))

rounds["count"] = np.floor(rounds["tc"]).clip(-5, 5).astype(int)
rounds["per_bet"] = rounds["net"] / rounds["bet"]
table = rounds.groupby("count").agg(
    rounds=("net", "size"), mean_bet=("bet", "mean"), edge=("per_bet", "mean"), sd=("per_bet", "std"))
table["ci"] = 1.96 * table["sd"] / table["rounds"] ** 0.5
print(table.round(4))
```

The edge should rise with the count, and the mean bet with it. High counts are
rare, so their intervals are wide. This rounds the count down, as the bettors'
steps do; the workbook rounds to the nearest number.

### Bankroll and ruin

```python
import pandas as pd
import bjsim

run = bjsim.run("my_bankroll.toml", out="runs/ruin")
print(run.summary[["risk_of_ruin", "risk_of_ruin_ci_95_lower", "risk_of_ruin_ci_95_upper", "mean_drawdown", "score"]].T)

hands = pd.read_parquet(run.hands_path)
hands["total"] = hands["net"] + hands["insurance_net"].fillna(0)
rounds = hands.groupby(["chunk_id", "session_in_chunk", "round_in_session"]).agg(
    net=("total", "sum"), start=("bankroll_start", "first"))
rounds["end"] = rounds["start"] + rounds["net"]
sessions = rounds.groupby(["chunk_id", "session_in_chunk"])["end"].last()

print(f"{len(sessions)} sessions, {(sessions < 0.95).mean():.2%} ruined")
print(sessions.quantile([0.1, 0.5, 0.9]))
```

The last line shows the money at the end of a poor, a middling and a good
session that began with 200 units. A session is ruined when less than the
minimum bet is left. The test is for 0.95 instead of 1 because small rounding
errors are possible.

### A training set

An `explore` seat that plays everything at random shows a model all actions, not
only the good ones:

```toml
# my_training.toml
[experiment]
name = "my_training"
rounds = 200_000
seed = 101

[rules]
surrender = "late"

[[seats]]
strategy = "explore"
base = "random"
scope = "all"

[output]
decisions = "parquet"
```

```python
import pandas as pd
import bjsim

# A seed of its own for each run that is combined.
runs = [bjsim.run("my_training.toml", seed=s, out=f"runs/training_{s}") for s in (101, 102)]
data = pd.concat(pd.read_parquet(r.decisions_path) for r in runs)
data = data[~data["table_sees_hidden"] & (data["decision_kind"] == "play")]

train, test = data[data["fold"] != 0], data[data["fold"] == 0]
features = bjsim.columns("decisions", role="feature")
print(len(train), len(test), features)

# The simplest possible model: for each situation, the play basic strategy makes most often.
situation = ["p_total", "p_soft", "p_pair", "dealer_up", "allowed_mask"]
model = train.groupby(situation)["basic_action"].agg(lambda a: a.mode()[0]).rename("guess")
checked = test.join(model, on=situation)
print(f"{(checked['guess'] == checked['basic_action']).mean():.2%} of unseen decisions match basic strategy")
```

That model *imitates*: its target is the reference column `basic_action`. To
*discover* good play from results instead, use `out_reward` and `out_return`.
Averaging `out_return` by action gives wrong answers here, because it also
contains the random plays that came after.
[Chapter 16](#16-the-notebook-and-the-learning-script) shows the right way.

`bjsim.gym.observations(data)` turns rows into the arrays the environment of the
next chapter shows, so that a model trained on recorded data can play there.

## 15. Python: play a seat yourself, or train an agent

### `bjsim.Env`

One seat, with the strategy `"agent"`, is played by your code. The others play
their strategies.

```python
import bjsim

env = bjsim.Env(rules={"decks": 6}, seats=[{"strategy": "agent"}, {"strategy": "book_card"}], seed=1)
total = 0.0
for _ in range(1000):
    obs = env.reset()
    done = False
    while not done:
        action = "H" if obs["total"] < 17 else "S"
        obs, reward, done, info = env.step(action)
    total += reward
print((total + env.skipped_net) / (1000 + env.skipped_rounds))
```

- `reset()` deals until you have a decision and returns what you can see:
  `decision_kind`, `cards`, `total`, `is_soft`, `is_pair`, `hand_idx`,
  `is_split_hand`, `split_depth`, `dealer_up`, `allowed` (letters) and
  `allowed_mask`, `running_count`, `true_count`, `cards_remaining` and
  `remaining_by_rank`. `cards` is a `bytes` object: `list(obs["cards"])` gives the
  card values.
- `step(action)` takes `H`, `S`, `D`, `P`, `R` or a code from 0 to 4. The reward
  is the round's net in units, and 0 until the round is over; `obs` is then
  `None`, and `info` has `hands` (for each hand its `cards`, `outcome`, `net`
  and `bet`), `insurance_net`, `dealer_cards`, `dealer_total` and
  `dealer_blackjack`. An action that is not allowed raises an error.
- Some rounds end before you are asked, such as on a dealer blackjack.
  `skipped_rounds` and `skipped_net` add them up. Leave them out and your
  average is wrong.
- The agent never takes insurance or even money here. With an early surrender
  rule, that offer comes first: `R` accepts and anything else declines.
- `agent_seat` is the agent's seat number. `betting=` and `bankroll=` take the
  keys of those sections as dicts; `bankroll={}` turns sessions on with the
  defaults. The seat's `bettor` makes the bets. Oracles
  cannot join. If it may [sit out](#sitting-rounds-out), `reset()` passes over those
  rounds, and `sat_out_rounds` counts them.

### Gymnasium

[Gymnasium](https://gymnasium.farama.org/) is the common interface for
reinforcement learning. `bjsim.gym` offers the same seat through it, and here
the agent also answers insurance and even money, and can choose its bets.

```python
import gymnasium
import bjsim.gym

env = gymnasium.make("bjsim/Blackjack-v0", rules={"decks": 6, "surrender": "late"})
obs, info = env.reset(seed=1)
total, rounds = 0.0, 0
for _ in range(1000):
    done = False
    while not done:
        action = env.action_space.sample(info["action_mask"])
        obs, reward, done, truncated, info = env.step(action)
        total += reward
    rounds += 1
    obs, info = env.reset()
    total += info["skipped_return"]
    rounds += info["skipped_rounds"]
print(total / rounds)
```

- The observation has the feature columns of the `decisions` table, and the
  actions are its codes 0 to 10. Everything is a number: `decision_kind` is 0 for
  a play, 1 insurance, 2 even money and 3 an early surrender offer
  (`bjsim.gym.DECISION_KINDS` has the names). `allowed_mask` is eleven zeros and
  ones, one for each code. The lists `p_cards` and `remaining_by_rank` have a fixed
  length, filled up with 0. A missing value is −1 (`bjsim.gym.MISSING`), such as
  the bankroll when there is none. `bjsim.gym.observation_space()` gives the shape
  and range of each.
- `info["action_mask"]` marks the legal actions; others raise `ValueError`.
- The reward is the round's net per initial bet, at the end of the round. A
  round is an episode. At its end `info` has what it has in `bjsim.Env`, and `net`
  in units and `initial_bet`. The last observation is all zeros.
- `seats`, `betting` and `bankroll` work as for `bjsim.Env`.
- Bets are made by the seat's `bettor`, unless you let the agent choose them. Where
  that bettor may [sit out](#sitting-rounds-out), `reset` passes over those rounds and
  `info["sat_out_rounds"]` counts them. Add them to the rounds for an average per
  round at the table.

### Let the agent choose its bets

With `choose_bets=True` the agent is asked for a bet before every deal, and then
plays the hand as before. An episode is a whole session ([chapter 8](#8-bets-and-bankrolls)):
by default 200 units, bets of 1 to 12 and at most 500 rounds. Change that with
`bankroll=` and `betting=`.

This agent bets more when the true count is high, and plays basic strategy: of the
legal plays, the one with the highest EV in the computed chart.

```python
import gymnasium
import numpy as np
import bjsim.gym

SESSIONS = 100
env = gymnasium.make("bjsim/Blackjack-v0", choose_bets=True)
SITUATION = ["p_total", "p_soft", "p_pair", "dealer_up"]
chart = bjsim.chart_evs().set_index(SITUATION).fillna(-9)   # never legal: never best
chart = {tuple(map(int, row.Index)): np.array(row[1:]) for row in chart.itertuples()}

def policy(obs, mask):
    kind = bjsim.gym.DECISION_KINDS[obs["decision_kind"]]
    if kind == "bet":
        units = 1
        for count, more in [(2, 2), (3, 4), (4, 8), (5, 12)]:
            if obs["tc"][0] >= count:
                units = more
        most = np.flatnonzero(mask)[-1]               # what the bankroll still covers
        return min(bjsim.gym.BET + units, most)
    if kind == "insurance":
        return 5                                      # decline
    evs = chart[tuple(int(obs[name][0]) for name in SITUATION)]
    return np.argmax(np.where(mask[:5], evs, -10))    # the codes of H, S, D, P, R

total, ruined = 0.0, 0
for i in range(SESSIONS):
    obs, info = env.reset(seed=1 if i == 0 else None)
    done = False
    while not done:
        obs, reward, done, truncated, info = env.step(policy(obs, info["action_mask"]))
        total += reward
    ruined += info["ruined"]
print(f"{total:.1f} units in {SESSIONS} sessions, {ruined} ruined")
```

The simulator has the same player, `basic_computed` with the `spread` bettor. With
the same seed, and all sessions in one chunk, it plays the same cards, so both
print the same line:

```python
from pathlib import Path

Path("same_player.toml").write_text(f"""
[experiment]
name = "same_player"
rounds = {SESSIONS * 500}
chunk_rounds = {SESSIONS * 500}
seed = 1
[bankroll]
[[seats]]
strategy = "basic_computed"
bettor = "spread"
""")
run = bjsim.run("same_player.toml").summary.iloc[0]
print(f"{run['mean_net'] * run['rounds']:.1f} units in {run['sessions']} sessions, "
      f"{run['risk_of_ruin'] * run['sessions']:.0f} ruined")
```

A hundred sessions show that the two agree, not how good the player is: with other
seeds the total is often a loss. Over 20 million rounds this player wins about 7 units
per 1,000 rounds, and with flat bets of 1 unit it loses about 4. That is with the
default rules, which have no surrender, and 200 units.
[Chapter 17](#17-train-a-player-and-its-bets) has better results for the same player
because its rules allow late surrender.

- Action `bjsim.gym.BET + n` (10 + n) bets n units; the other actions keep their
  codes. The mask covers both, and marks only bets within the table limits and the
  bankroll.
- With `betting={"sit_out": True}` a bet of 0 is legal too: action `bjsim.gym.BET`
  [sits the round out](#sitting-rounds-out), for a reward of 0. The agent then needs
  another seat that always plays, or the environment is refused:

  ```python
  env = gymnasium.make("bjsim/Blackjack-v0", choose_bets=True, betting={"sit_out": True},
                       seats=[{"strategy": "agent"}, {"strategy": "basic_computed"}])
  ```

  A round sat out is one of the session's rounds, so the episode ends even if the agent
  only watches. The mask leaves the action out once the other seats are ruined.
- At a bet, `decision_kind` is 4 and the features of the hand are 0. The agent sees
  what a card counter could: the unseen cards, the counts, and `bankroll_start`.
  All observations also have `min_bet`, `max_bet` and `rounds_left`, which counts
  the round in play.
- An action must be an integer: 12.0 raises `TypeError`.
- The reward comes when a round ends and is its net **in units**, not per bet, so
  the rewards of an episode add up to what the session won. The observation is then
  that of the next bet, and `info` has the finished round's `hands`, `net` and so on.
  A round can end right at the bet, on a dealer blackjack for example, so no rounds
  are skipped.
- `terminated` is true when the session is over: after its last round, or when the
  money no longer covers the smallest bet. `info["ruined"]` then says which.
  `truncated` is always false.
- `info["bankroll"]` is the money after the last finished round. To train for the
  growth of the bankroll instead of units, wrap the environment:

  ```python
  import math

  class LogGrowth(gymnasium.Wrapper):
      """Rewards add up to the logarithm of the last bankroll over the first."""

      def reset(self, **kwargs):
          obs, info = self.env.reset(**kwargs)
          self.bankroll = info["bankroll"]
          return obs, info

      def step(self, action):
          obs, _, terminated, truncated, info = self.env.step(action)
          before, self.bankroll = self.bankroll, max(info["bankroll"], 0.1)  # 0 has no logarithm
          return obs, math.log(self.bankroll / before), terminated, truncated, info
  ```
- `reset()` in the middle of a session gives it up and starts the next. The seat
  cannot also have a `bettor`.
- To judge an agent's bets with 200 units under the trained models' rules, compare them
  with the `trained` bettor at `fraction = 2.5`, not at one half
  ([why](#which-fraction-for-which-bankroll)).

## 16. The notebook and the learning script

`notebooks/explore_a_run.ipynb` simulates three players, looks at their results
by strategy, count and bankroll with charts, and then finds basic strategy from
random play. It takes a minute or two.

```bash
.venv/Scripts/jupyter lab notebooks/explore_a_run.ipynb
```

`notebooks/discover_basic_strategy.py` does the last part on its own:

```bash
.venv/Scripts/python notebooks/discover_basic_strategy.py --rounds 2e6 --exam-rounds 2e5
```

It plays random rounds, works backwards from the last decision of each round to
the first, and compares the chart it finds with `basic_computed`. The last line
says whether it passed the test that was set for it: at least 95% of decisions
match and every miss costs at most 0.01 units. Runs as small as this one do not
pass.

| Option | Default | Meaning |
|---|---|---|
| `--rounds`, `--seed` | 20 million, 1 | The random rounds to learn from |
| `--exam-rounds`, `--exam-seed` | 1 million, 1,000,001 | The rounds of `basic_computed` to be tested on |
| `--full` | off | The size of the project's proof: 2 billion rounds. Takes long |
| `--save FILE.npz` | none | Keep the learned values |

[FR-IO-020](spec/io.md) records the results of the full-size runs.

## 17. Train a player and its bets

This chapter makes a player that knows which cards are left, then a bettor that
knows what the next round is worth, tests both, and plays them. Both come with
bjsim already trained, so you can go straight to [playing them](#play-them).

**What to expect.** The results here are simulated, under one fixed set of rules,
with cards that are shuffled perfectly. The player and the bettor remember every
card that was dealt and calculate with all of them each time. Nobody can do that in
their head, and casinos do not allow a device that does it. Take the results as a
measure of how much the cards tell, not as a way to earn money.

### Train a player

`notebooks/train_player.py` makes a model like the one that comes with bjsim. Run
it from the repository's folder; it needs `pandas` and `pyarrow` (the `parquet`
extra). Training takes about a minute, and so does the test:

```bash
.venv/Scripts/python notebooks/train_player.py -o my_player.json
.venv/Scripts/python notebooks/train_player.py --exam my_player.json
```

It plays rounds with many deliberate mistakes, so that all kinds of hands come up,
and asks the perfect counter what every possible play was worth. From that it learns
to estimate those values from the cards not yet seen, which is much faster than
calculating them. The last line of the training says how much it learned on other
shoes: "closes 96% of the gap" means that it wins back 96% of what basic strategy
gives up against `perfect_counter` in play.

The test measures three things, each with its uncertainty, and says whether the
model passes:

| Line | Meaning | Passes when |
|---|---|---|
| `gap closed` | The share of basic strategy's losses in play that the model wins back | At least 95%, uncertainty included |
| `own loss` | What the model still gives up per round against `perfect_counter`, insurance included | At most 0.0002 units, uncertainty included |
| `results` | What it really won per round above basic strategy | Above 0 by more than 3 standard errors |

A model as small as this one may miss the first. More rounds make it better.

| Option | Default | Meaning |
|---|---|---|
| `-o`, `--output FILE.json` | | Train, and write the model here |
| `--name` | the file's name | What results call the player: lower-case letters, digits, `_` and `-` |
| `--rounds`, `--seed` | 400,000, 160,500,000 | The rounds to learn from. A quarter as many again are played at tables of seven |
| `--exam FILE.json` | | Test this model instead |
| `--full` | off | The size of the shipped model (4 million rounds, 7 minutes), or of its test (200 million rounds of play, 2 minutes) |

Use the model as a seat's strategy: `strategy = "my_player.json"`. To train for
other rules, change `RULES` at the top of the script. SPEC
[section 6.7](../SPEC.md) explains the file, and
[FR-STRAT-031](spec/strat.md) has the shipped model's results.

### Train its bets

Before each round `notebooks/train_bettor.py` counts the cards that are left and asks
the perfect counter what the round is worth. From some thousands of such answers it
learns to estimate that value, and from the results of millions of rounds how much
they vary. It needs the shipped trained player, whose results it uses:

```bash
.venv/Scripts/python notebooks/train_bettor.py -o my_bets.json
.venv/Scripts/python notebooks/train_bettor.py --exam my_bets.json
.venv/Scripts/python notebooks/train_bettor.py --tuned my_bets.json
.venv/Scripts/python notebooks/train_bettor.py --fractions my_bets.json
.venv/Scripts/python notebooks/train_bettor.py --sit-out my_bets.json
.venv/Scripts/python notebooks/train_bettor.py --table-sizes my_bets.json
```

The first four take about five minutes each on a fast computer. The last lines of the training say
how much of the value's rise and fall the model explains on other shoes; the Hi-Lo
true count explains about 89%.

The test plays sessions of 500 rounds with 1,000 units and bets of 1 to 12:

| Line | Meaning | Passes when |
|---|---|---|
| `edge explained` | The share of the variance of the next round's value that the model explains | At least 95% at a table of one, uncertainty included |
| the table | Results of players and bettors, see below | |
| `SCORE above the spread's` | The trained bets' SCORE minus the count spread's, with the same player | Above 0 by more than 3 standard errors |
| `ruined sessions` | Shares of sessions that went broke, and in brackets how high the true share may be | At most 5% for the trained bets, uncertainty included |
| `growth per session` | How much the bankroll grows in a typical session, against half Kelly on the count | The difference is more than 3 standard errors above 0 |
| `lost by the trained player` | What the player gives up when money may run short | It never doubles or splits without the money |

| Option | Default | Meaning |
|---|---|---|
| `-o`, `--output FILE.json` | | Train, and write the model here |
| `--name` | the file's name | The model's name in manifests: lower-case letters, digits, `_` and `-` |
| `--exam FILE.json` | | Test this model instead |
| `--tuned FILE.json` | | Compare this model with count bets tuned to its rules instead. Nothing to pass |
| `--fractions FILE.json` | | Try this model with [other fractions and bankrolls](#which-fraction-for-which-bankroll) instead. Nothing to pass |
| `--sit-out FILE.json` | | Compare this model and count bets with and without [sitting out](#sitting-rounds-out) instead. Nothing to pass |
| `--table-sizes FILE.json` | | Try sitting out with this model beside 1, 3 and 5 other seats instead. Nothing to pass |
| `--full` | off | The size of the shipped model (10 minutes), of its test or of a comparison (half an hour or more each) |

SPEC [section 6.8](../SPEC.md) explains the file.

### Play them

```toml
# my_trained_bets.toml
[experiment]
name = "my_trained_bets"
rounds = 10_000_000
seed = 1

[rules]
decks = 6
surrender = "late"

[betting]
min_bet = 1
max_bet = 12

[bankroll]
units = 1000
session_rounds = 500

[[seats]]
strategy = "strategies/trained_6d_s17.json"
bettor = { type = "trained", model = "strategies/trained_6d_s17_bets.json" }

[output]
excel_summary = true
```

```bash
bjsim run my_trained_bets.toml --out runs/my_trained_bets
```

Put your own files in their place to play those. `experiments/betting/trained_bets.toml`
compares the same player with trained bets and with the default count spread and
Kelly on the count.
The [visualizer](#18-the-visualizer) plays such a table too.

### Read the results

These are the shipped models' results, per 1,000 rounds, from the full test. Its rules
and its 1,000 units are those of the file above, late surrender included:

| Player | Bets | Net, units | Per unit bet | Average bet | SCORE | Average drawdown |
|---|---|---|---|---|---|---|
| Trained | Trained | +25.7 | +1.24% | 2.07 | 46 | 89 |
| Trained | Count spread | +18.1 | +1.14% | 1.59 | 37 | 69 |
| Trained | Half Kelly on the count | +14.5 | +0.96% | 1.51 | 31 | 61 |
| `illustrious_18` | Count spread | +12.7 | +0.80% | 1.59 | 19 | 69 |
| `basic_computed` | Count spread | +9.9 | +0.63% | 1.58 | 12 | 68 |
| `basic_computed` | Flat | −3.5 | −0.35% | 1.00 | none | 31 |

None of the 400,000 sessions of any of them went broke, so the risk of ruin in 500
rounds with 1,000 units is below 0.001%.

- **Compare SCORE, not the net.** A bettor can win more simply by betting more. SCORE
  weighs the win against the swings. A million rounds are too few to compare two good
  bettors: their intervals overlap, and either may come out ahead.
- **Play and bets both matter.** With the same spread, trained play raises SCORE from 12 to
  37.
- **The count bets above are the defaults, not tuned to this game.** They expect too
  little of a high count here and raise the bet too late. Tuned, they make up two
  thirds of the gap, as a later and larger test shows (a billion rounds each, all with
  the trained player):

  | Bets | SCORE | Bankroll growth per session |
  |---|---|---|
  | Trained | 46.7 ± 0.8 | 0.93% |
  | `{ type = "kelly", base_edge = -0.0027, edge_per_count = 0.0067 }` | 41.9 ± 0.8 | 0.87% |
  | `{ type = "spread", steps = [[1, 2], [2, 4], [3, 8], [4, 12]] }` | 41.6 ± 0.8 | 0.88% |
  | `"spread"` | 33.4 ± 0.7 | 0.64% |
  | `"kelly"` | 31.4 ± 0.7 | 0.56% |

  So the trained bets are worth about 5 points of SCORE more than a well-tuned count,
  not the 13 to 15 that the defaults suggest.
- **Money sets the bets.** Half Kelly bets a share of the bankroll, so with 200 units
  the bets hardly leave the minimum, and the spread then wins more, at a small risk
  of ruin. A [larger fraction](#which-fraction-for-which-bankroll) mends that.
- **Luck still rules a session.** In 500 rounds the trained pair wins about 12 units on average,
  but one session in 20 loses 120 units or more, and 45% of sessions lose something.

[FR-BET-014](spec/bet.md) has the exact results with their intervals.

## 18. The visualizer

A window that shows a table being played, one event at a time. Start it from the
repository's folder:

```bash
cd crates/bj-viz
cargo tauri dev
```

The first start compiles for some minutes. The command keeps running until you
close the window.

### Open something

Press **Open…** and choose one of these:

| File | Shows |
|---|---|
| An experiment (`.toml`) | A live table with its rules and seats, dealt on without end. Not one with a `[sweep]` |
| A run's `manifest.json` | That run, round for round. For a sweep, take the one in a point's folder |
| An `events.jsonl` | The recorded rounds |

If a seat uses a chart file that the viewer cannot find, it asks for the
**Folder you run bjsim in**. Enter the repository's folder and press **Open
again**. It also asks if the file it found has changed since the run.

### Controls

| Control | Does |
|---|---|
| **Chunk**, **Round**, **Go to** | Jump to a round, numbered from 0 as in the tables. Far into a large chunk this takes a moment |
| **Step back**, **Step** | One event back or forward |
| **Play** / **Pause** | Keep going, or stop |
| **Speed** | From 1 to 1000 events per second. Can be changed while playing |

### What you see

- **At the top:** chunk, round and number of shuffles, the session if there is a
  bankroll, running count, true count and cards left.
- **The table:** the dealer's cards, with the hole card face down until it is
  turned up, and each seat with its strategy, money, bets, plays and results. ▸
  marks the seat that played last. `≠ Hit (chart: Stand)` means that a play
  departed from the seat's chart, on purpose or by mistake. `✕ Ruined` means
  that the seat is broke. Without it, "Sits this round out" was the seat's own choice.
- **Bankroll,** below: a line of a seat's money. The first list picks the seat,
  the second **Whole chunk** or **Latest session**. Point at the line, or select
  it and use the arrow keys, Home and End, to read single rounds. ✕ marks a
  ruin. Without a bankroll the chart is called **Units won**.
- **Strategy chart,** on the right: the chart of the seat that is playing, with
  the cell in use marked. The list can keep it on one seat instead of **Follow
  the play**. Strategies that do not play from a chart show "No chart".
- **Events,** on the right: the latest 200 events, newest first.

Seats are numbered from 1 here.

## 19. Troubleshooting

| Message or problem | What to do |
|---|---|
| `bjsim` is not recognized / command not found | Open a new terminal after installing. Or use `cargo run --release --bin bjsim --` |
| `linker link.exe not found` while building | Install the Visual Studio Build Tools with "Desktop development with C++" |
| A run is very slow | Use the installed command or `--release`. `oracle_shoe` and `perfect_counter` are slow by nature: play fewer rounds |
| `output directory ... already holds a run: choose another, or empty it first` | Give another `--out`, or delete the old folder |
| `unknown strategy: "..."` | The message lists the valid names. A chart file must end in `.toml`, a trained model in `.json` |
| `it was trained for other rules than this table's` | A trained model plays only the rules it knows. Change the table's rules to those it lists, or [train another](#train-a-player) |
| `rules: unknown field ...`, `unknown option ... for ...` | A misspelled key, or one in the wrong section. The message lists the valid ones |
| `cannot read chart file ...` | The path starts from the folder you are in, not from the experiment file |
| `... is not a multiple of bankroll.session_rounds = ...` | Use the value it suggests. It can be about `rounds` or `chunk_rounds` |
| `kelly bets a share of the bankroll, so it needs a [bankroll]` | Add a `[bankroll]` section. The same goes for `trained` |
| `sit_out = true lets seat ... bet nothing, but no other seat always plays` | Add a seat with flat bets, such as `strategy = "basic_computed"`, or remove `sit_out` ([why](#sitting-rounds-out)) |
| `counter_ev adds columns to the decisions table, so it needs decisions` | Set `decisions = "parquet"` |
| `needs a table it can predict` | `oracle_shoe` with `objective = "shoe"` cannot sit with `random`, `noisy` or `explore` |
| `the [sweep] of this experiment varies rules....` | `strategy compute` and `diff` need one set of rules. Put it in a file of its own, such as one line `decks = 2`, and give that to `--rules` |
| `rules: unknown field ...` or ``unexpected `...` outside [rules]`` from `strategy compute` | A misspelled rule. The names are in [chapter 5](#rules) |
| `the chart of basic_computed depends on the rules` | Write it with `strategy compute`, then show that file |
| `chunk ... is out of range`, `round index ... is out of range` | The message names the last valid one. With a bankroll, chunks can end early |
| `the strategy ... is faulty: it chose ..., which is not allowed` | A bug in the strategy, not in your experiment. The run stopped because its results would be wrong. Report it with the message, which names the round |
| `... has changed since this run` | Replay needs the chart file or trained model as it was, down to its line ends. Put that version back, from git for example, or run the experiment again |
| `the hands table is not as the run wrote it`, or a replay warns that a folder `holds ... files, but the run wrote ...` | With fewer files, or some cut short: copy the folder again, or run the experiment again. With more: move your own files out of it |
| `there is no manifest.json in ...` | Name the folder of a run, or of a sweep's point. If it is, the run did not finish |
| Replay refuses an old run | It was made before the way of shuffling changed. Run the experiment again |
| Warnings about a chart: `made for ...`, `rows filled in by default` | The run went on. Check that the chart fits the table's rules |
| `ModuleNotFoundError: No module named 'bjsim'` | Use `.venv/Scripts/python`, not the system's Python |
| `bjsim.gym needs gymnasium`, or pandas asks for `pyarrow` | Install the extras, from the repository's folder: `.venv/Scripts/python -m pip install -e "crates/bj-py[parquet,gym]"`. Do not install a package called `bjsim` from the internet |
| N0 and SCORE are empty | They only exist for a player who wins |
| `note: nothing was written` | `--out` only names the folder. Say what to write in the file's `[output]` section |
| `Best Is Clear` says `Not ranked` | Use `explore` with `base = "basic_computed"` and without `scope = "all"` |
| Two runs give the same numbers | They have the same seed. Change it with `--seed` |

## 20. What it does not do

- `bjsim` itself does not train models: [scripts](#train-a-player) do, with its data.
  It plays only models of its own format, not neural networks from elsewhere.
- Agents in `bjsim.Env` choose plays, not bets. In Gymnasium they can choose
  [both](#let-the-agent-choose-its-bets). An agent trained there does not become a
  bettor for `bjsim run`: trained bettors come from [a script](#train-its-bets).
- It only knows the Hi-Lo count, and no continuous shuffling machines.
- You cannot play by hand in the visualizer.

What the program is required to do is in [docs/spec/](spec/index.md), and why it
is built the way it is in [architecture.md](architecture.md) and
[docs/decisions/](decisions/).
