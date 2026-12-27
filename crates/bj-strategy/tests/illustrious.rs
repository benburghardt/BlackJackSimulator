//! The Illustrious 18. [FR-STRAT-024]

use bj_core::action::{Action, AllowedActions};
use bj_core::card::*;
use bj_core::rules::{HoleCardRule, Rules, SurrenderRule};
use bj_core::view::{DecisionView, InsuranceView};
use bj_core::{Decision, Shoe, Step, Table};
use bj_strategy::computed::compute_basic_chart;
use bj_strategy::{IllustriousStrategy, Privileges, SeatRng, Strategy};
use rand::SeedableRng;
use Action::{Double, Hit, Split, Stand, Surrender};

fn strategy(rules: &Rules) -> IllustriousStrategy {
    IllustriousStrategy::new(compute_basic_chart(rules), rules.double_after_split)
}

/// The view of a hand dealt from a real table, so legal actions are the engine's.
fn view(rules: &Rules, cards: [u8; 2], up: u8, true_count: f32) -> DecisionView {
    let order = [cards[0], up, cards[1], SEVEN, TWO, TWO].map(Card::new).to_vec();
    let mut table = Table::with_shoe(rules.clone(), Shoe::from_order(order));
    let mut step = table.begin_round(&mut ());
    while let Step::NeedInsurance { .. } = step {
        step = table.apply(Decision::Insurance(false), &mut ());
    }
    let Step::NeedDecision { mut view, .. } = step else { panic!("expected a decision") };
    view.true_count = true_count;
    view
}

fn insurance_view(is_blackjack: bool, true_count: f32) -> InsuranceView {
    InsuranceView {
        cards: [TEN, if is_blackjack { ACE } else { SIX }].map(Card::new).into_iter().collect(),
        best_total: if is_blackjack { 21 } else { 16 },
        is_blackjack,
        dealer_up: Card::new(ACE),
        cards_remaining: 200,
        remaining_by_value: [0; 11],
        running_count: 0,
        true_count,
        hole_card: None,
    }
}

/// Hand, up-card, index, play just below it, play at it. Written out again from
/// the source, apart from the table in the code.
const PLAYS: [([u8; 2], u8, f32, Action, Action); 17] = [
    ([TEN, SIX], TEN, 0.0, Hit, Stand),
    ([TEN, FIVE], TEN, 4.0, Hit, Stand),
    ([TEN, KING], FIVE, 5.0, Stand, Split),
    ([TEN, KING], SIX, 4.0, Stand, Split),
    ([SIX, FOUR], TEN, 4.0, Hit, Double),
    ([TEN, TWO], THREE, 2.0, Hit, Stand),
    ([TEN, TWO], TWO, 3.0, Hit, Stand),
    ([SIX, FIVE], ACE, 1.0, Hit, Double),
    ([FIVE, FOUR], TWO, 1.0, Hit, Double),
    ([SIX, FOUR], ACE, 4.0, Hit, Double),
    ([FIVE, FOUR], SEVEN, 3.0, Hit, Double),
    ([TEN, SIX], NINE, 5.0, Hit, Stand),
    ([TEN, THREE], TWO, -1.0, Hit, Stand),
    ([TEN, TWO], FOUR, 0.0, Hit, Stand),
    ([TEN, TWO], FIVE, -2.0, Hit, Stand),
    ([TEN, TWO], SIX, -1.0, Hit, Stand),
    ([TEN, THREE], THREE, -2.0, Hit, Stand),
];

#[test]
fn fr_strat_024_each_play_changes_at_its_index() {
    let rules = Rules::default();
    let (mut s, mut rng) = (strategy(&rules), SeatRng::seed_from_u64(0));
    for (cards, up, index, below, at) in PLAYS {
        for (count, want) in [
            (index - 9.0, below),
            (index - 0.5, below),
            (index - 0.01, below),
            (index, at),
            (index + 0.5, at),
            (index + 9.0, at),
        ] {
            let got = s.decide(&view(&rules, cards, up, count), &mut rng);
            assert_eq!(got, want, "{cards:?} vs {up} at {count}");
        }
    }
}

