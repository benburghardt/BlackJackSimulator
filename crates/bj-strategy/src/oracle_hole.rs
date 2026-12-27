// [FR-STRAT-015]

use bj_core::action::Action;
use bj_core::rules::{HoleCardRule, Rules};
use bj_core::view::{DecisionView, InsuranceView};

use crate::ev::{
    dealer_dist, dealer_dist_known_hole, ev_double, ev_hit, ev_split, ev_stand, ev_surrender,
    Composition, DealerCache, PlayerCache, PlayerState,
};
use crate::strategy::{Privileges, SeatRng, Strategy};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OracleHoleMode {
    Approx,
    Exact,
}

#[derive(Clone, Debug)]
pub struct OracleHoleStrategy {
    mode: OracleHoleMode,
    rules: Rules,
    full_comp: Composition,
}

impl OracleHoleStrategy {
    pub fn new(rules: &Rules, mode: OracleHoleMode) -> Self {
        Self {
            mode,
            rules: rules.clone(),
            full_comp: Composition::full_shoe(rules.decks),
        }
    }

    fn build_composition(&self, view: &DecisionView, hole_value: u8) -> Composition {
        match self.mode {
            OracleHoleMode::Approx => {
                let mut comp = self.full_comp.clone();
                for &c in &view.cards {
                    comp.remove(c.value() as usize);
                }
                comp.remove(view.dealer_up.value() as usize);
                comp.remove(hole_value as usize);
                comp
            }
            OracleHoleMode::Exact => {
                let mut comp = Composition([0; 11]);
                for v in 1..=10usize {
                    comp.0[v] = view.remaining_by_value[v];
                }
                // The visible composition counts the face-down hole card as
                // unseen; this oracle has seen it, so take it out here.
                comp.remove(hole_value as usize);
                comp
            }
        }
    }
}

impl Strategy for OracleHoleStrategy {
    fn id(&self) -> &str {
        "oracle_hole"
    }

    fn decide(&mut self, view: &DecisionView, _rng: &mut SeatRng) -> Action {
        let up_value = view.dealer_up.value();
        let h17 = self.rules.dealer_hits_soft_17;

        let mut dealer_cache = DealerCache::new();
        let mut player_cache = PlayerCache::new();

        let dd = if let Some(hole) = view.hole_card {
            let hole_value = hole.value();
            let comp = self.build_composition(view, hole_value);
            dealer_dist_known_hole(&comp, up_value, hole_value, h17, &mut dealer_cache)
        } else {
            // No hole card (ENHC) — fall back to probabilistic distribution.
            let mut comp = self.full_comp.clone();
            for &c in &view.cards {
                comp.remove(c.value() as usize);
            }
            comp.remove(up_value as usize);
            let peek_no_bj = self.rules.hole_card == HoleCardRule::UsPeek
                && (up_value == 1 || up_value == 10);
            dealer_dist(&comp, up_value, h17, peek_no_bj, &mut dealer_cache)
        };

        let comp_for_player = if let Some(hole) = view.hole_card {
            self.build_composition(view, hole.value())
        } else {
            let mut comp = self.full_comp.clone();
            for &c in &view.cards {
                comp.remove(c.value() as usize);
            }
            comp.remove(up_value as usize);
            comp
        };

        let player = PlayerState {
            hard_total: view.hard_total,
            is_soft: view.is_soft,
            num_cards: view.num_cards as u8,
        };

        let best_total = player.best_total();

        // Evaluate each allowed action and pick the best.
        let stand_ev = ev_stand(best_total, &dd);

        let hit_ev = if view.allowed.is_allowed(Action::Hit) {
            ev_hit(player, &comp_for_player, &dd, &self.rules, &mut player_cache)
        } else {
            f64::NEG_INFINITY
        };

        let double_ev = if view.allowed.is_allowed(Action::Double) {
            ev_double(player, &comp_for_player, &dd, &self.rules)
        } else {
            f64::NEG_INFINITY
        };

        let surrender_ev = if view.allowed.is_allowed(Action::Surrender) {
            ev_surrender()
        } else {
            f64::NEG_INFINITY
        };

        let split_ev = if view.allowed.is_allowed(Action::Split) && view.is_pair {
            let pair_value = view.cards[0].value();
            ev_split(
                pair_value,
                &comp_for_player,
                up_value,
                &dd,
                &self.rules,
                &mut player_cache,
            )
        } else {
            f64::NEG_INFINITY
        };

        // Tie-break order: Stand > Hit > Double > Split > Surrender
        // Use >= so earlier actions in the list win ties.
        let mut best_ev = stand_ev;
        let mut best_action = Action::Stand;

        if hit_ev > best_ev {
            best_ev = hit_ev;
            best_action = Action::Hit;
        }
        if double_ev > best_ev {
            best_ev = double_ev;
            best_action = Action::Double;
        }
        if split_ev > best_ev {
            best_ev = split_ev;
            best_action = Action::Split;
        }
        if surrender_ev > best_ev {
            best_action = Action::Surrender;
        }

        // Safety: ensure the chosen action is actually allowed.
        if !view.allowed.is_allowed(best_action) {
            // Fall back to Stand if allowed, else Hit.
            if view.allowed.is_allowed(Action::Stand) {
                return Action::Stand;
            }
            return Action::Hit;
        }

        best_action
    }

