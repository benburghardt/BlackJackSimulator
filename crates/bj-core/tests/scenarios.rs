//! Scenario tests with stacked shoes. Each test sets up a specific shoe order
//! and verifies the engine handles the rule correctly.
//!
//! Coverage targets: every settlement row in §5.3, every rule variant in §4,
//! and state machine edge cases.

use bj_core::action::{Action, AllowedActions, Decision};
use bj_core::card::*;
use bj_core::event::{EventLog, Outcome};
use bj_core::rules::*;
use bj_core::shoe::Shoe;
use bj_core::table::{RoundResult, Step, Table};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn c(rank: u8) -> bj_core::Card {
    bj_core::Card::new(rank)
}

/// Drive a round with a callback that decides each step.
fn play_round<F>(shoe_order: Vec<bj_core::Card>, rules: Rules, mut decide: F) -> RoundResult
where
    F: FnMut(&Step) -> Decision,
{
    let shoe = Shoe::from_order(shoe_order);
    let mut table = Table::with_shoe(rules, shoe);
    let mut log = EventLog::default();
    let mut step = table.begin_round(&mut log);

    loop {
        match step {
            Step::RoundComplete(result) => return result,
            ref s => {
                let d = decide(s);
                step = table.apply(d, &mut log);
            }
        }
    }
}

/// Play with all-stand, decline insurance/even-money.
fn play_all_stand(shoe_order: Vec<bj_core::Card>, rules: Rules) -> RoundResult {
    play_round(shoe_order, rules, |step| match step {
        Step::NeedDecision { .. } => Decision::Play(Action::Stand),
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    })
}

