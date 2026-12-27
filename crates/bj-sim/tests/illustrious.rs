//! What the Illustrious 18 gain over basic strategy. [FR-STRAT-024]
//!
//! The ignored tests take minutes:
//! cargo test --release -p bj-sim --test illustrious -- --ignored --nocapture

use bj_core::rules::{Rules, SurrenderRule};
use bj_core::view::{DecisionView, InsuranceView};
use bj_core::{Action, Decision, Step, Table};
use bj_sim::resolve::{chart_warnings, resolve_seats};
use bj_sim::ExperimentConfig;
use bj_strategy::computed::compute_basic_chart;
use bj_strategy::{
    BasicComputedStrategy, IllustriousStrategy, PerfectCounterStrategy, SeatRng, Strategy,
};
use rand::SeedableRng;

fn config(strategy: &str, h17: bool, rounds: u64) -> ExperimentConfig {
    ExperimentConfig::from_toml(&format!(
        r#"
[experiment]
name = "illustrious"
rounds = {rounds}
seed = 42

[rules]
decks = 6
dealer_hits_soft_17 = {h17}
penetration = 0.75
surrender = "late"
double_after_split = true

[[seats]]
strategy = "{strategy}"
"#
    ))
    .unwrap()
}

#[test]
fn fr_strat_024_runs_and_warns_only_where_the_indices_do_not_cover_the_rules() {
    for (h17, warnings) in [(false, 0), (true, 1)] {
        let config = config("illustrious_18", h17, 2_000);
        assert_eq!(chart_warnings(&config.seats, &config.rules).unwrap().len(), warnings);
        assert_eq!(resolve_seats(&config).unwrap()[0].id(), "illustrious_18");
        assert_eq!(bj_sim::run_experiment(&config, None).unwrap().total_rounds, 2_000);
    }
}

type Conversion = fn(f32) -> f32;

/// The Illustrious 18 with the true count converted before it is compared.
#[derive(Clone)]
struct Converted {
    inner: IllustriousStrategy,
    convert: Conversion,
}

impl Strategy for Converted {
    fn id(&self) -> &str {
        "converted"
    }
    fn decide(&mut self, view: &DecisionView, rng: &mut SeatRng) -> Action {
        let true_count = (self.convert)(view.true_count);
        self.inner.decide(&DecisionView { true_count, ..view.clone() }, rng)
    }
    fn insurance(&mut self, view: &InsuranceView, rng: &mut SeatRng) -> bool {
        let true_count = (self.convert)(view.true_count);
        self.inner.insurance(&InsuranceView { true_count, ..view.clone() }, rng)
    }
}

/// What a strategy gives up in one shoe against the perfect counter, by playing
/// it and valuing each of its choices. Two strategies' losses differ by exactly
/// what one gains on the other, without the noise of how the hands come out.
struct Loss {
    play: f64,
    insurance: f64,
    rounds: f64,
}

fn shoe_loss(rules: &Rules, seed: u64, player: &mut dyn Strategy, counter: &mut PerfectCounterStrategy) -> Loss {
    let mut rng = SeatRng::seed_from_u64(seed);
    let mut table = Table::new(rules.clone());
    table.shuffle_and_burn(&mut rng, &mut ());
    let mut loss = Loss { play: 0.0, insurance: 0.0, rounds: 0.0 };
    while !table.needs_shuffle() {
        loss.rounds += 1.0;
        let mut step = table.begin_round(&mut ());
        loop {
            let decision = match &step {
                Step::RoundComplete(_) => break,
                Step::NeedDecision { view, .. } => {
                    let action = player.decide(view, &mut rng);
                    let values = counter.action_values(view);
                    loss.play += values.best().unwrap().1 - values.get(action).unwrap();
                    Decision::Play(action)
                }
                Step::NeedInsurance { view, .. } => {
                    let taken = player.insurance(view, &mut rng);
                    let unseen: u16 = view.remaining_by_value.iter().sum();
                    let value = 1.5 * f64::from(view.remaining_by_value[10]) / f64::from(unseen) - 0.5;
                    loss.insurance += value.max(0.0) - if taken { value } else { 0.0 };
                    Decision::Insurance(taken)
                }
                Step::NeedEvenMoney { .. } => unreachable!("not offered"),
            };
            step = table.apply(decision, &mut ());
        }
    }
    loss
}

