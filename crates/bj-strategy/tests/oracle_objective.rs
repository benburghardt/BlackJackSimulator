//! `oracle_shoe` against exhaustive search, the owner's example program and
//! itself. [FR-STRAT-025]
//!
//! The random shoes are real one-deck shoes with most cards burned, so they are
//! small enough to search exhaustively and some of them run out mid-round.

use bj_core::rules::{DoubleOn, EnhcLose, HoleCardRule, Rules, SurrenderRule};
use bj_core::{Action, Card, Decision, Shoe, Stake, Step, Table};
use bj_strategy::{
    book_card, ChartStrategy, DealerMimic, InsuranceSetting, OracleContext, OracleHoleMode,
    OracleHoleStrategy, OracleObjective, OracleShoeStrategy, PerfectCounterStrategy, Privileges,
    SeatRng, Strategy, WithInsurance,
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

/// Same totals as the owner's example program. [FR-STRAT-025]
#[test]
fn shoe_objective_equals_the_example_program() {
    let mut shoes = 0;
    for line in include_str!("fixtures/oracle_shoes.txt").lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split('|').collect();
        let on = |i: usize| f[i] == "1";
        let rules = Rules {
            dealer_hits_soft_17: on(2),
            surrender: if on(3) { SurrenderRule::Late } else { SurrenderRule::None },
            double_after_split: on(4),
            max_split_hands: f[5].parse().unwrap(),
            insurance_offered: on(6),
            even_money_offered: on(6),
            ..Rules::default()
        };
        // Rank code 0 is an ace, so value v has code v - 1.
        let order = f[7].split(' ').map(|v| Card::new(v.parse::<u8>().unwrap() - 1)).collect();
        let mut shoe = Shoe::from_order(order).with_cut(f[1].parse().unwrap());
        shoe.burn(1);
        let mut table = Table::with_shoe(rules, shoe);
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
