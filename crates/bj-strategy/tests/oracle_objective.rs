//! `oracle_shoe` against exhaustive search, the owner's example program and
//! itself. [FR-STRAT-025]
//!
//! The random shoes are real one-deck shoes with most cards burned, so they are
//! small enough to search exhaustively and some of them run out mid-round.

use std::collections::HashMap;

use bj_core::rules::{DoubleOn, EnhcLose, HoleCardRule, Rules, SurrenderRule};
use bj_core::{Action, Card, Decision, Shoe, Stake, Step, Table};
use bj_strategy::{
    book_card, BetLimits, ChartStrategy, DealerMimic, InsuranceSetting, OracleContext, OracleHoleMode,
    OracleHoleStrategy, OracleObjective, OracleShoeStrategy, PerfectCounterStrategy, Privileges,
    RoundMoney, SeatRng, Strategy, WithInsurance,
};
use rand::{Rng, SeedableRng};

/// Answer a step the way the driver does: the hole card goes to every seat
/// allowed to see it, and an oracle gets the table to look ahead with.
fn answer(table: &Table, step: &Step, strategies: &mut [Box<dyn Strategy>], rngs: &mut [SeatRng]) -> Decision {
    let seat = match step {
        Step::NeedDecision { seat, .. }
        | Step::NeedInsurance { seat, .. }
        | Step::NeedEvenMoney { seat, .. } => *seat,
        Step::RoundComplete(_) => unreachable!("nobody is asked after the round"),
    };
    let privileges = strategies[seat].privileges();
    let hole = privileges.contains(Privileges::HOLE_CARD).then(|| table.dealer_hole_card()).flatten();
    if privileges.contains(Privileges::SHOE_ORDER) {
        let ctx = OracleContext {
            table: table.clone(),
            strategies: strategies.to_vec(),
            seat_rngs: rngs.to_vec(),
            my_seat: seat,
        };
        strategies[seat].set_oracle_context(ctx);
    }
    let (strategy, rng) = (&mut strategies[seat], &mut rngs[seat]);
    match step.clone() {
        Step::NeedDecision { mut view, .. } => {
            view.hole_card = hole;
            Decision::Play(strategy.decide(&view, rng))
        }
        Step::NeedInsurance { mut view, .. } => {
            view.hole_card = hole;
            Decision::Insurance(strategy.insurance(&view, rng))
        }
        Step::NeedEvenMoney { mut view, .. } => {
            view.hole_card = hole;
            Decision::EvenMoney(strategy.even_money(&view, rng))
        }
        Step::RoundComplete(_) => unreachable!(),
    }
}

/// Play the round in progress. Returns the net of `seat`.
fn finish_round(
    table: &mut Table,
    mut step: Step,
    strategies: &mut [Box<dyn Strategy>],
    rngs: &mut [SeatRng],
    seat: usize,
) -> f64 {
    loop {
        if let Step::RoundComplete(result) = step {
            return result.seats[seat].total_net;
        }
        let decision = answer(table, &step, strategies, rngs);
        step = table.apply(decision, &mut ());
    }
}

/// Every decision sequence of `seat`, with no memory, no pruning and no
/// assumption about insurance. `whole_shoe` searches on to the cut card.
fn brute_force(
    table: Table,
    step: Step,
    others: &mut [Box<dyn Strategy>],
    rngs: &mut [SeatRng],
    seat: usize,
    whole_shoe: Option<f64>,
) -> f64 {
    brute_force_insuring(table, step, others, rngs, seat, whole_shoe, None)
}

/// `brute_force` for a seat whose insurance answer is not its to choose, if
/// `insure` is given.
fn brute_force_insuring(
    mut table: Table,
    step: Step,
    others: &mut [Box<dyn Strategy>],
    rngs: &mut [SeatRng],
    seat: usize,
    whole_shoe: Option<f64>,
    insure: Option<bool>,
) -> f64 {
    let options: Vec<Decision> = match &step {
        Step::RoundComplete(result) => {
            let net = result.seats[seat].total_net;
            let Some(round_cost) = whole_shoe else { return net };
            if table.needs_shuffle() {
                return net - round_cost;
            }
            let next = table.begin_round(&mut ());
            let rest = brute_force_insuring(table, next, others, rngs, seat, whole_shoe, insure);
            return net - round_cost + rest;
        }
        Step::NeedDecision { seat: s, view, .. } if *s == seat => Action::ALL
            .into_iter()
            .filter(|&a| view.allowed.is_allowed(a))
            .map(Decision::Play)
            .collect(),
        Step::NeedInsurance { seat: s, .. } if *s == seat => {
            insure.map_or(vec![true, false], |i| vec![i]).into_iter().map(Decision::Insurance).collect()
        }
        Step::NeedEvenMoney { seat: s, .. } if *s == seat => {
            vec![Decision::EvenMoney(true), Decision::EvenMoney(false)]
        }
        _ => vec![answer(&table, &step, others, rngs)],
    };
    options
        .into_iter()
        .map(|d| {
            let mut t = table.clone();
            let next = t.apply(d, &mut ());
            brute_force_insuring(t, next, others, rngs, seat, whole_shoe, insure)
        })
        .fold(f64::NEG_INFINITY, f64::max)
}

fn pick<T: Copy>(rng: &mut SeatRng, options: &[T]) -> T {
    options[rng.gen_range(0..options.len())]
}

