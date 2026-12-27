//! Statistical validation of the EV calculator, the computed charts and the
//! simulator's returns. SPEC §7 and §12.5. [NFR-STRAT-004] [NFR-RUN-003]
//!
//! Slow, so ignored by default but for the shuffle check. In a release build:
//!     cargo test --release -p bj-sim --test validation -- --ignored --nocapture
//!
//! The tests live here rather than in bj-strategy because they need the
//! simulator, which depends on it. Seeds are fixed, so a result is reproducible;
//! tolerances are in standard errors (SE) of the measured quantity.

use bj_core::card::NUM_RANKS;
use bj_core::rules::{EnhcLose, HoleCardRule, Rules, SurrenderRule};
use bj_core::{Action, Card, Decision, DecisionView, Shoe, Step, Table};
use bj_sim::aggregator::WelfordAccumulator;
use bj_sim::seed::derive_chunk_seed;
use bj_strategy::computed::compute_basic_chart;
use bj_strategy::ev::{
    action_evs, dealer_dist, ev_split, Composition, DealerCache, PlayerCache, PlayerState,
};
use bj_strategy::CompiledChart;
use rand::{Rng, SeedableRng};
use rand_xoshiro::Xoshiro256PlusPlus;
use rayon::prelude::*;

const SEED: u64 = 20_261_211;

/// Dealer up-card values in chart column order.
const UPS: [u8; 10] = [2, 3, 4, 5, 6, 7, 8, 9, 10, 1];

/// Plays a round to its end, answering every play decision with `decide`.
fn finish(
    table: &mut Table,
    mut step: Step,
    mut decide: impl FnMut(&DecisionView) -> Action,
) -> bj_core::RoundResult {
    loop {
        let decision = match step {
            Step::RoundComplete(result) => return result,
            Step::NeedDecision { ref view, .. } => Decision::Play(decide(view)),
            Step::NeedInsurance { .. } => Decision::Insurance(false),
            Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        };
        step = table.apply(decision, &mut ());
    }
}

/// Plays `rounds` rounds, each from a freshly shuffled shoe, split over chunks
/// with their own random streams, and folds each result into a chunk's `T`.
fn fresh_shoe_rounds<T: Send + Default>(
    rules: &Rules,
    rounds: u64,
    seed: u64,
    decide: impl Fn(&DecisionView) -> Action + Sync,
    record: impl Fn(&mut T, &bj_core::RoundResult) + Sync,
) -> Vec<T> {
    const CHUNKS: u64 = 1000;
    (0..CHUNKS)
        .into_par_iter()
        .map(|chunk| {
            let mut rng = Xoshiro256PlusPlus::seed_from_u64(derive_chunk_seed(seed, chunk));
            let mut table = Table::new(rules.clone());
            let mut out = T::default();
            for _ in 0..rounds / CHUNKS {
                table.shuffle_and_burn(&mut rng, &mut ());
                let step = table.begin_round(&mut ());
                record(&mut out, &finish(&mut table, step, &decide));
            }
            out
        })
        .collect()
}

