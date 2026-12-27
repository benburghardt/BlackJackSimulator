//! Bets and funds at the table: settlement that scales, actions a seat cannot
//! pay for, and seats that sit out. [FR-BET-001] [FR-BET-007] [FR-BET-008]

use bj_core::card::*;
use bj_core::event::{DealTarget, EventLog, GameEvent, Outcome};
use bj_core::rules::*;
use bj_core::{Action, AllowedActions, Card, Decision, RoundResult, Shoe, Stake, Step, Table};
use rand::{Rng, SeedableRng};
use rand_xoshiro::Xoshiro256PlusPlus;

type TestRng = Xoshiro256PlusPlus;

fn pick<T: Copy>(rng: &mut TestRng, options: &[T]) -> T {
    options[rng.gen_range(0..options.len())]
}

fn random_rules(rng: &mut TestRng) -> Rules {
    let hole_card = pick(rng, &[HoleCardRule::UsPeek, HoleCardRule::Enhc]);
    let rules = Rules {
        decks: pick(rng, &[1, 2, 6]),
        dealer_hits_soft_17: rng.gen(),
        blackjack_payout: pick(rng, &[1.5, 1.2, 1.0]),
        seats: rng.gen_range(1..=4),
        hole_card,
        enhc_lose: match hole_card {
            HoleCardRule::Enhc => pick(rng, &[EnhcLose::All, EnhcLose::OriginalBetOnly]),
            HoleCardRule::UsPeek => EnhcLose::All,
        },
        even_money_offered: rng.gen(),
        surrender: pick(
            rng,
            &[SurrenderRule::None, SurrenderRule::Late, SurrenderRule::EarlyAll, SurrenderRule::EarlyExceptAce],
        ),
        resplit_aces: rng.gen(),
        hit_split_aces: rng.gen(),
        dealer_plays_if_all_resolved: rng.gen(),
        ..Rules::default()
    };
    rules.validate().unwrap();
    rules
}

/// Leans to splitting and doubling, which are what bets and funds are about.
fn random_decision(step: &Step, rng: &mut TestRng) -> Decision {
    match step {
        Step::NeedDecision { view, .. } => {
            if rng.gen_bool(0.5) {
                for action in [Action::Split, Action::Double] {
                    if view.allowed.is_allowed(action) {
                        return Decision::Play(action);
                    }
                }
            }
            let legal: Vec<Action> =
                Action::ALL.into_iter().filter(|&a| view.allowed.is_allowed(a)).collect();
            Decision::Play(pick(rng, &legal))
        }
        Step::NeedInsurance { .. } => Decision::Insurance(rng.gen()),
        Step::NeedEvenMoney { .. } => Decision::EvenMoney(rng.gen()),
        Step::RoundComplete(_) => unreachable!(),
    }
}

/// Play a round with random decisions; the same `rng` state gives the same
/// decisions as long as the same actions are legal.
fn play(table: &mut Table, stakes: &[Stake], rng: &mut TestRng, log: &mut EventLog) -> RoundResult {
    let mut step = table.begin_round_with(stakes, log);
    loop {
        if let Step::RoundComplete(result) = step {
            return result;
        }
        let decision = random_decision(&step, rng);
        step = table.apply(decision, log);
    }
}