fn random_rules(rng: &mut SeatRng) -> Rules {
    let hole_card = pick(rng, &[HoleCardRule::UsPeek, HoleCardRule::UsPeek, HoleCardRule::Enhc]);
    let rules = Rules {
        decks: 1,
        dealer_hits_soft_17: rng.gen(),
        blackjack_payout: pick(rng, &[1.5, 1.2, 1.0]),
        penetration: rng.gen_range(0.80..0.92),
        burn_cards: rng.gen_range(33..42),
        seats: pick(rng, &[1, 1, 1, 2, 3]),
        hole_card,
        enhc_lose: if hole_card == HoleCardRule::Enhc {
            pick(rng, &[EnhcLose::All, EnhcLose::OriginalBetOnly])
        } else {
            EnhcLose::All
        },
        insurance_offered: rng.gen(),
        even_money_offered: rng.gen(),
        surrender: pick(
            rng,
            &[
                SurrenderRule::None,
                SurrenderRule::Late,
                SurrenderRule::EarlyAll,
                SurrenderRule::EarlyExceptAce,
            ],
        ),
        double_on: pick(rng, &[DoubleOn::AnyTwo, DoubleOn::NineToEleven, DoubleOn::TenEleven]),
        double_after_split: rng.gen(),
        max_split_hands: rng.gen_range(1..=4),
        resplit_aces: rng.gen(),
        hit_split_aces: rng.gen(),
        dealer_plays_if_all_resolved: rng.gen(),
    };
    rules.validate().unwrap();
    rules
}

fn neighbor(rng: &mut SeatRng, rules: &Rules) -> Box<dyn Strategy> {
    match rng.gen_range(0..4) {
        0 => Box::new(ChartStrategy::new(book_card(), rules.double_after_split)),
        1 => Box::new(DealerMimic::new(rules.dealer_hits_soft_17)),
        2 => Box::new(OracleHoleStrategy::new(rules, OracleHoleMode::Approx)),
        _ => Box::new(OracleHoleStrategy::new(rules, OracleHoleMode::Exact)),
    }
}

/// A shuffled table with `oracle` at one seat and predictable neighbors.
struct SmallShoe {
    table: Table,
    strategies: Vec<Box<dyn Strategy>>,
    rngs: Vec<SeatRng>,
    seat: usize,
}

fn small_shoe(
    seed: u64,
    oracle: impl Strategy + Clone + 'static,
    set_rules: impl Fn(&mut Rules),
) -> SmallShoe {
    let mut rng = SeatRng::seed_from_u64(seed);
    let mut rules = random_rules(&mut rng);
    set_rules(&mut rules);
    let seats = rules.seats as usize;
    let seat = rng.gen_range(0..seats);
    let strategies = (0..seats)
        .map(|s| -> Box<dyn Strategy> {
            if s == seat { Box::new(oracle.clone()) } else { neighbor(&mut rng, &rules) }
        })
        .collect();
    let mut table = Table::new(rules);
    table.shuffle_and_burn(&mut rng, &mut ());
    SmallShoe { table, strategies, rngs: vec![SeatRng::seed_from_u64(0); seats], seat }
}

/// `round` wins the most each round can give, whoever sits beside it. Fails
/// for an `oracle_hole` neighbor if the look-ahead hides the hole card.
/// [FR-STRAT-025] [FR-STRAT-016]
#[test]
fn round_objective_equals_brute_force_on_random_small_shoes() {
    let mut with_neighbors = 0;
    for seed in 0..1_500 {
        let mut s = small_shoe(seed, OracleShoeStrategy::new(), |_| {});
        with_neighbors += (s.strategies.len() > 1) as u32;
        while !s.table.needs_shuffle() {
            let step = s.table.begin_round(&mut ());
            let best =
                brute_force(s.table.clone(), step.clone(), &mut s.strategies, &mut s.rngs, s.seat, None);
            let net = finish_round(&mut s.table, step, &mut s.strategies, &mut s.rngs, s.seat);
            assert!((net - best).abs() < 1e-9, "seed {seed}: played {net}, best {best}");
        }
    }
    assert!(with_neighbors > 400, "{with_neighbors}");
}

fn shoe_oracle(round_cost: f64) -> OracleShoeStrategy {
    OracleShoeStrategy::with_objective(OracleObjective::Shoe { round_cost })
}

/// Play to the cut card. Returns the total net of `seat`, the rounds played and
/// whether the shoe ran out during one.
fn play_shoe(
    table: &mut Table,
    strategies: &mut [Box<dyn Strategy>],
    rngs: &mut [SeatRng],
    seat: usize,
) -> (f64, u32, bool) {
    let (mut net, mut rounds) = (0.0, 0);
    let cards = table.shoe().clone();
    while !table.needs_shuffle() {
        let step = table.begin_round(&mut ());
        net += finish_round(table, step, strategies, rngs, seat);
        rounds += 1;
    }
    (net, rounds, !table.shoe().is_same_shoe(&cards))
}

/// What the oracle wins by playing equals the best of every way to play the
/// shoe: under any rules, with up to two neighbors, with and without a round
/// cost, and when the shoe runs out mid-round. [FR-STRAT-025]
#[test]
fn shoe_objective_equals_brute_force_on_random_small_shoes() {
    let (mut shoes, mut multi_round, mut refilled, mut with_neighbors) = (0, 0, 0, 0);
    for seed in 0..1_100 {
        let round_cost = [0.0, 0.0, 0.4][seed as usize % 3];
        let mut s = small_shoe(seed, shoe_oracle(round_cost), |_| {});
        if s.table.needs_shuffle() {
            continue;
        }
        let mut t = s.table.clone();
        let step = t.begin_round(&mut ());
        let best = brute_force(t, step, &mut s.strategies, &mut s.rngs, s.seat, Some(round_cost));
        let (net, rounds, ran_out) =
            play_shoe(&mut s.table, &mut s.strategies, &mut s.rngs, s.seat);
        let value = net - round_cost * rounds as f64;
        assert!((value - best).abs() < 1e-9, "seed {seed}: played {value}, best {best}");
        shoes += 1;
        multi_round += (rounds > 1) as u32;
        refilled += ran_out as u32;
        with_neighbors += (s.strategies.len() > 1) as u32;
    }
    println!("{shoes} shoes: {multi_round} multi-round, {refilled} ran out, {with_neighbors} with neighbors");
    assert!(shoes >= 1_000 && multi_round > 500 && refilled > 50 && with_neighbors > 400);
}