/// SPEC §7 validation 1: the exact dealer distribution against dealers drawing
/// in the engine. Each round has a fresh shoe, so the up-card's distribution is
/// exactly that of the full shoe minus the up-card; the player stands and the
/// dealer always plays. About 2 minutes. [FR-STRAT-010]
#[test]
#[ignore]
fn dealer_outcomes_match_simulation() {
    const ROUNDS: u64 = 40_000_000;
    let mut bust_z = Vec::new();
    let mut chi_square = 0.0;
    let mut degrees = 0;
    for (i, (decks, h17)) in
        [1, 2, 6, 8].into_iter().flat_map(|d| [(d, false), (d, true)]).enumerate()
    {
        let rules = Rules {
            decks,
            dealer_hits_soft_17: h17,
            dealer_plays_if_all_resolved: true,
            ..Rules::default()
        };
        // counts[up][outcome], outcomes as in `DealerDist`; blackjacks left out.
        type Counts = [[u64; 6]; 11];
        let parts: Vec<Counts> = fresh_shoe_rounds(
            &rules,
            ROUNDS,
            SEED + i as u64,
            |_| Action::Stand,
            |counts: &mut Counts, result| {
                if !result.dealer_blackjack {
                    let outcome = (result.dealer_total as usize - 17).min(5);
                    counts[result.dealer_cards[0].value() as usize][outcome] += 1;
                }
            },
        );
        let mut worst: f64 = 0.0;
        for up in UPS {
            let mut comp = Composition::full_shoe(decks);
            comp.remove(up as usize);
            let expected = dealer_dist(&comp, up, h17, up == 1 || up == 10, &mut DealerCache::new());
            let counts: Vec<u64> =
                (0..6).map(|o| parts.iter().map(|p| p[up as usize][o]).sum()).collect();
            let n = counts.iter().sum::<u64>() as f64;
            for o in 0..6 {
                let (seen, want) = (counts[o] as f64, n * expected[o]);
                chi_square += (seen - want).powi(2) / want;
            }
            degrees += 5;
            let p = expected[5];
            let z = (counts[5] as f64 / n - p) / (p * (1.0 - p) / n).sqrt();
            worst = worst.max(z.abs());
            bust_z.push((format!("{decks}D {} up {up}", if h17 { "H17" } else { "S17" }), z));
        }
        println!("{decks} decks, h17={h17}: worst bust rate {worst:.2} SE off");
    }
    // Normal approximation to chi-square, ample at 400 degrees of freedom.
    let chi_z = (chi_square - degrees as f64) / (2.0 * degrees as f64).sqrt();
    println!("all outcomes: chi-square {chi_square:.1} on {degrees} degrees ({chi_z:+.2} SE)");
    for (cell, z) in &bust_z {
        assert!(z.abs() <= 3.0, "{cell}: simulated bust rate {z:+.2} SE from the exact one");
    }
    assert!(chi_z.abs() < 3.0, "outcome distribution: chi-square {chi_z:+.2} SE off");
}

/// One chart cell: the two-card hands played by it, with how often each comes
/// up against this up-card.
struct Cell {
    name: String,
    up: u8,
    hands: Vec<((u8, u8), f64)>,
}

fn cells(chart: &CompiledChart, rules: &Rules) -> Vec<Cell> {
    let mut out = Vec::new();
    for (col, up) in UPS.into_iter().enumerate() {
        let weigh = |c1: u8, c2: u8| {
            let mut comp = Composition::full_shoe(rules.decks);
            comp.remove(up as usize);
            let p1 = comp.prob(c1 as usize);
            comp.remove(c1 as usize);
            p1 * comp.prob(c2 as usize)
        };
        let splits = |v: u8| chart.pairs[v as usize - 1][col].is_split();
        let up_name = ["A", "2", "3", "4", "5", "6", "7", "8", "9", "T"][up as usize - 1];
        for total in 5..=20u8 {
            let hands = (2..=10u8)
                .filter(|&a| (2..=10).contains(&total.wrapping_sub(a)))
                .map(|a| (a, total - a))
                .filter(|&(a, b)| a != b || !splits(a))
                .map(|(a, b)| ((a, b), weigh(a, b)))
                .collect();
            out.push(Cell { name: format!("hard {total} vs {up_name}"), up, hands });
        }
        for other in 2..=9u8 {
            let name = format!("soft {} vs {up_name}", other + 11);
            out.push(Cell { name, up, hands: vec![((1, other), 1.0)] });
        }
        for v in 1..=10u8 {
            let name = format!("pair {v} vs {up_name}");
            out.push(Cell { name, up, hands: vec![((v, v), 1.0)] });
        }
    }
    out
}

/// What each action earns in a cell, measured on the same shoes.
struct Measured {
    name: String,
    chosen: Action,
    calculated: [f64; 5],
    /// Per action: its net, and its net minus the chosen action's.
    actions: Vec<(Action, WelfordAccumulator, WelfordAccumulator)>,
}

fn standard_error(w: &WelfordAccumulator) -> f64 {
    (w.sample_variance() / w.count as f64).sqrt()
}

