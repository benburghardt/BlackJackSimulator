//! Dynamic programming over shoe position for `oracle_shoe` with
//! `objective = "shoe"`. [FR-STRAT-025]
//!
//! Between rounds, everything that matters is how far into the shoe play is:
//! the cards dealt so far fix the count, the composition and what comes next.
//! So a shoe is solved from the back: the best total from a position is the
//! best, over every way to play the round there, of the round's net plus the
//! best total from where that round ends. This needs a table whose answers
//! follow from the view alone (`Strategy::is_predictable`).
//!
//! Unless the oracle chooses its bets, every round counts alike, whatever is bet
//! on it: nets are per unit of the initial bet, so a plan stays good when the bet
//! changes. If it does choose them, a round won is worth the largest bet and any
//! other the smallest, and nets are in units. [FR-BET-011]
//!
//! This plan needs unlimited funds. With a bankroll, what can be doubled or split
//! depends on the rounds won so far; `money_plan` follows that for an oracle that
//! plays alone. A ruined neighbor would also stop taking cards, so the config
//! loader keeps tables with others out. [FR-BET-007]

use std::collections::{BTreeMap, HashSet};

use bj_core::action::Decision;
use bj_core::{SeatResult, Shoe, Stake, Step, Table};

use crate::bettor::BetLimits;
use crate::oracle_shoe::TIE_BREAK_ORDER;
use crate::strategy::{look_ahead_play, visible_hole_card, SeatRng, Strategy};

/// `Rules::max_split_hands` allows at most four hands.
const MAX_HANDS: usize = 4;

/// Two states of one round with equal keys have the same continuations and the
/// same nets. The hands' cards say how many cards the seat has drawn, and so
/// where the shoe is, even across a mid-round refill.
type StateKey = [u32; MAX_HANDS + 1];

/// Where a round leaves the shoe: the next round's position, or `None` once the
/// cut card is out. A refill mid-round counts as the cut (ADR-0003).
pub(crate) type Landing = Option<usize>;

fn landing(table: &Table) -> Landing {
    (!table.needs_shuffle()).then(|| table.shoe().cards_dealt())
}

/// Tries every line of play for one seat while the others play their strategies.
pub(crate) struct Lookahead<'a> {
    pub seat: usize,
    pub strategies: &'a mut [Box<dyn Strategy>],
    pub seat_rngs: &'a mut [SeatRng],
    seen: HashSet<StateKey>,
    /// Try both answers to insurance and even money too. [FR-BET-011]
    search_offers: bool,
}

impl<'a> Lookahead<'a> {
    pub fn new(
        seat: usize,
        strategies: &'a mut [Box<dyn Strategy>],
        seat_rngs: &'a mut [SeatRng],
    ) -> Self {
        Lookahead { seat, strategies, seat_rngs, seen: HashSet::new(), search_offers: false }
    }

    /// For a seat with a bankroll, whose best answer to insurance or even money
    /// can be the one that loses: more money is not always better. [FR-BET-011]
    pub fn with_bankroll(
        seat: usize,
        strategies: &'a mut [Box<dyn Strategy>],
        seat_rngs: &'a mut [SeatRng],
    ) -> Self {
        Lookahead { search_offers: true, ..Self::new(seat, strategies, seat_rngs) }
    }

    /// Whether it tries both answers to insurance. A seat's own setting is not
    /// the oracle's to change.
    pub fn searches_insurance(&self) -> bool {
        self.search_offers && self.strategies[self.seat].chooses_insurance()
    }

    /// Finish the round every distinct way and give `visit` the table and the
    /// seat's result each time. Lines come in tie-break order, and a line that
    /// reaches a state an earlier one reached is dropped.
    pub fn explore(
        &mut self,
        mut table: Table,
        mut step: Step,
        visit: &mut dyn FnMut(Table, &SeatResult),
    ) {
        let (view, hand_idx) = loop {
            let decision = match step {
                Step::RoundComplete(result) => {
                    return visit(table, &result.seats[self.seat]);
                }
                Step::NeedDecision { seat, hand_idx, view } if seat == self.seat => {
                    break (view, hand_idx);
                }
                Step::NeedDecision { seat, hand_idx, mut view } => {
                    view.hole_card = visible_hole_card(&*self.strategies[seat], &table);
                    let rng = &mut self.seat_rngs[seat];
                    let strategy = &mut *self.strategies[seat];
                    Decision::Play(look_ahead_play(strategy, &table, seat, hand_idx, &view, rng))
                }
                Step::NeedInsurance { seat, .. } if seat == self.seat && self.searches_insurance() => {
                    return self.explore_each([true, false].map(Decision::Insurance), &table, visit);
                }
                Step::NeedEvenMoney { seat, .. } if seat == self.seat && self.search_offers => {
                    return self.explore_each([true, false].map(Decision::EvenMoney), &table, visit);
                }
                // Otherwise the planning seat is asked like any other, because a
                // seat can override its oracle's answer. With unlimited funds
                // nothing is lost by not searching: neither offer changes which
                // cards are dealt, so what is best for the round is best for the
                // shoe.
                Step::NeedInsurance { seat, mut view } => {
                    view.hole_card = visible_hole_card(&*self.strategies[seat], &table);
                    let rng = &mut self.seat_rngs[seat];
                    Decision::Insurance(self.strategies[seat].insurance(&view, rng))
                }
                Step::NeedEvenMoney { seat, mut view } => {
                    view.hole_card = visible_hole_card(&*self.strategies[seat], &table);
                    let rng = &mut self.seat_rngs[seat];
                    Decision::EvenMoney(self.strategies[seat].even_money(&view, rng))
                }
            };
            step = table.apply(decision, &mut ());
        };

        if !self.seen.insert(state_key(&table, self.seat, hand_idx)) {
            return;
        }
        let legal = TIE_BREAK_ORDER.into_iter().filter(|&a| view.allowed.is_allowed(a));
        self.explore_each(legal.map(Decision::Play), &table, visit);
    }