/// A six-column fixture shoe (`cut` to `insurance`) and its cards, one burned.
fn fixture_table(rules: &[&str], cards: &str) -> Table {
    let on = |i: usize| rules[i] == "1";
    let table_rules = Rules {
        dealer_hits_soft_17: on(1),
        surrender: if on(2) { SurrenderRule::Late } else { SurrenderRule::None },
        double_after_split: on(3),
        max_split_hands: rules[4].parse().unwrap(),
        insurance_offered: on(5),
        even_money_offered: on(5),
        ..Rules::default()
    };
    // Rank code 0 is an ace, so value v has code v - 1.
    let order = cards.split(' ').map(|v| Card::new(v.parse::<u8>().unwrap() - 1)).collect();
    let mut shoe = Shoe::from_order(order).with_cut(rules[0].parse().unwrap());
    shoe.burn(1);
    Table::with_shoe(table_rules, shoe)
}

/// Same totals as the owner's example program. [FR-STRAT-025]
#[test]
fn shoe_objective_equals_the_example_program() {
    let mut shoes = 0;
    for line in include_str!("fixtures/oracle_shoes.txt").lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split('|').collect();
        let mut table = fixture_table(&f[1..7], f[7]);
        let mut oracle: Vec<Box<dyn Strategy>> = vec![Box::new(shoe_oracle(0.0))];
        let (net, _, _) = play_shoe(&mut table, &mut oracle, &mut [SeatRng::seed_from_u64(0)], 0);
        assert_eq!(net, f[0].parse::<f64>().unwrap(), "shoe {shoes}");
        shoes += 1;
    }
    assert_eq!(shoes, 26);
}

/// Heads-up, planning the shoe never wins less than winning each round.
/// [FR-STRAT-025]
#[test]
fn shoe_objective_never_wins_less_than_round() {
    let mut better = 0;
    for seed in 0..40 {
        let mut rng = SeatRng::seed_from_u64(seed);
        let rules = Rules { surrender: SurrenderRule::Late, ..Rules::default() };
        let mut table = Table::new(rules);
        table.shuffle_and_burn(&mut rng, &mut ());
        let total = |oracle: OracleShoeStrategy| {
            play_shoe(&mut table.clone(), &mut [Box::new(oracle)], &mut [rng.clone()], 0).0
        };
        let (shoe, round) = (total(shoe_oracle(0.0)), total(OracleShoeStrategy::new()));
        assert!(shoe >= round, "seed {seed}: shoe {shoe}, round {round}");
        better += (shoe > round) as u32;
    }
    assert!(better > 30, "{better}");
}

/// The plan does not depend on having made the earlier decisions: put down
/// anywhere in a shoe, after any play, it is solved again and still optimal.
/// [FR-STRAT-025]
#[test]
fn plan_is_solved_again_when_play_is_elsewhere() {
    for seed in 0..300 {
        let mut s = small_shoe(seed, shoe_oracle(0.0), |_| {});
        let mut other = small_shoe(seed + 10_000, shoe_oracle(0.0), |_| {});
        // Keep the oracle, now holding a plan for another shoe.
        play_shoe(&mut other.table, &mut other.strategies, &mut other.rngs, other.seat);
        s.strategies[s.seat] = other.strategies[other.seat].clone();
        if s.table.needs_shuffle() {
            continue;
        }
        // Someone else plays the seat's first round.
        let step = s.table.begin_round(&mut ());
        let oracle = std::mem::replace(&mut s.strategies[s.seat], Box::new(DealerMimic::new(false)));
        finish_round(&mut s.table, step, &mut s.strategies, &mut s.rngs, s.seat);
        s.strategies[s.seat] = oracle;
        if s.table.needs_shuffle() {
            continue;
        }
        let mut t = s.table.clone();
        let step = t.begin_round(&mut ());
        let best = brute_force(t, step, &mut s.strategies, &mut s.rngs, s.seat, Some(0.0));
        let (net, _, _) = play_shoe(&mut s.table, &mut s.strategies, &mut s.rngs, s.seat);
        assert!((net - best).abs() < 1e-9, "seed {seed}: played {net}, best {best}");
    }
}

/// Early surrender is weighed against the insurance the seat will really
/// take, not the insurance the oracle would like. [FR-STRAT-025] [FR-STRAT-017]
#[test]
fn look_ahead_uses_the_seats_own_insurance_answer() {
    let early_surrender = |rules: &mut Rules| {
        rules.hole_card = HoleCardRule::UsPeek;
        rules.enhc_lose = EnhcLose::All;
        rules.surrender = SurrenderRule::EarlyAll;
        rules.insurance_offered = true;
        rules.even_money_offered = false;
    };
    for (objective, whole_shoe) in
        [(OracleObjective::Round, None), (OracleObjective::Shoe { round_cost: 0.0 }, Some(0.0))]
    {
        for take in [false, true] {
            for seed in 0..500 {
                let setting = if take { InsuranceSetting::Always } else { InsuranceSetting::Never };
                let oracle = Box::new(OracleShoeStrategy::with_objective(objective));
                let seat = WithInsurance::new(oracle, setting);
                let mut s = small_shoe(seed, seat, early_surrender);
                if s.table.needs_shuffle() {
                    continue;
                }
                let mut t = s.table.clone();
                let step = t.begin_round(&mut ());
                let best = brute_force_insuring(
                    t, step.clone(), &mut s.strategies, &mut s.rngs, s.seat, whole_shoe, Some(take),
                );
                let net = if whole_shoe.is_some() {
                    play_shoe(&mut s.table, &mut s.strategies, &mut s.rngs, s.seat).0
                } else {
                    s.table.begin_round(&mut ());
                    finish_round(&mut s.table, step, &mut s.strategies, &mut s.rngs, s.seat)
                };
                let case = format!("{objective:?}, insured {take}, seed {seed}");
                assert!((net - best).abs() < 1e-9, "{case}: played {net}, best {best}");
            }
        }
    }
}

