//! The table refuses an answer it did not ask for, in release builds too.
//! [FR-ENGINE-012]

use std::panic::{catch_unwind, AssertUnwindSafe};

use bj_core::card::*;
use bj_core::rules::*;
use bj_core::{Action, Card, Decision, Shoe, Step, Table};

/// One seat dealt these two cards against `up`, with a deuce in the hole.
fn dealt(cards: [u8; 2], up: u8, rules: Rules) -> (Table, Step) {
    let order = [cards[0], up, cards[1], TWO].into_iter().chain([FIVE; 40]);
    let shoe = Shoe::from_order(order.map(Card::new).collect());
    let mut table = Table::with_shoe(rules, shoe);
    let step = table.begin_round(&mut ());
    (table, step)
}

/// The message of the panic, or `None` if the table took the answer.
fn refusal(table: &Table, answer: Decision) -> Option<String> {
    let mut table = table.clone();
    let result = catch_unwind(AssertUnwindSafe(|| drop(table.apply(answer, &mut ()))));
    result.err().map(|payload| *payload.downcast::<String>().expect("a message"))
}

fn assert_takes_only(table: &Table, legal: &[Decision]) {
    let answers = Action::ALL
        .map(Decision::Play)
        .into_iter()
        .chain([true, false].map(Decision::Insurance))
        .chain([true, false].map(Decision::EvenMoney));
    for answer in answers {
        let refused = refusal(table, answer);
        assert_eq!(refused.is_none(), legal.contains(&answer), "{answer:?}: {refused:?}");
        if let Some(message) = refused {
            assert!(message.contains(&format!("illegal answer {answer:?} from seat 0")), "{message}");
        }
    }
}

#[test]
fn a_hand_may_only_be_played_as_allowed() {
    let (table, step) = dealt([TEN, SIX], TEN, Rules::default());
    assert!(matches!(step, Step::NeedDecision { .. }));
    assert_takes_only(&table, &[Action::Hit, Action::Stand, Action::Double].map(Decision::Play));
    let message = refusal(&table, Decision::Play(Action::Split)).unwrap();
    assert!(message.contains("hand 0, which may Hit, Stand, Double"), "{message}");

    // After a third card, doubling is no longer allowed.
    let (mut table, _) = dealt([TWO, THREE], TEN, Rules::default());
    table.apply(Decision::Play(Action::Hit), &mut ());
    assert_takes_only(&table, &[Action::Hit, Action::Stand].map(Decision::Play));
}

#[test]
fn an_early_surrender_offer_is_declined_with_an_allowed_play_only() {
    let rules = Rules { surrender: SurrenderRule::EarlyAll, ..Rules::default() };
    let (table, _) = dealt([TEN, SIX], TEN, rules);
    assert!(table.is_early_surrender_offer());
    let legal = [Action::Hit, Action::Stand, Action::Double, Action::Surrender];
    assert_takes_only(&table, &legal.map(Decision::Play));
}

#[test]
fn an_offer_is_answered_in_its_own_kind() {
    let (table, step) = dealt([TEN, SIX], ACE, Rules::default());
    assert!(matches!(step, Step::NeedInsurance { .. }));
    assert_takes_only(&table, &[true, false].map(Decision::Insurance));

    let rules = Rules { even_money_offered: true, ..Rules::default() };
    let (table, step) = dealt([TEN, ACE], ACE, rules);
    assert!(matches!(step, Step::NeedEvenMoney { .. }));
    assert_takes_only(&table, &[true, false].map(Decision::EvenMoney));
}