#[test]
fn fr_strat_024_insures_from_plus_three() {
    let mut s = strategy(&Rules::default());
    let mut rng = SeatRng::seed_from_u64(0);
    for (count, want) in [(-3.0, false), (0.0, false), (2.99, false), (3.0, true), (8.0, true)] {
        assert_eq!(s.insurance(&insurance_view(false, count), &mut rng), want, "{count}");
        assert_eq!(s.even_money(&insurance_view(true, count), &mut rng), want, "{count}");
    }
}

/// Away from the 17 hands the count changes nothing.
#[test]
fn fr_strat_024_plays_basic_strategy_everywhere_else() {
    for surrender in [SurrenderRule::None, SurrenderRule::Late] {
        let rules = Rules { surrender, ..Rules::default() };
        let mut basic = bj_strategy::BasicComputedStrategy::new(&rules);
        let (mut s, mut rng) = (strategy(&rules), SeatRng::seed_from_u64(0));
        for up in ACE..=TEN {
            for a in ACE..=TEN {
                for b in a..=TEN {
                    if (a, b) == (ACE, TEN) {
                        continue;
                    }
                    let value = |rank: u8| Card::new(rank).value();
                    let soft = a == ACE;
                    let listed = PLAYS.iter().any(|(cards, listed_up, ..)| {
                        let total = value(cards[0]) + value(cards[1]);
                        !soft && *listed_up == up && total == value(a) + value(b)
                    });
                    for count in [-20.0, 0.0, 20.0] {
                        let view = view(&rules, [a, b], up, count);
                        let want = basic.decide(&view, &mut rng);
                        let got = s.decide(&view, &mut rng);
                        // A listed total can still be surrendered or a split pair.
                        if !listed || matches!(want, Surrender | Split) {
                            assert_eq!(got, want, "{a}-{b} vs {up} at {count}");
                        }
                    }
                }
            }
        }
    }
}

/// A deviation the table does not allow leaves the basic play.
#[test]
fn fr_strat_024_never_picks_an_illegal_play() {
    let rules = Rules::default();
    let (mut s, mut rng) = (strategy(&rules), SeatRng::seed_from_u64(0));
    let hit_stand = AllowedActions::new(AllowedActions::HIT | AllowedActions::STAND);
    for (cards, up, _, below, at) in PLAYS {
        if matches!(at, Double | Split) {
            let mut view = view(&rules, cards, up, 9.0);
            view.allowed = hit_stand;
            assert_eq!(s.decide(&view, &mut rng), below, "{cards:?} vs {up}");
        }
    }
}

/// It asks for no privileges, and only the count moves it: not the cards left.
#[test]
fn fr_strat_024_uses_only_the_count() {
    let rules = Rules::default();
    let (mut s, mut rng) = (strategy(&rules), SeatRng::seed_from_u64(0));
    assert_eq!(s.privileges(), Privileges::NONE);
    for (cards, up, index, ..) in PLAYS {
        for count in [index - 1.0, index] {
            let mut view = view(&rules, cards, up, count);
            let seen = s.decide(&view, &mut rng);
            view.remaining_by_value = [3; 11];
            view.hole_card = Some(Card::new(TEN));
            assert_eq!(s.decide(&view, &mut rng), seen);
        }
    }
}

#[test]
fn fr_strat_024_warns_under_rules_the_indices_do_not_cover() {
    let covered = Rules::default();
    assert!(IllustriousStrategy::warnings(&covered).is_empty());
    let late = Rules { surrender: SurrenderRule::Late, decks: 4, ..Rules::default() };
    assert!(IllustriousStrategy::warnings(&late).is_empty());
    for (rules, named) in [
        (Rules { decks: 1, ..Rules::default() }, "decks = 1"),
        (Rules { decks: 8, ..Rules::default() }, "decks = 8"),
        (Rules { dealer_hits_soft_17: true, ..Rules::default() }, "dealer_hits_soft_17 = true"),
        (Rules { double_after_split: false, ..Rules::default() }, "double_after_split = false"),
        (Rules { hole_card: HoleCardRule::Enhc, ..Rules::default() }, "hole_card = \"enhc\""),
        (Rules { even_money_offered: true, blackjack_payout: 1.2, ..Rules::default() }, "blackjack_payout = 1.2"),
    ] {
        let warnings = IllustriousStrategy::warnings(&rules);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains(named), "{warnings:?}");
    }
}