/// A perfect counter beside the oracle plays by the cards the oracle's choices
/// reveal, so the plan holds only if the look-ahead shows it the same
/// composition as play does. [FR-STRAT-025] [FR-STRAT-026]
#[test]
fn shoe_objective_equals_brute_force_beside_a_perfect_counter() {
    let mut multi_round = 0;
    for seed in 0..400 {
        let mut s = small_shoe(seed, shoe_oracle(0.0), |rules| rules.seats = 2);
        if s.table.needs_shuffle() {
            continue;
        }
        s.strategies[1 - s.seat] = Box::new(PerfectCounterStrategy::new(s.table.rules()));
        let mut t = s.table.clone();
        let step = t.begin_round(&mut ());
        let best = brute_force(t, step, &mut s.strategies, &mut s.rngs, s.seat, Some(0.0));
        let (net, rounds, _) = play_shoe(&mut s.table, &mut s.strategies, &mut s.rngs, s.seat);
        assert!((net - best).abs() < 1e-9, "seed {seed}: played {net}, best {best}");
        multi_round += (rounds > 1) as u32;
    }
    assert!(multi_round > 100, "{multi_round}");
}

/// With bets and money that differ by seat, `round` still wins the most the
/// round can give: the look-ahead table carries both, so it never counts on a
/// double or split the seat cannot fund. [FR-BET-007] [FR-STRAT-016]
#[test]
fn round_objective_equals_brute_force_with_limited_funds() {
    let mut poorer = 0;
    for seed in 0..1_500 {
        let mut s = small_shoe(seed, OracleShoeStrategy::new(), |_| {});
        let mut rng = SeatRng::seed_from_u64(seed);
        while !s.table.needs_shuffle() {
            let stakes: Vec<Stake> = (0..s.strategies.len())
                .map(|_| {
                    let bet = rng.gen_range(1..=12) as f64;
                    Stake { bet, bankroll: bet + 0.5 * rng.gen_range(0..=(4.0 * bet) as u32) as f64 }
                })
                .collect();
            let rich: Vec<Stake> =
                stakes.iter().map(|s| Stake { bankroll: f64::INFINITY, ..*s }).collect();
            let mut t = s.table.clone();
            let step = t.begin_round_with(&rich, &mut ());
            let unlimited = brute_force(t, step, &mut s.strategies, &mut s.rngs, s.seat, None);

            let step = s.table.begin_round_with(&stakes, &mut ());
            let best =
                brute_force(s.table.clone(), step.clone(), &mut s.strategies, &mut s.rngs, s.seat, None);
            let net = finish_round(&mut s.table, step, &mut s.strategies, &mut s.rngs, s.seat);
            assert!((net - best).abs() < 1e-9, "seed {seed}: played {net}, best {best}");
            poorer += (s.strategies.len() == 1 && best < unlimited - 1e-9) as u32;
        }
    }
    assert!(poorer > 100, "money limited only {poorer} rounds");
}

/// A plan counts every round's bet as equal, so changing the bet from round to
/// round neither changes the play nor spoils the plan. [FR-BET-008] [FR-BET-011]
#[test]
fn shoe_objective_is_planned_per_unit_bet() {
    let mut multi_round = 0;
    for seed in 0..600 {
        let round_cost = [0.0, 0.4][seed as usize % 2];
        let mut s = small_shoe(seed, shoe_oracle(round_cost), |_| {});
        if s.table.needs_shuffle() {
            continue;
        }
        let mut t = s.table.clone();
        let step = t.begin_round(&mut ());
        let best = brute_force(t, step, &mut s.strategies, &mut s.rngs, s.seat, Some(round_cost));

        let mut rng = SeatRng::seed_from_u64(seed);
        let (mut value, mut rounds) = (0.0, 0);
        while !s.table.needs_shuffle() {
            let stakes: Vec<Stake> = (0..s.strategies.len())
                .map(|_| Stake { bet: rng.gen_range(1..=12) as f64, bankroll: f64::INFINITY })
                .collect();
            let step = s.table.begin_round_with(&stakes, &mut ());
            let net = finish_round(&mut s.table, step, &mut s.strategies, &mut s.rngs, s.seat);
            value += net / stakes[s.seat].bet - round_cost;
            rounds += 1;
        }
        assert!((value - best).abs() < 1e-9, "seed {seed}: played {value}, best {best}");
        multi_round += (rounds > 1) as u32;
    }
    assert!(multi_round > 250, "{multi_round}");
}