    fn explore_each(
        &mut self,
        decisions: impl IntoIterator<Item = Decision>,
        table: &Table,
        visit: &mut dyn FnMut(Table, &SeatResult),
    ) {
        for decision in decisions {
            let mut t = table.clone();
            let next = t.apply(decision, &mut ());
            self.explore(t, next, visit);
        }
    }

    /// Forget the states of the last round explored.
    fn start_round(&mut self) {
        self.seen.clear();
    }
}

fn state_key(table: &Table, seat: usize, hand_idx: usize) -> StateKey {
    let hands = table.seat_hands(seat);
    let mut key = [0; MAX_HANDS + 1];
    let mut cards = 0;
    for (slot, hand) in key.iter_mut().zip(hands) {
        cards += hand.cards.len() as u32;
        *slot = if hand.is_resolved() {
            // Only what settlement reads. Every busted total loses alike.
            1 << 31
                | (hand.best_total() as u32).min(22)
                | (hand.doubled as u32) << 5
                | (hand.surrendered as u32) << 6
        } else {
            // Also what decides the legal actions: length, pair, split aces.
            hand.hard_total() as u32
                | (hand.cards.iter().any(|c| c.value() == 1) as u32) << 5
                | (hand.cards.len() as u32).min(3) << 6
                | (hand.is_pair() as u32) << 8
                | (hand.is_split_hand as u32) << 9
                | (hand.from_split_aces as u32) << 10
                | 1 << 30
        };
    }
    // Finished hands settle the same in any order.
    key[..hand_idx].sort_unstable();
    key[MAX_HANDS] = cards << 8
        | (table.is_insured(seat) as u32) << 3
        | (hand_idx as u32) << 1
        | table.is_early_surrender_offer() as u32;
    key
}

/// Explore every round play can reach in a shoe, from the rounds that can come
/// next, given as tables between rounds, keyed by position. `add` collects the
/// lines of one round. Returns them by position, first to last.
///
/// `short_of_money` also explores, last, a round that offers insurance as a lone
/// seat that cannot afford it, and tells `add` so.
pub(crate) fn explore_shoe<T: Default>(
    mut starts: BTreeMap<usize, Table>,
    ahead: &mut Lookahead,
    short_of_money: bool,
    add: impl Fn(&mut T, Landing, &SeatResult, bool),
) -> Vec<(usize, T)> {
    let mut rounds = Vec::new();
    while let Some((position, table)) = starts.pop_first() {
        let mut lines = T::default();
        for broke in [false, true] {
            let mut t = table.clone();
            let step = if broke {
                t.begin_round_with(&[Stake { bet: 1.0, bankroll: 1.0 }], &mut ())
            } else {
                t.begin_round(&mut ())
            };
            let offer = matches!(step, Step::NeedInsurance { .. } | Step::NeedEvenMoney { .. })
                || t.is_early_surrender_offer();
            ahead.start_round();
            ahead.explore(t, step, &mut |table, seat| {
                let end = landing(&table);
                add(&mut lines, end, seat, broke);
                if let Some(p) = end {
                    let known = starts.entry(p).or_insert(table);
                    debug_assert!(known.shoe().cards_dealt() == p && p > position);
                }
            });
            // Early surrender and even money come before the insurance offer.
            if !(short_of_money && offer) {
                break;
            }
        }
        rounds.push((position, lines));
    }
    rounds
}

/// What a round is worth to the plan.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Bets {
    /// The same whatever the bet.
    PerUnit,
    /// What the oracle's own bet makes of it. [FR-BET-011]
    Chosen(BetLimits),
}

