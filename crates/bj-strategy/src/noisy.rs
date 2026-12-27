// [FR-STRAT-007]

use bj_core::action::Action;
use bj_core::event::GameEvent;
use bj_core::view::{DecisionView, InsuranceView};
use rand::Rng;

use crate::chart::CompiledChart;
use crate::strategy::{OracleContext, Privileges, SeatRng, Strategy};
use crate::trained::TrainedModel;

/// Wraps a base strategy. With `error_rate` probability, picks a random
/// *other* legal action instead of the base action.
#[derive(Clone)]
pub struct NoisyStrategy {
    base: Box<dyn Strategy>,
    error_rate: f64,
}

impl std::fmt::Debug for NoisyStrategy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NoisyStrategy")
            .field("base", &self.base.id())
            .field("error_rate", &self.error_rate)
            .finish()
    }
}

impl NoisyStrategy {
    pub fn new(base: Box<dyn Strategy>, error_rate: f64) -> Self {
        Self { base, error_rate }
    }

    /// The chance of a yes, given the base's.
    fn flipped(&self, base: f64) -> f64 {
        (1.0 - self.error_rate) * base + self.error_rate * (1.0 - base)
    }
}

impl Strategy for NoisyStrategy {
    fn id(&self) -> &str {
        "noisy"
    }

    fn decide(&mut self, view: &DecisionView, rng: &mut SeatRng) -> Action {
        let base_action = self.base.decide(view, rng);

        if rng.gen_bool(self.error_rate) {
            // Pick a random *other* legal action.
            let mut buf = [Action::Hit; 5];
            let mut count = 0;
            for &action in &Action::ALL {
                if action != base_action && view.allowed.is_allowed(action) {
                    buf[count] = action;
                    count += 1;
                }
            }
            if count > 0 {
                return buf[rng.gen_range(0..count)];
            }
            // No other legal actions (only one was legal), return base.
        }

        base_action
    }

    fn insurance(&mut self, view: &InsuranceView, rng: &mut SeatRng) -> bool {
        if rng.gen_bool(self.error_rate) {
            !self.base.insurance(view, rng)
        } else {
            self.base.insurance(view, rng)
        }
    }

    fn even_money(&mut self, view: &InsuranceView, rng: &mut SeatRng) -> bool {
        if rng.gen_bool(self.error_rate) {
            !self.base.even_money(view, rng)
        } else {
            self.base.even_money(view, rng)
        }
    }

    // [FR-IO-020]
    fn action_probability(&mut self, view: &DecisionView, action: Action) -> f64 {
        let others = view.allowed.bits().count_ones() as f64 - 1.0;
        if others < 1.0 || !view.allowed.is_allowed(action) {
            return f64::from(view.allowed.is_allowed(action));
        }
        // An error replaces any other base action by this one, one time in `others`.
        let base = self.base.action_probability(view, action);
        (1.0 - self.error_rate) * base + self.error_rate * (1.0 - base) / others
    }

    fn insurance_probability(&mut self, view: &InsuranceView) -> f64 {
        let base = self.base.insurance_probability(view);
        self.flipped(base)
    }

    fn even_money_probability(&mut self, view: &InsuranceView) -> f64 {
        let base = self.base.even_money_probability(view);
        self.flipped(base)
    }

    fn privileges(&self) -> Privileges {
        self.base.privileges()
    }

    // [FR-STRAT-025]
    fn is_predictable(&self) -> bool {
        false
    }

    // [FR-STRAT-025]
    fn needs_predictable_table(&self) -> bool {
        self.base.needs_predictable_table()
    }

    // [FR-STRAT-016]
    fn set_oracle_context(&mut self, ctx: OracleContext) {
        self.base.set_oracle_context(ctx);
    }

    // [FR-VIZ-008]
    fn chart(&self) -> Option<&CompiledChart> {
        self.base.chart()
    }

    // [FR-STRAT-030]
    fn model(&self) -> Option<&TrainedModel> {
        self.base.model()
    }

    fn on_event(&mut self, event: &GameEvent) {
        self.base.on_event(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dealer_mimic::DealerMimic;
    use bj_core::action::AllowedActions;
    use bj_core::card::{Card, FIVE, TEN, TWO};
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
    fn error_rate_zero_matches_base() {
        let base = Box::new(DealerMimic::new(false));
        let mut noisy = NoisyStrategy::new(base, 0.0);
        let mut rng = SeatRng::seed_from_u64(42);
        let mut base2 = DealerMimic::new(false);
        let mut rng2 = SeatRng::seed_from_u64(42);
        let allowed = AllowedActions::HIT | AllowedActions::STAND;

        let view = make_view(&[TEN, FIVE], TWO, allowed);
        for _ in 0..100 {
            let noisy_action = noisy.decide(&view, &mut rng);
            let base_action = base2.decide(&view, &mut rng2);
            assert_eq!(noisy_action, base_action);
        }
    }

    #[test]
    fn error_rate_one_always_differs() {
        let base = Box::new(DealerMimic::new(false));
        let mut noisy = NoisyStrategy::new(base, 1.0);
        let mut rng = SeatRng::seed_from_u64(42);
        let allowed = AllowedActions::HIT | AllowedActions::STAND;

        // DealerMimic on hard 15 would Hit. With error_rate=1.0 it should Stand.
        let view = make_view(&[TEN, FIVE], TWO, allowed);
        for _ in 0..50 {
            let action = noisy.decide(&view, &mut rng);
            assert_eq!(action, Action::Stand, "should always pick the other action");
        }
    }
}