/// A shoe that ran out and was refilled ends with its round, and the next one
/// is planned to its own cut card again, by an oracle still holding the old
/// plan. [FR-STRAT-025] [FR-ENGINE-009]
#[test]
fn shoe_objective_equals_brute_force_on_the_shoe_after_a_refill() {
    let (mut refills, mut multi_round) = (0, 0);
    for seed in 0..1_100 {
        let mut s = small_shoe(seed, shoe_oracle(0.0), |_| {});
        if s.table.needs_shuffle() {
            continue;
        }
        let (_, _, ran_out) = play_shoe(&mut s.table, &mut s.strategies, &mut s.rngs, s.seat);
        if !ran_out {
            continue;
        }
        refills += 1;
        s.table.shuffle_and_burn(&mut SeatRng::seed_from_u64(seed), &mut ());
        assert!(!s.table.needs_shuffle(), "seed {seed}: the cut card is back in its place");
        let mut t = s.table.clone();
        let step = t.begin_round(&mut ());
        let best = brute_force(t, step, &mut s.strategies, &mut s.rngs, s.seat, Some(0.0));
        let (net, rounds, _) = play_shoe(&mut s.table, &mut s.strategies, &mut s.rngs, s.seat);
        assert!((net - best).abs() < 1e-9, "seed {seed}: played {net}, best {best}");
        multi_round += (rounds > 1) as u32;
    }
    println!("{refills} refills, {multi_round} followed by more than one round");
    assert!(refills > 50 && multi_round > 20, "{refills} {multi_round}");
}

/// Split aces that may be split again but not hit, in shoes with many aces.
/// [FR-STRAT-025] [FR-STRAT-016] [FR-ENGINE-007]
#[test]
fn oracles_equal_brute_force_when_split_aces_can_only_be_split_again() {
    let rules = Rules { resplit_aces: true, surrender: SurrenderRule::Late, ..Rules::default() };
    let mut resplits = 0;
    for seed in 0..300 {
        let mut rng = SeatRng::seed_from_u64(seed);
        let mut order: Vec<Card> =
            (0..60).map(|_| Card::new(if rng.gen_bool(0.4) { 0 } else { rng.gen_range(1..13) })).collect();
        (order[0], order[2]) = (Card::new(0), Card::new(0));
        let shoe = Shoe::from_order(order).with_cut(9);
        for (oracle, whole_shoe) in [(OracleShoeStrategy::new(), None), (shoe_oracle(0.0), Some(0.0))] {
            let mut table = Table::with_shoe(rules.clone(), shoe.clone());
            let mut oracle: Vec<Box<dyn Strategy>> = vec![Box::new(oracle)];
            let mut rngs = [SeatRng::seed_from_u64(0)];
            let mut t = table.clone();
            let step = t.begin_round(&mut ());
            let best = brute_force(t, step, &mut oracle, &mut rngs, 0, whole_shoe);
            let step = table.begin_round(&mut ());
            let mut net = finish_round(&mut table, step, &mut oracle, &mut rngs, 0);
            resplits += (table.seat_hands(0).len() > 2) as u32;
            if whole_shoe.is_some() {
                net += play_shoe(&mut table, &mut oracle, &mut rngs, 0).0;
            }
            assert!((net - best).abs() < 1e-9, "seed {seed}, {whole_shoe:?}: played {net}, best {best}");
        }
    }
    assert!(resplits > 30, "{resplits}");
}

/// How the seat at `seat` bets, for how long and from what.
#[derive(Clone, Copy, Debug)]
struct Game {
    seat: usize,
    limits: BetLimits,
    /// A flat bettor's units; `None` if the oracle chooses.
    flat: Option<u32>,
    bankroll: f64,
    rounds_left: u64,
    round_cost: f64,
    insure: Option<bool>,
}

impl Game {
    fn oracle(&self) -> OracleShoeStrategy {
        let oracle = shoe_oracle(self.round_cost);
        if self.flat.is_some() { oracle } else { oracle.choosing_bets() }
    }

    fn money(&self) -> RoundMoney {
        RoundMoney {
            limits: self.limits,
            bankroll: self.bankroll,
            bettor_units: self.flat.unwrap_or(self.limits.min),
            rounds_left: self.rounds_left,
        }
    }

    fn stakes(&self, seats: usize, bet: u32) -> Vec<Stake> {
        let mut stakes = vec![Stake::UNIT; seats];
        stakes[self.seat] = Stake { bet: bet as f64, bankroll: self.bankroll };
        stakes
    }

    fn is_over(&self, table: &Table) -> bool {
        table.needs_shuffle() || self.rounds_left == 0 || self.bankroll < self.limits.min as f64
    }

    /// The game after a round. Money is kept in tenths, as in a run.
    fn after(&self, net: f64) -> Self {
        let bankroll = ((self.bankroll + net) * 10.0).round() / 10.0;
        Game { bankroll, rounds_left: self.rounds_left - 1, ..*self }
    }

    /// The highest total net of every bet and every decision, to the cut card,
    /// the end of the session or ruin.
    fn brute_force(&self, table: &Table, strategies: &mut [Box<dyn Strategy>], rngs: &mut [SeatRng]) -> f64 {
        if self.is_over(table) {
            return 0.0;
        }
        let most = self.limits.max.min(self.bankroll as u32);
        let bets = self.flat.map_or(self.limits.min..=most, |f| f.min(most)..=f.min(most));
        bets.map(|bet| {
            let mut t = table.clone();
            let step = t.begin_round_with(&self.stakes(strategies.len(), bet), &mut ());
            self.brute_force_round(t, step, strategies, rngs)
        })
        .fold(f64::NEG_INFINITY, f64::max)
    }