/// Deals the cell's hands `samples` times from full shoes and plays each legal
/// action on the very same shoe, followed by the chart. Hands from a split are
/// played by the chart throughout. Under US peek, dealer blackjacks are left out,
/// as they are from the EVs.
fn measure(chart: &CompiledChart, rules: &Rules, cell: &Cell, samples: u64, seed: u64) -> Measured {
    let das = rules.double_after_split;
    let total_weight: f64 = cell.hands.iter().map(|h| h.1).sum();
    let mut rng = Xoshiro256PlusPlus::seed_from_u64(seed);
    let mut measured: Vec<(Action, WelfordAccumulator, WelfordAccumulator)> = Vec::new();
    let mut chosen_net = Vec::new();
    let card = |value: u8| Card::new(value - 1);

    let mut done = 0;
    while done < samples {
        let mut pick = rng.gen::<f64>() * total_weight;
        let mut hand = cell.hands[0].0;
        for &(h, w) in &cell.hands {
            hand = h;
            pick -= w;
            if pick <= 0.0 {
                break;
            }
        }
        // Undealt cards by rank; only as many as a round can use are drawn.
        let mut counts = [4 * rules.decks as usize; NUM_RANKS];
        for v in [hand.0, cell.up, hand.1] {
            counts[v as usize - 1] -= 1;
        }
        let mut left: usize = counts.iter().sum();
        let mut order = Vec::with_capacity(64);
        order.extend([card(hand.0), card(cell.up), card(hand.1)]);
        while order.len() < 48 && left > 0 {
            let mut i = rng.gen_range(0..left);
            let rank = counts.iter().position(|&n| i < n || { i -= n; false }).unwrap();
            counts[rank] -= 1;
            left -= 1;
            order.push(Card::new(rank as u8));
        }
        let mut table = Table::with_shoe(rules.clone(), Shoe::from_order(order));
        let mut step = table.begin_round(&mut ());
        if let Step::NeedInsurance { .. } = step {
            step = table.apply(Decision::Insurance(false), &mut ());
        }
        let view = match step {
            Step::NeedDecision { view, .. } => view,
            _ => continue, // dealer blackjack found by the peek
        };
        done += 1;

        let chosen = chart.action(&view, das);
        if measured.is_empty() {
            measured.push((chosen, Default::default(), Default::default()));
            // Not every hand of a cell with several can be split. Pairs have cells of
            // their own.
            let same_for_all = |a| a != Action::Split || cell.hands.len() == 1;
            for a in Action::ALL {
                if a != chosen && view.allowed.is_allowed(a) && same_for_all(a) {
                    measured.push((a, Default::default(), Default::default()));
                }
            }
        }
        chosen_net.clear();
        for (action, net, diff) in &mut measured {
            let mut t = table.clone();
            let step = t.apply(Decision::Play(*action), &mut ());
            let x = finish(&mut t, step, |v| chart.action(v, das)).seats[0].total_net;
            chosen_net.push(x);
            net.push(x);
            diff.push(x - chosen_net[0]);
        }
    }
    Measured {
        name: cell.name.clone(),
        chosen: measured[0].0,
        calculated: calculated(rules, cell),
        actions: measured,
    }
}

/// The calculator's EV of each action in the cell (indexed like `Action::ALL`),
/// on the scale `measure` uses.
fn calculated(rules: &Rules, cell: &Cell) -> [f64; 5] {
    let peek = rules.hole_card == HoleCardRule::UsPeek && matches!(cell.up, 1 | 10);
    let mut dealer_cache = DealerCache::new();
    let mut sums = [0.0; 5];
    let mut weights = 0.0;
    for &((a, b), weight) in &cell.hands {
        let mut comp = Composition::full_shoe(rules.decks);
        for v in [a, b, cell.up] {
            comp.remove(v as usize);
        }
        let weight = if peek { weight * (1.0 - comp.prob(11 - cell.up as usize)) } else { weight };
        let dd = dealer_dist(&comp, cell.up, rules.dealer_hits_soft_17, peek, &mut dealer_cache);
        let player = PlayerState { hard_total: a + b, is_soft: a == 1 || b == 1, num_cards: 2 };
        let cache = &mut PlayerCache::new();
        let evs = action_evs(player, &comp, cell.up, &dd, rules, cache);
        let split = if a == b {
            ev_split(a, &comp, cell.up, &dd, rules, cache)
        } else {
            f64::NAN
        };
        let nan = f64::NAN;
        let of = [evs.hit, evs.stand, evs.double.unwrap_or(nan), split, evs.surrender.unwrap_or(nan)];
        for (sum, ev) in sums.iter_mut().zip(of) {
            *sum += weight * ev;
        }
        weights += weight;
    }
    sums.map(|s| s / weights)
}