/// The same cards and decisions at other bets: every amount is multiplied and
/// nothing else changes. [FR-BET-008]
#[test]
fn fr_bet_008_round_at_bet_b_nets_b_times_the_round_at_one() {
    let mut rng = TestRng::seed_from_u64(8);
    let mut seen = std::collections::HashMap::new();
    let (mut insured, mut even_money, mut capped, mut most_hands) = (0, 0, 0, 0);
    for _ in 0..40_000 {
        let rules = random_rules(&mut rng);
        let mut table = Table::new(rules.clone());
        table.shuffle_and_burn(&mut rng, &mut ());
        let bets: Vec<f64> = (0..rules.seats).map(|_| rng.gen_range(1..=100) as f64).collect();
        // Four hands, each doubled, and insurance: the most a round can cost.
        let stakes: Vec<Stake> = bets.iter().map(|&bet| Stake { bet, bankroll: 8.5 * bet }).collect();

        let mut same_rng = rng.clone();
        let (mut log, mut scaled_log) = (EventLog::default(), EventLog::default());
        let one = play(&mut table.clone(), &vec![Stake::UNIT; bets.len()], &mut rng, &mut log);
        let scaled = play(&mut table, &stakes, &mut same_rng, &mut scaled_log);

        assert_eq!(one.dealer_cards, scaled.dealer_cards);
        for ((a, b), &bet) in one.seats.iter().zip(&scaled.seats).zip(&bets) {
            let close = |x: f64, y: f64| assert!((x * bet - y).abs() < 1e-9, "{x} x {bet} = {y}? {rules:?}");
            assert_eq!((a.bet, b.bet), (1.0, bet));
            assert_eq!((a.insured, a.even_money_taken, a.hands.len()), (b.insured, b.even_money_taken, b.hands.len()));
            close(a.total_net, b.total_net);
            close(a.insurance_net, b.insurance_net);
            for (x, y) in a.hands.iter().zip(&b.hands) {
                assert_eq!((x.outcome, &x.cards), (y.outcome, &y.cards));
                close(x.bet, y.bet);
                close(x.net, y.net);
                *seen.entry(format!("{:?}", x.outcome)).or_insert(0) += 1;
            }
            insured += a.insured as u32;
            even_money += a.even_money_taken as u32;
            most_hands = most_hands.max(a.hands.len());
            capped += (a.hands.len() > 1
                && a.hands[0].outcome == Outcome::DealerBlackjackLoss
                && rules.enhc_lose == EnhcLose::OriginalBetOnly) as u32;
        }
        let plain = |log: &EventLog| {
            let kept = log.events.iter().filter(|e| {
                !matches!(e, GameEvent::BetPlaced { .. } | GameEvent::Settle { .. })
            });
            kept.map(|e| format!("{e:?}")).collect::<Vec<_>>()
        };
        assert_eq!(plain(&log), plain(&scaled_log));
        assert!(!log.events.iter().any(|e| matches!(e, GameEvent::BetPlaced { .. })));
    }
    assert!(seen.len() == 7 && seen.values().all(|&n| n > 100), "{seen:?}");
    assert!(insured > 100 && even_money > 20 && capped > 20 && most_hands == 4, "{insured} {even_money} {capped} {most_hands}");
}

/// A seat is offered exactly what its bankroll covers, so it can never lose
/// more than it has. The money is followed here from the decisions alone.
/// [FR-BET-007]
#[test]
fn fr_bet_007_only_affordable_bets_are_offered() {
    let mut rng = TestRng::seed_from_u64(7);
    let (mut doubles, mut splits, mut insurance) = ([0; 2], [0; 2], [0; 2]);
    for _ in 0..40_000 {
        // One seat: the unlimited twin then plays the same cards.
        let rules = Rules { seats: 1, ..random_rules(&mut rng) };
        let mut table = Table::new(rules.clone());
        table.shuffle_and_burn(&mut rng, &mut ());
        let mut rich = table.clone();

        let bet = rng.gen_range(1..=12) as f64;
        let bankroll = bet + 0.5 * rng.gen_range(0..=(8.0 * bet) as u32) as f64;
        let mut left = bankroll - bet;
        let mut step = table.begin_round_with(&[Stake { bet, bankroll }], &mut ());
        let mut rich_step = rich.begin_round_with(&[Stake { bet, bankroll: f64::INFINITY }], &mut ());
        loop {
            // Insurance that is not offered counts as declined.
            if let (Step::NeedInsurance { .. }, false) = (&rich_step, matches!(step, Step::NeedInsurance { .. })) {
                assert!(left < 0.5 * bet);
                insurance[0] += 1;
                rich_step = rich.apply(Decision::Insurance(false), &mut ());
                continue;
            }
            let decision = match (&step, &rich_step) {
                (Step::RoundComplete(a), Step::RoundComplete(b)) => {
                    assert_eq!(a.seats[0].total_net, b.seats[0].total_net);
                    assert!(bankroll + a.seats[0].total_net >= 0.0);
                    break;
                }
                (Step::NeedDecision { view, .. }, Step::NeedDecision { view: rich_view, .. }) => {
                    assert_eq!(view.extra_bets, left / bet);
                    let more = AllowedActions::DOUBLE | AllowedActions::SPLIT;
                    let affordable = left >= bet;
                    let expected =
                        if affordable { rich_view.allowed } else { rich_view.allowed.without(more) };
                    assert_eq!(view.allowed, expected);
                    doubles[affordable as usize] += rich_view.allowed.is_allowed(Action::Double) as u32;
                    splits[affordable as usize] += rich_view.allowed.is_allowed(Action::Split) as u32;
                    random_decision(&step, &mut rng)
                }
                (Step::NeedInsurance { .. }, Step::NeedInsurance { .. }) => {
                    assert!(left >= 0.5 * bet);
                    insurance[1] += 1;
                    random_decision(&step, &mut rng)
                }
                (Step::NeedEvenMoney { .. }, Step::NeedEvenMoney { .. }) => random_decision(&step, &mut rng),
                other => panic!("{other:?}"),
            };
            let early = table.is_early_surrender_offer();
            match decision {
                Decision::Play(Action::Double | Action::Split) if !early => left -= bet,
                Decision::Insurance(true) => left -= 0.5 * bet,
                _ => {}
            }
            step = table.apply(decision, &mut ());
            rich_step = rich.apply(decision, &mut ());
        }
    }
    for counts in [doubles, splits, insurance] {
        assert!(counts.iter().all(|&n| n > 100), "{doubles:?} {splits:?} {insurance:?}");
    }
}

