//! `oracle_shoe` against exhaustive search, the owner's example program and
//! itself. [FR-STRAT-025]
//!
//! The random shoes are real one-deck shoes with most cards burned, so they are
//! small enough to search exhaustively and some of them run out mid-round.

use bj_core::rules::{DoubleOn, EnhcLose, HoleCardRule, Rules, SurrenderRule};
use bj_core::{Action, Decision, Step, Table};
use bj_strategy::{
    book_card, ChartStrategy, DealerMimic, OracleContext, OracleHoleMode, OracleHoleStrategy,
    OracleShoeStrategy, Privileges, SeatRng, Strategy,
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
    mut table: Table,
    step: Step,
    others: &mut [Box<dyn Strategy>],
    rngs: &mut [SeatRng],
    seat: usize,
    whole_shoe: Option<f64>,
) -> f64 {
    let options: Vec<Decision> = match &step {
        Step::RoundComplete(result) => {
            let net = result.seats[seat].total_net;
            let Some(round_cost) = whole_shoe else { return net };
            if table.needs_shuffle() {
                return net - round_cost;
            }
            let next = table.begin_round(&mut ());
            return net - round_cost + brute_force(table, next, others, rngs, seat, whole_shoe);
        }
        Step::NeedDecision { seat: s, view, .. } if *s == seat => Action::ALL
            .into_iter()
            .filter(|&a| view.allowed.is_allowed(a))
            .map(Decision::Play)
            .collect(),
        Step::NeedInsurance { seat: s, .. } if *s == seat => {
            vec![Decision::Insurance(true), Decision::Insurance(false)]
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
            brute_force(t, next, others, rngs, seat, whole_shoe)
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
        penetration: rng.gen_range(0.80..0.95),
        burn_cards: rng.gen_range(28..42),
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

fn small_shoe(seed: u64, oracle: OracleShoeStrategy) -> SmallShoe {
    let mut rng = SeatRng::seed_from_u64(seed);
    let rules = random_rules(&mut rng);
    let seats = rules.seats as usize;
    let seat = rng.gen_range(0..seats);
    let strategies = (0..seats)
        .map(|s| if s == seat { Box::new(oracle.clone()) } else { neighbor(&mut rng, &rules) })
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
        let mut s = small_shoe(seed, OracleShoeStrategy::new());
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
