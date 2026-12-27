// [FR-STRAT-005]

use bj_core::action::Action;
use bj_core::view::DecisionView;

use crate::strategy::{Privileges, SeatRng, Strategy};

/// Mimics the dealer: hit below 17, stand on 17+.
/// Never doubles, splits, surrenders, or takes insurance.
#[derive(Debug, Clone)]
pub struct DealerMimic {
    hit_soft_17: bool,
}

impl DealerMimic {
    pub fn new(hit_soft_17: bool) -> Self {
        Self { hit_soft_17 }
    }
}

impl Strategy for DealerMimic {
    fn id(&self) -> &str {
        "dealer_mimic"
    }

    fn decide(&mut self, view: &DecisionView, _rng: &mut SeatRng) -> Action {
        let total = view.best_total;
        let must_hit =
            total < 17 || (total == 17 && view.is_soft && self.hit_soft_17);
        // A split ace that may only be split again or stood on can't be hit.
        if must_hit && view.allowed.is_allowed(Action::Hit) {
            Action::Hit
        } else {
            Action::Stand
        }
    }

    fn privileges(&self) -> Privileges {
        Privileges::NONE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bj_core::action::AllowedActions;
    use bj_core::card::{Card, ACE, EIGHT, FIVE, SEVEN, SIX, TEN, TWO};
    use bj_core::Hand;
    use bj_core::view::DecisionView;
    use rand::SeedableRng;

    fn make_view(cards: &[u8], dealer_up: u8) -> DecisionView {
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
            allowed: AllowedActions::new(AllowedActions::HIT | AllowedActions::STAND),
            cards_remaining: 312,
            remaining_by_value: [0; 11],
            running_count: 0,
            true_count: 0.0,
            hole_card: None,
        }
    }

    fn rng() -> SeatRng {
        SeatRng::seed_from_u64(42)
    }

    #[test]
    fn hits_below_17() {
        let mut s = DealerMimic::new(false);
        let view = make_view(&[TEN, FIVE], TWO); // hard 15
        assert_eq!(s.decide(&view, &mut rng()), Action::Hit);
    }

    #[test]
    fn stands_on_hard_17() {
        let mut s = DealerMimic::new(false);
        let view = make_view(&[TEN, SEVEN], TWO); // hard 17
        assert_eq!(s.decide(&view, &mut rng()), Action::Stand);
    }

    #[test]
    fn hits_soft_17_when_configured() {
        let mut s = DealerMimic::new(true);
        let view = make_view(&[ACE, SIX], TWO); // soft 17
        assert_eq!(s.decide(&view, &mut rng()), Action::Hit);
    }

    #[test]
    fn stands_soft_17_when_not_configured() {
        let mut s = DealerMimic::new(false);
        let view = make_view(&[ACE, SIX], TWO); // soft 17
        assert_eq!(s.decide(&view, &mut rng()), Action::Stand);
    }

    #[test]
    fn stands_on_18() {
        let mut s = DealerMimic::new(true);
        let view = make_view(&[TEN, EIGHT], TWO); // hard 18
        assert_eq!(s.decide(&view, &mut rng()), Action::Stand);
    }

    #[test]
    fn stands_soft_18() {
        let mut s = DealerMimic::new(true);
        let view = make_view(&[ACE, SEVEN], TWO); // soft 18
        assert_eq!(s.decide(&view, &mut rng()), Action::Stand);
    }
}