    fn brute_force_round(
        &self,
        table: Table,
        step: Step,
        strategies: &mut [Box<dyn Strategy>],
        rngs: &mut [SeatRng],
    ) -> f64 {
        let options: Vec<Decision> = match &step {
            Step::RoundComplete(result) => {
                let net = result.seats[self.seat].total_net;
                return net - self.round_cost + self.after(net).brute_force(&table, strategies, rngs);
            }
            Step::NeedDecision { seat, view, .. } if *seat == self.seat => {
                Action::ALL.into_iter().filter(|&a| view.allowed.is_allowed(a)).map(Decision::Play).collect()
            }
            Step::NeedInsurance { seat, .. } if *seat == self.seat => {
                self.insure.map_or(vec![true, false], |i| vec![i]).into_iter().map(Decision::Insurance).collect()
            }
            Step::NeedEvenMoney { seat, .. } if *seat == self.seat => {
                vec![Decision::EvenMoney(true), Decision::EvenMoney(false)]
            }
            _ => vec![answer(&table, &step, strategies, rngs)],
        };
        options
            .into_iter()
            .map(|d| {
                let mut t = table.clone();
                let next = t.apply(d, &mut ());
                self.brute_force_round(t, next, strategies, rngs)
            })
            .fold(f64::NEG_INFINITY, f64::max)
    }

    /// `brute_force` for a seat alone, as the money it ends with. It remembers
    /// what each amount leads to, which whole shoes need.
    fn best_end(&self, table: &Table, known: &mut HashMap<(usize, u64, i64), f64>) -> f64 {
        if self.is_over(table) {
            return self.bankroll;
        }
        let key = (table.shoe().cards_dealt(), self.rounds_left, (self.bankroll * 10.0).round() as i64);
        if let Some(&best) = known.get(&key) {
            return best;
        }
        let most = self.limits.max.min(self.bankroll as u32);
        let bets = self.flat.map_or(self.limits.min..=most, |f| f.min(most)..=f.min(most));
        // Rounds that end alike, by position and net in tenths.
        let mut ends = HashMap::new();
        for bet in bets {
            let mut t = table.clone();
            let step = t.begin_round_with(&self.stakes(1, bet), &mut ());
            let mut open = vec![(t, step)];
            while let Some((t, step)) = open.pop() {
                let options: Vec<Decision> = match &step {
                    Step::RoundComplete(result) => {
                        let net = result.seats[0].total_net;
                        let end = (!t.needs_shuffle()).then(|| t.shoe().cards_dealt());
                        ends.entry((end, (net * 10.0).round() as i64)).or_insert((t, net));
                        continue;
                    }
                    Step::NeedDecision { view, .. } => {
                        Action::ALL.into_iter().filter(|&a| view.allowed.is_allowed(a)).map(Decision::Play).collect()
                    }
                    Step::NeedInsurance { .. } => {
                        self.insure.map_or(vec![true, false], |i| vec![i]).into_iter().map(Decision::Insurance).collect()
                    }
                    Step::NeedEvenMoney { .. } => vec![Decision::EvenMoney(true), Decision::EvenMoney(false)],
                };
                for d in options {
                    let mut t = t.clone();
                    let next = t.apply(d, &mut ());
                    open.push((t, next));
                }
            }
        }
        let best = ends.values().map(|(t, net)| self.after(*net).best_end(t, known)).fold(f64::NEG_INFINITY, f64::max);
        known.insert(key, best);
        best
    }

    /// Let the oracle play as a driver does. Returns its total net, less the
    /// round costs, and the game where it stopped.
    fn play(mut self, table: &mut Table, strategies: &mut [Box<dyn Strategy>], rngs: &mut [SeatRng]) -> (f64, Self) {
        let mut total = 0.0;
        while !self.is_over(table) {
            let ctx = OracleContext {
                table: table.clone(),
                strategies: strategies.to_vec(),
                seat_rngs: rngs.to_vec(),
                my_seat: self.seat,
            };
            let chosen = strategies[self.seat].plan_round(ctx, &self.money());
            assert_eq!(chosen.is_none(), self.flat.is_some());
            let wanted = chosen.or(self.flat).unwrap();
            let bet = wanted.min(self.bankroll as u32);
            assert!((self.limits.min..=self.limits.max).contains(&bet));
            assert!(chosen.is_none() || bet == wanted, "it chose a bet it cannot cover");
            let step = table.begin_round_with(&self.stakes(strategies.len(), bet), &mut ());
            // On a small shoe, a copy plays every other round and has to plan it anew.
            let net = if self.rounds_left.is_multiple_of(2) || table.shoe().num_decks() != 1 {
                finish_round(table, step, strategies, rngs, self.seat)
            } else {
                finish_round(table, step, &mut strategies.to_vec(), rngs, self.seat)
            };
            total += net - self.round_cost;
            self = self.after(net);
        }
        (total, self)
    }
}

/// A random game around `small_shoe`, for a seat whose money can run out.
fn small_bankroll_game(seed: u64) -> (SmallShoe, Game) {
    let mut rng = SeatRng::seed_from_u64(seed ^ 0xBE7);
    let min = rng.gen_range(1..=3);
    let limits = BetLimits { min, max: min + rng.gen_range(0..=3) };
    let game = Game {
        seat: 0,
        limits,
        flat: rng.gen::<bool>().then(|| rng.gen_range(limits.min..=limits.max)),
        bankroll: min as f64 + rng.gen_range(0..=(8 * limits.max) as i64 * 5) as f64 / 10.0,
        rounds_left: pick(&mut rng, &[1, 2, 3, 500, 500]),
        round_cost: 0.0,
        insure: pick(&mut rng, &[None, None, Some(true), Some(false)]),
    };
    let set_rules = |rules: &mut Rules| rules.seats = 1;
    let s = match game.insure {
        None => small_shoe(seed, game.oracle(), set_rules),
        Some(take) => {
            let setting = if take { InsuranceSetting::Always } else { InsuranceSetting::Never };
            small_shoe(seed, WithInsurance::new(Box::new(game.oracle()), setting), set_rules)
        }
    };
    (s, game)
}

