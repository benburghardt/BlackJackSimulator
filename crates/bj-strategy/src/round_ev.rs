//! What the next round is worth to the perfect counter, before any card of it is
//! dealt. [FR-IO-030]

use bj_core::action::AllowedActions;
use bj_core::card::NUM_VALUES;
use bj_core::rules::{HoleCardRule, Rules, SurrenderRule};
use bj_core::view::DecisionView;
use bj_core::{Card, Hand};

use crate::counter_ev::CounterEv;

/// Adds up the best play's EV over every deal of the player's two cards and the
/// dealer's up-card. It takes some 700 times as long as valuing one decision.
pub struct RoundEv {
    rules: Rules,
    plays: CounterEv,
}

impl RoundEv {
    /// Rules under which the player decides something before the peek are refused:
    /// their hands cannot be valued one stage at a time as here. The error reads on
    /// from the name of what needs the value, such as `round_ev`.
    pub fn new(rules: &Rules) -> Result<Self, &'static str> {
        if rules.hole_card != HoleCardRule::UsPeek {
            return Err("needs hole_card = \"us_peek\", but the rules have hole_card = \"enhc\"");
        }
        match rules.surrender {
            SurrenderRule::EarlyAll => {
                return Err("cannot be used with surrender = \"early_all\"; use \"late\" or \"none\"")
            }
            SurrenderRule::EarlyExceptAce => {
                return Err("cannot be used with surrender = \"early_except_ace\"; use \"late\" or \"none\"")
            }
            SurrenderRule::None | SurrenderRule::Late => {}
        }
        Ok(RoundEv { rules: rules.clone(), plays: CounterEv::new(rules) })
    }

    /// Per initial bet, with money for every double, split and insurance bet.
    pub fn value(&mut self, unseen: &[u16; NUM_VALUES]) -> f64 {
        let total: u32 = unseen[1..].iter().map(|&n| n as u32).sum();
        let mut sum = 0.0;
        for up in 1..=10 {
            for first in 1..=10 {
                for second in first..=10 {
                    let mut left = *unseen;
                    let mut chance = if first == second { 1.0 } else { 2.0 };
                    for (dealt, value) in [up, first, second].into_iter().enumerate() {
                        chance *= left[value] as f64 / (total as f64 - dealt as f64);
                        left[value] = left[value].saturating_sub(1);
                    }
                    if chance > 0.0 {
                        sum += chance * self.deal_value(up as u8, [first as u8, second as u8], left);
                    }
                }
            }
        }
        sum
    }

    /// The same once these cards are on the table, `left` being the rest.
    fn deal_value(&mut self, up: u8, cards: [u8; 2], left: [u16; NUM_VALUES]) -> f64 {
        let total: u32 = left[1..].iter().map(|&n| n as u32).sum();
        let partner = match up {
            1 => left[10],
            10 => left[1],
            _ => 0,
        };
        let dealer_blackjack = partner as f64 / total as f64;
        let insurance = match up == 1 && self.rules.insurance_offered {
            true => (1.5 * dealer_blackjack - 0.5).max(0.0),
            false => 0.0,
        };
        if cards == [1, 10] {
            let play_on = self.rules.blackjack_payout * (1.0 - dealer_blackjack);
            // Offered in place of insurance.
            return if up == 1 && self.rules.even_money_offered { play_on.max(1.0) } else { play_on + insurance };
        }

        let mut hand = Hand::new();
        cards.iter().for_each(|&value| hand.push(Card::new(value - 1)));
        let view = DecisionView {
            best_total: hand.best_total(),
            hard_total: hand.hard_total(),
            is_soft: hand.is_soft(),
            is_pair: hand.is_pair(),
            num_cards: 2,
            is_split_hand: false,
            split_depth: 0,
            num_hands: 1,
            extra_bets: f64::INFINITY,
            dealer_up: Card::new(up - 1),
            allowed: AllowedActions::compute(&hand, &self.rules, true, 1),
            cards_remaining: total as usize,
            remaining_by_value: left,
            running_count: 0,
            true_count: 0.0,
            hole_card: None,
            cards: hand.cards,
        };
        let (_, best) = self.plays.action_values(&view).best().expect("standing is always legal");
        insurance - dealer_blackjack + (1.0 - dealer_blackjack) * best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shoe(cards: &[(usize, u16)]) -> [u16; NUM_VALUES] {
        let mut counts = [0; NUM_VALUES];
        cards.iter().for_each(|&(value, n)| counts[value] = n);
        counts
    }

    fn late() -> Rules {
        Rules { surrender: SurrenderRule::Late, ..Rules::default() }
    }

    #[test]
    fn shoes_of_few_values_have_the_worth_worked_out_by_hand() {
        let value = |rules: &Rules, cards| RoundEv::new(rules).unwrap().value(&shoe(cards));
        // Everyone always has 20.
        assert_eq!(value(&late(), &[(10, 40)]), 0.0);
        // Everyone has 18 against 18, or the player doubles nothing better.
        assert!(value(&late(), &[(9, 40)]).abs() < 1e-12);
        // One ace and 39 tens. Of the 40 × 39 × 38 deals of up-card and player:
        // the ace up (1/40): the dealer surely has blackjack; insured, 1 - 1 = 0.
        // The ace with the player (2/40): a blackjack against tens pays 1.5.
        // Otherwise (37/40) 20 against a ten, and one ace among the 37 left: the
        // dealer has blackjack with chance 1/37, else a push. Splitting could catch
        // the ace.
        let whole = Rules { max_split_hands: 1, ..late() };
        let expected = 2.0 / 40.0 * 1.5 - 37.0 / 40.0 / 37.0;
        assert!((value(&whole, &[(1, 1), (10, 39)]) - expected).abs() < 1e-12);
        assert!(value(&late(), &[(1, 1), (10, 39)]) > expected);
        let uninsured = Rules { insurance_offered: false, ..whole };
        let expected = expected - 1.0 / 40.0;
        assert!((value(&uninsured, &[(1, 1), (10, 39)]) - expected).abs() < 1e-12);
    }

    /// At 3:2, a blackjack that insures itself wins 1 whatever the dealer has, which is
    /// what even money pays. So the choice of even money must be worth that of insurance.
    #[test]
    fn even_money_is_worth_insuring_a_three_to_two_blackjack() {
        let value = |even_money_offered, cards: [(usize, u16); 3]| {
            let rules = Rules { even_money_offered, insurance_offered: true, ..late() };
            RoundEv::new(&rules).unwrap().value(&shoe(&cards))
        };
        // Seen from a blackjack against an ace, 35 of 37 cards are tens and it takes
        // even money, or 8 of 37 and it does not.
        for cards in [[(1, 4), (10, 36), (5, 0)], [(1, 4), (10, 9), (5, 27)]] {
            let (offered, insured) = (value(true, cards), value(false, cards));
            assert!((offered - insured).abs() < 1e-12, "{offered} {insured}");
        }
        // At 6:5 even money is the better deal: insured, such a blackjack can win less.
        let value = |even_money_offered| {
            let rules = Rules { even_money_offered, blackjack_payout: 1.2, ..late() };
            RoundEv::new(&rules).unwrap().value(&shoe(&[(1, 4), (10, 36)]))
        };
        assert!(value(true) > value(false));
    }

    #[test]
    fn rules_with_decisions_before_the_peek_are_refused() {
        for rules in [
            Rules { hole_card: HoleCardRule::Enhc, ..late() },
            Rules { surrender: SurrenderRule::EarlyAll, ..late() },
        ] {
            assert!(RoundEv::new(&rules).is_err());
        }
    }
}
