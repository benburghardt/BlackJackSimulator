use crate::event::Outcome;
use crate::hand::Hand;
use crate::rules::{EnhcLose, HoleCardRule, Rules};

/// Settle a single player hand against the dealer. [FR-ENGINE-005]
///
/// `hand_idx` is the hand's position at its seat; hand 0 carries the original
/// bet, `initial_bet`. Returns `(outcome, net)`, net in units. [FR-BET-008]
pub fn settle_hand(
    player: &Hand,
    hand_idx: usize,
    initial_bet: f64,
    dealer_total: u8,
    dealer_blackjack: bool,
    rules: &Rules,
) -> (Outcome, f64) {
    // Even money was already handled before this point (the hand would have
    // been settled and not reach here).

    // Surrender
    if player.surrendered {
        return (Outcome::Surrender, -0.5 * player.bet);
    }

    let player_bj = player.is_blackjack();
    let pt = player.best_total();

    // Both blackjack → push
    if player_bj && dealer_blackjack {
        return (Outcome::Push, 0.0);
    }

    // Player blackjack wins
    if player_bj {
        return (Outcome::BlackjackWin, rules.blackjack_payout * player.bet);
    }

    // Dealer blackjack wins
    if dealer_blackjack {
        let loss = match rules.hole_card {
            HoleCardRule::Enhc if rules.enhc_lose == EnhcLose::OriginalBetOnly => {
                // The seat loses its original bet once, however many hands it
                // split or doubled; the added bets are returned.
                if hand_idx == 0 { initial_bet } else { 0.0 }
            }
            _ => player.bet,
        };
        // `0.0 - loss` rather than `-loss`: a returned bet nets 0, not -0.
        return (Outcome::DealerBlackjackLoss, 0.0 - loss);
    }

    // Player bust
    if player.is_bust() {
        return (Outcome::Bust, -player.bet);
    }

    // Dealer bust
    if dealer_total > 21 {
        return (Outcome::Win, player.bet);
    }

    // Compare totals
    match pt.cmp(&dealer_total) {
        std::cmp::Ordering::Greater => (Outcome::Win, player.bet),
        std::cmp::Ordering::Less => (Outcome::Loss, -player.bet),
        std::cmp::Ordering::Equal => (Outcome::Push, 0.0),
    }
}

/// What insurance costs: half the initial bet.
#[inline]
pub fn insurance_stake(initial_bet: f64) -> f64 {
    0.5 * initial_bet
}

/// Settle an insurance side bet, which pays 2:1 if the dealer has blackjack.
/// Returns the net for the side bet. [FR-BET-008]
#[inline]
pub fn settle_insurance(initial_bet: f64, dealer_blackjack: bool) -> f64 {
    let stake = insurance_stake(initial_bet);
    if dealer_blackjack { 2.0 * stake } else { -stake }
}

