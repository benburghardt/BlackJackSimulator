//! The probabilities strategies report for their answers, against how often they
//! give them. [FR-IO-020]

use std::collections::HashMap;

use bj_core::action::{Action, AllowedActions};
use bj_core::card::{Card, ACE, NUM_VALUES, SIX, TEN};
use bj_core::view::{DecisionView, InsuranceView};
use bj_core::Hand;
use bj_strategy::{
    book_card, ChartStrategy, ExploreScope, ExploreStrategy, InsuranceSetting, NoisyStrategy, RandomStrategy,
    SeatRng, Strategy, WithInsurance,
};
use rand::SeedableRng;

fn view(cards: &[u8], allowed: u8) -> DecisionView {
    let mut hand = Hand::new();
    for &c in cards {
        hand.push(Card::new(c));
    }
    DecisionView {
        cards: hand.cards.clone(),
        best_total: hand.best_total(),
        hard_total: hand.hard_total(),
        is_soft: hand.is_soft(),
        is_pair: hand.is_pair(),
        num_cards: hand.num_cards(),
        is_split_hand: false,
        split_depth: 0,
        num_hands: 1,
        extra_bets: f64::INFINITY,
        dealer_up: Card::new(TEN),
        allowed: AllowedActions::new(allowed),
        cards_remaining: 300,
        remaining_by_value: [10; NUM_VALUES],
        running_count: 0,
        true_count: 0.0,
        hole_card: None,
    }
}

fn insurance_view() -> InsuranceView {
    InsuranceView {
        cards: [Card::new(TEN), Card::new(ACE)].into_iter().collect(),
        best_total: 21,
        is_blackjack: true,
        dealer_up: Card::new(ACE),
        cards_remaining: 300,
        remaining_by_value: [10; NUM_VALUES],
        running_count: 0,
        true_count: 0.0,
        hole_card: None,
    }
}

fn book() -> Box<dyn Strategy> {
    Box::new(ChartStrategy::new(book_card(), true))
}

fn noisy(base: Box<dyn Strategy>, error_rate: f64) -> Box<dyn Strategy> {
    Box::new(NoisyStrategy::new(base, error_rate))
}

fn strategies() -> Vec<(&'static str, Box<dyn Strategy>)> {
    let all = |base| Box::new(ExploreStrategy::new(base).with_scope(ExploreScope::All)) as Box<dyn Strategy>;
    vec![
        ("book", book()),
        ("random", Box::new(RandomStrategy::new(0.2))),
        ("explore", Box::new(ExploreStrategy::new(book()))),
        ("explore all", all(book())),
        ("noisy", noisy(book(), 0.3)),
        ("noisy random", noisy(Box::new(RandomStrategy::new(0.2)), 0.3)),
        ("noisy noisy", noisy(noisy(book(), 0.4), 0.3)),
        ("noisy explore", noisy(Box::new(ExploreStrategy::new(book())), 0.25)),
        ("insured", Box::new(WithInsurance::new(noisy(book(), 0.3), InsuranceSetting::Probability(0.7)))),
    ]
}

const DRAWS: u32 = 40_000;

fn check(name: &str, reported: f64, times: u32) {
    let share = times as f64 / DRAWS as f64;
    let se = (reported * (1.0 - reported) / DRAWS as f64).sqrt();
    assert!((share - reported).abs() <= 4.5 * se + 1e-12, "{name}: reported {reported}, seen {share}");
}

#[test]
fn reported_action_probabilities_match_frequencies() {
    // [FR-IO-020]
    use AllowedActions as A;
    let views = [
        view(&[TEN, SIX], A::HIT | A::STAND | A::DOUBLE | A::SURRENDER),
        view(&[TEN, TEN], A::HIT | A::STAND | A::DOUBLE | A::SPLIT),
        view(&[SIX, SIX, SIX], A::HIT | A::STAND),
        view(&[ACE, ACE], A::STAND), // nothing to choose
    ];
    for (name, mut strategy) in strategies() {
        let mut rng = SeatRng::seed_from_u64(7);
        for v in &views {
            let mut seen: HashMap<Action, u32> = HashMap::new();
            for _ in 0..DRAWS {
                *seen.entry(strategy.decide(v, &mut rng)).or_default() += 1;
            }
            let mut total = 0.0;
            for action in Action::ALL.into_iter().filter(|a| v.allowed.is_allowed(*a)) {
                let p = strategy.action_probability(v, action);
                check(&format!("{name} {action:?} {:?}", v.cards), p, seen.get(&action).copied().unwrap_or(0));
                total += p;
            }
            assert!((total - 1.0).abs() < 1e-12, "{name}: {total}");
        }
    }
}

#[test]
fn reported_insurance_probabilities_match_frequencies() {
    // [FR-IO-020]
    let v = insurance_view();
    for (name, mut strategy) in strategies() {
        let mut rng = SeatRng::seed_from_u64(8);
        let insured = (0..DRAWS).filter(|_| strategy.insurance(&v, &mut rng)).count() as u32;
        check(&format!("{name} insurance"), strategy.insurance_probability(&v), insured);
        let even = (0..DRAWS).filter(|_| strategy.even_money(&v, &mut rng)).count() as u32;
        check(&format!("{name} even money"), strategy.even_money_probability(&v), even);
    }
}