fn measure_all(rules: &Rules, samples: u64, seed: u64) -> Vec<Measured> {
    let chart = compute_basic_chart(rules);
    let cells = cells(&chart, rules);
    cells
        .par_iter()
        .enumerate()
        .map(|(i, cell)| measure(&chart, rules, cell, samples, derive_chunk_seed(seed, i as u64)))
        .collect()
}

/// SPEC §7 validation 3, over every cell and action: the action the computed
/// chart takes is not beaten by another by more than 3 SE, splits included.
/// Actions are compared on the same shoes, which makes the comparison far
/// sharper than independent rounds would. The calculator's EVs are checked on
/// the way. About 6 minutes. [FR-STRAT-011] [FR-STRAT-012]
///
/// The calculator does not remove the cards a player draws from the shoe
/// (ADR-0010), an error that grows as decks shrink. `beaten` lists the cells
/// where that costs the best play; published charts have the better one. The
/// two-deck cells lose 0.003 and 0.006 units, measured with 20 million shoes; at
/// this sample size they only show up by chance.
#[test]
#[ignore]
fn computed_chart_is_not_beaten() {
    const SAMPLES: u64 = 400_000;
    let d = Rules { surrender: SurrenderRule::Late, ..Rules::default() };
    let enhc = Rules { hole_card: HoleCardRule::Enhc, surrender: SurrenderRule::None, ..d.clone() };
    let mut failures = Vec::new();
    for (name, rules, beaten) in [
        ("6D S17 LS", d.clone(), vec![]),
        ("6D H17 LS", Rules { dealer_hits_soft_17: true, ..d.clone() }, vec![]),
        ("6D S17 ENHC", enhc.clone(), vec![]),
        ("6D S17 ENHC obo", Rules { enhc_lose: EnhcLose::OriginalBetOnly, ..enhc }, vec![]),
        ("2D S17 LS", Rules { decks: 2, ..d.clone() }, vec!["hard 11 vs A", "pair 6 vs 7"]),
        // 7-7 is played by the hard 14 row: a chart has no surrender code for a
        // pair that is not split (FR-STRAT-003).
        ("1D S17 LS", Rules { decks: 1, ..d }, vec!["soft 13 vs 4", "pair 7 vs T"]),
    ] {
        // Stand EVs are exact. The rest are off by the approximation above: about
        // 0.02 on one deck, inversely proportional to the number of decks.
        let bias = 0.03 / rules.decks as f64;
        let mut worst = [const { (String::new(), 0.0f64) }; 5];
        let check_ev = |m: &Measured, a: Action, net: &WelfordAccumulator, bias: f64| {
            let off = net.mean - m.calculated[a as usize];
            // 4.5 SE: about 1,200 EVs are checked per rule set.
            (off.abs() > 4.5 * standard_error(net) + bias)
                .then(|| format!("{name}, {}: {a:?} EV off by {off:+.4}", m.name))
        };
        for m in measure_all(&rules, SAMPLES, SEED) {
            for (action, net, diff) in &m.actions {
                let z = diff.mean / standard_error(diff);
                if *action != m.chosen && z > 2.0 {
                    println!(
                        "{name}, {}: {action:?} beats {:?} by {:.4} ({z:.1} SE)",
                        m.name, m.chosen, diff.mean
                    );
                    if z > 3.0 && !beaten.contains(&m.name.as_str()) {
                        failures.push(format!("{name}, {}: {action:?} beats {:?}", m.name, m.chosen));
                    }
                }
                let off = net.mean - m.calculated[*action as usize];
                if off.abs() > worst[*action as usize].1.abs() {
                    worst[*action as usize] = (m.name.clone(), off);
                }
                // Resplits are not modelled, so splits are checked below.
                if *action != Action::Split {
                    let bias = if *action == Action::Stand { 0.0 } else { bias };
                    failures.extend(check_ev(&m, *action, net, bias));
                }
            }
        }
        print!("{name}: largest EV errors");
        for (action, (cell, off)) in Action::ALL.iter().zip(&worst).take(4) {
            print!(", {action:?} {off:+.4} ({cell})");
        }
        println!();

        // With no resplitting, the split EV leaves out nothing else.
        let two_hands = Rules { max_split_hands: 2, ..rules.clone() };
        let mut worst = 0.0f64;
        for m in measure_all(&two_hands, SAMPLES / 4, SEED + 1) {
            for (_, net, _) in m.actions.iter().filter(|(a, ..)| *a == Action::Split) {
                worst = worst.max((net.mean - m.calculated[Action::Split as usize]).abs());
                failures.extend(check_ev(&m, Action::Split, net, 2.0 * bias));
            }
        }
        println!("{name}: largest split EV error without resplitting {worst:.4}");
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// SPEC §7 validation 3 as worded: an `explore` run through the experiment
/// runner. About 1 minute. [FR-STRAT-008] [FR-STRAT-012]
///
/// Every cell and action is compared, splits included: `explore` randomizes only
/// the play on the original two cards, so a split is followed by the chart's own
/// play of the new hands (`FR-STRAT-018`).
#[test]
#[ignore]
fn explore_run_does_not_beat_the_computed_chart() {
    use bj_sim::excel_aggregator::index_to_class;
    use bj_strategy::CellCode;

    let mut config = bj_sim::ExperimentConfig::from_toml(&format!(
        "[experiment]\nname = \"explore\"\nrounds = 300_000_000\nseed = {SEED}\nchunk_rounds = 250_000\n\
         [rules]\nsurrender = \"late\"\n\
         [[seats]]\nstrategy = \"explore\"\nbase = \"basic_computed\"\n"
    ))
    .unwrap();
    config.output.excel_summary = true; // only collects the per-action results
    let result = bj_sim::run_experiment(&config, None).unwrap();
    let table = result.excel_accumulators.as_ref().unwrap()[0].action_ev.as_ref().unwrap();
    let chart = compute_basic_chart(&config.rules);

    let (mut cells, mut split_cells, mut comparisons) = (0, 0, 0);
    let mut fewest = u64::MAX;
    let mut worst = (f64::NEG_INFINITY, String::new());
    for (class, row) in table.iter().enumerate() {
        let class = index_to_class(class);
        let Ok(n) = class[1..].replace('A', "1").parse::<usize>() else { continue }; // BJ
        for (col, actions) in row.iter().enumerate() {
            if class == "S21" {
                continue; // an ace and a ten are a blackjack, never asked
            }
            let code = match &class[..1] {
                "S" => chart.soft[n - 12][col],
                "P" => match chart.pairs[n - 1][col] {
                    pair if pair.is_split() || pair == CellCode::Rp => pair,
                    _ => chart.hard[2 * n - 4][col],
                },
                _ => chart.hard[n - 4][col],
            };
            let chosen = match code {
                CellCode::H => Action::Hit,
                CellCode::S => Action::Stand,
                CellCode::Dh | CellCode::Ds => Action::Double,
                CellCode::Rh | CellCode::Rs | CellCode::Rp => Action::Surrender,
                CellCode::P | CellCode::Ph => Action::Split, // these rules double after splits
            };
            let of = |a: Action| &actions[bj_sim::rows::action_to_u8(a) as usize];
            let best = of(chosen);
            if matches!(class, "H4" | "H20") {
                continue; // only 2-2 and T-T make these, and they have their own rows
            }
            assert!(best.count > 0, "no data for {class}, column {col}");
            cells += 1;
            split_cells += (chosen == Action::Split) as u32;
            for a in Action::ALL {
                let other = of(a);
                if a == chosen || other.count == 0 {
                    continue;
                }
                comparisons += 1;
                fewest = fewest.min(other.count).min(best.count);
                let se = standard_error(other).hypot(standard_error(best));
                let z = (other.mean - best.mean) / se;
                if z > worst.0 {
                    let up = UPS[col];
                    worst = (z, format!("{class} vs {up}: {a:?} against {chosen:?}"));
                }
            }
        }
    }
    println!(
        "{cells} cells ({split_cells} split), {comparisons} comparisons, the rarest action played \
         {fewest} times; closest: {} at {:+.2} SE",
        worst.1, worst.0
    );
    assert_eq!((cells, split_cells), (330, 52), "cells, of which split");
    assert!(comparisons > 1_000, "{comparisons} comparisons");
    assert!(worst.0 <= 3.0, "{} is {:.2} SE better", worst.1, worst.0);
}

/// One rule set of the published house-edge calculator.
struct Published {
    name: &'static str,
    rules: Rules,
    /// "Basic strategy with continuous shuffler", percent.
    edge: f64,
    /// The part of `edge` that corrects the calculator's exact figure, which is
    /// for composition-dependent play, to basic strategy. It is one number per
    /// deck count, applied whatever the other rules, so the figure is not known
    /// to better than about this. Percent.
    correction: f64,
    /// The part of "Basic strategy with cut card" on top of `edge`, percent.
    cut_card: f64,
}

/// House edges of basic strategy, from Michael Shackleford, "Blackjack House Edge
/// Calculator", Wizard of Odds, https://wizardofodds.com/games/blackjack/calculator/
/// (read 2026-12-26). Every rule set: 3:2 unless noted, double any two cards and
/// after splits, split to four hands, split aces get one card, no resplitting aces
/// unless noted. "Player loses only original bet against dealer BJ" is yes for US
/// peek and no for ENHC with `enhc_lose = all`.
fn published() -> Vec<Published> {
    use SurrenderRule::Late;
    let d = Rules::default();
    let six = |name, rules, edge| Published { name, rules, edge, correction: 0.0031, cut_card: 0.020 };
    vec![
        six("6D S17 LS", Rules { surrender: Late, ..d.clone() }, 0.3336),
        six("6D H17 LS", Rules { surrender: Late, dealer_hits_soft_17: true, ..d.clone() }, 0.5305),
        six("6D S17", d.clone(), 0.4062),
        six("6D S17 LS 6:5", Rules { surrender: Late, blackjack_payout: 1.2, ..d.clone() }, 1.6933),
        six("6D S17 resplit aces", Rules { resplit_aces: true, ..d.clone() }, 0.3377),
        six("6D S17 ENHC", Rules { hole_card: HoleCardRule::Enhc, ..d.clone() }, 0.5173),
        Published { name: "8D S17", rules: Rules { decks: 8, ..d.clone() }, edge: 0.4329, correction: 0.0019, cut_card: 0.014 },
        Published { name: "2D H17", rules: Rules { decks: 2, dealer_hits_soft_17: true, ..d.clone() }, edge: 0.3939, correction: 0.0140, cut_card: 0.063 },
        Published { name: "1D S17", rules: Rules { decks: 1, ..d }, edge: -0.1442, correction: 0.0387, cut_card: 0.113 },
    ]
}

/// Percent, with the house's sign.
fn house_edge(net: &WelfordAccumulator) -> (f64, f64) {
    (-100.0 * net.mean, 100.0 * standard_error(net))
}

/// The game and `basic_computed` against published house edges, with a fresh
/// shoe every round: the figure for a continuous shuffler, free of any cut-card
/// effect. Tolerance: 3 SE plus the uncertainty of the published figure.
/// About 5 minutes. [NFR-RUN-003]
#[test]
#[ignore]
fn fresh_shoe_returns_match_published_house_edges() {
    const ROUNDS: u64 = 100_000_000;
    let mut failures = Vec::new();
    for (i, p) in published().into_iter().enumerate() {
        let chart = compute_basic_chart(&p.rules);
        let das = p.rules.double_after_split;
        let parts: Vec<WelfordAccumulator> = fresh_shoe_rounds(
            &p.rules,
            ROUNDS,
            SEED + 100 + i as u64,
            |view| chart.action(view, das),
            |net: &mut WelfordAccumulator, result| net.push(result.seats[0].total_net),
        );
        let mut net = WelfordAccumulator::new();
        parts.iter().for_each(|part| net.merge(part));
        let (edge, se) = house_edge(&net);
        let tolerance = 3.0 * se + p.correction;
        let off = edge - p.edge;
        println!(
            "{:22} simulated {edge:7.4}% (SE {se:.4}), published {:7.4}%, off {off:+.4}, tolerance {tolerance:.4}",
            p.name, p.edge
        );
        if off.abs() > tolerance {
            failures.push(p.name);
        }
    }
    assert!(failures.is_empty(), "house edge off the published one: {failures:?}");
}

/// Every shoe a chunk deals goes to the configured cut card. The house-edge
/// comparison below cannot show this: at one deck its tolerance is as wide as
/// the whole cut-card effect. So the share of rounds that open a new shoe is
/// compared with tables that each deal a single shoe, whose penetration no
/// earlier round can have disturbed. [FR-ENGINE-002] [FR-ENGINE-009]
#[test]
fn chunks_shuffle_as_often_as_the_penetration_asks() {
    use bj_sim::{chunk::run_chunk, Betting, ReferenceCharts, RoundCollector};
    const CHUNKS: u64 = 40;
    const ROUNDS: u64 = 1_000;
    for (decks, seats, penetration) in [(1, 3, 0.75), (1, 7, 0.75), (1, 7, 0.5), (2, 7, 0.9)] {
        let rules = Rules { decks, seats, penetration, ..Rules::default() };
        let chart = compute_basic_chart(&rules);
        let das = rules.double_after_split;
        let strategies: Vec<Box<dyn bj_strategy::Strategy>> = (0..seats)
            .map(|_| Box::new(bj_strategy::ChartStrategy::new(chart.clone(), das)) as _)
            .collect();

        let refs = ReferenceCharts::for_rules(&rules);

        // Shoes per round, chunk by chunk.
        let mut simulated = WelfordAccumulator::new();
        for chunk in 0..CHUNKS {
            let mut rows = RoundCollector::new(0, refs.clone(), rules.shoe_size());
            run_chunk(
                &rules, &strategies, &Betting::one_unit(seats as usize), SEED, chunk, ROUNDS, Some(&mut rows), 1,
                None, None,
            );
            let shoes = rows.hand_rows.last().unwrap().shoe_id + 1;
            simulated.push(shoes as f64 / ROUNDS as f64);
        }

        // Rounds per shoe, each from a table of its own.
        let mut rng = Xoshiro256PlusPlus::seed_from_u64(SEED);
        let mut single = WelfordAccumulator::new();
        for _ in 0..10_000 {
            let mut table = Table::new(rules.clone());
            table.shuffle_and_burn(&mut rng, &mut ());
            let mut rounds = 0;
            while !table.needs_shuffle() {
                let step = table.begin_round(&mut ());
                finish(&mut table, step, |view| chart.action(view, das));
                rounds += 1;
            }
            single.push(rounds as f64);
        }
        let want = 1.0 / single.mean;
        let se = standard_error(&simulated).hypot(want * want * standard_error(&single));
        let off = simulated.mean - want;
        println!(
            "{decks} decks, {seats} seats, {penetration}: {:.4} shoes a round, expected {want:.4} (SE {se:.4})",
            simulated.mean
        );
        // A chunk's last shoe is cut short, which adds up to one shoe per chunk.
        assert!(
            off.abs() <= 4.0 * se + 1.0 / ROUNDS as f64,
            "{decks} decks, {seats} seats: {:.4} shoes a round, expected {want:.4}",
            simulated.mean
        );
    }
}

/// The experiment runner, dealing to a cut card at 75%, against the published
/// figures for a cut card. The calculator does not say where its cut card is, so
/// the tolerance adds half the published cut-card effect to that of
/// `fresh_shoe_returns_match_published_house_edges`. About 4 minutes. [NFR-RUN-003]
#[test]
#[ignore]
fn experiment_returns_match_published_house_edges() {
    let mut failures = Vec::new();
    for p in published() {
        let rules = toml::to_string(&p.rules).unwrap();
        let config = bj_sim::ExperimentConfig::from_toml(&format!(
            "[experiment]\nname = \"edge\"\nrounds = 250_000_000\nseed = {SEED}\nchunk_rounds = 250_000\n\
             [rules]\n{rules}\n[[seats]]\nstrategy = \"basic_computed\"\n"
        ))
        .unwrap();
        let result = bj_sim::run_experiment(&config, None).unwrap();
        let (edge, se) = house_edge(&result.seat_accumulators[0].net);
        let published = p.edge + p.cut_card;
        let tolerance = 3.0 * se + p.correction + p.cut_card / 2.0;
        let off = edge - published;
        println!(
            "{:22} simulated {edge:7.4}% (SE {se:.4}), published {published:7.4}%, off {off:+.4}, tolerance {tolerance:.4}",
            p.name
        );
        if off.abs() > tolerance {
            failures.push(p.name);
        }
    }
    assert!(failures.is_empty(), "house edge off the published one: {failures:?}");
}