fn losses(rules: &Rules, shoes: u64, player: &dyn Strategy) -> Vec<Loss> {
    const WORKERS: u64 = 8;
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..WORKERS)
            .map(|worker| {
                let mut player = player.clone_box();
                scope.spawn(move || {
                    let mut counter = PerfectCounterStrategy::new(rules);
                    (worker..shoes)
                        .step_by(WORKERS as usize)
                        .map(|seed| shoe_loss(rules, seed, &mut *player, &mut counter))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        // Every strategy gets the shoes in the same order, so they pair up.
        workers.into_iter().flat_map(|w| w.join().unwrap()).collect()
    })
}

/// Gain per round of `better` over `worse` and its standard error, pairing the
/// two strategies' losses on the same shuffled shoe.
fn gain(worse: &[Loss], better: &[Loss], part: impl Fn(&Loss) -> f64) -> (f64, f64) {
    let n = worse.len() as f64;
    let per_round = |shoes: &[Loss]| {
        let rounds: f64 = shoes.iter().map(|s| s.rounds).sum();
        (shoes.iter().map(&part).sum::<f64>() / rounds, rounds / n)
    };
    let ((worse_mean, worse_rounds), (better_mean, better_rounds)) = (per_round(worse), per_round(better));
    let squares: f64 = worse
        .iter()
        .zip(better)
        .map(|(w, b)| {
            let deviation = |s: &Loss, mean: f64, rounds: f64| (part(s) - mean * s.rounds) / rounds;
            (deviation(w, worse_mean, worse_rounds) - deviation(b, better_mean, better_rounds)).powi(2)
        })
        .sum();
    (worse_mean - better_mean, (squares / (n - 1.0) / n).sqrt())
}

#[test]
#[ignore]
fn fr_strat_024_gain_over_basic_strategy_in_expectation() {
    const SHOES: u64 = 8_000;
    for h17 in [false, true] {
        let rules = Rules { dealer_hits_soft_17: h17, surrender: SurrenderRule::Late, ..Rules::default() };
        let basic = losses(&rules, SHOES, &BasicComputedStrategy::new(&rules));
        let rounds: f64 = basic.iter().map(|s| s.rounds).sum();
        let left: f64 = basic.iter().map(|s| s.play + s.insurance).sum::<f64>() / rounds;
        eprintln!("H17 {h17}, {rounds} rounds, {SHOES} shoes: perfect play gains {left:.6}");
        let inner = IllustriousStrategy::new(compute_basic_chart(&rules), rules.double_after_split);
        let conversions: [(&str, Conversion); 4] =
            [("exact", |t| t), ("floored", f32::floor), ("truncated", f32::trunc), ("rounded", f32::round)];
        let mut exact = None;
        for (name, convert) in conversions {
            let player = losses(&rules, SHOES, &Converted { inner: inner.clone(), convert });
            let (play, play_se) = gain(&basic, &player, |s| s.play);
            let (insurance, insurance_se) = gain(&basic, &player, |s| s.insurance);
            let (total, total_se) = gain(&basic, &player, |s| s.play + s.insurance);
            eprintln!(
                "  {name}: play {play:.6} ± {play_se:.6}, insurance {insurance:.6} ± {insurance_se:.6}, \
                 total {total:.6} ± {total_se:.6} units per round"
            );
            if name == "exact" {
                assert!(play > 5.0 * play_se && insurance > 5.0 * insurance_se);
                assert!(total < left, "gains more than perfect play: {total}");
                exact = Some(total);
            } else if name == "floored" {
                assert_eq!(exact, Some(total), "flooring must not change a play");
            }
        }
    }
}

/// The same gain from how the hands actually come out.
#[test]
#[ignore]
fn fr_strat_024_gain_over_basic_strategy_in_results() {
    const ROUNDS: u64 = 400_000_000;
    let net = |strategy: &str| {
        let result = bj_sim::run_experiment(&config(strategy, false, ROUNDS), None).unwrap();
        result.seat_accumulators[0].net.clone()
    };
    let (basic, deviating) = (net("basic_computed"), net("illustrious_18"));
    let se = ((basic.variance() + deviating.variance()) / ROUNDS as f64).sqrt();
    let gain = deviating.mean - basic.mean;
    eprintln!(
        "{ROUNDS} rounds each: {:.6} to {:.6}, gain {gain:.6} ± {se:.6} units per round",
        basic.mean, deviating.mean
    );
    assert!(gain > 4.0 * se && gain < 0.0025, "gain {gain} ± {se}");
}