/// Even money: player has blackjack, dealer shows ace, player takes even money.
/// The hand ends immediately and wins its bet. [FR-BET-008]
#[inline]
pub fn even_money_net(initial_bet: f64) -> f64 {
    initial_bet
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::*;
    use crate::hand::Hand;

    fn make_hand(ranks: &[u8], bet: f64) -> Hand {
        let mut h = Hand::new();
        h.bet = bet;
        for &r in ranks {
            h.push(Card::new(r));
        }
        h
    }

    fn default_rules() -> Rules {
        Rules::default()
    }

    // --- §5.3 settlement rows ---

    #[test]
    fn player_blackjack_dealer_no_bj() {
        let h = make_hand(&[ACE, TEN], 1.0);
        let (outcome, net) = settle_hand(&h, 0, 1.0, 20, false, &default_rules());
        assert_eq!(outcome, Outcome::BlackjackWin);
        assert!((net - 1.5).abs() < 1e-9); // 3:2
    }

    #[test]
    fn player_blackjack_6to5() {
        let h = make_hand(&[ACE, KING], 1.0);
        let mut rules = default_rules();
        rules.blackjack_payout = 1.2;
        let (outcome, net) = settle_hand(&h, 0, 1.0, 20, false, &rules);
        assert_eq!(outcome, Outcome::BlackjackWin);
        assert!((net - 1.2).abs() < 1e-9);
    }

    #[test]
    fn both_blackjack_push() {
        let h = make_hand(&[ACE, TEN], 1.0);
        let (outcome, net) = settle_hand(&h, 0, 1.0, 21, true, &default_rules());
        assert_eq!(outcome, Outcome::Push);
        assert!((net).abs() < 1e-9);
    }

    #[test]
    fn dealer_blackjack_player_no_bj() {
        let h = make_hand(&[TEN, EIGHT], 1.0);
        let (outcome, net) = settle_hand(&h, 0, 1.0, 21, true, &default_rules());
        assert_eq!(outcome, Outcome::DealerBlackjackLoss);
        assert!((net + 1.0).abs() < 1e-9);
    }

    #[test]
    fn dealer_blackjack_doubled_hand_us_peek() {
        // Under US peek, this shouldn't happen (peek catches BJ before play),
        // but if it did, the full doubled bet is lost.
        let mut h = make_hand(&[FIVE, SIX], 2.0);
        h.doubled = true;
        let (outcome, net) = settle_hand(&h, 0, 1.0, 21, true, &default_rules());
        assert_eq!(outcome, Outcome::DealerBlackjackLoss);
        assert!((net + 2.0).abs() < 1e-9);
    }

    #[test]
    fn enhc_original_bet_only() {
        let mut h = make_hand(&[FIVE, SIX], 2.0);
        h.doubled = true;
        let mut rules = default_rules();
        rules.hole_card = HoleCardRule::Enhc;
        rules.enhc_lose = EnhcLose::OriginalBetOnly;
        let (outcome, net) = settle_hand(&h, 0, 1.0, 21, true, &rules);
        assert_eq!(outcome, Outcome::DealerBlackjackLoss);
        assert!((net + 1.0).abs() < 1e-9); // only original bet lost
    }

    #[test]
    fn surrender_net() {
        let mut h = make_hand(&[TEN, SIX], 1.0);
        h.surrendered = true;
        let (outcome, net) = settle_hand(&h, 0, 1.0, 20, false, &default_rules());
        assert_eq!(outcome, Outcome::Surrender);
        assert!((net + 0.5).abs() < 1e-9);
    }

    #[test]
    fn player_bust() {
        let h = make_hand(&[TEN, KING, FIVE], 1.0);
        let (outcome, net) = settle_hand(&h, 0, 1.0, 18, false, &default_rules());
        assert_eq!(outcome, Outcome::Bust);
        assert!((net + 1.0).abs() < 1e-9);
    }

    #[test]
    fn player_bust_dealer_also_busts() {
        // Player bust loses even if dealer also busts.
        let h = make_hand(&[TEN, KING, FIVE], 1.0);
        let (outcome, net) = settle_hand(&h, 0, 1.0, 25, false, &default_rules());
        assert_eq!(outcome, Outcome::Bust);
        assert!((net + 1.0).abs() < 1e-9);
    }

    #[test]
    fn dealer_bust_player_ok() {
        let h = make_hand(&[TEN, EIGHT], 1.0);
        let (outcome, net) = settle_hand(&h, 0, 1.0, 25, false, &default_rules());
        assert_eq!(outcome, Outcome::Win);
        assert!((net - 1.0).abs() < 1e-9);
    }

    #[test]
    fn higher_total_wins() {
        let h = make_hand(&[TEN, NINE], 1.0); // 19
        let (outcome, net) = settle_hand(&h, 0, 1.0, 18, false, &default_rules());
        assert_eq!(outcome, Outcome::Win);
        assert!((net - 1.0).abs() < 1e-9);
    }

    #[test]
    fn lower_total_loses() {
        let h = make_hand(&[TEN, SEVEN], 1.0); // 17
        let (outcome, net) = settle_hand(&h, 0, 1.0, 20, false, &default_rules());
        assert_eq!(outcome, Outcome::Loss);
        assert!((net + 1.0).abs() < 1e-9);
    }

    #[test]
    fn equal_totals_push() {
        let h = make_hand(&[TEN, EIGHT], 1.0); // 18
        let (outcome, net) = settle_hand(&h, 0, 1.0, 18, false, &default_rules());
        assert_eq!(outcome, Outcome::Push);
        assert!((net).abs() < 1e-9);
    }

    #[test]
    fn doubled_hand_wins() {
        let mut h = make_hand(&[FIVE, SIX, TEN], 2.0); // 21
        h.doubled = true;
        let (outcome, net) = settle_hand(&h, 0, 1.0, 20, false, &default_rules());
        assert_eq!(outcome, Outcome::Win);
        assert!((net - 2.0).abs() < 1e-9);
    }

    // --- Insurance ---

    #[test]
    fn insurance_win() {
        assert!((settle_insurance(1.0, true) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn insurance_loss() {
        assert!((settle_insurance(1.0, false) + 0.5).abs() < 1e-9);
    }

    // --- Even money ---

    #[test]
    fn even_money() {
        assert!((even_money_net(1.0) - 1.0).abs() < 1e-9);
    }
}