    fn insurance(&mut self, view: &InsuranceView, _rng: &mut SeatRng) -> bool {
        if let Some(hole) = view.hole_card {
            let up = view.dealer_up.value();
            let hv = hole.value();
            (up == 1 && hv == 10) || (up == 10 && hv == 1)
        } else {
            false
        }
    }

    fn even_money(&mut self, view: &InsuranceView, _rng: &mut SeatRng) -> bool {
        // Take even money exactly when dealer has blackjack.
        self.insurance(view, &mut SeatRng::from_seed([0; 32]))
    }

    fn privileges(&self) -> Privileges {
        Privileges::HOLE_CARD
    }
}

use rand::SeedableRng;

#[cfg(test)]
mod tests {
    use super::*;
    use bj_core::card::*;
    use bj_core::action::AllowedActions;
    use bj_core::Hand;

    fn make_view(
        cards: &[u8],
        dealer_up: u8,
        hole_card: Option<u8>,
        allowed_bits: u8,
    ) -> DecisionView {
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
            hole_card: hole_card.map(Card::new),
        }
    }

    fn make_insurance_view(hole_card: Option<u8>, dealer_up: u8) -> InsuranceView {
        InsuranceView {
            cards: vec![Card::new(TEN), Card::new(EIGHT)].into(),
            best_total: 18,
            is_blackjack: false,
            dealer_up: Card::new(dealer_up),
            cards_remaining: 312,
            remaining_by_value: [0; 11],
            running_count: 0,
            true_count: 0.0,
            hole_card: hole_card.map(Card::new),
        }
    }

    #[test]
    fn insures_on_dealer_bj() {
        let rules = Rules::default();
        let mut oracle = OracleHoleStrategy::new(&rules, OracleHoleMode::Approx);
        let mut rng = SeatRng::seed_from_u64(0);

        // Dealer: A up, T hole → BJ → insure
        assert!(oracle.insurance(&make_insurance_view(Some(TEN), ACE), &mut rng));
        // Dealer: T up, A hole → BJ → insure
        assert!(oracle.insurance(&make_insurance_view(Some(ACE), TEN), &mut rng));
        // Dealer: A up, 6 hole → no BJ → don't insure
        assert!(!oracle.insurance(&make_insurance_view(Some(SIX), ACE), &mut rng));
        // No hole card → don't insure
        assert!(!oracle.insurance(&make_insurance_view(None, ACE), &mut rng));
    }

    #[test]
    fn stands_on_20_vs_dealer_20() {
        let rules = Rules::default();
        let mut oracle = OracleHoleStrategy::new(&rules, OracleHoleMode::Approx);
        let mut rng = SeatRng::seed_from_u64(0);

        // Player 20 vs dealer showing T with T hole (dealer 20) → push on stand
        // Standing ties at 0, hitting risks bust → should stand.
        let allowed = AllowedActions::HIT | AllowedActions::STAND;
        let view = make_view(&[TEN, KING], TEN, Some(TEN), allowed);
        let action = oracle.decide(&view, &mut rng);
        assert_eq!(action, Action::Stand);
    }

    #[test]
    fn hits_hard_16_vs_dealer_17() {
        let rules = Rules::default();
        let mut oracle = OracleHoleStrategy::new(&rules, OracleHoleMode::Approx);
        let mut rng = SeatRng::seed_from_u64(0);

        // Player hard 16 vs dealer 7+T=17 → standing loses, hitting has a chance
        let allowed = AllowedActions::HIT | AllowedActions::STAND;
        let view = make_view(&[TEN, SIX], SEVEN, Some(TEN), allowed);
        let action = oracle.decide(&view, &mut rng);
        assert_eq!(action, Action::Hit);
    }

    #[test]
    fn stands_hard_16_vs_dealer_bust() {
        let rules = Rules::default();
        let mut oracle = OracleHoleStrategy::new(&rules, OracleHoleMode::Approx);
        let mut rng = SeatRng::seed_from_u64(0);

        // Player hard 16 vs dealer 6+T=16 → dealer likely busts → stand
        let allowed = AllowedActions::HIT | AllowedActions::STAND;
        let view = make_view(&[TEN, SIX], SIX, Some(TEN), allowed);
        let action = oracle.decide(&view, &mut rng);
        assert_eq!(action, Action::Stand);
    }

    /// The exact composition is what the shoe still holds: the hole card is
    /// taken out of the visible composition once, not twice. [FR-STRAT-015]
    #[test]
    fn exact_composition_removes_hole_card_once() {
        use bj_core::{Decision, Shoe, Step, Table};

        // P: T+3, D: 6 up, 5 in the hole, the shoe's only 5.
        let order = [TEN, SIX, THREE, FIVE, TWO, TEN, NINE, SEVEN].map(Card::new).to_vec();
        let rules = Rules::default();
        let mut table = Table::with_shoe(rules.clone(), Shoe::from_order(order));
        let oracle = OracleHoleStrategy::new(&rules, OracleHoleMode::Exact);

        let mut step = table.begin_round(&mut ());
        for undealt in [&[TWO, TEN, NINE, SEVEN][..], &[TEN, NINE, SEVEN][..]] {
            let Step::NeedDecision { ref view, .. } = step else { panic!("expected decision") };
            let hole = table.dealer_hole_card().unwrap();
            let mut expected = Composition([0; 11]);
            for &rank in undealt {
                expected.add(Card::new(rank).value() as usize);
            }
            assert_eq!(oracle.build_composition(view, hole.value()), expected);
            step = table.apply(Decision::Play(Action::Hit), &mut ());
        }
    }

    /// Asked before the peek with a blackjack in the hole, every other answer
    /// loses the whole bet. [FR-STRAT-015]
    #[test]
    fn early_surrenders_every_hand_to_a_known_dealer_blackjack() {
        let rules = Rules::default();
        let mut oracle = OracleHoleStrategy::new(&rules, OracleHoleMode::Approx);
        let mut rng = SeatRng::seed_from_u64(0);
        let allowed = AllowedActions::HIT
            | AllowedActions::STAND
            | AllowedActions::DOUBLE
            | AllowedActions::SPLIT
            | AllowedActions::SURRENDER;
        for (up, hole) in [(ACE, KING), (TEN, ACE)] {
            for a in ACE..=TEN {
                for b in a..=TEN {
                    if a == ACE && b == TEN {
                        continue; // a player blackjack is never asked
                    }
                    let view = make_view(&[a, b], up, Some(hole), allowed);
                    assert_eq!(oracle.decide(&view, &mut rng), Action::Surrender, "{a} {b}");
                }
            }
        }
    }
}