/// Choosing its bets with unlimited funds, the oracle wins the most any bets and
/// plays can, neighbors and round costs included. [FR-BET-011]
#[test]
fn chosen_bets_equal_brute_force_on_random_small_shoes() {
    let (mut shoes, mut multi_round, mut with_neighbors) = (0, 0, 0);
    for seed in 0..1_100 {
        let mut rng = SeatRng::seed_from_u64(seed ^ 0xBE7);
        let min = rng.gen_range(1..=3);
        let mut game = Game {
            seat: 0,
            limits: BetLimits { min, max: min + rng.gen_range(0..=2) },
            flat: None,
            bankroll: f64::INFINITY,
            rounds_left: u64::MAX,
            round_cost: [0.0, 0.0, 0.7][seed as usize % 3],
            insure: None,
        };
        let mut s = small_shoe(seed, game.oracle(), |_| {});
        if s.table.needs_shuffle() {
            continue;
        }
        game.seat = s.seat;
        let best = game.brute_force(&s.table, &mut s.strategies, &mut s.rngs);
        let (total, end) = game.play(&mut s.table, &mut s.strategies, &mut s.rngs);
        assert!((total - best).abs() < 1e-9, "seed {seed}: won {total}, best {best}");
        shoes += 1;
        multi_round += (u64::MAX - end.rounds_left > 1) as u32;
        with_neighbors += (s.strategies.len() > 1) as u32;
    }
    println!("{shoes} shoes: {multi_round} multi-round, {with_neighbors} with neighbors");
    assert!(shoes >= 1_000 && multi_round > 500 && with_neighbors > 400);
}

/// With a bankroll, alone, the oracle ends with the most money any bets and
/// plays can leave it: with its own bets or a flat bettor's, through ruin, short
/// sessions, and doubles, splits and insurance it cannot fund.
/// [FR-BET-011] [FR-BET-006] [FR-BET-007]
#[test]
fn bankroll_plan_equals_brute_force_on_random_small_shoes() {
    let (mut shoes, mut chosen, mut limited, mut ruined, mut cut_short) = (0, 0, 0, 0, 0);
    for seed in 0..1_300 {
        let (mut s, game) = small_bankroll_game(seed);
        if s.table.needs_shuffle() {
            continue;
        }
        let best = game.brute_force(&s.table, &mut s.strategies, &mut s.rngs);
        let rich = Game { bankroll: f64::INFINITY, ..game };
        limited += (rich.brute_force(&s.table, &mut s.strategies, &mut s.rngs) > best + 1e-9) as u32;
        let (total, end) = game.play(&mut s.table, &mut s.strategies, &mut s.rngs);
        assert!((total - best).abs() < 1e-9, "seed {seed}, {game:?}: won {total}, best {best}");
        shoes += 1;
        chosen += game.flat.is_none() as u32;
        ruined += (end.bankroll < game.limits.min as f64) as u32;
        cut_short += (end.rounds_left == 0 && !s.table.needs_shuffle()) as u32;
    }
    println!("{shoes} shoes: {chosen} chose bets, {limited} short of money, {ruined} ruined, {cut_short} cut short");
    assert!(shoes >= 1_000 && chosen > 500 && limited > 150 && ruined > 40 && cut_short > 150);
}

/// With 1 unit, the best this game can end with is half a unit, by losing an
/// insurance bet: declining it leaves a full unit, which must be bet and lost.
/// [FR-BET-011]
#[test]
fn oracle_insures_to_lose_when_that_ends_better() {
    let cards = "2 9 4 5 10 9 5 1 8 6 10 10 10 7 1 9 10 2 4 10 10 1 9 6 7 6 7 10 3 10 3 10 10 8 10 4 2 10 10 1 5 10 8 7 2 8 5 10 4 3 2 3";
    let order = cards.split(' ').map(|v| Card::new(v.parse::<u8>().unwrap() - 1)).collect();
    let mut shoe = Shoe::from_order(order).with_cut(34);
    shoe.burn(1);
    let rules = Rules {
        decks: 1,
        dealer_hits_soft_17: true,
        blackjack_payout: 1.2,
        even_money_offered: true,
        double_after_split: false,
        max_split_hands: 3,
        ..Rules::default()
    };
    let mut table = Table::with_shoe(rules, shoe);
    let limits = BetLimits { min: 1, max: 7 };
    let game =
        Game { seat: 0, limits, flat: None, bankroll: 1.0, rounds_left: 5, round_cost: 0.0, insure: None };
    let mut oracle: Vec<Box<dyn Strategy>> = vec![Box::new(game.oracle())];
    let (net, _) = game.play(&mut table, &mut oracle, &mut [SeatRng::seed_from_u64(0)]);
    assert_eq!(net, -0.5);
}

