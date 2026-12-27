// [FR-STRAT-008]

use bj_core::action::Action;
use bj_core::event::GameEvent;
use bj_core::view::{DecisionView, InsuranceView};

use crate::random::pick_random_legal;
use crate::strategy::{OracleContext, Privileges, SeatRng, Strategy};

/// First decision of each hand is random (detected via `num_cards == 2`),
/// then follows the base strategy.
///
/// Stateless: `num_cards == 2` reliably detects the first decision since the
/// table always deals two cards before asking.
#[derive(Clone)]
pub struct ExploreStrategy {
    base: Box<dyn Strategy>,
}

impl std::fmt::Debug for ExploreStrategy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExploreStrategy")
            .field("base", &self.base.id())
            .finish()
    }
}

impl ExploreStrategy {
    pub fn new(base: Box<dyn Strategy>) -> Self {
        Self { base }
    }
}

impl Strategy for ExploreStrategy {
    fn id(&self) -> &str {
        "explore"
    }

    fn decide(&mut self, view: &DecisionView, rng: &mut SeatRng) -> Action {
        if view.num_cards == 2 {
            // First decision: random legal action
            pick_random_legal(view.allowed, rng)
        } else {
            // Subsequent decisions: follow base
            self.base.decide(view, rng)
        }
    }

    fn insurance(&mut self, view: &InsuranceView, rng: &mut SeatRng) -> bool {
        self.base.insurance(view, rng)
    }

    fn even_money(&mut self, view: &InsuranceView, rng: &mut SeatRng) -> bool {
        self.base.even_money(view, rng)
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

    fn on_event(&mut self, event: &GameEvent) {
        self.base.on_event(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dealer_mimic::DealerMimic;
    use bj_core::action::AllowedActions;
    use bj_core::card::{Card, FIVE, SIX, THREE, TWO};
    use bj_core::Hand;
    use rand::SeedableRng;

    fn make_view(cards: &[u8], dealer_up: u8, allowed_bits: u8) -> DecisionView {
        let card_objs: Vec<Card> = cards.iter().map(|&r| Card::new(r)).collect();
        let mut hand = Hand::new();
        for &c in &card_objs {
            hand.push(c);
        }
        DecisionView {
            cards: card_objs,
            best_total: hand.best_total(),
            hard_total: hand.hard_total(),
            is_soft: hand.is_soft(),
            is_pair: hand.is_pair(),
            num_cards: hand.num_cards(),
            is_split_hand: false,
            split_depth: 0,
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
    fn first_decision_is_random() {
        let base = Box::new(DealerMimic::new(false));
        let mut explore = ExploreStrategy::new(base);
        let allowed =
            AllowedActions::HIT | AllowedActions::STAND | AllowedActions::DOUBLE;
        let view = make_view(&[FIVE, SIX], TWO, allowed); // 2 cards

        let mut saw_hit = false;
        let mut saw_stand = false;
        let mut saw_double = false;
        for i in 0..200u64 {
            let mut rng_i = SeatRng::seed_from_u64(i);
            let action = explore.decide(&view, &mut rng_i);
            match action {
                Action::Hit => saw_hit = true,
                Action::Stand => saw_stand = true,
                Action::Double => saw_double = true,
                _ => {}
            }
        }
        assert!(saw_hit && saw_stand && saw_double, "should exercise all legal actions");
    }

    #[test]
    fn subsequent_decisions_follow_base() {
        let base = Box::new(DealerMimic::new(false));
        let mut explore = ExploreStrategy::new(base);
        let mut rng = SeatRng::seed_from_u64(42);
        let allowed = AllowedActions::HIT | AllowedActions::STAND;

        // 3 cards: not the first decision
        let view = make_view(&[FIVE, SIX, THREE], TWO, allowed); // hard 14, 3 cards
        for _ in 0..50 {
            let action = explore.decide(&view, &mut rng);
            // DealerMimic hits below 17
            assert_eq!(action, Action::Hit);
        }
    }
}
