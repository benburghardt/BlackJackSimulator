//! Playing strategies that run short of money. [FR-BET-007]

use bj_core::card::*;
use bj_core::rules::{Rules, SurrenderRule};
use bj_core::{Action, Card, Decision, Shoe, Stake, Step, Table};
use bj_strategy::{
    book_card, BasicComputedStrategy, ChartStrategy, PerfectCounterStrategy, SeatRng, Strategy,
};
use rand::{Rng, SeedableRng};

/// The strategy's first play on these cards, bet 4 from `bankroll`.
fn first_play(strategy: &mut dyn Strategy, player: [u8; 2], up: u8, bankroll: f64) -> Action {
    let order = [player[0], up, player[1], TEN, TWO, TWO, TWO, TEN, TEN, TEN, TEN];
    let shoe = Shoe::from_order(order.map(Card::new).to_vec());
    let mut table = Table::with_shoe(Rules::default(), shoe);
    match table.begin_round_with(&[Stake { bet: 4.0, bankroll }], &mut ()) {
        Step::NeedDecision { view, .. } => strategy.decide(&view, &mut SeatRng::seed_from_u64(0)),
        other => panic!("{other:?}"),
    }
}

/// A `Dh` cell hits, a `Ds` cell stands and a pair plays by its total.
#[test]
fn fr_bet_007_charts_fall_back_when_a_bet_cannot_be_funded() {
    let rules = Rules::default();
    let strategies: [Box<dyn Strategy>; 2] = [
        Box::new(ChartStrategy::new(book_card(), true)),
        Box::new(BasicComputedStrategy::new(&rules)),
    ];
    for mut s in strategies {
        for (player, up, funded, short) in [
            ([SIX, FIVE], SIX, Action::Double, Action::Hit), // Dh
            ([EIGHT, EIGHT], SIX, Action::Split, Action::Stand), // hard 16
            ([EIGHT, EIGHT], NINE, Action::Split, Action::Hit),
        ] {
            assert_eq!(first_play(&mut *s, player, up, 8.0), funded, "{} {player:?}", s.id());
            assert_eq!(first_play(&mut *s, player, up, 7.5), short, "{} {player:?}", s.id());
        }
    }
    let mut computed = BasicComputedStrategy::new(&rules);
    assert_eq!(first_play(&mut computed, [ACE, SEVEN], SIX, 8.0), Action::Double); // Ds
    assert_eq!(first_play(&mut computed, [ACE, SEVEN], SIX, 7.5), Action::Stand);
}

/// `perfect_counter` and `basic_computed` play only what they can fund, from a
/// single bet's worth of money up. The counter values exactly the legal actions.
#[test]
fn fr_bet_007_strategies_play_legally_at_any_bankroll() {
    let rules = Rules { surrender: SurrenderRule::Late, resplit_aces: true, ..Rules::default() };
    let mut counter = PerfectCounterStrategy::new(&rules);
    let mut basic = BasicComputedStrategy::new(&rules);
    let mut rng = SeatRng::seed_from_u64(7);
    let mut table = Table::new(rules);
    let (mut short, mut added) = (0, 0);
    for round in 0..1_000 {
        table.shuffle_and_burn(&mut rng, &mut ());
        let bet = rng.gen_range(1..=12) as f64;
        let bankroll = bet + 0.5 * rng.gen_range(0..=(6.0 * bet) as u32) as f64;
        let mut step = table.begin_round_with(&[Stake { bet, bankroll }], &mut ());
        let result = loop {
            let strategy: &mut dyn Strategy = if round % 2 == 0 { &mut counter } else { &mut basic };
            let decision = match &step {
                Step::NeedDecision { view, .. } => {
                    let action = strategy.decide(view, &mut rng);
                    assert!(view.allowed.is_allowed(action), "{action:?} {view:?}");
                    short += (view.is_pair && view.extra_bets < 1.0) as u32;
                    added += matches!(action, Action::Double | Action::Split) as u32;
                    let values = PerfectCounterStrategy::new(table.rules()).action_values(view);
                    for a in Action::ALL {
                        assert_eq!(values.get(a).is_some(), view.allowed.is_allowed(a));
                    }
                    Decision::Play(action)
                }
                Step::NeedInsurance { view, .. } => Decision::Insurance(strategy.insurance(view, &mut rng)),
                Step::NeedEvenMoney { view, .. } => Decision::EvenMoney(strategy.even_money(view, &mut rng)),
                Step::RoundComplete(result) => break result.clone(),
            };
            step = table.apply(decision, &mut ());
        };
        assert!(bankroll + result.seats[0].total_net >= 0.0);
    }
    assert!(short > 15 && added > 30, "{short} {added}");
}
