//! perfect_counter in experiments, and against basic_computed. [FR-STRAT-026]

use bj_core::rules::{Rules, SurrenderRule};
use bj_core::{Decision, Step, Table};
use bj_sim::ExperimentConfig;
use bj_strategy::{BasicComputedStrategy, PerfectCounterStrategy, SeatRng, Strategy};
use rand::SeedableRng;

fn config(rounds: u64, threads: usize, h17: bool) -> ExperimentConfig {
    ExperimentConfig::from_toml(&format!(
        r#"
[experiment]
name = "perfect_counter"
rounds = {rounds}
seed = 42
chunk_rounds = 50
threads = {threads}

[rules]
decks = 6
dealer_hits_soft_17 = {h17}
penetration = 0.75
surrender = "late"
double_after_split = true

[[seats]]
strategy = "perfect_counter"
"#
    ))
    .unwrap()
}

/// The strategy keeps dealer odds between decisions; that must not show.
#[test]
fn fr_strat_026_results_do_not_depend_on_threads() {
    let one = bj_sim::run_experiment(&config(400, 1, false), None).unwrap();
    let four = bj_sim::run_experiment(&config(400, 4, false), None).unwrap();
    assert_eq!(one.total_rounds, 400);
    let (a, b) = (&one.seat_accumulators[0], &four.seat_accumulators[0]);
    assert_eq!((a.total_hands, a.total_wagered), (b.total_hands, b.total_wagered));
    // Merging chunks in another order may round the last digit differently.
    assert!((a.net.mean - b.net.mean).abs() < 1e-12);
}

/// Run with: cargo test --release -p bj-sim --test perfect_counter -- --ignored --nocapture
#[test]
#[ignore]
fn perfect_counter_throughput() {
    for h17 in [false, true] {
        let config = config(20_000, 1, h17);
        let start = std::time::Instant::now();
        let result = bj_sim::run_experiment(&config, None).unwrap();
        let rate = result.total_rounds as f64 / start.elapsed().as_secs_f64();
        eprintln!("perfect_counter, 6 decks, H17 {h17}: {rate:.0} rounds/s on one thread");
        assert!(rate > 500.0, "perfect_counter is too slow: {rate:.0} rounds/s");
    }
}

/// Gain over basic_computed in expectation, decision by decision.
///
/// The rounds are played by basic_computed. What each of its choices gives up,
/// against the best choice for the unseen cards, adds up to the whole gain from
/// playing the round as the counter would.
struct Gain {
    play: f64,
    insurance: f64,
    rounds: f64,
}

fn shoe_gain(rules: &Rules, seed: u64, basic: &mut dyn Strategy, counter: &mut PerfectCounterStrategy) -> Gain {
    let mut rng = SeatRng::seed_from_u64(seed);
    let mut table = Table::new(rules.clone());
    table.shuffle_and_burn(&mut rng, &mut ());
    let mut gain = Gain { play: 0.0, insurance: 0.0, rounds: 0.0 };
    while !table.needs_shuffle() {
        gain.rounds += 1.0;
        let mut step = table.begin_round(&mut ());
        loop {
            let decision = match &step {
                Step::RoundComplete(_) => break,
                Step::NeedDecision { view, .. } => {
                    let action = basic.decide(view, &mut rng);
                    let values = counter.action_values(view);
                    let given_up = values.best().unwrap().1 - values.get(action).unwrap();
                    assert!(given_up >= 0.0);
                    gain.play += given_up;
                    Decision::Play(action)
                }
                Step::NeedInsurance { view, .. } | Step::NeedEvenMoney { view, .. } => {
                    // At a 3:2 payout even money is the same bet as insurance.
                    if counter.insurance(view, &mut rng) {
                        let unseen: u16 = view.remaining_by_value.iter().sum();
                        gain.insurance += 1.5 * view.remaining_by_value[10] as f64 / unseen as f64 - 0.5;
                    }
                    match step {
                        Step::NeedInsurance { .. } => Decision::Insurance(false),
                        _ => Decision::EvenMoney(false),
                    }
                }
            };
            step = table.apply(decision, &mut ());
        }
    }
    gain
}

/// Mean per round and its standard error, taking whole shoes as the sample.
fn per_round(shoes: &[Gain], value: impl Fn(&Gain) -> f64) -> (f64, f64) {
    let n = shoes.len() as f64;
    let rounds: f64 = shoes.iter().map(|s| s.rounds).sum();
    let mean = shoes.iter().map(&value).sum::<f64>() / rounds;
    let squares: f64 = shoes.iter().map(|s| (value(s) - mean * s.rounds).powi(2)).sum();
    (mean, (squares * n / (n - 1.0)).sqrt() / rounds)
}

/// Run with: cargo test --release -p bj-sim --test perfect_counter -- --ignored --nocapture
#[test]
#[ignore]
fn perfect_counter_gain_over_basic_computed() {
    const SHOES: u64 = 8_000;
    const WORKERS: u64 = 8;
    for h17 in [false, true] {
        let rules = Rules {
            dealer_hits_soft_17: h17,
            surrender: SurrenderRule::Late,
            ..Rules::default()
        };
        let shoes: Vec<Gain> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..WORKERS)
                .map(|worker| {
                    let rules = &rules;
                    scope.spawn(move || {
                        let mut basic = BasicComputedStrategy::new(rules);
                        let mut counter = PerfectCounterStrategy::new(rules);
                        (worker..SHOES)
                            .step_by(WORKERS as usize)
                            .map(|seed| shoe_gain(rules, seed, &mut basic, &mut counter))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            workers.into_iter().flat_map(|w| w.join().unwrap()).collect()
        });
        let rounds: f64 = shoes.iter().map(|s| s.rounds).sum();
        let (play, play_se) = per_round(&shoes, |s| s.play);
        let (insurance, insurance_se) = per_round(&shoes, |s| s.insurance);
        eprintln!(
            "H17 {h17}, {rounds} rounds, {SHOES} shoes: play {play:.6} ± {play_se:.6}, \
             insurance {insurance:.6} ± {insurance_se:.6} units per round"
        );
        assert!(play > 5.0 * play_se && insurance > 5.0 * insurance_se);
    }
}
