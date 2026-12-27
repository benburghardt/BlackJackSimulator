//! The whole-shoe plan of an `oracle_shoe` that plays alone from a bankroll.
//! [FR-BET-011] [FR-STRAT-025]
//!
//! With limited money a position no longer says enough. What a seat can double
//! or split depends on what it holds, it stops when it cannot cover the minimum
//! bet, and its session can end before the cut card. So the plan is exact over
//! position, rounds left and money. More money is not always better (a seat just
//! above ruin must play on through losing rounds, and a flat bettor bets more of
//! what it has), so no amount is dropped in favor of a larger one.
//!
//! What keeps this small is that enough money makes it irrelevant. See `Bounds`.
//!
//! Money is in whole tenths of a unit, as the bankroll is kept.

use std::collections::{BTreeMap, HashMap};

use bj_core::{SeatResult, Shoe, Table};

use crate::shoe_plan::{explore_shoe, Landing, Lookahead};

const UNIT: i64 = 10;

/// What a seat may bet: anything from `min` to `max`, or as near to a fixed
/// `max` as its money allows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BetRange {
    pub min: u32,
    pub max: u32,
    pub fixed: bool,
}

impl BetRange {
    /// Every bet the seat can make with `money`, which covers the minimum.
    fn affordable(&self, money: i64) -> std::ops::RangeInclusive<i64> {
        let most = (self.max as i64).min(money / UNIT);
        (if self.fixed { most } else { self.min as i64 })..=most
    }

    /// The bet that makes the most of a round's net, funds aside. A higher bet
    /// always adds to a win and to a loss.
    fn best_for(&self, net: i64) -> i64 {
        (if net > 0 || self.fixed { self.max } else { self.min }) as i64
    }
}

/// One way a round can go.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Line {
    end: Landing,
    /// In tenths, for a bet of one unit.
    net: i64,
    /// Doubles, splits and insurance, in half-bets beside the initial bet.
    /// Money can only run out while they are placed, so the sum decides.
    extra: i64,
    /// Only for a seat too poor to be offered insurance (`FR-BET-007`), if it is
    /// set to insure or not. One that chooses can decline to the same effect.
    uninsurable: bool,
}

impl Line {
    fn new(end: Landing, seat: &SeatResult, uninsurable: bool) -> Self {
        let bets: f64 = seat.hands.iter().map(|h| h.bet).sum();
        Line {
            end,
            net: tenths(seat.total_net / seat.bet),
            extra: (2.0 * (bets / seat.bet - 1.0)).round() as i64 + seat.insured as i64,
            uninsurable,
        }
    }

    fn fits(&self, money: i64, bet: i64) -> bool {
        let spare_half_bets = (money - bet * UNIT) / (bet * UNIT / 2);
        if self.uninsurable { spare_half_bets == 0 } else { self.extra <= spare_half_bets }
    }
}

/// The round that starts at one position.
struct Round {
    lines: Vec<Line>,
    /// The most rounds the shoe can last from here. More left in the session
    /// than this makes no difference.
    longest: u32,
}

/// What can be said about a position and a number of rounds left for any amount
/// of money.
///
/// Call money *short* below 1.5 times the largest bet: only then can a seat be
/// ruined, bet less than its range allows, or miss an insurance offer. A seat
/// that is never short has the choices of one with unlimited funds, less what it
/// cannot cover, so it gains at most `gain`. One that becomes short somewhere
/// ends with less than short money plus `relaxed_ahead`. With `enough` money
/// the unlimited plan is playable throughout and beats both.
#[derive(Debug, Clone, Copy)]
struct Bounds {
    /// What unlimited funds gain, and the bet that starts it.
    gain: i64,
    bet: i64,
    /// Money that plays the unlimited plan without once being short.
    playable: i64,
    enough: i64,
    /// No amount of money gains more: each round takes the best bet and line of
    /// any amount, and stopping is free.
    relaxed: i64,
    /// The largest `relaxed` of the rounds after this one.
    relaxed_ahead: i64,
}

/// A solved shoe. Amounts of money are solved as they are asked for.
pub(crate) struct MoneyPlan {
    shoe: Shoe,
    range: BetRange,
    /// Indexed by position. `None`: no line of play starts a round there.
    rounds: Vec<Option<Round>>,
    bounds: HashMap<(usize, u32), Bounds>,
    /// By position, rounds left and money: the final money and the first bet.
    solved: HashMap<(usize, u32, i64), (i64, i64)>,
}