/// The same check on longer shoes, for seats a round or two from ruin, where
/// losing an insurance bet or giving up even money can end best.
/// [FR-BET-011] [FR-BET-007]
#[test]
fn low_bankroll_plan_equals_brute_force() {
    let (mut games, mut ruined, mut wrong) = (0, 0, Vec::new());
    for seed in 0..LOW_BANKROLL_SHOES {
        let mut rng = SeatRng::seed_from_u64(seed ^ 0x10BE7);
        let rules = Rules {
            decks: 1,
            seats: 1,
            burn_cards: 24,
            insurance_offered: true,
            penetration: rng.gen_range(0.5..0.9),
            ..random_rules(&mut rng)
        };
        let mut table = Table::new(rules);
        // Three shoes in four offer insurance in the first round.
        loop {
            table.shuffle_and_burn(&mut rng, &mut ());
            if seed % 4 == 0 || table.shoe().peek_at(1).unwrap().value() == 1 {
                break;
            }
        }
        let min = rng.gen_range(1..=3);
        let limits = BetLimits { min, max: min + rng.gen_range(0..=6) };
        let flat = rng.gen::<bool>().then(|| rng.gen_range(limits.min..=limits.max));
        let insure = pick(&mut rng, &[None, None, None, None, None, None, Some(true), Some(false)]);
        let rounds_left = pick(&mut rng, &[2, 3, 5, 500]);
        let mut known = HashMap::new();
        for halves in 0..6 {
            let bankroll = min as f64 + 0.5 * halves as f64;
            let game = Game { seat: 0, limits, flat, bankroll, rounds_left, round_cost: 0.0, insure };
            let best = game.best_end(&table, &mut known);
            let mut oracle: Vec<Box<dyn Strategy>> = vec![Box::new(game.oracle())];
            if let Some(take) = insure {
                let setting = if take { InsuranceSetting::Always } else { InsuranceSetting::Never };
                oracle = vec![Box::new(WithInsurance::new(oracle.remove(0), setting))];
            }
            let (_, end) = game.play(&mut table.clone(), &mut oracle, &mut [rng.clone()]);
            if (end.bankroll - best).abs() > 1e-9 {
                wrong.push(format!("seed {seed}, {game:?}: ended with {}, best {best}", end.bankroll));
            }
            games += 1;
            ruined += (end.bankroll < min as f64) as u32;
        }
    }
    println!("{games} games, {ruined} ruined");
    assert!(wrong.is_empty(), "{} wrong of {games}:\n{}", wrong.len(), wrong.join("\n"));
    assert!(ruined > games / 20);
}

/// Enough for six games that end worse if the oracle always gives the winning
/// answer to insurance and even money.
const LOW_BANKROLL_SHOES: u64 = 5_000;

/// Same totals as the owner's example program choosing its own bets, by its own
/// limits, with unlimited funds and with bankrolls down to one bet. [FR-BET-011]
#[test]
fn chosen_bets_equal_the_example_program() {
    let (mut shoes, mut with_bankroll) = (0, 0);
    for line in include_str!("fixtures/oracle_bets.txt").lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split('|').collect();
        let mut table = fixture_table(&f[1..7], f[10]);
        let game = Game {
            seat: 0,
            limits: BetLimits { min: f[7].parse().unwrap(), max: f[8].parse().unwrap() },
            flat: None,
            bankroll: f[9].parse().unwrap_or(f64::INFINITY),
            rounds_left: 500,
            round_cost: 0.0,
            insure: None,
        };
        let mut oracle: Vec<Box<dyn Strategy>> = vec![Box::new(game.oracle())];
        let (net, _) = game.play(&mut table, &mut oracle, &mut [SeatRng::seed_from_u64(0)]);
        assert_eq!(net, f[0].parse::<f64>().unwrap(), "shoe {shoes}, {game:?}");
        shoes += 1;
        with_bankroll += game.bankroll.is_finite() as u32;
    }
    assert_eq!((shoes, with_bankroll), (37, 32));
}

/// Why the plan keeps every amount of money apart: a richer seat can end with
/// less than a poorer one. If this ever fails, keeping only the most money at
/// each position would do. [FR-BET-011]
#[test]
fn more_money_is_not_always_better() {
    let (mut chosen, mut flat) = (0, 0);
    for seed in 0..1_000 {
        let (mut s, game) = small_bankroll_game(seed);
        let mut end = |bankroll| {
            let game = Game { bankroll, ..game };
            bankroll + game.brute_force(&s.table, &mut s.strategies, &mut s.rngs)
        };
        let poorer = game.limits.min as f64 - 0.5;
        let ends: Vec<f64> = (0..8).map(|i| end(poorer + 0.5 * i as f64)).collect();
        if ends.windows(2).any(|w| w[1] < w[0] - 1e-9) {
            *(if game.flat.is_some() { &mut flat } else { &mut chosen }) += 1;
        }
    }
    println!("a richer seat ends poorer: {chosen} with chosen bets, {flat} with flat bets");
    assert!(chosen > 0 && flat > 0);
}

/// On six-deck shoes, from any bankroll and for any session, choosing bets never
/// wins less than betting flat. [FR-BET-011]
#[test]
fn chosen_bets_never_win_less_than_flat_bets() {
    let mut better = 0;
    for seed in 0..5 {
        let mut rng = SeatRng::seed_from_u64(seed);
        let mut table = Table::new(Rules { surrender: SurrenderRule::Late, ..Rules::default() });
        table.shuffle_and_burn(&mut rng, &mut ());
        for (bankroll, rounds_left) in
            [(f64::INFINITY, u64::MAX), (200.0, 500), (12.0, 500), (3.0, 500), (30.0, 20)]
        {
            let total = |flat| {
                let limits = BetLimits::default();
                let game =
                    Game { seat: 0, limits, flat, bankroll, rounds_left, round_cost: 0.0, insure: None };
                game.play(&mut table.clone(), &mut [Box::new(game.oracle())], &mut [rng.clone()]).0
            };
            let own = total(None);
            for units in [1, 5, 12] {
                let flat = total(Some(units));
                assert!(own >= flat - 1e-9, "seed {seed}, {bankroll}: own {own}, flat {units} {flat}");
                better += (own > flat + 1e-9) as u32;
            }
        }
    }
    assert!(better > 60, "{better}");
}