/// Aces that could be split again stand at once when the seat cannot fund it,
/// as they do when a rule forbids it. [FR-BET-007] [FR-ENGINE-007]
#[test]
fn fr_bet_007_split_aces_stand_when_a_resplit_is_unaffordable() {
    let order = [ACE, SIX, ACE, TEN, ACE, NINE, TEN, TEN, TEN];
    let play = |bankroll| {
        let rules = Rules { resplit_aces: true, ..Rules::default() };
        let mut table = Table::with_shoe(rules, Shoe::from_order(order.map(Card::new).to_vec()));
        let first = table.begin_round_with(&[Stake { bet: 5.0, bankroll }], &mut ());
        assert!(matches!(first, Step::NeedDecision { .. }));
        table.apply(Decision::Play(Action::Split), &mut ())
    };
    let Step::RoundComplete(result) = play(14.5) else { panic!("asked again") };
    assert_eq!(result.seats[0].hands.len(), 2);
    assert!(result.seats[0].hands.iter().all(|h| h.bet == 5.0));
    assert!(matches!(play(15.0), Step::NeedDecision { ref view, .. } if view.allowed.is_allowed(Action::Split)));
}

/// A seat that sits out gets no cards and no result, and the other seats play
/// the round they would play at a table without it. [FR-BET-006]
#[test]
fn fr_bet_006_seat_sitting_out_is_dealt_nothing() {
    let mut rng = TestRng::seed_from_u64(6);
    for _ in 0..5_000 {
        let rules = Rules { seats: 3, ..random_rules(&mut rng) };
        let mut table = Table::new(rules.clone());
        let mut small = Table::new(Rules { seats: 2, ..rules });
        let mut shuffle = rng.clone();
        table.shuffle_and_burn(&mut rng, &mut ());
        small.shuffle_and_burn(&mut shuffle, &mut ());

        let out = rng.gen_range(0..3);
        let mut stakes = [Stake::UNIT; 3];
        stakes[out] = Stake::SIT_OUT;
        let mut same_rng = rng.clone();
        let mut log = EventLog::default();
        let result = play(&mut table, &stakes, &mut rng, &mut log);
        let expected = play(&mut small, &[Stake::UNIT; 2], &mut same_rng, &mut EventLog::default());

        assert!(result.seats[out].hands.is_empty());
        assert_eq!((result.seats[out].bet, result.seats[out].total_net), (0.0, 0.0));
        assert_eq!(result.dealer_cards, expected.dealer_cards);
        let playing = (0..3).filter(|&s| s != out);
        for (s, e) in playing.zip(&expected.seats) {
            assert_eq!(format!("{:?}", result.seats[s]), format!("{e:?}"));
        }
        assert!(matches!(log.events[0], GameEvent::BetPlaced { seat, amount: 0.0 } if seat as usize == out));
        assert!(!log.events.iter().any(|e| {
            matches!(e, GameEvent::Deal { to: DealTarget::Seat(s) | DealTarget::SeatHand { seat: s, .. }, .. }
                if *s as usize == out)
        }));
    }
}