/// Money in whole tenths of a unit.
pub(crate) fn tenths(units: f64) -> i64 {
    (units * UNIT as f64).round() as i64
}

impl MoneyPlan {
    /// Explore a shoe from the rounds that can come next, given as tables
    /// between rounds, keyed by position. The seat must be alone.
    pub fn new(
        shoe: &Shoe,
        starts: BTreeMap<usize, Table>,
        ahead: &mut Lookahead,
        range: BetRange,
    ) -> Self {
        let short_of_money = !ahead.searches_insurance();
        let found = explore_shoe(starts, ahead, short_of_money, |lines: &mut Vec<Line>, end, seat, broke| {
            let line = Line::new(end, seat, broke);
            let same = |l: &&mut Line| {
                (l.end, l.net, l.uninsurable) == (line.end, line.net, line.uninsurable)
            };
            match lines.iter_mut().find(same) {
                Some(known) => known.extra = known.extra.min(line.extra),
                None => lines.push(line),
            }
        });
        let mut rounds: Vec<Option<Round>> = (0..=shoe.total_cards()).map(|_| None).collect();
        for (position, lines) in found.into_iter().rev() {
            let after = |l: &Line| l.end.map_or(0, |p| rounds[p].as_ref().expect("solved back to front").longest);
            let longest = 1 + lines.iter().map(after).max().expect("a round has an end");
            rounds[position] = Some(Round { lines, longest });
        }
        MoneyPlan { shoe: shoe.clone(), range, rounds, bounds: HashMap::new(), solved: HashMap::new() }
    }

    pub fn is_for(&self, shoe: &Shoe, range: BetRange) -> bool {
        self.range == range && self.shoe.is_same_shoe(shoe)
    }

    pub fn covers(&self, position: usize) -> bool {
        self.rounds[position].is_some()
    }

    /// The most money the seat can hold at the cut card, at the end of its
    /// session or when ruined, whichever comes first.
    pub fn final_money(&mut self, at: Landing, rounds_left: u32, money: i64) -> i64 {
        match at {
            Some(position) if rounds_left > 0 && money >= self.range.min as i64 * UNIT => {
                self.solve(position, rounds_left, money).0
            }
            _ => money,
        }
    }

    /// The bet that starts the best plan. `money` must cover the minimum.
    pub fn best_bet(&mut self, position: usize, rounds_left: u32, money: i64) -> u32 {
        self.solve(position, rounds_left, money).1 as u32
    }

    fn round(&self, position: usize) -> &Round {
        self.rounds[position].as_ref().expect("a position the plan covers")
    }

    fn solve(&mut self, position: usize, rounds_left: u32, money: i64) -> (i64, i64) {
        let left = rounds_left.min(self.round(position).longest);
        let bounds = self.bounds(position, left);
        if money >= bounds.enough {
            return (money + bounds.gain, bounds.bet);
        }
        if let Some(&known) = self.solved.get(&(position, left, money)) {
            return known;
        }
        // The most promising first, so that most need no solving.
        let mut options = Vec::new();
        for i in 0..self.round(position).lines.len() {
            let line = self.round(position).lines[i];
            let relaxed = self.relaxed(line.end, left - 1);
            for bet in self.range.affordable(money).filter(|&b| line.fits(money, b)) {
                let then = money + bet * line.net;
                options.push((then + relaxed, then, bet, line.end));
            }
        }
        options.sort_by_key(|&(at_most, ..)| std::cmp::Reverse(at_most));
        let mut best = (i64::MIN, 0);
        for (at_most, then, bet, end) in options {
            if at_most <= best.0 {
                break;
            }
            let last = self.final_money(end, left - 1, then);
            if last > best.0 {
                best = (last, bet);
            }
        }
        self.solved.insert((position, left, money), best);
        best
    }

    fn relaxed(&mut self, at: Landing, rounds_left: u32) -> i64 {
        match at {
            Some(position) if rounds_left > 0 => self.bounds(position, rounds_left).relaxed,
            _ => 0,
        }
    }

