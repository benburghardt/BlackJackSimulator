//! Integration tests: drive full rounds via Table with each strategy type.

use bj_core::action::Decision;
use bj_core::event::EventLog;
use bj_core::rules::Rules;
use bj_core::table::{Step, Table};
use bj_strategy::strategy::{SeatRng, Strategy};
use bj_strategy::{
    book_card, ChartStrategy, DealerMimic, ExploreStrategy, NoisyStrategy, RandomStrategy,
};
use rand::SeedableRng;

/// Run N rounds with the given strategy, return total net.
fn run_rounds(strategy: &mut dyn Strategy, rounds: usize, seed: u64) -> f64 {
    let rules = Rules {
        seats: 1,
        ..Rules::default()
    };
    let mut table = Table::new(rules);
    let mut obs = EventLog::default();
    let mut rng = rand_xoshiro::Xoshiro256PlusPlus::seed_from_u64(seed);
    let mut seat_rng = SeatRng::seed_from_u64(seed.wrapping_add(1));
    let mut total_net = 0.0;

    table.shuffle_and_burn(&mut rng, &mut obs);

    for _ in 0..rounds {
        if table.needs_shuffle() {
            table.shuffle_and_burn(&mut rng, &mut obs);
        }
        obs.events.clear();
        let mut step = table.begin_round(&mut obs);

        loop {
            match step {
                Step::RoundComplete(result) => {
                    total_net += result.seats[0].total_net;
                    break;
                }
                Step::NeedDecision { view, .. } => {
                    let action = strategy.decide(&view, &mut seat_rng);
                    step = table.apply(Decision::Play(action), &mut obs);
                }
                Step::NeedInsurance { view, .. } => {
                    let take = strategy.insurance(&view, &mut seat_rng);
                    step = table.apply(Decision::Insurance(take), &mut obs);
                }
                Step::NeedEvenMoney { view, .. } => {
                    let take = strategy.even_money(&view, &mut seat_rng);
                    step = table.apply(Decision::EvenMoney(take), &mut obs);
                }
            }
        }
    }

    total_net
}

#[test]
fn book_card_strategy_runs_1000_rounds() {
    let chart = book_card();
    let mut strategy = ChartStrategy::new(chart, true);
    let net = run_rounds(&mut strategy, 1000, 42);
    // Just verify it runs without panicking. Net should be in a reasonable range.
    assert!(net > -500.0 && net < 500.0, "unexpected net: {net}");
}

#[test]
fn dealer_mimic_runs_1000_rounds() {
    let mut strategy = DealerMimic::new(false);
    let net = run_rounds(&mut strategy, 1000, 42);
    assert!(net > -500.0 && net < 500.0, "unexpected net: {net}");
}

#[test]
fn random_strategy_runs_1000_rounds() {
    let mut strategy = RandomStrategy::default();
    let net = run_rounds(&mut strategy, 1000, 42);
    assert!(net > -1000.0 && net < 500.0, "unexpected net: {net}");
}

#[test]
fn noisy_strategy_runs_1000_rounds() {
    let chart = book_card();
    let base = Box::new(ChartStrategy::new(chart, true));
    let mut strategy = NoisyStrategy::new(base, 0.05);
    let net = run_rounds(&mut strategy, 1000, 42);
    assert!(net > -500.0 && net < 500.0, "unexpected net: {net}");
}

#[test]
fn explore_strategy_runs_1000_rounds() {
    let chart = book_card();
    let base = Box::new(ChartStrategy::new(chart, true));
    let mut strategy = ExploreStrategy::new(base);
    let net = run_rounds(&mut strategy, 1000, 42);
    assert!(net > -1000.0 && net < 500.0, "unexpected net: {net}");
}
