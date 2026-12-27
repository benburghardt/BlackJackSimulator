// [FR-STRAT-006]

use bj_core::action::{Action, AllowedActions};
use bj_core::view::{DecisionView, InsuranceView};
use rand::Rng;

use crate::strategy::{Privileges, SeatRng, Strategy};

/// Uniform random strategy: picks a random legal action each time.
#[derive(Debug, Clone)]
pub struct RandomStrategy {
    p_insurance: f64,
}

impl RandomStrategy {
    pub fn new(p_insurance: f64) -> Self {
        Self { p_insurance }
    }
}

impl Default for RandomStrategy {
    fn default() -> Self {
        Self { p_insurance: 0.5 }
    }
}

/// Collect legal actions into a small buffer and pick one uniformly.
fn random_legal_action(allowed: AllowedActions, rng: &mut SeatRng) -> Action {
    let mut buf = [Action::Hit; 5];
    let mut count = 0;
    for &action in &Action::ALL {
        if allowed.is_allowed(action) {
            buf[count] = action;
            count += 1;
        }
    }
    debug_assert!(count > 0, "no legal actions");
    buf[rng.gen_range(0..count)]
}

impl Strategy for RandomStrategy {
    fn id(&self) -> &str {
        "random"
    }

    fn decide(&mut self, view: &DecisionView, rng: &mut SeatRng) -> Action {
        random_legal_action(view.allowed, rng)
    }

    fn insurance(&mut self, _view: &InsuranceView, rng: &mut SeatRng) -> bool {
        rng.gen_bool(self.p_insurance)
    }

    fn even_money(&mut self, _view: &InsuranceView, rng: &mut SeatRng) -> bool {
        rng.gen_bool(self.p_insurance)
    }

    // [FR-IO-020]
    fn action_probability(&mut self, view: &DecisionView, action: Action) -> f64 {
        uniform_probability(view.allowed, action)
    }

    fn insurance_probability(&mut self, _view: &InsuranceView) -> f64 {
        self.p_insurance
    }

    fn even_money_probability(&mut self, _view: &InsuranceView) -> f64 {
        self.p_insurance
    }

    fn privileges(&self) -> Privileges {
        Privileges::NONE
    }

    // [FR-STRAT-025]
    fn is_predictable(&self) -> bool {
        false
    }
}

/// The chance that `pick_random_legal` picks this action. [FR-IO-020]
pub fn uniform_probability(allowed: AllowedActions, action: Action) -> f64 {
    if allowed.is_allowed(action) {
        1.0 / allowed.bits().count_ones() as f64
    } else {
        0.0
    }
}

/// Pick a random legal action (public for use by other strategies).
pub fn pick_random_legal(allowed: AllowedActions, rng: &mut SeatRng) -> Action {
    random_legal_action(allowed, rng)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bj_core::card::{Card, FIVE, SIX, TWO};
    use bj_core::Hand;
    use rand::SeedableRng;

    fn make_view(cards: &[u8], dealer_up: u8, allowed_bits: u8) -> DecisionView {
        let card_objs: Vec<Card> = cards.iter().map(|&r| Card::new(r)).collect();
        let mut hand = Hand::new();
        for &c in &card_objs {
            hand.push(c);
        }
        DecisionView {
            cards: card_objs.into(),
            best_total: hand.best_total(),
            hard_total: hand.hard_total(),
            is_soft: hand.is_soft(),
            is_pair: hand.is_pair(),
            num_cards: hand.num_cards(),
            is_split_hand: false,
            split_depth: 0,
            num_hands: 1,
            extra_bets: f64::INFINITY,
            dealer_up: Card::new(dealer_up),
            allowed: AllowedActions::new(allowed_bits),
            cards_remaining: 312,
            remaining_by_value: [0; 11],
            running_count: 0,
            true_count: 0.0,
            hole_card: None,
        }
    }

    #[test]
    fn always_returns_legal_action() {
        let mut s = RandomStrategy::default();
        let mut rng = SeatRng::seed_from_u64(42);
        let allowed = AllowedActions::HIT | AllowedActions::STAND;
        let view = make_view(&[FIVE, SIX], TWO, allowed);
        for _ in 0..100 {
            let action = s.decide(&view, &mut rng);
            assert!(
                action == Action::Hit || action == Action::Stand,
                "got illegal action: {:?}",
                action
            );
        }
    }

    #[test]
    fn exercises_all_legal_actions() {
        let mut s = RandomStrategy::default();
        let mut rng = SeatRng::seed_from_u64(42);
        let allowed = AllowedActions::HIT | AllowedActions::STAND | AllowedActions::DOUBLE;
        let view = make_view(&[FIVE, SIX], TWO, allowed);
        let mut saw_hit = false;
        let mut saw_stand = false;
        let mut saw_double = false;
        for _ in 0..200 {
            match s.decide(&view, &mut rng) {
                Action::Hit => saw_hit = true,
                Action::Stand => saw_stand = true,
                Action::Double => saw_double = true,
                _ => panic!("illegal action"),
            }
        }
        assert!(saw_hit && saw_stand && saw_double);
    }
}