impl Bets {
    /// The bet that makes the most of a net per unit. The total only grows with
    /// a won bet and shrinks with a lost one, so it is one of the limits.
    fn best_for(self, net: f64) -> u32 {
        match self {
            Bets::PerUnit => 1,
            Bets::Chosen(limits) if net > 0.0 => limits.max,
            Bets::Chosen(limits) => limits.min,
        }
    }
}

/// The best total from every position play can reach in one shoe.
#[derive(Clone)]
pub(crate) struct ShoePlan {
    shoe: Shoe,
    bets: Bets,
    /// Indexed by position. `None`: no line of play the plan knows starts a
    /// round there. With the total, the bet that starts it.
    best_from: Vec<Option<(f64, u32)>>,
}

impl ShoePlan {
    /// Solve a shoe from the rounds that can come next, given as tables between
    /// rounds, keyed by position.
    pub fn solve(
        shoe: &Shoe,
        starts: BTreeMap<usize, Table>,
        ahead: &mut Lookahead,
        bets: Bets,
        round_cost: f64,
    ) -> Self {
        // Forward: find the reachable positions, and for each place a round
        // from there can end, the most it can win on the way.
        let rounds = explore_shoe(starts, ahead, false, |ends: &mut Vec<(Landing, f64)>, end, seat, _| {
            let net = seat.total_net / seat.bet;
            match ends.iter_mut().find(|(e, _)| *e == end) {
                Some((_, best)) => *best = best.max(net),
                None => ends.push((end, net)),
            }
        });

        // Backward: every round ends further into the shoe than it began.
        let mut plan = ShoePlan {
            shoe: shoe.clone(),
            bets,
            best_from: vec![None; shoe.total_cards() + 1],
        };
        for (position, ends) in rounds.into_iter().rev() {
            let mut best = (f64::NEG_INFINITY, 0);
            for (end, net) in ends {
                let bet = bets.best_for(net);
                let total = net * bet as f64 + plan.best_from(end).expect("solved back to front");
                if total > best.0 {
                    best = (total, bet);
                }
            }
            plan.best_from[position] = Some((best.0 - round_cost, best.1));
        }
        plan
    }

    pub fn is_for(&self, shoe: &Shoe, bets: Bets) -> bool {
        self.bets == bets && self.shoe.is_same_shoe(shoe)
    }

    /// The best total after a round that ends at `landing`, or `None` if the
    /// plan does not cover it. Nothing is won past the cut card, because the
    /// next shoe is unknown.
    pub fn best_from(&self, landing: Landing) -> Option<f64> {
        match landing {
            None => Some(0.0),
            Some(position) => self.best_from[position].map(|(total, _)| total),
        }
    }

    /// The bet that starts the best total from `position`, or `None` if the plan
    /// does not cover it. [FR-BET-011]
    pub fn best_bet(&self, position: usize) -> Option<u32> {
        self.best_from[position].map(|(_, bet)| bet)
    }
}

/// One way to finish the round in progress.
pub(crate) struct Line {
    first: Decision,
    /// Per unit of the initial bet.
    pub net: f64,
    pub end: Landing,
}

/// Every way to finish the round in progress, by the decision it starts with.
pub(crate) struct RoundLines {
    lines: Vec<Line>,
    /// The table after the round, for each place the round can end before the cut.
    ends: BTreeMap<usize, Table>,
}

impl RoundLines {
    pub fn from(table: &Table, options: impl Iterator<Item = Decision>, ahead: &mut Lookahead) -> Self {
        let mut found = RoundLines { lines: Vec::new(), ends: BTreeMap::new() };
        for first in options {
            let mut t = table.clone();
            let next = t.apply(first, &mut ());
            ahead.explore(t, next, &mut |table, seat| {
                let end = landing(&table);
                let net = seat.total_net / seat.bet;
                found.lines.push(Line { first, net, end });
                if let Some(p) = end {
                    found.ends.entry(p).or_insert(table);
                }
            });
        }
        found
    }

    /// Whether every place the round can end is one a plan `covers`.
    pub fn covered_by(&self, covers: impl Fn(usize) -> bool) -> bool {
        self.ends.keys().all(|&p| covers(p))
    }

    /// The rounds to solve a plan from.
    pub fn take_ends(&mut self) -> BTreeMap<usize, Table> {
        std::mem::take(&mut self.ends)
    }

    /// The decision that starts the line with the highest `total`. Ties go to the
    /// earlier line.
    pub fn best_decision(&self, mut total: impl FnMut(&Line) -> f64) -> Option<Decision> {
        let mut best: Option<(Decision, f64)> = None;
        for line in &self.lines {
            let total = total(line);
            // The margin keeps rounding of 6:5 payouts from deciding a tie.
            if best.is_none_or(|(_, b)| total > b + 1e-9) {
                best = Some((line.first, total));
            }
        }
        best.map(|(first, _)| first)
    }
}