/// Play with all-hit until stand or bust, decline insurance/even-money.
fn play_all_hit(shoe_order: Vec<bj_core::Card>, rules: Rules) -> RoundResult {
    play_round(shoe_order, rules, |step| match step {
        Step::NeedDecision { view, .. } => {
            if view.allowed.is_allowed(Action::Hit) {
                Decision::Play(Action::Hit)
            } else {
                Decision::Play(Action::Stand)
            }
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    })
}

fn one_seat() -> Rules {
    Rules {
        seats: 1,
        ..Rules::default()
    }
}

fn with_even_money() -> Rules {
    Rules { even_money_offered: true, ..one_seat() }
}

fn assert_net(result: &RoundResult, seat: usize, expected: f64) {
    let actual = result.seats[seat].total_net;
    assert!(
        (actual - expected).abs() < 1e-9,
        "seat {seat}: expected net {expected}, got {actual}"
    );
}

fn assert_outcome(result: &RoundResult, seat: usize, hand: usize, expected: Outcome) {
    let actual = result.seats[seat].hands[hand].outcome;
    assert_eq!(actual, expected, "seat {seat} hand {hand}");
}

// ===========================================================================
// §5.3 Settlement rows
// ===========================================================================

#[test]
fn settle_player_blackjack_3to2() {
    // P: A+T = BJ, D: 7+T = 17
    let shoe = vec![c(ACE), c(SEVEN), c(TEN), c(TEN)];
    let result = play_all_stand(shoe, one_seat());
    assert_outcome(&result, 0, 0, Outcome::BlackjackWin);
    assert_net(&result, 0, 1.5);
}

#[test]
fn settle_player_blackjack_6to5() {
    let shoe = vec![c(ACE), c(SEVEN), c(KING), c(TEN)];
    let mut rules = one_seat();
    rules.blackjack_payout = 1.2;
    let result = play_all_stand(shoe, rules);
    assert_outcome(&result, 0, 0, Outcome::BlackjackWin);
    assert_net(&result, 0, 1.2);
}

#[test]
fn settle_player_blackjack_1to1() {
    let shoe = vec![c(ACE), c(SEVEN), c(KING), c(TEN)];
    let mut rules = one_seat();
    rules.blackjack_payout = 1.0;
    let result = play_all_stand(shoe, rules);
    assert_outcome(&result, 0, 0, Outcome::BlackjackWin);
    assert_net(&result, 0, 1.0);
}

#[test]
fn settle_both_blackjack_push() {
    let shoe = vec![c(ACE), c(ACE), c(TEN), c(KING)];
    let result = play_all_stand(shoe, one_seat());
    assert_outcome(&result, 0, 0, Outcome::Push);
    assert_net(&result, 0, 0.0);
}

#[test]
fn settle_dealer_blackjack_loss() {
    // P: T+9=19, D: A+K=BJ
    let shoe = vec![c(TEN), c(ACE), c(NINE), c(KING)];
    let result = play_all_stand(shoe, one_seat());
    assert!(result.dealer_blackjack);
    assert_outcome(&result, 0, 0, Outcome::DealerBlackjackLoss);
    assert_net(&result, 0, -1.0);
}

#[test]
fn settle_surrender() {
    // P: T+6=16, surrenders. D: 9+T=19.
    let shoe = vec![c(TEN), c(NINE), c(SIX), c(TEN)];
    let mut rules = one_seat();
    rules.surrender = SurrenderRule::Late;
    let result = play_round(shoe, rules, |step| match step {
        Step::NeedDecision { view, .. } => {
            if view.allowed.is_allowed(Action::Surrender) {
                Decision::Play(Action::Surrender)
            } else {
                Decision::Play(Action::Stand)
            }
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });
    assert_outcome(&result, 0, 0, Outcome::Surrender);
    assert_net(&result, 0, -0.5);
}

#[test]
fn settle_player_bust() {
    // P: T+6=16, hits T → 26 bust. D: 7+T=17
    let shoe = vec![c(TEN), c(SEVEN), c(SIX), c(TEN), c(TEN)];
    let result = play_all_hit(shoe, one_seat());
    assert_outcome(&result, 0, 0, Outcome::Bust);
    assert_net(&result, 0, -1.0);
}

#[test]
fn settle_player_bust_even_if_dealer_busts() {
    // P: T+6=16, hits T → 26. D: 6+T=16, would draw T → 26.
    // Player bust loses regardless.
    let shoe = vec![c(TEN), c(SIX), c(SIX), c(TEN), c(TEN), c(TEN)];
    let result = play_all_hit(shoe, one_seat());
    assert_outcome(&result, 0, 0, Outcome::Bust);
    assert_net(&result, 0, -1.0);
}

#[test]
fn settle_dealer_bust() {
    // P: T+8=18 (stands). D: 6+T=16, draws T → 26, bust.
    let shoe = vec![c(TEN), c(SIX), c(EIGHT), c(TEN), c(TEN)];
    let result = play_all_stand(shoe, one_seat());
    assert_outcome(&result, 0, 0, Outcome::Win);
    assert_net(&result, 0, 1.0);
}

#[test]
fn settle_higher_total_wins() {
    // P: T+9=19, D: T+8=18.
    let shoe = vec![c(TEN), c(TEN), c(NINE), c(EIGHT)];
    let result = play_all_stand(shoe, one_seat());
    assert_outcome(&result, 0, 0, Outcome::Win);
    assert_net(&result, 0, 1.0);
}

#[test]
fn settle_lower_total_loses() {
    // P: T+7=17, D: T+9=19.
    let shoe = vec![c(TEN), c(TEN), c(SEVEN), c(NINE)];
    let result = play_all_stand(shoe, one_seat());
    assert_outcome(&result, 0, 0, Outcome::Loss);
    assert_net(&result, 0, -1.0);
}

#[test]
fn settle_equal_totals_push() {
    // P: T+8=18, D: T+8=18.
    let shoe = vec![c(TEN), c(TEN), c(EIGHT), c(EIGHT)];
    let result = play_all_stand(shoe, one_seat());
    assert_outcome(&result, 0, 0, Outcome::Push);
    assert_net(&result, 0, 0.0);
}

// ===========================================================================
// Insurance and even money
// ===========================================================================

#[test]
fn insurance_wins_on_dealer_blackjack() {
    // P: T+9=19, D: A+K=BJ. Player takes insurance.
    let shoe = vec![c(TEN), c(ACE), c(NINE), c(KING)];
    let result = play_round(shoe, one_seat(), |step| match step {
        Step::NeedInsurance { .. } => Decision::Insurance(true),
        Step::NeedDecision { .. } => Decision::Play(Action::Stand),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });
    assert!(result.dealer_blackjack);
    // Hand net: -1.0, insurance net: +1.0, total: 0.0
    assert_eq!(result.seats[0].insurance_net, 1.0);
    assert_net(&result, 0, 0.0);
}

#[test]
fn insurance_loses_on_no_blackjack() {
    // P: T+8=18, D: A+6=soft 17 (no BJ). Player takes insurance.
    let shoe = vec![c(TEN), c(ACE), c(EIGHT), c(SIX)];
    let result = play_round(shoe, one_seat(), |step| match step {
        Step::NeedInsurance { .. } => Decision::Insurance(true),
        Step::NeedDecision { .. } => Decision::Play(Action::Stand),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });
    assert!(!result.dealer_blackjack);
    // Hand wins +1.0, insurance loses -0.5, total: +0.5
    assert!((result.seats[0].insurance_net - (-0.5)).abs() < 1e-9);
    assert_net(&result, 0, 0.5);
}

#[test]
fn even_money_taken() {
    // P: A+T=BJ, D shows A. Player takes even money → +1.0 immediately.
    let shoe = vec![c(ACE), c(ACE), c(TEN), c(KING)];
    let result = play_round(shoe, with_even_money(), |step| match step {
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(true),
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedDecision { .. } => Decision::Play(Action::Stand),
        Step::RoundComplete(_) => unreachable!(),
    });
    assert!(result.seats[0].even_money_taken);
    assert_net(&result, 0, 1.0);
}

#[test]
fn even_money_declined_both_bj() {
    // P: A+T=BJ, D: A+K=BJ. Even money declined → push (0).
    let shoe = vec![c(ACE), c(ACE), c(TEN), c(KING)];
    let result = play_round(shoe, with_even_money(), |step| match step {
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedDecision { .. } => Decision::Play(Action::Stand),
        Step::RoundComplete(_) => unreachable!(),
    });
    assert!(!result.seats[0].even_money_taken);
    assert_net(&result, 0, 0.0);
}

#[test]
fn no_insurance_when_not_offered() {
    // D shows A but insurance_offered = false. No insurance step should appear.
    let shoe = vec![c(TEN), c(ACE), c(EIGHT), c(SIX)];
    let mut rules = one_seat();
    rules.insurance_offered = false;
    rules.even_money_offered = false;
    let mut saw_insurance = false;
    let _result = play_round(shoe, rules, |step| match step {
        Step::NeedInsurance { .. } => {
            saw_insurance = true;
            Decision::Insurance(false)
        }
        Step::NeedEvenMoney { .. } => {
            saw_insurance = true;
            Decision::EvenMoney(false)
        }
        Step::NeedDecision { .. } => Decision::Play(Action::Stand),
        Step::RoundComplete(_) => unreachable!(),
    });
    assert!(!saw_insurance);
}

// ===========================================================================
// §4 Rule variants — dealer
// ===========================================================================

#[test]
fn h17_dealer_hits_soft_17() {
    // D: A+6 = soft 17. With H17, dealer hits. Gets 3 → soft 20.
    let shoe = vec![c(TEN), c(ACE), c(EIGHT), c(SIX), c(THREE)];
    let mut rules = one_seat();
    rules.dealer_hits_soft_17 = true;
    let result = play_all_stand(shoe, rules);
    assert_eq!(result.dealer_total, 20);
}

#[test]
fn s17_dealer_stands_soft_17() {
    // D: A+6 = soft 17. With S17, dealer stands.
    let shoe = vec![c(TEN), c(ACE), c(EIGHT), c(SIX)];
    let result = play_all_stand(shoe, one_seat()); // S17 by default
    assert_eq!(result.dealer_total, 17);
}

#[test]
fn h17_dealer_hits_a7_stands() {
    // D: A+7 = soft 18. With H17, dealer stands on soft 18.
    let shoe = vec![c(TEN), c(ACE), c(EIGHT), c(SEVEN)];
    let mut rules = one_seat();
    rules.dealer_hits_soft_17 = true;
    let result = play_all_stand(shoe, rules);
    assert_eq!(result.dealer_total, 18);
}

// ===========================================================================
// §4 Rule variants — splitting
// ===========================================================================

#[test]
fn split_pair() {
    // P: 8+8, splits. First hand: 8+T=18, stand. Second hand: 8+9=17, stand.
    // D: 6+T=16, draws 5=21.
    let shoe = vec![
        c(EIGHT), // P card 1
        c(SIX),   // D up
        c(EIGHT), // P card 2
        c(TEN),   // D hole
        // After split:
        c(TEN),  // first hand gets T → 8+T=18
        c(NINE), // second hand gets 9 → 8+9=17
        c(FIVE), // dealer draws → 6+T+5=21
    ];
    let result = play_round(shoe, one_seat(), |step| match step {
        Step::NeedDecision { view, .. } => {
            if view.is_pair && view.allowed.is_allowed(Action::Split) {
                Decision::Play(Action::Split)
            } else {
                Decision::Play(Action::Stand)
            }
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });

    assert_eq!(result.seats[0].hands.len(), 2);
    // Both hands lose to dealer 21.
    assert_outcome(&result, 0, 0, Outcome::Loss); // 18 < 21
    assert_outcome(&result, 0, 1, Outcome::Loss); // 17 < 21
    assert_net(&result, 0, -2.0);
}

#[test]
fn split_aces_one_card_each() {
    // P: A+A, splits. Each gets one card, stands automatically.
    // First: A+T=21 (not BJ, it's a split hand). Second: A+5=soft 16.
    // D: 7+T=17.
    let shoe = vec![
        c(ACE),   // P card 1
        c(SEVEN), // D up
        c(ACE),   // P card 2
        c(TEN),   // D hole
        c(TEN),   // first split hand: A+T = 21
        c(FIVE),  // second split hand: A+5 = 16
    ];
    let rules = one_seat(); // hit_split_aces = false (default)
    let result = play_round(shoe, rules, |step| match step {
        Step::NeedDecision { view, .. } => {
            if view.is_pair && view.allowed.is_allowed(Action::Split) {
                Decision::Play(Action::Split)
            } else {
                Decision::Play(Action::Stand)
            }
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });

    assert_eq!(result.seats[0].hands.len(), 2);
    // A+T after split = 21 but NOT blackjack → wins 1:1
    assert_outcome(&result, 0, 0, Outcome::Win);
    assert!((result.seats[0].hands[0].net - 1.0).abs() < 1e-9);
    // A+5 = soft 16 < 17 → loss
    assert_outcome(&result, 0, 1, Outcome::Loss);
}

#[test]
fn max_split_hands_respected() {
    // P: 8+8, split to 4 hands. Need enough 8s and fill cards.
    // Deal: 8(P_c1), 7(D_up), 8(P_c2), T(D_hole)
    // Split 1: hands=[8],[8]. enter_play deals to hand 0.
    //   hand 0 gets 8 → [8,8] → pair, split again
    // Split 2: hands=[8],[8],[8]. enter_play deals to hand 0.
    //   hand 0 gets 8 → [8,8] → pair, split again
    // Split 3: hands=[8],[8],[8],[8]. enter_play deals to hand 0.
    //   hand 0 gets T → [8,T]=18. Stand.
    //   hand 1 gets T → [8,T]=18. Stand.
    //   hand 2 gets T → [8,T]=18. Stand.
    //   hand 3 gets T → [8,T]=18. Stand.
    // D: 7+T=17.
    let shoe = vec![
        c(EIGHT), // P card 1
        c(SEVEN), // D up
        c(EIGHT), // P card 2
        c(TEN),   // D hole
        c(EIGHT), // split 1: hand 0 gets 8 → pair
        c(EIGHT), // split 2: hand 0 gets 8 → pair
        c(TEN),   // split 3: hand 0 gets T → 18
        c(TEN),   // hand 1 gets T → 18
        c(TEN),   // hand 2 gets T → 18
        c(TEN),   // hand 3 gets T → 18
    ];
    let mut rules = one_seat();
    rules.max_split_hands = 4;
    let mut split_count = 0;
    let result = play_round(shoe, rules, |step| match step {
        Step::NeedDecision { view, .. } => {
            if view.is_pair && view.allowed.is_allowed(Action::Split) {
                split_count += 1;
                Decision::Play(Action::Split)
            } else {
                Decision::Play(Action::Stand)
            }
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });

    assert_eq!(result.seats[0].hands.len(), 4);
    assert_eq!(split_count, 3); // Split 3 times from 1 → 4 hands
}

/// `resplit_aces` on its own offers a second ace on a split ace as a new split,
/// and nothing else but standing; any other second card still stands
/// automatically, and so does an ace once the hand limit is reached.
/// [FR-ENGINE-004] [FR-ENGINE-007]
#[test]
fn resplit_aces_without_hitting_split_aces() {
    let shoe = || vec![
        c(ACE),   // P card 1
        c(SEVEN), // D up
        c(ACE),   // P card 2
        c(TEN),   // D hole (17)
        c(ACE),   // hand 0: A-A, split again
        c(NINE),  // hand 0: 20
        c(ACE),   // hand 1: A-A, split again (3 -> 4 hands)
        c(ACE),   // hand 1: A-A at the limit, stands on 12
        c(FIVE),  // hand 2: 16
        c(EIGHT), // hand 3: 19
    ];
    let mut rules = one_seat();
    rules.resplit_aces = true;

    let mut offered = Vec::new();
    let result = play_round(shoe(), rules.clone(), |step| match step {
        Step::NeedDecision { hand_idx, view, .. } => {
            offered.push((*hand_idx, view.allowed.bits()));
            Decision::Play(Action::Split)
        }
        _ => panic!("unexpected step"),
    });
    let split_or_stand = AllowedActions::SPLIT | AllowedActions::STAND;
    assert_eq!(offered.len(), 3);
    assert_eq!(offered[1..], [(0, split_or_stand), (1, split_or_stand)]);
    let totals: Vec<u8> = result.seats[0]
        .hands
        .iter()
        .map(|h| {
            let hard: u8 = h.cards.iter().map(|c| c.value()).sum();
            if hard <= 11 { hard + 10 } else { hard }
        })
        .collect();
    assert_eq!(totals, [20, 12, 16, 19]);
    assert_net(&result, 0, 0.0); // two hands beat 17, two lose

    // Declining the resplit stands on A-A.
    let mut decisions = 0;
    let result = play_round(shoe(), rules, |_| {
        decisions += 1;
        Decision::Play(if decisions == 1 { Action::Split } else { Action::Stand })
    });
    assert_eq!(decisions, 2); // hand 1 draws a nine and is never asked
    assert_eq!(result.seats[0].hands.len(), 2);
}

#[test]
fn no_resplit_aces() {
    // P: A+A, splits. First hand gets A → A+A. Can't resplit (resplit_aces=false).
    let shoe = vec![
        c(ACE),   // P card 1
        c(SEVEN), // D up
        c(ACE),   // P card 2
        c(TEN),   // D hole
        c(ACE),   // first split hand: A+A — but can't resplit
        c(FIVE),  // second split hand: A+5
    ];
    let rules = one_seat(); // resplit_aces = false
    let mut tried_resplit = false;
    let result = play_round(shoe, rules, |step| match step {
        Step::NeedDecision { view, .. } => {
            if view.is_pair && view.allowed.is_allowed(Action::Split) {
                Decision::Play(Action::Split)
            } else {
                if view.is_pair && !view.allowed.is_allowed(Action::Split) {
                    tried_resplit = true;
                }
                Decision::Play(Action::Stand)
            }
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });

    // Should have 2 hands (not 3).
    assert_eq!(result.seats[0].hands.len(), 2);
}

#[test]
fn double_after_split() {
    // P: 5+5, splits. First hand: 5+6=11, doubles, gets T → 21.
    // Second hand: 5+8=13, hits 5 → 18. D: 7+T=17.
    // Deal: 5(P_c1), 7(D_up), 5(P_c2), T(D_hole)
    // Split: hand 0=[5], hand 1=[5]
    // enter_play: hand 0 gets 6 → [5,6]=11, doubles, gets T → 21
    // enter_play: hand 1 gets 8 → [5,8]=13, hits 5 → 18
    // D: 7+T=17
    let shoe = vec![
        c(FIVE),  // P card 1
        c(SEVEN), // D up
        c(FIVE),  // P card 2
        c(TEN),   // D hole
        c(SIX),   // hand 0: 5+6=11
        c(TEN),   // hand 0 doubles: 5+6+T=21
        c(EIGHT), // hand 1: 5+8=13
        c(FIVE),  // hand 1 hits: 5+8+5=18
    ];
    let rules = one_seat(); // double_after_split = true
    let result = play_round(shoe, rules, |step| match step {
        Step::NeedDecision { view, .. } => {
            if view.is_pair && view.allowed.is_allowed(Action::Split) {
                Decision::Play(Action::Split)
            } else if view.best_total == 11 && view.allowed.is_allowed(Action::Double) {
                Decision::Play(Action::Double)
            } else if view.allowed.is_allowed(Action::Hit) && view.best_total < 17 {
                Decision::Play(Action::Hit)
            } else {
                Decision::Play(Action::Stand)
            }
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });

    assert_eq!(result.seats[0].hands.len(), 2);
    assert_outcome(&result, 0, 0, Outcome::Win); // 21 > 17, doubled
    assert!((result.seats[0].hands[0].net - 2.0).abs() < 1e-9);
}

#[test]
fn no_double_after_split_when_disabled() {
    // Same setup but DAS disabled.
    // Deal: 5(P), 7(D_up), 5(P), T(D_hole)
    // Split: hand 0=[5], hand 1=[5]
    // hand 0 gets 6 → 11, can't double (DAS off), hits T → 21
    // hand 1 gets 8 → 13, hits 5 → 18
    let shoe = vec![
        c(FIVE),  // P card 1
        c(SEVEN), // D up
        c(FIVE),  // P card 2
        c(TEN),   // D hole
        c(SIX),   // hand 0: 5+6=11
        c(TEN),   // hand 0 hits: 5+6+T=21
        c(EIGHT), // hand 1: 5+8=13
        c(FIVE),  // hand 1 hits: 5+8+5=18
    ];
    let mut rules = one_seat();
    rules.double_after_split = false;
    let mut double_was_allowed = false;
    let _result = play_round(shoe, rules, |step| match step {
        Step::NeedDecision { view, .. } => {
            if view.is_pair && view.allowed.is_allowed(Action::Split) {
                Decision::Play(Action::Split)
            } else {
                if view.is_split_hand && view.allowed.is_allowed(Action::Double) {
                    double_was_allowed = true;
                }
                if view.allowed.is_allowed(Action::Hit) && view.best_total < 17 {
                    Decision::Play(Action::Hit)
                } else {
                    Decision::Play(Action::Stand)
                }
            }
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });
    assert!(!double_was_allowed);
}

// ===========================================================================
// §4 Rule variants — surrender
// ===========================================================================

#[test]
fn late_surrender_offered_after_peek() {
    // D shows 9 (no peek needed for non-A non-T), P: T+6=16.
    // Late surrender should be available.
    let shoe = vec![c(TEN), c(NINE), c(SIX), c(TEN)];
    let mut rules = one_seat();
    rules.surrender = SurrenderRule::Late;
    let mut surrender_was_allowed = false;
    let result = play_round(shoe, rules, |step| match step {
        Step::NeedDecision { view, .. } => {
            if view.allowed.is_allowed(Action::Surrender) {
                surrender_was_allowed = true;
                Decision::Play(Action::Surrender)
            } else {
                Decision::Play(Action::Stand)
            }
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });
    assert!(surrender_was_allowed);
    assert_outcome(&result, 0, 0, Outcome::Surrender);
}

#[test]
fn late_surrender_not_offered_when_dealer_bj() {
    // D: A+K=BJ. With US peek, round ends at peek — no surrender window.
    let shoe = vec![c(TEN), c(ACE), c(SIX), c(KING)];
    let mut rules = one_seat();
    rules.surrender = SurrenderRule::Late;
    let mut surrender_seen = false;
    let result = play_round(shoe, rules, |step| match step {
        Step::NeedDecision { view, .. } => {
            if view.allowed.is_allowed(Action::Surrender) {
                surrender_seen = true;
            }
            Decision::Play(Action::Stand)
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });
    assert!(!surrender_seen);
    assert!(result.dealer_blackjack);
}

#[test]
fn early_surrender_before_peek() {
    // D shows A, early surrender available (EarlyAll).
    // P: T+6=16, surrenders BEFORE peek/insurance.
    let shoe = vec![c(TEN), c(ACE), c(SIX), c(KING)];
    let mut rules = one_seat();
    rules.surrender = SurrenderRule::EarlyAll;
    rules.insurance_offered = false;
    rules.even_money_offered = false;
    let result = play_round(shoe, rules, |step| match step {
        Step::NeedDecision { view, .. } => {
            if view.allowed.is_allowed(Action::Surrender) {
                Decision::Play(Action::Surrender)
            } else {
                Decision::Play(Action::Stand)
            }
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });
    assert_outcome(&result, 0, 0, Outcome::Surrender);
    assert_net(&result, 0, -0.5);
}

#[test]
fn early_except_ace_no_surrender_vs_ace() {
    // D shows A with EarlyExceptAce. No early surrender offered.
    let shoe = vec![c(TEN), c(ACE), c(SIX), c(SEVEN)]; // D: A+7 = 18
    let mut rules = one_seat();
    rules.surrender = SurrenderRule::EarlyExceptAce;
    let mut early_surrender_offered = false;
    let _result = play_round(shoe, rules, |step| match step {
        Step::NeedDecision { view, .. } => {
            // In early surrender phase, we'd see surrender allowed.
            // But with EarlyExceptAce vs Ace, no early surrender.
            if view.allowed.is_allowed(Action::Surrender) {
                early_surrender_offered = true;
            }
            Decision::Play(Action::Stand)
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });
    // No surrender should have been offered at all (no late surrender either since rule is Early*).
    assert!(!early_surrender_offered);
}

// ===========================================================================
// §4 Rule variants — doubling restrictions
// ===========================================================================

#[test]
fn double_on_any_two() {
    // P: 7+2=9, can double with AnyTwo.
    let shoe = vec![c(SEVEN), c(TEN), c(TWO), c(TEN), c(TEN)];
    let rules = one_seat(); // double_on = AnyTwo
    let mut could_double = false;
    play_round(shoe, rules, |step| match step {
        Step::NeedDecision { view, .. } => {
            if view.best_total == 9 && view.allowed.is_allowed(Action::Double) {
                could_double = true;
            }
            Decision::Play(Action::Stand)
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });
    assert!(could_double);
}

/// A restricted `double_on` counts hard totals only: A-8 and A-9 are soft 19 and
/// 20, not 9 and 10. [FR-ENGINE-007]
#[test]
fn restricted_doubles_leave_out_soft_hands() {
    let can_double = |double_on, ranks: [u8; 2]| {
        let rules = Rules { double_on, ..one_seat() };
        let shoe = vec![c(ranks[0]), c(SEVEN), c(ranks[1]), c(TEN)];
        match Table::with_shoe(rules, Shoe::from_order(shoe)).begin_round(&mut ()) {
            Step::NeedDecision { view, .. } => view.allowed.is_allowed(Action::Double),
            other => panic!("expected a decision, got {other:?}"),
        }
    };
    for (ranks, nine, ten) in [
        ([ACE, EIGHT], false, false),
        ([ACE, NINE], false, false),
        ([FOUR, FIVE], true, false),
        ([FOUR, SIX], true, true),
        ([FIVE, SIX], true, true),
    ] {
        assert!(can_double(DoubleOn::AnyTwo, ranks));
        assert_eq!(can_double(DoubleOn::NineToEleven, ranks), nine, "{ranks:?}");
        assert_eq!(can_double(DoubleOn::TenEleven, ranks), ten, "{ranks:?}");
    }
}

#[test]
fn double_on_ten_eleven_restricts() {
    // P: 7+2=9. With TenEleven, can't double.
    let shoe = vec![c(SEVEN), c(TEN), c(TWO), c(TEN)];
    let mut rules = one_seat();
    rules.double_on = DoubleOn::TenEleven;
    let mut could_double = false;
    play_round(shoe, rules, |step| match step {
        Step::NeedDecision { view, .. } => {
            if view.best_total == 9 && view.allowed.is_allowed(Action::Double) {
                could_double = true;
            }
            Decision::Play(Action::Stand)
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });
    assert!(!could_double);
}

// ===========================================================================
// ENHC
// ===========================================================================

#[test]
fn enhc_dealer_draws_hole_after_play() {
    // Under ENHC, dealer has no hole card during play.
    // P: T+8=18, stands. Dealer: 7, then draws T=17.
    // (No peek, no insurance under ENHC by default.)
    let shoe = vec![
        c(TEN),   // P card 1
        c(SEVEN), // D up
        c(EIGHT), // P card 2
        // No hole card yet under ENHC
        c(TEN),   // D second card (drawn after play) → 17
    ];
    let mut rules = one_seat();
    rules.hole_card = HoleCardRule::Enhc;
    rules.insurance_offered = false;
    rules.even_money_offered = false;
    let result = play_all_stand(shoe, rules);
    assert_eq!(result.dealer_total, 17);
    assert_outcome(&result, 0, 0, Outcome::Win); // 18 > 17
}

#[test]
fn enhc_original_bet_only_on_dealer_bj() {
    // ENHC with original_bet_only: doubled hand loses only 1 unit.
    // P: 5+6=11, doubles with T → 21. D: A, draws K → BJ.
    let shoe = vec![
        c(FIVE),  // P card 1
        c(ACE),   // D up
        c(SIX),   // P card 2
        c(TEN),   // P doubles → 21
        c(KING),  // D second card → BJ
    ];
    let mut rules = one_seat();
    rules.hole_card = HoleCardRule::Enhc;
    rules.enhc_lose = EnhcLose::OriginalBetOnly;
    rules.insurance_offered = false;
    rules.even_money_offered = false;
    let result = play_round(shoe, rules, |step| match step {
        Step::NeedDecision { view, .. } => {
            if view.allowed.is_allowed(Action::Double) {
                Decision::Play(Action::Double)
            } else {
                Decision::Play(Action::Stand)
            }
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });
    assert!(result.dealer_blackjack);
    // Only original bet (1.0) is lost, not the doubled bet (2.0).
    assert_net(&result, 0, -1.0);
}

#[test]
fn enhc_all_lost_on_dealer_bj() {
    // ENHC with enhc_lose=All: doubled hand loses full bet.
    let shoe = vec![
        c(FIVE), c(ACE), c(SIX),
        c(TEN),  // P double card → 21
        c(KING), // D second card → BJ
    ];
    let mut rules = one_seat();
    rules.hole_card = HoleCardRule::Enhc;
    rules.enhc_lose = EnhcLose::All;
    rules.insurance_offered = false;
    rules.even_money_offered = false;
    let result = play_round(shoe, rules, |step| match step {
        Step::NeedDecision { view, .. } => {
            if view.allowed.is_allowed(Action::Double) {
                Decision::Play(Action::Double)
            } else {
                Decision::Play(Action::Stand)
            }
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });
    assert!(result.dealer_blackjack);
    assert_net(&result, 0, -2.0);
}

// ===========================================================================
// Dealer behavior
// ===========================================================================

#[test]
fn dealer_skips_draw_when_all_busted() {
    // All hands bust. With dealer_plays_if_all_resolved=false, dealer doesn't draw.
    let shoe = vec![
        c(TEN),   // P card 1
        c(SEVEN), // D up
        c(SIX),   // P card 2 → 16
        c(TEN),   // D hole
        c(TEN),   // P hits → 26 bust
        // No dealer draw needed
    ];
    let mut rules = one_seat();
    rules.dealer_plays_if_all_resolved = false;
    let result = play_all_hit(shoe, rules);
    assert_outcome(&result, 0, 0, Outcome::Bust);
    // Dealer hand should have only the up card + hole card (no draws).
    assert_eq!(result.dealer_cards.len(), 2);
}

// ===========================================================================
// Multi-seat ordering
// ===========================================================================

#[test]
fn multi_seat_left_to_right() {
    // 3 seats, all stand. Verify deal order and results.
    // Deal: S0_c1=T, S1_c1=9, S2_c1=8, D_up=7, S0_c2=8, S1_c2=9, S2_c2=T, D_hole=T
    // S0: T+8=18, S1: 9+9=18, S2: 8+T=18, D: 7+T=17.
    let shoe = vec![
        c(TEN), c(NINE), c(EIGHT), // S0, S1, S2 card 1
        c(SEVEN),                   // D up
        c(EIGHT), c(NINE), c(TEN), // S0, S1, S2 card 2
        c(TEN),                     // D hole
    ];
    let rules = Rules { seats: 3, ..Rules::default() };
    let result = play_all_stand(shoe, rules);

    assert_eq!(result.seats.len(), 3);
    assert_eq!(result.dealer_total, 17);
    // All seats: 18 > 17 → win.
    for s in 0..3 {
        assert_outcome(&result, s, 0, Outcome::Win);
        assert_net(&result, s, 1.0);
    }
}

// ===========================================================================
// Cut card behavior
// ===========================================================================

#[test]
fn needs_shuffle_after_cut_card() {
    // Small stacked shoe. After dealing most cards, cut card should be reached.
    let shoe_cards: Vec<_> = (0..10).map(|_| c(TEN)).collect();
    let _shoe = Shoe::from_order(shoe_cards);
    // from_order sets cut_position = len, so it's never reached.
    // Test with a real shoe instead.
    let mut rules = one_seat();
    rules.decks = 1;
    rules.penetration = 0.5; // cut at 26 cards

    let mut table = Table::new(rules);
    // Need to shuffle first.
    use rand::SeedableRng;
    use rand_xoshiro::Xoshiro256PlusPlus;
    let mut rng = Xoshiro256PlusPlus::seed_from_u64(42);
    table.shuffle_and_burn(&mut rng, &mut ());

    // Play rounds until cut card is reached.
    let mut rounds = 0;
    while !table.needs_shuffle() && rounds < 20 {
        let mut step = table.begin_round(&mut ());
        loop {
            match step {
                Step::RoundComplete(_) => break,
                Step::NeedDecision { .. } => {
                    step = table.apply(Decision::Play(Action::Stand), &mut ());
                }
                Step::NeedInsurance { .. } => {
                    step = table.apply(Decision::Insurance(false), &mut ());
                }
                Step::NeedEvenMoney { .. } => {
                    step = table.apply(Decision::EvenMoney(false), &mut ());
                }
            }
        }
        rounds += 1;
    }
    // After some rounds, the cut card should be reached.
    assert!(table.needs_shuffle(), "cut card should be reached after {rounds} rounds");
}

// ===========================================================================
// Split-then-bust
// ===========================================================================

#[test]
fn split_then_bust_first_hand() {
    // P: 6+6, splits. First hand: 6+T=16, hits T → 26 bust. Second: 6+9=15, hits 5 → 20.
    // D: 7+T=17. First busts, second wins.
    let shoe = vec![
        c(SIX),   // P card 1
        c(SEVEN), // D up
        c(SIX),   // P card 2
        c(TEN),   // D hole
        c(TEN),   // hand 0: 6+T = 16
        c(TEN),   // hand 0 hits → bust (26)
        c(NINE),  // hand 1: 6+9 = 15
        c(FIVE),  // hand 1 hits → 20
    ];
    let result = play_round(shoe, one_seat(), |step| match step {
        Step::NeedDecision { view, .. } => {
            if view.is_pair && view.allowed.is_allowed(Action::Split) {
                Decision::Play(Action::Split)
            } else if view.best_total < 17 && view.allowed.is_allowed(Action::Hit) {
                Decision::Play(Action::Hit)
            } else {
                Decision::Play(Action::Stand)
            }
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });

    assert_eq!(result.seats[0].hands.len(), 2);
    assert_outcome(&result, 0, 0, Outcome::Bust);
    assert_outcome(&result, 0, 1, Outcome::Win); // 20 > 17
}

// ===========================================================================
// Hit split aces
// ===========================================================================

#[test]
fn hit_split_aces_when_allowed() {
    // P: A+A, splits. With hit_split_aces=true, can hit after split.
    // Deal: A(P_c1), 7(D_up), A(P_c2), T(D_hole)
    // Split: hand 0=[A], hand 1=[A]
    // enter_play: hand 0 gets 5 → [A,5]=soft 16, hit gets 5 → soft 21.
    // enter_play: hand 1 gets T → [A,T]=21.
    // D: 7+T=17.
    let shoe = vec![
        c(ACE),   // P card 1
        c(SEVEN), // D up
        c(ACE),   // P card 2
        c(TEN),   // D hole
        c(FIVE),  // hand 0: A+5 = soft 16
        c(FIVE),  // hand 0 hits: A+5+5 = soft 21
        c(TEN),   // hand 1: A+T = 21
    ];
    let mut rules = one_seat();
    rules.hit_split_aces = true;
    let result = play_round(shoe, rules, |step| match step {
        Step::NeedDecision { view, .. } => {
            if view.is_pair && view.allowed.is_allowed(Action::Split) {
                Decision::Play(Action::Split)
            } else if view.best_total < 17 && view.allowed.is_allowed(Action::Hit) {
                Decision::Play(Action::Hit)
            } else {
                Decision::Play(Action::Stand)
            }
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });

    assert_eq!(result.seats[0].hands.len(), 2);
    // Both should be 21.
    assert_outcome(&result, 0, 0, Outcome::Win);
    assert_outcome(&result, 0, 1, Outcome::Win);
}

// ===========================================================================
// No splitting allowed (max_split_hands = 1)
// ===========================================================================

#[test]
fn no_split_when_max_1() {
    let shoe = vec![c(EIGHT), c(SEVEN), c(EIGHT), c(TEN)];
    let mut rules = one_seat();
    rules.max_split_hands = 1;
    let mut split_allowed = false;
    play_round(shoe, rules, |step| match step {
        Step::NeedDecision { view, .. } => {
            if view.allowed.is_allowed(Action::Split) {
                split_allowed = true;
            }
            Decision::Play(Action::Stand)
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });
    assert!(!split_allowed);
}

// ===========================================================================
// Peek with dealer showing 10-value
// ===========================================================================

#[test]
fn peek_dealer_ten_no_bj() {
    // D shows T, hole is 7 (no BJ). Play continues normally.
    let shoe = vec![c(EIGHT), c(TEN), c(NINE), c(SEVEN)];
    let result = play_all_stand(shoe, one_seat());
    assert!(!result.dealer_blackjack);
    assert_eq!(result.dealer_total, 17);
    assert_outcome(&result, 0, 0, Outcome::Push); // 17 == 17? No, P=17, D=17.
    // P: 8+9=17, D: T+7=17 → push
    assert_outcome(&result, 0, 0, Outcome::Push);
}

#[test]
fn peek_dealer_ten_has_bj() {
    // D shows T, hole is A → BJ. Round ends immediately.
    let shoe = vec![c(EIGHT), c(TEN), c(NINE), c(ACE)];
    let result = play_all_stand(shoe, one_seat());
    assert!(result.dealer_blackjack);
    assert_outcome(&result, 0, 0, Outcome::DealerBlackjackLoss);
}

// ---------------------------------------------------------------------------
// Shoe exhaustion mid-round [FR-ENGINE-009]
// ---------------------------------------------------------------------------

/// One deck, deep penetration, seven seats that split and hit everything:
/// rounds regularly run past the last card. Every round must complete, the
/// refill must be announced with a Shuffle event, and the next round must
/// start on a fresh shuffle.
#[test]
fn exhausted_shoe_reshuffles_discards_mid_round() {
    use bj_core::event::GameEvent;
    use rand::SeedableRng;

    let rules = Rules {
        decks: 1,
        penetration: 0.9,
        seats: 7,
        ..Rules::default()
    };
    let mut rng = rand_xoshiro::Xoshiro256PlusPlus::seed_from_u64(1);
    let mut table = Table::new(rules);
    let mut mid_round_refills = 0;

    for _ in 0..2_000 {
        if table.needs_shuffle() {
            table.shuffle_and_burn(&mut rng, &mut ());
        }
        let mut log = EventLog::default();
        let mut step = table.begin_round(&mut log);
        let result = loop {
            step = match step {
                Step::RoundComplete(r) => break r,
                Step::NeedDecision { ref view, .. } => {
                    let a = if view.allowed.is_allowed(Action::Split) {
                        Action::Split
                    } else if view.best_total < 21 && view.allowed.is_allowed(Action::Hit) {
                        Action::Hit
                    } else {
                        Action::Stand
                    };
                    table.apply(Decision::Play(a), &mut log)
                }
                Step::NeedInsurance { .. } => table.apply(Decision::Insurance(false), &mut log),
                Step::NeedEvenMoney { .. } => table.apply(Decision::EvenMoney(false), &mut log),
            };
        };
        if log.events.iter().any(|e| matches!(e, GameEvent::Shuffle)) {
            mid_round_refills += 1;
            assert!(result.shuffled);
            assert!(table.needs_shuffle(), "next round must start on a full shuffle");
            // A refilled shoe has no burn card and the hole card is face up by
            // now, so unseen == undealt exactly.
            let rem: u16 = table.shoe().remaining_by_value().iter().sum();
            assert_eq!(rem as usize, table.shoe().cards_remaining());
        }
    }
    assert!(mid_round_refills > 0, "test never exhausted the shoe; make it harsher");
}

// ---------------------------------------------------------------------------
// Event stream completeness [FR-ENGINE-006]
// ---------------------------------------------------------------------------

/// Like `play_round`, but also returns every event the round emitted.
fn play_round_logged<F>(
    shoe_order: Vec<bj_core::Card>,
    rules: Rules,
    mut decide: F,
) -> (RoundResult, Vec<bj_core::GameEvent>)
where
    F: FnMut(&Step) -> Decision,
{
    let mut table = Table::with_shoe(rules, Shoe::from_order(shoe_order));
    let mut log = EventLog::default();
    let mut step = table.begin_round(&mut log);
    loop {
        match step {
            Step::RoundComplete(result) => return (result, log.events),
            ref s => {
                let d = decide(s);
                step = table.apply(d, &mut log);
            }
        }
    }
}

#[test]
fn events_late_surrender_emits_one_decision() {
    // P: T+6=16, surrenders. D: 9+T=19.
    let shoe = vec![c(TEN), c(NINE), c(SIX), c(TEN)];
    let mut rules = one_seat();
    rules.surrender = SurrenderRule::Late;
    let (_, events) = play_round_logged(shoe, rules, |step| match step {
        Step::NeedDecision { view, .. } if view.allowed.is_allowed(Action::Surrender) => {
            Decision::Play(Action::Surrender)
        }
        Step::NeedDecision { .. } => Decision::Play(Action::Stand),
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });
    let surrenders = events
        .iter()
        .filter(|e| {
            matches!(
                e,
                bj_core::GameEvent::PlayerDecision { action: Action::Surrender, .. }
            )
        })
        .count();
    assert_eq!(surrenders, 1);
}

#[test]
fn events_even_money_seat_is_settled() {
    // P: A+T=BJ, D shows A. Player takes even money.
    let shoe = vec![c(ACE), c(ACE), c(TEN), c(KING)];
    let (result, events) = play_round_logged(shoe, with_even_money(), |step| match step {
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(true),
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedDecision { .. } => Decision::Play(Action::Stand),
        Step::RoundComplete(_) => unreachable!(),
    });
    let settles: Vec<f64> = events
        .iter()
        .filter_map(|e| match e {
            bj_core::GameEvent::Settle { seat: 0, hand_idx: 0, net, .. } => Some(*net),
            _ => None,
        })
        .collect();
    assert_eq!(settles, vec![result.seats[0].total_net]);
}

// ---------------------------------------------------------------------------
// Visible composition: the face-down hole card is unseen [FR-ENGINE-002]
// ---------------------------------------------------------------------------

#[test]
fn hole_card_stays_in_visible_composition_until_revealed() {
    // P: T+3, D: A up, 5 in the hole (no BJ). The shoe holds a single 5, so a
    // composition without it would give the hole card away.
    let shoe = vec![c(TEN), c(ACE), c(THREE), c(FIVE), c(TWO), c(TEN), c(TEN)];
    let mut table = Table::with_shoe(one_seat(), Shoe::from_order(shoe));

    let mut step = table.begin_round(&mut ());
    let Step::NeedInsurance { ref view, .. } = step else { panic!("expected insurance") };
    assert_eq!(view.remaining_by_value[5], 1, "insurance view leaks the hole card");
    assert_eq!(view.cards_remaining, 3);

    step = table.apply(Decision::Insurance(false), &mut ());
    let Step::NeedDecision { ref view, .. } = step else { panic!("expected decision") };
    assert_eq!(view.remaining_by_value[5], 1, "decision view leaks the hole card");
    assert!(view.hole_card.is_none());

    step = table.apply(Decision::Play(Action::Hit), &mut ());
    assert!(matches!(step, Step::NeedDecision { .. }));
    assert_eq!(table.shoe().remaining_by_value()[2], 0, "a face-up card is seen");
    assert_eq!(table.shoe().remaining_by_value()[5], 1);

    step = table.apply(Decision::Play(Action::Stand), &mut ());
    assert!(matches!(step, Step::RoundComplete(_)));
    assert_eq!(table.shoe().remaining_by_value()[5], 0, "revealed at dealer play");
}

#[test]
fn hole_card_leaves_visible_composition_when_peek_finds_blackjack() {
    let shoe = vec![c(TEN), c(TEN), c(NINE), c(ACE), c(TWO)];
    let mut table = Table::with_shoe(one_seat(), Shoe::from_order(shoe));
    assert!(matches!(table.begin_round(&mut ()), Step::RoundComplete(_)));
    assert_eq!(table.shoe().remaining_by_value()[1], 0);
    assert_eq!(table.shoe().remaining_by_value()[2], 1);
}

/// Rebuilds, from face-up cards alone, what a player at the table has seen.
#[derive(Default)]
struct SeenCards {
    since_shuffle: [u16; 11],
    on_table: [u16; 11],
    hole_hidden: bool,
    in_round: bool,
    refilled: bool,
    /// Every card was on the table, so a second full shoe was opened. The
    /// hole card still belongs to the first one.
    fresh_shoe: bool,
}

impl SeenCards {
    fn see(&mut self, card: bj_core::Card) {
        self.since_shuffle[card.value() as usize] += 1;
        self.on_table[card.value() as usize] += 1;
    }
}

impl bj_core::Observer for SeenCards {
    fn observe(&mut self, event: &bj_core::GameEvent) {
        use bj_core::{DealTarget, GameEvent};
        match *event {
            GameEvent::Shuffle => {
                let on_table: u16 = self.on_table.iter().sum::<u16>() + self.hole_hidden as u16;
                self.fresh_shoe = self.in_round && on_table == 52;
                self.since_shuffle =
                    if self.in_round && !self.fresh_shoe { self.on_table } else { [0; 11] };
                self.refilled = self.in_round;
            }
            GameEvent::Deal { to: DealTarget::DealerHole, .. } => self.hole_hidden = true,
            GameEvent::HoleCardRevealed { card } => {
                self.hole_hidden = false;
                self.see(card);
            }
            GameEvent::Deal { card, .. } | GameEvent::DealerDraw { card } => {
                self.in_round = true;
                self.see(card);
            }
            GameEvent::RoundEnd => {
                self.in_round = false;
                self.on_table = [0; 11];
            }
            _ => {}
        }
    }
}

/// The composition every strategy receives is exactly "full shoe minus the
/// cards seen", through burns, reveals and mid-round refills. [FR-ENGINE-009]
#[test]
fn visible_composition_is_full_shoe_minus_seen_cards() {
    use rand::SeedableRng;

    let rules = Rules { decks: 1, penetration: 0.9, seats: 7, ..Rules::default() };
    let full: [u16; 11] = [0, 4, 4, 4, 4, 4, 4, 4, 4, 4, 16];
    let mut rng = rand_xoshiro::Xoshiro256PlusPlus::seed_from_u64(1);
    let mut table = Table::new(rules);
    let mut seen = SeenCards::default();
    let mut checked_after_refill = 0;
    let mut checked_fresh_shoe = 0;
    table.shuffle_and_burn(&mut rng, &mut seen);

    for _ in 0..2_000 {
        if table.needs_shuffle() {
            table.shuffle_and_burn(&mut rng, &mut seen);
        }
        let mut step = table.begin_round(&mut seen);
        loop {
            let (d, remaining, undealt) = match step {
                Step::RoundComplete(_) => break,
                Step::NeedDecision { ref view, .. } => {
                    let a = if view.allowed.is_allowed(Action::Split) {
                        Action::Split
                    } else if view.best_total < 21 && view.allowed.is_allowed(Action::Hit) {
                        Action::Hit
                    } else {
                        Action::Stand
                    };
                    (Decision::Play(a), view.remaining_by_value, view.cards_remaining)
                }
                Step::NeedInsurance { ref view, .. } => {
                    (Decision::Insurance(false), view.remaining_by_value, view.cards_remaining)
                }
                Step::NeedEvenMoney { ref view, .. } => {
                    (Decision::EvenMoney(false), view.remaining_by_value, view.cards_remaining)
                }
            };
            let mut expected = full;
            if seen.fresh_shoe && seen.hole_hidden {
                expected[table.dealer_hole_card().unwrap().value() as usize] += 1;
                checked_fresh_shoe += 1;
            }
            for v in 1..=10 {
                assert_eq!(remaining[v] + seen.since_shuffle[v], expected[v], "value {v}");
            }
            // Unseen cards are the undealt ones, the hole card and the burn
            // card; a refill shuffles the burn card back in.
            let burned = usize::from(!seen.refilled);
            let unseen: u16 = remaining.iter().sum();
            assert_eq!(unseen as usize, undealt + seen.hole_hidden as usize + burned);
            checked_after_refill += seen.refilled as u32;
            step = table.apply(d, &mut seen);
        }
    }
    assert!(checked_after_refill > 0, "no decision followed a mid-round refill");
    assert!(checked_fresh_shoe > 0, "never ran out with every card on the table");
}

// ---------------------------------------------------------------------------
// Player and dealer blackjacks [FR-ENGINE-010]
// ---------------------------------------------------------------------------

/// Three seats: a blackjack (A-K), a pair (8-8) and a plain hand (T-6),
/// against `up` and `hole`, followed by `rest`.
fn blackjack_pair_and_stiff(up: u8, hole: u8, rest: &[u8]) -> Vec<bj_core::Card> {
    let mut order = vec![c(ACE), c(EIGHT), c(TEN), c(up), c(KING), c(EIGHT), c(SIX), c(hole)];
    order.extend(rest.iter().map(|&r| c(r)));
    order
}

/// Play a round recording which seats were asked for a play decision.
fn play_recording_seats(
    shoe: Vec<bj_core::Card>,
    rules: Rules,
    action: Action,
) -> (RoundResult, Vec<usize>, Vec<bj_core::GameEvent>) {
    let mut asked = Vec::new();
    let (result, events) = play_round_logged(shoe, rules, |step| match step {
        Step::NeedDecision { seat, view, .. } => {
            asked.push(*seat);
            let legal = view.allowed.is_allowed(action);
            Decision::Play(if legal { action } else { Action::Stand })
        }
        Step::NeedInsurance { .. } => Decision::Insurance(false),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(false),
        Step::RoundComplete(_) => unreachable!(),
    });
    (result, asked, events)
}

#[test]
fn us_peek_is_the_default() {
    assert_eq!(Rules::default().hole_card, HoleCardRule::UsPeek);
}

/// A dealer blackjack ends the round at the peek: nobody acts, blackjacks push
/// and everyone else loses one bet. Shown for both up-cards and for every
/// surrender rule that is not asked before the peek.
#[test]
fn dealer_blackjack_ends_the_round_before_anyone_acts() {
    for (up, hole) in [(ACE, KING), (ACE, TEN), (TEN, ACE), (QUEEN, ACE)] {
        for surrender in [SurrenderRule::None, SurrenderRule::Late] {
            for action in Action::ALL {
                let rules = Rules { seats: 3, surrender, ..Rules::default() };
                let shoe = blackjack_pair_and_stiff(up, hole, &[]);
                let (result, asked, events) = play_recording_seats(shoe, rules, action);
                assert!(result.dealer_blackjack);
                assert!(asked.is_empty(), "seats {asked:?} acted against a dealer blackjack");
                assert!(!events
                    .iter()
                    .any(|e| matches!(e, bj_core::GameEvent::PlayerDecision { .. })));
                assert_outcome(&result, 0, 0, Outcome::Push);
                assert_net(&result, 0, 0.0);
                for seat in [1, 2] {
                    assert_eq!(result.seats[seat].hands.len(), 1);
                    assert_outcome(&result, seat, 0, Outcome::DealerBlackjackLoss);
                    assert_net(&result, seat, -1.0);
                }
                assert_eq!(result.dealer_cards.len(), 2);
            }
        }
    }
}

/// Without a dealer blackjack the player's blackjack is paid with no decision,
/// whatever the seat would have answered, while other seats play on.
#[test]
fn player_blackjack_is_paid_without_a_decision() {
    // Up-cards that peek (A, T) and one that does not (7); dealer totals 17-18.
    for (up, hole) in [(ACE, SEVEN), (TEN, SEVEN), (SEVEN, TEN)] {
        for surrender in [SurrenderRule::None, SurrenderRule::Late] {
            for action in [Action::Hit, Action::Stand, Action::Double, Action::Surrender] {
                let rules = Rules { seats: 3, surrender, ..Rules::default() };
                let shoe = blackjack_pair_and_stiff(up, hole, &[TEN; 6]);
                let (result, asked, _) = play_recording_seats(shoe, rules, action);
                assert!(!asked.contains(&0), "blackjack was asked to act, up {up} {action:?}");
                assert!(asked.contains(&1) && asked.contains(&2));
                assert_eq!(result.seats[0].hands[0].cards.len(), 2);
                assert_outcome(&result, 0, 0, Outcome::BlackjackWin);
                assert_net(&result, 0, 1.5);
            }
        }
    }
}

/// Early surrender is asked before the peek, but not of a blackjack.
#[test]
fn player_blackjack_is_not_offered_early_surrender() {
    for (up, hole, expected) in [(TEN, ACE, 0.0), (ACE, KING, 0.0), (TEN, SEVEN, 1.5)] {
        let rules = Rules { seats: 3, surrender: SurrenderRule::EarlyAll, ..Rules::default() };
        let shoe = blackjack_pair_and_stiff(up, hole, &[]);
        let (result, asked, _) = play_recording_seats(shoe, rules, Action::Surrender);
        assert_eq!(asked, vec![1, 2], "only the other seats may surrender");
        assert_net(&result, 0, expected);
        assert_net(&result, 1, -0.5);
        assert_net(&result, 2, -0.5);
    }
}

/// Even money, or insurance where even money is not offered, is still put to a
/// blackjack against an ace; declining leads to no other question.
#[test]
fn player_blackjack_is_still_offered_even_money_or_insurance() {
    for even_money_offered in [true, false] {
        let rules = Rules { even_money_offered, ..one_seat() };
        let mut offers = Vec::new();
        let shoe = vec![c(ACE), c(ACE), c(KING), c(SEVEN)];
        let result = play_round(shoe, rules, |step| match step {
            Step::NeedEvenMoney { .. } => {
                offers.push("even money");
                Decision::EvenMoney(false)
            }
            Step::NeedInsurance { .. } => {
                offers.push("insurance");
                Decision::Insurance(false)
            }
            _ => panic!("a blackjack was asked for a play"),
        });
        assert_eq!(offers, [if even_money_offered { "even money" } else { "insurance" }]);
        assert_net(&result, 0, 1.5);
    }
}

/// Unless the rules turn even money on, a blackjack against an ace is offered
/// insurance like any other hand. [FR-ENGINE-011]
#[test]
fn even_money_is_off_by_default() {
    assert!(!Rules::default().even_money_offered);
    for (hole, taken, net) in [(KING, false, 0.0), (KING, true, 1.0), (SEVEN, false, 1.5), (SEVEN, true, 1.0)] {
        let shoe = vec![c(ACE), c(ACE), c(KING), c(hole)];
        let mut offers = 0;
        let result = play_round(shoe, one_seat(), |step| match step {
            Step::NeedInsurance { .. } => {
                offers += 1;
                Decision::Insurance(taken)
            }
            _ => panic!("a blackjack is only offered insurance"),
        });
        assert_eq!(offers, 1);
        assert_net(&result, 0, net);
    }
}

/// ENHC: the dealer's second card is drawn even if only blackjacks are left,
/// because it decides between a win and a push. No further card is drawn.
#[test]
fn enhc_player_blackjack_waits_for_the_dealers_second_card() {
    let rules = Rules { hole_card: HoleCardRule::Enhc, ..one_seat() };
    for (up, second, net) in
        [(ACE, KING, 0.0), (TEN, ACE, 0.0), (ACE, FIVE, 1.5), (TEN, FIVE, 1.5)]
    {
        let shoe = vec![c(ACE), c(up), c(KING), c(second)];
        let (result, asked, _) = play_recording_seats(shoe, rules.clone(), Action::Hit);
        assert!(asked.is_empty());
        assert_eq!(result.dealer_cards.len(), 2);
        assert_net(&result, 0, net);
    }
    // A seven cannot make a dealer blackjack, so nothing is drawn.
    let shoe = vec![c(ACE), c(SEVEN), c(KING), c(TEN)];
    let (result, _, _) = play_recording_seats(shoe, rules, Action::Hit);
    assert_eq!(result.dealer_cards.len(), 1);
    assert_net(&result, 0, 1.5);
}

// ---------------------------------------------------------------------------
// ENHC original_bet_only: one bet per seat, not per hand [FR-ENGINE-005]
// ---------------------------------------------------------------------------

/// Split every pair of eights, double 11, hit 16 made of three cards or T-6,
/// otherwise stand.
fn split_double_or_stand(step: &Step) -> Decision {
    let Step::NeedDecision { view, .. } = step else { panic!("unexpected {step:?}") };
    Decision::Play(if view.allowed.is_allowed(Action::Split) {
        Action::Split
    } else if view.best_total == 11 {
        Action::Double
    } else if view.best_total == 16 {
        Action::Hit
    } else {
        Action::Stand
    })
}

fn enhc(enhc_lose: EnhcLose, seats: u8) -> Rules {
    Rules { hole_card: HoleCardRule::Enhc, enhc_lose, seats, ..Rules::default() }
}

fn hand_nets(result: &RoundResult, seat: usize) -> Vec<f64> {
    result.seats[seat].hands.iter().map(|h| h.net).collect()
}

/// P splits 8-8: first hand 8-3 doubles to 21 (bet 2), second stands on 18.
fn split_and_double(dealer_rest: &[u8]) -> Vec<bj_core::Card> {
    let mut order = vec![c(EIGHT), c(ACE), c(EIGHT), c(THREE), c(TEN), c(TEN)];
    order.extend(dealer_rest.iter().map(|&r| c(r)));
    order
}

#[test]
fn enhc_original_bet_only_takes_one_bet_after_split_and_double() {
    let shoe = split_and_double(&[KING]);
    let result = play_round(
        shoe.clone(),
        enhc(EnhcLose::OriginalBetOnly, 1),
        split_double_or_stand,
    );
    assert!(result.dealer_blackjack);
    assert_eq!(result.seats[0].hands.len(), 2);
    assert_net(&result, 0, -1.0);
    // The first hand carries the original bet; added bets are returned.
    assert_eq!(hand_nets(&result, 0), [-1.0, 0.0]);
    assert_outcome(&result, 0, 1, Outcome::DealerBlackjackLoss);

    let result = play_round(shoe, enhc(EnhcLose::All, 1), split_double_or_stand);
    assert_eq!(hand_nets(&result, 0), [-2.0, -1.0]);
}

/// Only a two-card dealer blackjack is capped. A dealer who draws to 21 or
/// otherwise beats split hands takes every bet, under every rule set.
#[test]
fn dealer_beating_split_hands_without_blackjack_takes_every_bet() {
    // P splits 8-8 into 18 and 17. D: 6 up, T, 5 = 21, or 9 up, T = 19.
    for (up, rest) in [(SIX, &[TEN, FIVE][..]), (NINE, &[TEN][..])] {
        let mut us = vec![c(EIGHT), c(up), c(EIGHT), c(rest[0]), c(TEN), c(NINE)];
        us.extend(rest[1..].iter().map(|&r| c(r)));
        let mut eu = vec![c(EIGHT), c(up), c(EIGHT), c(TEN), c(NINE)];
        eu.extend(rest.iter().map(|&r| c(r)));
        for (shoe, rules) in [
            (us, one_seat()),
            (eu.clone(), enhc(EnhcLose::All, 1)),
            (eu, enhc(EnhcLose::OriginalBetOnly, 1)),
        ] {
            let result = play_round(shoe, rules, split_double_or_stand);
            assert!(!result.dealer_blackjack);
            assert_eq!(hand_nets(&result, 0), [-1.0, -1.0]);
        }
    }
}

/// The cap covers bets lost by busting, and does so whether or not another
/// seat keeps the round alive.
#[test]
fn enhc_original_bet_only_covers_busted_hands_at_any_table() {
    // Seat 0 splits 8-8 and busts both hands (8-8 can't resplit: limit 2).
    let split_and_bust = [EIGHT, TEN, EIGHT, TEN];
    let rules = |seats| Rules {
        max_split_hands: 2,
        ..enhc(EnhcLose::OriginalBetOnly, seats)
    };
    let alone = |second: u8| {
        let mut order = vec![c(EIGHT), c(ACE), c(EIGHT)];
        order.extend(split_and_bust.map(c));
        order.push(c(second));
        play_round(order, rules(1), split_double_or_stand)
    };
    let result = alone(KING);
    assert!(result.dealer_blackjack);
    assert_net(&result, 0, -1.0);
    // No dealer blackjack: both busts cost their bet, and the dealer stops at
    // the card that settled the question.
    let result = alone(FIVE);
    assert_net(&result, 0, -2.0);
    assert_eq!(result.dealer_cards.len(), 2);

    // Same hands with a neighbour standing on 19.
    let mut order = vec![c(EIGHT), c(TEN), c(ACE), c(EIGHT), c(NINE)];
    order.extend(split_and_bust.map(c));
    order.push(c(KING));
    let result = play_round(order, rules(2), split_double_or_stand);
    assert_net(&result, 0, -1.0);
    assert_net(&result, 1, -1.0);
}

/// The caller can tell the early-surrender offer, where any other answer plays
/// nothing, from the play decision that follows it.
#[test]
fn early_surrender_offer_is_distinguishable_from_play() {
    let rules = Rules { surrender: SurrenderRule::EarlyAll, ..one_seat() };
    let shoe = vec![c(TEN), c(NINE), c(SIX), c(EIGHT), c(TWO)];
    let mut table = Table::with_shoe(rules, Shoe::from_order(shoe));
    let cards_at = |step: &Step| match step {
        Step::NeedDecision { view, .. } => view.num_cards,
        other => panic!("expected a decision, got {other:?}"),
    };
    let step = table.begin_round(&mut ());
    assert_eq!(cards_at(&step), 2);
    assert!(table.is_early_surrender_offer());
    let step = table.apply(Decision::Play(Action::Hit), &mut ());
    assert_eq!(cards_at(&step), 2, "the hit was not played");
    assert!(!table.is_early_surrender_offer());
    let step = table.apply(Decision::Play(Action::Hit), &mut ());
    assert_eq!(cards_at(&step), 3);
    assert!(!table.is_early_surrender_offer());
}

/// Play rounds of hitting and splitting everything, which empties small shoes,
/// checking every reshuffle between rounds: it happens at the cut card or right
/// after a round that ran the shoe dry, and never otherwise. Returns how many
/// rounds ran dry and how many later shoes were dealt to the cut card.
fn play_checking_cut_card(
    table: &mut Table,
    rng: &mut rand_xoshiro::Xoshiro256PlusPlus,
    rounds: u32,
) -> (u32, u32) {
    let rules = table.rules().clone();
    let cut = (rules.decks as f64 * 52.0 * rules.penetration) as usize;
    let (mut ran_dry, mut full_shoes_after) = (0, 0);
    let mut last_ran_dry = false;
    for _ in 0..rounds {
        let dealt = table.shoe().cards_dealt();
        assert_eq!(
            table.needs_shuffle(),
            last_ran_dry || dealt >= cut,
            "{} decks, {} seats: {dealt} dealt, cut card at {cut}, ran dry {last_ran_dry}",
            rules.decks, rules.seats,
        );
        if table.needs_shuffle() {
            full_shoes_after += (ran_dry > 0 && !last_ran_dry) as u32;
            table.shuffle_and_burn(rng, &mut ());
        }
        let mut step = table.begin_round(&mut ());
        last_ran_dry = loop {
            step = match step {
                Step::RoundComplete(result) => break result.shuffled,
                Step::NeedDecision { view, .. } => {
                    let split = view.allowed.is_allowed(Action::Split);
                    table.apply(Decision::Play(if split { Action::Split } else { Action::Hit }), &mut ())
                }
                Step::NeedInsurance { .. } => table.apply(Decision::Insurance(false), &mut ()),
                Step::NeedEvenMoney { .. } => table.apply(Decision::EvenMoney(false), &mut ()),
            };
        };
        ran_dry += last_ran_dry as u32;
    }
    (ran_dry, full_shoes_after)
}

/// A shoe that ran dry mid-round leaves the penetration of later shoes alone.
/// [FR-ENGINE-002] [FR-ENGINE-009]
#[test]
fn later_shoes_reach_the_cut_card_after_a_refill() {
    use rand::SeedableRng;
    for (decks, seats, penetration) in
        [(1, 1, 0.9), (1, 3, 0.75), (1, 7, 0.5), (2, 7, 0.75), (6, 7, 0.95)]
    {
        let rules = Rules { decks, seats, penetration, ..Rules::default() };
        let mut rng = rand_xoshiro::Xoshiro256PlusPlus::seed_from_u64(7);
        let mut table = Table::new(rules);
        table.shuffle_and_burn(&mut rng, &mut ());
        let (ran_dry, full_shoes) = play_checking_cut_card(&mut table, &mut rng, 5_000);
        assert!(ran_dry > 0 && full_shoes > 0, "{decks} decks, {seats} seats: {ran_dry}, {full_shoes}");
    }
}

/// A clone taken right after a refill keeps the refilled shoe's one-off early
/// shuffle and the original cut card. [FR-ENGINE-009] [NFR-ENGINE-002]
#[test]
fn a_table_cloned_after_a_refill_keeps_its_cut_card() {
    use rand::SeedableRng;
    let rules = Rules { decks: 1, seats: 7, ..Rules::default() };
    let mut rng = rand_xoshiro::Xoshiro256PlusPlus::seed_from_u64(3);
    let mut table = Table::new(rules);
    table.shuffle_and_burn(&mut rng, &mut ());
    while play_checking_cut_card(&mut table, &mut rng, 1).0 == 0 {
        if table.needs_shuffle() {
            table.shuffle_and_burn(&mut rng, &mut ());
        }
    }
    let mut clone = table.clone();
    for t in [&mut table, &mut clone] {
        assert!(t.needs_shuffle());
        let mut rng = rand_xoshiro::Xoshiro256PlusPlus::seed_from_u64(4);
        t.shuffle_and_burn(&mut rng, &mut ());
        assert!(!t.needs_shuffle());
        let (_, full_shoes) = play_checking_cut_card(t, &mut rng, 1_000);
        assert!(full_shoes > 0);
    }
}