    fn bounds(&mut self, position: usize, rounds_left: u32) -> Bounds {
        let left = rounds_left.min(self.round(position).longest);
        if let Some(&known) = self.bounds.get(&(position, left)) {
            return known;
        }
        let short = self.range.max as i64 * UNIT * 3 / 2;
        let mut b =
            Bounds { gain: i64::MIN, bet: 0, playable: 0, enough: 0, relaxed: 0, relaxed_ahead: 0 };
        for i in 0..self.round(position).lines.len() {
            let line = self.round(position).lines[i];
            let next = line.end.filter(|_| left > 1).map(|p| self.bounds(p, left - 1));
            let relaxed = next.map_or(0, |n| n.relaxed);
            b.relaxed_ahead = b.relaxed_ahead.max(next.map_or(0, |n| n.relaxed.max(n.relaxed_ahead)));
            let free = if line.net > 0 { self.range.max } else { self.range.min } as i64;
            b.relaxed = b.relaxed.max(free * line.net + relaxed);
            if line.uninsurable {
                continue;
            }
            let bet = self.range.best_for(line.net);
            let gain = bet * line.net + next.map_or(0, |n| n.gain);
            let playable = short
                .max(bet * UNIT + line.extra * bet * UNIT / 2)
                .max(next.map_or(0, |n| n.playable - bet * line.net));
            if gain > b.gain || (gain == b.gain && playable < b.playable) {
                (b.gain, b.bet, b.playable) = (gain, bet, playable);
            }
        }
        b.enough = b.playable.max(short + b.relaxed_ahead - b.gain);
        self.bounds.insert((position, left), b);
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::insurance::{InsuranceSetting, WithInsurance};
    use crate::oracle_shoe::OracleShoeStrategy;
    use crate::strategy::{SeatRng, Strategy};
    use bj_core::rules::{Rules, SurrenderRule};
    use rand::{Rng, SeedableRng};

    type Known = HashMap<(usize, u32, i64), i64>;

    /// `MoneyPlan::final_money` without a single shortcut.
    fn every_option(plan: &MoneyPlan, known: &mut Known, at: Landing, left: u32, money: i64) -> i64 {
        let Some(position) = at.filter(|_| left > 0 && money >= plan.range.min as i64 * UNIT) else {
            return money;
        };
        if let Some(&last) = known.get(&(position, left, money)) {
            return last;
        }
        let mut best = i64::MIN;
        for line in &plan.round(position).lines {
            for bet in plan.range.affordable(money).filter(|&b| line.fits(money, b)) {
                best = best.max(every_option(plan, known, line.end, left - 1, money + bet * line.net));
            }
        }
        known.insert((position, left, money), best);
        best
    }

    /// The bounds only save work, on shoes long enough that money runs out in
    /// some and stops mattering in others. [FR-BET-011]
    #[test]
    fn bounds_never_change_the_plan() {
        let (mut enough, mut short) = (0, 0);
        for seed in 0..110 {
            let mut rng = SeatRng::seed_from_u64(seed);
            let rules = Rules {
                decks: 1,
                penetration: rng.gen_range(0.5..0.9),
                blackjack_payout: [1.5, 1.2][seed as usize % 2],
                surrender: SurrenderRule::Late,
                ..Rules::default()
            };
            let mut table = Table::new(rules);
            table.shuffle_and_burn(&mut rng, &mut ());
            let mut seat: Box<dyn Strategy> = Box::new(OracleShoeStrategy::new());
            if rng.gen() {
                seat = Box::new(WithInsurance::new(seat, InsuranceSetting::Always));
            }
            let (mut seats, mut rngs) = ([seat], [rng.clone()]);
            let mut ahead = Lookahead::with_bankroll(0, &mut seats, &mut rngs);
            let min = rng.gen_range(1..=2);
            let range = BetRange { min, max: min + rng.gen_range(0..=3), fixed: rng.gen() };
            let start = table.shoe().cards_dealt();
            let shoe = table.shoe().clone();
            let mut plan = MoneyPlan::new(&shoe, [(start, table)].into(), &mut ahead, range);
            let mut known = Known::new();
            for left in [2, 4, u32::MAX] {
                let left = left.min(plan.round(start).longest);
                let bounds = plan.bounds(start, left);
                for money in (min as i64 * UNIT..300).step_by(5) {
                    let best = every_option(&plan, &mut known, Some(start), left, money);
                    let found = plan.final_money(Some(start), left, money);
                    assert_eq!(found, best, "seed {seed}, {range:?}, {left} rounds, {money} tenths");
                    *(if money >= bounds.enough { &mut enough } else { &mut short }) += 1;
                }
            }
        }
        println!("{enough} with enough money, {short} without");
        assert!(enough > 1_000 && short > 1_000);
    }
}
