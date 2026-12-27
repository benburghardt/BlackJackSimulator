//! perfect_counter at the table. [FR-STRAT-026]

use bj_core::action::{Action, Decision};
use bj_core::card::Card;
use bj_core::rules::{HoleCardRule, Rules, SurrenderRule};
use bj_core::shoe::Shoe;
use bj_core::{Step, Table};
use bj_strategy::{PerfectCounterStrategy, Privileges, SeatRng, Strategy};
use rand::seq::SliceRandom;
use rand::SeedableRng;

fn shuffled(decks: usize, rng: &mut SeatRng) -> Vec<Card> {
    let mut cards: Vec<Card> = (0..13).flat_map(|r| vec![Card::new(r); 4 * decks]).collect();
    cards.shuffle(rng);
    cards
}

/// Play one round heads-up and list every decision with its exact EVs.
fn decisions(rules: &Rules, order: &[Card], strategy: &mut PerfectCounterStrategy) -> Vec<String> {
    let mut rng = SeatRng::seed_from_u64(0);
    let mut table = Table::with_shoe(rules.clone(), Shoe::from_order(order.to_vec()));
    let mut made = Vec::new();
    let mut step = table.begin_round(&mut ());
    loop {
        let decision = match &step {
            Step::NeedDecision { view, .. } => {
                assert!(view.hole_card.is_none());
                let action = strategy.decide(view, &mut rng);
                assert!(view.allowed.is_allowed(action));
                made.push(format!("{action:?} {:?}", strategy.action_values(view)));
                Decision::Play(action)
            }
            Step::NeedInsurance { view, .. } => Decision::Insurance(strategy.insurance(view, &mut rng)),
            Step::NeedEvenMoney { view, .. } => Decision::EvenMoney(strategy.even_money(view, &mut rng)),
            Step::RoundComplete(_) => return made,
        };
        if !matches!(decision, Decision::Play(_)) {
            made.push(format!("{decision:?}"));
        }
        step = table.apply(decision, &mut ());
    }
}

/// Swap the hole card with a card too deep in the shoe to be dealt. Every
/// decision up to the peek must be the same, and the whole round when the swap
/// does not change the peek.
#[test]
fn fr_strat_026_swapping_the_hole_card_never_changes_a_decision() {
    const HOLE: usize = 3; // player, up-card, player, hole
    let mut rng = SeatRng::seed_from_u64(26);
    let (mut whole_rounds, mut to_the_peek, mut insurance) = (0, 0, 0);
    for surrender in [SurrenderRule::Late, SurrenderRule::EarlyAll] {
        let rules = Rules { surrender, ..Rules::default() };
        let mut strategy = PerfectCounterStrategy::new(&rules);
        assert_eq!(strategy.privileges(), Privileges::NONE);
        for round in 0..90 {
            let mut order = shuffled(2, &mut rng);
            if round % 3 == 0 {
                // Offer insurance more often than the cards would.
                let ace = order.iter().position(|c| c.value() == 1).unwrap();
                order.swap(1, ace);
            }
            let up = order[1].value();
            let blackjack = |hole: Card| matches!((up, hole.value()), (1, 10) | (10, 1));
            let original = decisions(&rules, &order, &mut strategy);
            for deep in 96..104 {
                let mut swapped = order.clone();
                swapped.swap(HOLE, deep);
                let other = decisions(&rules, &swapped, &mut strategy);
                if blackjack(order[HOLE]) == blackjack(swapped[HOLE]) {
                    assert_eq!(original, other);
                    whole_rounds += 1;
                } else {
                    // One of the two rounds ended at the peek.
                    let shared = original.len().min(other.len());
                    assert_eq!(original[..shared], other[..shared]);
                    to_the_peek += 1;
                }
            }
            insurance += original.iter().filter(|d| d.starts_with("Insurance")).count();
        }
    }
    assert!(whole_rounds > 1_000 && to_the_peek > 50 && insurance > 30);
}

/// The view carries the hands the seat holds, which limits further splits.
#[test]
fn fr_strat_026_view_counts_the_seats_hands() {
    let v = |value: u8| Card::new(value - 1);
    // Player 8,8 v 6; the first and third hands draw another 8.
    let order = [8, 6, 8, 10, 8, 10, 8, 10, 10, 10, 10, 10, 10].map(v).to_vec();
    let mut table = Table::with_shoe(Rules::default(), Shoe::from_order(order));
    let mut seen = Vec::new();
    let mut step = table.begin_round(&mut ());
    while let Step::NeedDecision { ref view, .. } = step {
        seen.push(view.num_hands);
        let split = view.allowed.is_allowed(Action::Split);
        let action = if split { Action::Split } else { Action::Stand };
        step = table.apply(Decision::Play(action), &mut ());
    }
    assert_eq!(seen, [1, 2, 3, 3, 4, 4, 4]);
}

/// Legal play in shoes dealt almost to the end, under every rule that changes
/// the evaluation. `decisions` checks legality.
#[test]
fn fr_strat_026_plays_every_rule_set_in_small_shoes() {
    let mut rng = SeatRng::seed_from_u64(7);
    for hole_card in [HoleCardRule::UsPeek, HoleCardRule::Enhc] {
        for surrender in [SurrenderRule::None, SurrenderRule::EarlyExceptAce, SurrenderRule::Late] {
            for (resplit_aces, hit_split_aces) in [(false, false), (true, false), (true, true)] {
                let rules = Rules {
                    decks: 1,
                    penetration: 0.95,
                    seats: 7,
                    hole_card,
                    surrender,
                    resplit_aces,
                    hit_split_aces,
                    ..Rules::default()
                };
                let mut strategy = PerfectCounterStrategy::new(&rules);
                let mut table = Table::new(rules);
                for _ in 0..5 {
                    table.shuffle_and_burn(&mut rng, &mut ());
                    while !table.needs_shuffle() {
                        let mut step = table.begin_round(&mut ());
                        loop {
                            let decision = match &step {
                                Step::NeedDecision { view, .. } => {
                                    let (action, ev) = strategy.action_values(view).best().unwrap();
                                    assert!(view.allowed.is_allowed(action) && ev.is_finite());
                                    Decision::Play(action)
                                }
                                Step::NeedInsurance { view, .. } => {
                                    Decision::Insurance(strategy.insurance(view, &mut rng))
                                }
                                Step::NeedEvenMoney { view, .. } => {
                                    Decision::EvenMoney(strategy.even_money(view, &mut rng))
                                }
                                Step::RoundComplete(_) => break,
                            };
                            step = table.apply(decision, &mut ());
                        }
                    }
                }
            }
        }
    }
}
