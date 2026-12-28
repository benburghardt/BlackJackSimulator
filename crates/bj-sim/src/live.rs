//! A live table for the Phase 2 visualizer (SPEC §15).
//!
//! `LiveTable` plays an experiment's table one event at a time; `TableView`
//! rebuilds what a viewer draws from those events alone, so a replayed event
//! log can be drawn by the same code. Neither knows about Tauri.

use std::collections::VecDeque;
use std::sync::Arc;

use rand_xoshiro::Xoshiro256PlusPlus;
use serde::{Deserialize, Serialize};

use bj_core::rules::{HoleCardRule, SurrenderRule};
use bj_core::card::NUM_RANKS;
use bj_core::{
    settle, Action, AllowedActions, Card, DealTarget, Decision, GameEvent, Hand, HiLoCounter, Observer, Outcome,
    RoundResult, Rules, Step, Table,
};
use bj_strategy::{catch_look_ahead, check_play, CellRef, ChartTable, CompiledChart, IllegalPlay, SeatRng, Strategy};

use crate::betting::{bankroll_after, Betting};
use crate::chunk::wire_privileges;
use crate::config::ExperimentConfig;
use crate::error::SimError;
use crate::resolve::resolve_seats;
use crate::seed::{chunk_rngs, derive_chunk_seed, derive_point_seed};

/// One event and the round it belongs to. Also one line of an event log.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveEvent {
    pub chunk: u64,
    /// Index of the round within its chunk, from 0. A shuffle between
    /// rounds belongs to the round that follows it.
    pub round: u64,
    pub event: GameEvent,
}

/// Collects engine events into the queue `next_event` drains.
struct QueueObserver<'a>(&'a mut VecDeque<GameEvent>);

impl Observer for QueueObserver<'_> {
    fn observe(&mut self, event: &GameEvent) {
        self.0.push_back(event.clone());
    }
}

/// A table played by its configured strategies, one event at a time. [FR-VIZ-001]
#[derive(Clone)]
pub struct LiveTable {
    chunk: u64,
    table: Table,
    shoe_rng: Xoshiro256PlusPlus,
    seat_rngs: Vec<SeatRng>,
    strats: Vec<Box<dyn Strategy>>,
    betting: Betting,
    /// The engine step awaiting a decision; `None` between rounds.
    step: Option<Step>,
    queue: VecDeque<GameEvent>,
    round: u64,
    /// Result of the round whose events are still being handed out.
    pending_result: Option<RoundResult>,
    last_result: Option<RoundResult>,
    /// The illegal play that ended the table. [FR-ENGINE-012]
    fault: Option<Box<IllegalPlay>>,
}

/// Parse experiment TOML for one table. A file with a `[sweep]` is rejected. [FR-VIZ-001]
pub(crate) fn parse_single_table(text: &str) -> Result<ExperimentConfig, SimError> {
    let raw: toml::Value = toml::from_str(text)?;
    if raw.get("sweep").is_some() {
        return Err(SimError::Config(
            "this file has a [sweep] section, so it describes many tables with different \
             rules; the viewer shows one table, so open a file without [sweep]"
                .into(),
        ));
    }
    ExperimentConfig::from_toml(text)
}

impl LiveTable {
    /// Seeded as the given chunk of a run of `config`, so round R is the
    /// round that chunk recorded. [FR-VIZ-001]
    pub fn at_chunk(config: &ExperimentConfig, chunk: u64) -> Result<Self, SimError> {
        let strats = resolve_seats(config)?;
        let betting = Betting::from_config(config)?;

        let seed = derive_chunk_seed(derive_point_seed(config.seed, config.config_id), chunk);
        let (mut shoe_rng, seat_rngs) = chunk_rngs(seed, strats.len());

        let mut queue = VecDeque::new();
        let mut table = Table::new(config.rules.clone());
        table.shuffle_and_burn(&mut shoe_rng, &mut QueueObserver(&mut queue));

        Ok(LiveTable {
            chunk,
            table,
            shoe_rng,
            seat_rngs,
            strats,
            betting,
            step: None,
            queue,
            round: 0,
            pending_result: None,
            last_result: None,
            fault: None,
        })
    }

    pub fn chunk(&self) -> u64 {
        self.chunk
    }

    /// Index of the round the next event belongs to.
    pub fn round(&self) -> u64 {
        self.round
    }

    /// Whether every event of a chunk of `rounds` rounds has been handed out. A
    /// bankroll can make that fewer rounds than `rounds`. [FR-BET-006]
    pub fn has_played(&self, rounds: u64) -> bool {
        self.queue.is_empty() && self.step.is_none() && self.betting.scheduled_rounds() >= rounds
    }

    #[cfg(test)]
    pub(crate) fn bankrolls(&self) -> Vec<f64> {
        self.betting.bankrolls()
    }

    /// The result of the last round whose `RoundEnd` has been handed out.
    pub fn last_result(&self) -> Option<&RoundResult> {
        self.last_result.as_ref()
    }

    /// Whether a seat sat out the round last begun, although it had money.
    /// [FR-BET-016]
    pub fn sat_out_by_choice(&self, seat: usize) -> bool {
        self.betting.stakes()[seat].sits_out_by_choice()
    }

    /// The chart each seat plays from, if it has one. [FR-VIZ-008]
    pub fn charts(&self) -> Vec<Option<CompiledChart>> {
        self.strats.iter().map(|s| s.chart().cloned()).collect()
    }

    /// The next event, playing the table forward as far as needed. An illegal play
    /// is an error, and nothing comes after it. [FR-VIZ-002] [FR-ENGINE-012]
    pub fn next_event(&mut self) -> Result<LiveEvent, SimError> {
        while self.queue.is_empty() {
            if let Some(play) = &self.fault {
                return Err(SimError::illegal_play(play.clone(), self.chunk, self.round));
            }
            if let Err(play) = catch_look_ahead(|| self.advance()) {
                self.fault = Some(play);
            }
        }
        let event = self.queue.pop_front().expect("queue is not empty");
        let live = LiveEvent { chunk: self.chunk, round: self.round, event };
        if matches!(live.event, GameEvent::RoundEnd) {
            self.last_result = self.pending_result.take();
            self.round += 1;
        }
        Ok(live)
    }

    /// Move the engine one step: start a round, or apply one seat's decision.
    fn advance(&mut self) {
        let mut obs = QueueObserver(&mut self.queue);
        let next = match self.step.take() {
            None => {
                self.betting.shuffle_if_due(&mut self.table, &mut self.shoe_rng, &mut obs);
                self.betting.plan_round(&self.table, &mut self.strats, &self.seat_rngs);
                self.betting.begin_round(&mut self.table, &mut obs)
            }
            Some(Step::NeedDecision { seat, hand_idx, mut view }) => {
                wire_privileges(&self.table, &mut self.strats, &self.seat_rngs, seat, &mut view.hole_card);
                let action = self.strats[seat].decide(&view, &mut self.seat_rngs[seat]);
                let checked = check_play(&*self.strats[seat], &self.table, seat, hand_idx, &view, action);
                if let Err(play) = checked {
                    self.fault = Some(play);
                    return;
                }
                self.table.apply(Decision::Play(action), &mut obs)
            }
            Some(Step::NeedInsurance { seat, mut view }) => {
                wire_privileges(&self.table, &mut self.strats, &self.seat_rngs, seat, &mut view.hole_card);
                let take = self.strats[seat].insurance(&view, &mut self.seat_rngs[seat]);
                self.table.apply(Decision::Insurance(take), &mut obs)
            }
            Some(Step::NeedEvenMoney { seat, mut view }) => {
                wire_privileges(&self.table, &mut self.strats, &self.seat_rngs, seat, &mut view.hole_card);
                let take = self.strats[seat].even_money(&view, &mut self.seat_rngs[seat]);
                self.table.apply(Decision::EvenMoney(take), &mut obs)
            }
            Some(Step::RoundComplete(_)) => unreachable!("a completed round is never kept as the step"),
        };
        match next {
            Step::RoundComplete(result) => {
                self.betting.round_ended(&result);
                self.pending_result = Some(result);
            }
            step => self.step = Some(step),
        }
    }
}

/// What a seat's chart says about one of its plays. [FR-VIZ-008]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChartPlay {
    /// The cell the hand is played from.
    pub cell: CellRef,
    /// What that cell gives here, its fallback included.
    pub action: Action,
    /// The seat did something else.
    pub departs: bool,
    /// The hand is a pair, but is played by its total.
    pub pair_by_total: bool,
}

/// One player hand as a viewer draws it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct HandView {
    pub cards: Vec<Card>,
    pub total: u8,
    pub soft: bool,
    /// Decisions taken on this hand, in order.
    pub actions: Vec<Action>,
    /// For each of `actions`, what the chart says; `None` without a chart.
    pub chart_plays: Vec<Option<ChartPlay>>,
    /// What rides on the hand, in units: the initial bet, twice it once doubled.
    /// [FR-VIZ-009]
    pub bet: f64,
    pub outcome: Option<Outcome>,
    pub net: Option<f64>,
}

impl HandView {
    fn push(&mut self, card: Card) {
        self.cards.push(card);
        self.recompute();
    }

    fn recompute(&mut self) {
        let hand = hand_of(&self.cards);
        self.total = hand.best_total();
        self.soft = hand.is_soft();
    }
}

fn hand_of(cards: &[Card]) -> Hand {
    let mut hand = Hand::new();
    for &c in cards {
        hand.push(c);
    }
    hand
}

/// One seat as a viewer draws it.
#[derive(Debug, Clone, Serialize)]
pub struct SeatView {
    /// The initial bet; 0 when the seat sits the round out. [FR-BET-001]
    pub bet: f64,
    /// The seat's bankroll or, with unlimited funds, what it has won since the
    /// chunk began, in units. Changes when a round ends, so it still includes the
    /// bets on the table. [FR-VIZ-009]
    pub balance: f64,
    /// Too little is left for the minimum bet, so it sits out until the next
    /// session. [FR-BET-006]
    pub ruined: bool,
    pub hands: Vec<HandView>,
    /// `Some` once the seat was offered insurance.
    pub insured: Option<bool>,
    /// What the seat put on insurance, if it took it. [FR-VIZ-009]
    pub insurance_bet: Option<f64>,
    /// `Some` once the seat was offered even money.
    pub even_money: Option<bool>,
    /// What insurance won or lost, once the dealer's peek settles it. `None`
    /// for a seat that did not take it. [FR-VIZ-011]
    pub insurance_net: Option<f64>,
    /// Hands plus insurance; set at the round's end.
    pub total_net: Option<f64>,
    /// The hand that made the seat's last play this round.
    pub last_hand: Option<usize>,
}

impl Default for SeatView {
    fn default() -> Self {
        // A bet of one unit has no event.
        SeatView {
            bet: 1.0,
            balance: 0.0,
            ruined: false,
            hands: Vec::new(),
            insured: None,
            insurance_bet: None,
            even_money: None,
            insurance_net: None,
            total_net: None,
            last_hand: None,
        }
    }
}

/// The session being played. [FR-VIZ-009]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SessionView {
    /// Counted from 0 in each chunk.
    pub number: u64,
    /// Round of the session, from 0.
    pub round: u64,
    /// What every seat started it with, in units.
    pub bankroll: f64,
    pub min_bet: f64,
}

/// What a viewer draws, rebuilt from `GameEvent`s alone. [FR-VIZ-004]
#[derive(Debug, Clone, Serialize)]
pub struct TableView {
    /// Index of the round shown, from 0.
    pub round: u64,
    /// Face-up dealer cards, in the order they were dealt or revealed.
    pub dealer: Vec<Card>,
    pub dealer_total: u8,
    pub dealer_soft: bool,
    /// A face-down hole card is on the table.
    pub hole_hidden: bool,
    pub seats: Vec<SeatView>,
    /// `None` with unlimited funds.
    pub session: Option<SessionView>,
    /// The seat that played last, in this round or an earlier one.
    pub last_seat: Option<usize>,
    /// The round shown has ended; the next deal starts a new one.
    pub round_over: bool,
    /// Shuffles seen so far, including mid-round refills of an empty shoe.
    pub shuffles: u32,
    /// Hi-Lo count of the cards seen since the last shuffle. [FR-VIZ-005]
    pub running_count: i16,
    pub true_count: f32,
    /// Cards left in the shoe; a face-down hole card has already left it.
    pub cards_remaining: usize,
    #[serde(skip)]
    counter: HiLoCounter,
    #[serde(skip)]
    total_cards: usize,
    #[serde(skip)]
    enhc: bool,
    #[serde(skip)]
    surrender: SurrenderRule,
    #[serde(skip)]
    das: bool,
    /// Each seat's chart. Not an event, but fixed for the table like the rules.
    #[serde(skip)]
    charts: Vec<Option<Arc<CompiledChart>>>,
    #[serde(skip)]
    started: bool,
    /// Bets placed for the round about to be dealt, by seat. The view keeps
    /// showing the finished round until the first card.
    #[serde(skip)]
    next_bets: Vec<(usize, f64)>,
    /// The session about to start, with its bankroll and minimum bet, likewise.
    #[serde(skip)]
    next_session: Option<(f64, f64)>,
    /// The hand a split decision was taken on, until its `Split` event.
    #[serde(skip)]
    pending_split: Option<(usize, usize)>,
}

/// No amount in a log can be larger, in units. Far above any real one, and far
/// below where sums stop being finite.
const MAX_AMOUNT: f64 = 1e15;

impl TableView {
    /// The rules' hole-card rule decides how a `DealerHole` deal is drawn: face
    /// down under US peek, face up under ENHC (it is dealt after the players
    /// act). The deck count sizes the shoe.
    pub fn new(num_seats: usize, rules: &Rules) -> Self {
        let total_cards = rules.decks as usize * NUM_RANKS * 4;
        TableView {
            round: 0,
            dealer: Vec::new(),
            dealer_total: 0,
            dealer_soft: false,
            hole_hidden: false,
            seats: vec![SeatView::default(); num_seats],
            session: None,
            last_seat: None,
            round_over: true,
            shuffles: 0,
            running_count: 0,
            true_count: 0.0,
            cards_remaining: total_cards,
            counter: HiLoCounter::new(),
            total_cards,
            enhc: rules.hole_card == HoleCardRule::Enhc,
            surrender: rules.surrender,
            das: rules.double_after_split,
            charts: vec![None; num_seats],
            started: false,
            next_bets: Vec::new(),
            next_session: None,
            pending_split: None,
        }
    }

    /// Compare each seat's plays with its chart, by seat. [FR-VIZ-008]
    pub fn with_charts(mut self, charts: Vec<Option<Arc<CompiledChart>>>) -> Self {
        assert_eq!(charts.len(), self.seats.len(), "one entry per seat");
        self.charts = charts;
        self
    }

    /// Show the first session before its `SessionStart`, which comes after the
    /// opening shuffle. Whether a table has a bankroll is fixed, like its rules.
    /// [FR-VIZ-009]
    pub fn with_bankroll(mut self, bankroll: Option<(f64, f64)>) -> Self {
        if let Some((bankroll, min_bet)) = bankroll {
            self.open_session(0, bankroll, min_bet);
        }
        self
    }

    fn open_session(&mut self, number: u64, bankroll: f64, min_bet: f64) {
        self.session = Some(SessionView { number, round: 0, bankroll, min_bet });
        for seat in &mut self.seats {
            (seat.balance, seat.ruined) = (bankroll, false);
        }
    }

    /// Fails, leaving the view unchanged, only on an event the engine would
    /// not emit here, which a damaged event log can hold.
    pub fn apply(&mut self, event: &GameEvent) -> Result<(), SimError> {
        self.check(event)?;
        if self.round_over && matches!(event, GameEvent::Deal { .. }) {
            self.start_round();
        }
        match *event {
            GameEvent::Shuffle => self.shuffle(),
            GameEvent::Burn { card_count } => {
                self.cards_remaining = self.cards_remaining.saturating_sub(card_count as usize)
            }
            GameEvent::SessionStart { bankroll, min_bet } => self.next_session = Some((bankroll, min_bet)),
            GameEvent::BetPlaced { seat, amount } => self.next_bets.push((seat as usize, amount)),
            GameEvent::Deal { to, card } => {
                self.cards_remaining = self.cards_remaining.saturating_sub(1);
                // Under US peek the hole card is face down: out of the shoe, not yet counted.
                let face_down = to == DealTarget::DealerHole && !self.enhc;
                if !face_down {
                    self.counter.observe(card);
                }
                match to {
                    DealTarget::Seat(s) => self.hand_mut(s as usize, 0).push(card),
                    DealTarget::SeatHand { seat, hand_idx } => {
                        self.hand_mut(seat as usize, hand_idx as usize).push(card)
                    }
                    DealTarget::DealerUp => self.dealer_push(card),
                    DealTarget::DealerHole if face_down => self.hole_hidden = true,
                    DealTarget::DealerHole => self.dealer_push(card),
                }
            }
            GameEvent::HoleCardRevealed { card } => {
                self.hole_hidden = false;
                self.dealer_push(card);
                self.counter.observe(card);
            }
            GameEvent::InsuranceOffered { .. } | GameEvent::EvenMoneyOffered { .. } => {}
            GameEvent::InsuranceTaken { seat, taken } => {
                let seat = &mut self.seats[seat as usize];
                seat.insured = Some(taken);
                seat.insurance_bet = taken.then(|| settle::insurance_stake(seat.bet));
            }
            GameEvent::EvenMoneyTaken { seat, taken } => self.seats[seat as usize].even_money = Some(taken),
            GameEvent::Peek { blackjack } => self.settle_insurance(blackjack),
            GameEvent::PlayerDecision { seat, hand_idx, action, allowed } => {
                let (s, h) = (seat as usize, hand_idx as usize);
                let chart_play = self.chart_play(s, h, action, allowed);
                let hand = self.hand_mut(s, h);
                hand.actions.push(action);
                hand.chart_plays.push(chart_play);
                if action == Action::Double {
                    hand.bet *= 2.0;
                }
                self.seats[s].last_hand = Some(h);
                self.last_seat = Some(s);
                if action == Action::Split {
                    self.pending_split = Some((s, h));
                }
            }
            GameEvent::Split { .. } => {
                // `Split` carries no hand index; the split decision just before it does.
                let (s, h) = self.pending_split.take().expect("checked: a split decision came first");
                let split = &mut self.seats[s].hands[h];
                let moved = split.cards.pop().expect("checked: the split hand has cards");
                split.recompute();
                let mut new_hand = HandView { bet: self.seats[s].bet, ..HandView::default() };
                new_hand.push(moved);
                self.seats[s].hands.insert(h + 1, new_hand);
            }
            GameEvent::DealerDraw { card } => {
                self.cards_remaining = self.cards_remaining.saturating_sub(1);
                self.dealer_push(card);
                self.counter.observe(card);
            }
            GameEvent::Settle { seat, hand_idx, outcome, net } => {
                let hand = self.hand_mut(seat as usize, hand_idx as usize);
                hand.outcome = Some(outcome);
                hand.net = Some(net);
            }
            GameEvent::RoundEnd => self.finish_round(),
        }
        self.running_count = self.counter.running_count();
        self.true_count = self.counter.true_count(self.cards_remaining);
        Ok(())
    }

    /// Reject events that cannot be drawn, or that no table could produce and
    /// whose totals or sums would overflow. [FR-VIZ-007]
    fn check(&self, event: &GameEvent) -> Result<(), SimError> {
        let bad = |why: String| Err(SimError::Config(why));
        if let GameEvent::Deal { to: DealTarget::Seat(seat) | DealTarget::SeatHand { seat, .. }, .. }
        | GameEvent::BetPlaced { seat, .. }
        | GameEvent::InsuranceOffered { seat }
        | GameEvent::InsuranceTaken { seat, .. }
        | GameEvent::EvenMoneyOffered { seat }
        | GameEvent::EvenMoneyTaken { seat, .. }
        | GameEvent::PlayerDecision { seat, .. }
        | GameEvent::Split { seat }
        | GameEvent::Settle { seat, .. } = *event
        {
            if seat as usize >= self.seats.len() {
                return bad(format!("no seat {seat} at a table of {}", self.seats.len()));
            }
        }
        if let GameEvent::Deal { card, .. }
        | GameEvent::HoleCardRevealed { card }
        | GameEvent::DealerDraw { card } = *event
        {
            if card.rank() as usize >= NUM_RANKS {
                return bad(format!("{} is not a card rank", card.rank()));
            }
            let over = match *event {
                // The first card of a round clears the table.
                GameEvent::Deal { .. } if self.round_over => false,
                GameEvent::Deal { to: DealTarget::Seat(seat), .. } => self.is_over(seat, 0),
                GameEvent::Deal { to: DealTarget::SeatHand { seat, hand_idx }, .. } => self.is_over(seat, hand_idx),
                _ => self.dealer_total > 21,
            };
            if over {
                return bad("a card for a hand that is already over 21".into());
            }
            if self.running_count.unsigned_abs() as usize >= self.total_cards {
                return bad("more low or high cards without a shuffle than the shoe holds".into());
            }
        }
        if let GameEvent::SessionStart { bankroll: amount, .. }
        | GameEvent::BetPlaced { amount, .. }
        | GameEvent::Settle { net: amount, .. } = *event
        {
            if amount.abs() > MAX_AMOUNT {
                return bad(format!("an amount of {amount:e} units is too large"));
            }
        }
        if let GameEvent::PlayerDecision { seat, hand_idx, action: Action::Double, .. } = *event {
            let hand = self.seats[seat as usize].hands.get(hand_idx as usize);
            if !self.round_over && hand.is_some_and(|h| h.actions.contains(&Action::Double)) {
                return bad("a hand is doubled twice".into());
            }
        }
        if let GameEvent::SessionStart { bankroll, min_bet } = *event {
            if !(bankroll.is_finite() && min_bet > 0.0 && bankroll >= min_bet) {
                return bad(format!("a session cannot start with {bankroll} units at a minimum bet of {min_bet}"));
            }
            if !self.round_over {
                return bad("a session starts during a round".into());
            }
        }
        if let GameEvent::BetPlaced { amount, .. } = *event {
            if !(amount.is_finite() && amount >= 0.0) {
                return bad(format!("{amount} is not a bet"));
            }
            if !self.round_over {
                return bad("a bet placed during a round".into());
            }
        }
        if let GameEvent::Split { seat } = *event {
            let splittable = self
                .pending_split
                .is_some_and(|(s, h)| s == seat as usize && !self.seats[s].hands[h].cards.is_empty());
            if !splittable {
                return bad(format!("split at seat {seat} without a split decision on a hand"));
            }
        }
        Ok(())
    }

    fn is_over(&self, seat: u8, hand_idx: u8) -> bool {
        self.seats[seat as usize].hands.get(hand_idx as usize).is_some_and(|h| h.total > 21)
    }

    /// A shuffle between rounds opens a full shoe. One mid-round refills the
    /// shoe with everything not on the table, and the count restarts from the
    /// cards a player can see (`FR-ENGINE-009`). [FR-VIZ-005]
    fn shuffle(&mut self) {
        self.shuffles += 1;
        self.counter.reset();
        if self.round_over {
            self.cards_remaining = self.total_cards;
            return;
        }
        let visible: Vec<Card> = self
            .seats
            .iter()
            .flat_map(|s| s.hands.iter())
            .flat_map(|h| h.cards.iter().copied())
            .chain(self.dealer.iter().copied())
            .collect();
        for &c in &visible {
            self.counter.observe(c);
        }
        let on_table = visible.len() + self.hole_hidden as usize;
        self.cards_remaining = self.total_cards.saturating_sub(on_table);
    }

    fn start_round(&mut self) {
        let first = !std::mem::replace(&mut self.started, true);
        if !first {
            self.round += 1;
        }
        self.round_over = false;
        self.dealer.clear();
        self.dealer_total = 0;
        self.dealer_soft = false;
        self.hole_hidden = false;
        self.pending_split = None;
        for seat in &mut self.seats {
            *seat = SeatView { balance: seat.balance, ruined: seat.ruined, ..SeatView::default() };
        }
        if let Some((bankroll, min_bet)) = self.next_session.take() {
            let number = self.session.as_ref().filter(|_| !first).map_or(0, |s| s.number + 1);
            self.open_session(number, bankroll, min_bet);
        } else if let Some(session) = &mut self.session {
            session.round += 1;
        }
        for (seat, bet) in self.next_bets.drain(..) {
            self.seats[seat].bet = bet;
        }
    }

    fn finish_round(&mut self) {
        self.round_over = true;
        for seat in &mut self.seats {
            let hands: f64 = seat.hands.iter().filter_map(|h| h.net).sum();
            let net = hands + seat.insurance_net.unwrap_or(0.0);
            seat.total_net = Some(net);
            // Only a bankroll is rounded, as the one the run keeps is.
            match &self.session {
                Some(session) => {
                    seat.balance = bankroll_after(seat.balance, net);
                    seat.ruined = seat.balance < session.min_bet;
                }
                None => seat.balance += net,
            }
        }
    }

    /// Insurance is offered only before a peek, which decides it. [FR-VIZ-011]
    fn settle_insurance(&mut self, dealer_blackjack: bool) {
        for seat in self.seats.iter_mut().filter(|s| s.insured == Some(true)) {
            seat.insurance_net = Some(settle::settle_insurance(seat.bet, dealer_blackjack));
        }
    }

    /// What the seat's chart says about a play about to be made. [FR-VIZ-008]
    fn chart_play(&self, seat: usize, hand_idx: usize, action: Action, allowed: AllowedActions) -> Option<ChartPlay> {
        let chart = self.charts[seat].as_ref()?;
        let up = *self.dealer.first()?;
        let hands = &self.seats[seat].hands;
        let view = hands.get(hand_idx).filter(|h| !h.cards.is_empty())?;
        if allowed == AllowedActions::EMPTY {
            return None;
        }
        // Early surrender is a question of its own, and declining it has no
        // event. So the first play of a hand that was asked also answers it.
        let asked_early = match self.surrender {
            SurrenderRule::EarlyAll => true,
            SurrenderRule::EarlyExceptAce => up.value() != 1,
            SurrenderRule::Late | SurrenderRule::None => false,
        };
        let first_play = hands.len() == 1 && view.actions.is_empty();
        let allowed = if asked_early && first_play {
            AllowedActions::new(allowed.bits() | AllowedActions::SURRENDER)
        } else {
            allowed
        };
        let hand = hand_of(&view.cards);
        let cell = chart.locate_hand(&hand, up, allowed);
        let chart_action = chart.action_at(cell, allowed, self.das);
        Some(ChartPlay {
            cell,
            action: chart_action,
            departs: chart_action != action,
            pair_by_total: hand.is_pair() && cell.table != ChartTable::Pairs,
        })
    }

    fn dealer_push(&mut self, card: Card) {
        self.dealer.push(card);
        let hand = hand_of(&self.dealer);
        self.dealer_total = hand.best_total();
        self.dealer_soft = hand.is_soft();
    }

    fn hand_mut(&mut self, seat: usize, hand_idx: usize) -> &mut HandView {
        let bet = self.seats[seat].bet;
        let hands = &mut self.seats[seat].hands;
        if hands.len() <= hand_idx {
            hands.resize(hand_idx + 1, HandView { bet, ..HandView::default() });
        }
        &mut hands[hand_idx]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::run_chunk;

    const MIXED: &str = r#"
        [experiment]
        name = "live_test"
        rounds = 2000
        seed = 7
        chunk_rounds = 2000

        [rules]
        decks = 2
        surrender = "late"
        even_money_offered = true
        double_after_split = true

        [[seats]]
        strategy = "random"
        p_insurance = 0.5

        [[seats]]
        strategy = "book_card"

        [[seats]]
        strategy = "random"
    "#;

    fn live_table(text: &str) -> Result<LiveTable, SimError> {
        LiveTable::at_chunk(&parse_single_table(text)?, 0)
    }

    /// Play `rounds` rounds, calling `on_round` with the view and the engine's result.
    fn play(text: &str, rounds: u64, mut on_round: impl FnMut(&TableView, &RoundResult)) {
        let mut live = live_table(text).unwrap();
        let mut view = TableView::new(live.strats.len(), live.table.rules());
        while live.round < rounds {
            let e = live.next_event().unwrap();
            view.apply(&e.event).unwrap();
            // Between rounds the view still shows the finished round.
            if !view.round_over || matches!(e.event, GameEvent::RoundEnd) {
                assert_eq!(view.round, e.round);
            }
            if matches!(e.event, GameEvent::RoundEnd) {
                on_round(&view, live.last_result().unwrap());
            }
        }
    }

    /// A replay and the viewer stop there too, and stay stopped. [FR-ENGINE-012]
    #[test]
    fn an_illegal_play_ends_the_table() {
        #[derive(Clone)]
        struct Splitter;
        impl Strategy for Splitter {
            fn id(&self) -> &str {
                "splitter"
            }
            fn decide(&mut self, _: &bj_core::DecisionView, _: &mut SeatRng) -> Action {
                Action::Split
            }
        }
        let mut live = live_table(MIXED).unwrap();
        live.strats[0] = Box::new(Splitter);
        let error = std::iter::repeat_with(|| live.next_event()).find_map(Result::err).unwrap().to_string();
        assert!(error.contains("strategy splitter at seat 0") && error.contains("chose Split"), "{error}");
        assert_eq!(live.next_event().unwrap_err().to_string(), error);

        // Also if only an oracle beside it finds out. [FR-ENGINE-012]
        for objective in ["round", "shoe"] {
            let mut live = live_table(&format!(
                "[experiment]\nname = 'l'\nrounds = 100\nseed = 1\n[[seats]]\nstrategy = 'oracle_shoe'\n\
                 objective = '{objective}'\n[[seats]]\nstrategy = 'book_card'\n"
            ))
            .unwrap();
            live.strats[1] = Box::new(Splitter);
            let error = std::iter::repeat_with(|| live.next_event()).find_map(Result::err).unwrap().to_string();
            assert!(error.contains("splitter at seat 1") && error.contains("look-ahead") && error.contains("(chunk 0, round "), "{error}");
            assert_eq!(live.next_event().unwrap_err().to_string(), error);
        }
    }

    #[test]
    fn live_table_is_deterministic() {
        // [FR-VIZ-001]
        let mut a = live_table(MIXED).unwrap();
        let mut b = live_table(MIXED).unwrap();
        for _ in 0..5000 {
            let (x, y) = (a.next_event().unwrap(), b.next_event().unwrap());
            assert_eq!(x.round, y.round);
            assert_eq!(format!("{:?}", x.event), format!("{:?}", y.event));
        }
    }

    #[test]
    fn live_table_rounds_match_chunk_zero() {
        // [FR-VIZ-001] The same rounds as chunk 0 of a run (what `replay` regenerates).
        let config = ExperimentConfig::from_toml(MIXED).unwrap();
        let strategies = resolve_seats(&config).unwrap();
        let betting = Betting::from_config(&config).unwrap();
        let chunk =
            run_chunk(&config.rules, &strategies, &betting, config.seed, 0, 2000, None, 1, None, None);

        let mut nets = vec![crate::aggregator::WelfordAccumulator::new(); config.seats.len()];
        play(MIXED, 2000, |_, result| {
            for (i, seat) in result.seats.iter().enumerate() {
                nets[i].push(seat.total_net);
            }
        });
        for (live, run) in nets.iter().zip(&chunk.seat_accumulators) {
            assert_eq!(live.count, run.net.count);
            assert!((live.mean - run.net.mean).abs() < 1e-12);
            assert!((live.variance() - run.net.variance()).abs() < 1e-12);
        }
    }

    #[test]
    fn live_table_reports_invalid_config() {
        // [FR-VIZ-001]
        assert!(live_table("not toml [").is_err());
        let sweep = format!("{MIXED}\n[sweep]\n\"rules.decks\" = [1, 2]\n");
        let err = live_table(&sweep).err().unwrap().to_string();
        assert!(err.contains("[sweep]") && err.contains("one table"), "{err}");
    }

    #[test]
    fn step_yields_engine_events_in_order() {
        // [FR-VIZ-002] Each round's events run from its deal to exactly one RoundEnd.
        let mut live = live_table(MIXED).unwrap();
        let mut round_ends = 0;
        let mut first_of_round = true;
        for _ in 0..20_000 {
            let e = live.next_event().unwrap();
            assert_eq!(e.round, round_ends);
            if first_of_round && !matches!(e.event, GameEvent::Shuffle | GameEvent::Burn { .. }) {
                assert!(matches!(e.event, GameEvent::Deal { to: DealTarget::Seat(0), .. }));
                first_of_round = false;
            }
            if matches!(e.event, GameEvent::RoundEnd) {
                round_ends += 1;
                first_of_round = true;
            }
        }
        assert!(round_ends > 100);
    }

    fn assert_view_matches(view: &TableView, result: &RoundResult) {
        assert!(!view.hole_hidden);
        assert_eq!(view.dealer, result.dealer_cards.to_vec());
        assert_eq!(view.dealer_total, result.dealer_total);
        for (seat, res) in view.seats.iter().zip(&result.seats) {
            assert_eq!(seat.hands.len(), res.hands.len());
            for (h, r) in seat.hands.iter().zip(&res.hands) {
                assert_eq!(h.cards, r.cards.to_vec());
                assert_eq!(h.outcome, Some(r.outcome));
                assert_eq!(h.net, Some(r.net));
                assert_eq!(h.bet, r.bet);
            }
            assert!((seat.total_net.unwrap() - res.total_net).abs() < 1e-12);
            assert_eq!(seat.insurance_net.unwrap_or(0.0), res.insurance_net);
        }
    }

    #[test]
    fn table_view_rebuilds_rounds_from_events() {
        // [FR-VIZ-004] Splits, doubles, surrenders, insurance and even money all occur.
        let (mut splits, mut surrenders, mut insured, mut even_money) = (0, 0, 0, 0);
        play(MIXED, 2000, |view, result| {
            assert_view_matches(view, result);
            for seat in &result.seats {
                splits += seat.hands.iter().filter(|h| h.is_split_hand).count();
                surrenders += seat.hands.iter().filter(|h| h.outcome == Outcome::Surrender).count();
                insured += seat.insured as usize;
                even_money += seat.even_money_taken as usize;
            }
        });
        assert!(splits > 0 && surrenders > 0 && insured > 0 && even_money > 0);
    }

    #[test]
    fn table_view_rebuilds_enhc_rounds() {
        // [FR-VIZ-004] Under ENHC the second dealer card is dealt face up after play.
        let enhc = MIXED.replace("surrender = \"late\"", "hole_card = \"enhc\"");
        play(&enhc, 500, assert_view_matches);
    }

    #[test]
    fn table_view_count_and_shoe_match_engine() {
        // [FR-VIZ-005] One deck dealt deep to seven seats refills mid-round.
        for hole_card in ["us_peek", "enhc"] {
            let text = format!(
                r#"
                [experiment]
                name = "count_test"
                rounds = 3000
                seed = 3
                [rules]
                decks = 1
                penetration = 0.9
                hole_card = "{hole_card}"
                [[seats]]
                strategy = "random"
                p_insurance = 0.5
                [[seats]]
                strategy = "random"
                [[seats]]
                strategy = "random"
                [[seats]]
                strategy = "random"
                [[seats]]
                strategy = "random"
                [[seats]]
                strategy = "random"
                [[seats]]
                strategy = "random"
                "#
            );
            let mut live = live_table(&text).unwrap();
            let mut view = TableView::new(live.strats.len(), live.table.rules());
            let (mut checks, mut refills) = (0, 0);
            while live.round < 3000 {
                let e = live.next_event().unwrap();
                if matches!(e.event, GameEvent::Shuffle) && !view.round_over {
                    refills += 1;
                }
                view.apply(&e.event).unwrap();
                // The engine is ahead of the view until its queued events are applied.
                if live.queue.is_empty() {
                    let counter = live.table.counter();
                    let remaining = live.table.shoe().cards_remaining();
                    assert_eq!(view.running_count, counter.running_count());
                    assert_eq!(view.cards_remaining, remaining);
                    assert_eq!(view.true_count, counter.true_count(remaining));
                    checks += 1;
                }
            }
            assert!(checks > 3000, "{hole_card}: {checks} checks");
            assert!(refills > 0, "{hole_card}: the shoe never refilled mid-round");
        }
    }

    fn view_with_charts(live: &LiveTable) -> TableView {
        let charts = live.charts().into_iter().map(|c| c.map(Arc::new)).collect();
        TableView::new(live.strats.len(), live.table.rules()).with_charts(charts)
    }

    #[test]
    fn chart_plays_match_what_the_seat_was_asked() {
        // [FR-VIZ-008] The cell and action rebuilt from events are those of the
        // view the engine gave the strategy, wrapped strategies included.
        let seats = r#"
            [[seats]]
            strategy = "book_card"
            [[seats]]
            strategy = "basic_computed"
            insurance = "always"
            [[seats]]
            strategy = "noisy"
            base = "basic_computed"
            error_rate = 0.4
            [[seats]]
            strategy = "explore"
            base = "noisy"
            base_params = { base = "book_card", error_rate = 0.4 }
            scope = "all"
            [[seats]]
            strategy = "illustrious_18"
            [[seats]]
            strategy = "random"
            [[seats]]
            strategy = "noisy"
            base = "dealer_mimic"
            error_rate = 0.2
        "#;
        let (mut early_declined, mut by_total, mut surrender_or_split) = (0, 0, 0);
        for rules in [
            "surrender = 'late'\ndouble_after_split = true",
            "surrender = 'early_all'\ndouble_after_split = false\ndealer_hits_soft_17 = true",
            "surrender = 'early_except_ace'\ndouble_after_split = true\nmax_split_hands = 2",
            "surrender = 'none'\ndouble_after_split = false\nmax_split_hands = 1\nhole_card = 'enhc'",
            "surrender = 'late'\nhit_split_aces = true\nresplit_aces = true\ndouble_on = 'ten_eleven'",
        ] {
            let text = format!(
                "[experiment]\nname = 'chart_test'\nrounds = 3000\nseed = 5\n[rules]\n{rules}\n{seats}"
            );
            let mut live = live_table(&text).unwrap();
            let charts = live.charts();
            let has_chart: Vec<bool> = charts.iter().map(|c| c.is_some()).collect();
            assert_eq!(has_chart, [true, true, true, true, true, false, false]);
            let das = live.table.rules().double_after_split;
            let mut view = view_with_charts(&live);

            // What each seat's chart said when it was last asked, and whether a
            // surrender it said to take early was declined.
            let mut asked = vec![None; charts.len()];
            let mut declined = vec![false; charts.len()];
            let mut departures = vec![0; charts.len()];
            while live.round < 3000 {
                if let (true, Some(Step::NeedDecision { seat, view: q, .. })) =
                    (live.queue.is_empty(), &live.step)
                {
                    let answer = charts[*seat].as_ref().map(|c| (c.lookup(q), c.action(q, das)));
                    if !declined[*seat] {
                        asked[*seat] = answer;
                    }
                    declined[*seat] |= live.table.is_early_surrender_offer()
                        && matches!(answer, Some((_, Action::Surrender)));
                }
                // Not `next_event`, which runs on when a declined offer emits nothing.
                if live.queue.is_empty() {
                    live.advance();
                    continue;
                }
                let e = live.next_event().unwrap().event;
                view.apply(&e).unwrap();
                match e {
                    GameEvent::PlayerDecision { seat, hand_idx, action, .. } => {
                        let s = seat as usize;
                        let hand = &view.seats[s].hands[hand_idx as usize];
                        assert_eq!((view.last_seat, view.seats[s].last_hand), (Some(s), Some(hand_idx as usize)));
                        assert_eq!(hand.actions.len(), hand.chart_plays.len());
                        let play = hand.chart_plays.last().unwrap();
                        assert_eq!(play.is_some(), has_chart[s]);
                        if let Some(play) = play {
                            let chart = charts[s].as_ref().unwrap();
                            assert_eq!(asked[s], Some((chart.cell(play.cell), play.action)));
                            assert_eq!(play.departs, play.action != action);
                            departures[s] += play.departs as u32;
                            early_declined += (declined[s] && action != Action::Surrender) as u32;
                            by_total += play.pair_by_total as u32;
                            surrender_or_split += (chart.cell(play.cell) == bj_strategy::CellCode::Rp) as u32;
                        }
                        declined[s] = false;
                    }
                    GameEvent::RoundEnd => declined.fill(false),
                    _ => {}
                }
            }
            assert_eq!(departures[..2], [0, 0], "{rules}: a plain chart never departs from itself");
            assert!(departures[2..5].iter().all(|&d| d > 20), "{rules}: {departures:?}");
        }
        assert!(early_declined > 20 && by_total > 20, "{early_declined} {by_total}");
        assert!(surrender_or_split > 0);
    }

    #[test]
    fn chart_play_names_the_cell() {
        // [FR-VIZ-008]
        let rules = Rules { seats: 1, ..Rules::default() };
        let chart = bj_strategy::book_card();
        let all = AllowedActions::HIT | AllowedActions::STAND | AllowedActions::DOUBLE;
        let play = |cards: [u8; 2], up: u8, allowed: u8, action: Action| {
            let mut view = TableView::new(1, &rules).with_charts(vec![Some(Arc::new(chart.clone()))]);
            let deals = [(DealTarget::Seat(0), cards[0]), (DealTarget::DealerUp, up), (DealTarget::Seat(0), cards[1])];
            for (to, rank) in deals {
                view.apply(&GameEvent::Deal { to, card: Card::new(rank) }).unwrap();
            }
            view.apply(&GameEvent::PlayerDecision {
                seat: 0,
                hand_idx: 0,
                action,
                allowed: AllowedActions::new(allowed),
            })
            .unwrap();
            view.seats[0].hands[0].chart_plays[0].clone()
        };
        let at = |table, row, col| CellRef { table, row, col };
        use bj_core::card::{ACE, EIGHT, FIVE, SEVEN, SIX, TEN};

        // Hard 16 against a ten, hit as the chart says and then not.
        let hit = play([TEN, SIX], TEN, all, Action::Hit).unwrap();
        assert_eq!((hit.cell, hit.departs, hit.pair_by_total), (at(ChartTable::Hard, 12, 8), false, false));
        assert!(play([TEN, SIX], TEN, all, Action::Stand).unwrap().departs);
        // Soft 18 against an ace, and a pair that is split.
        assert_eq!(play([ACE, SEVEN], ACE, all, Action::Hit).unwrap().cell, at(ChartTable::Soft, 6, 9));
        let eights = play([EIGHT, EIGHT], SIX, all | AllowedActions::SPLIT, Action::Split).unwrap();
        assert_eq!((eights.cell, eights.departs), (at(ChartTable::Pairs, 7, 4), false));
        // Fives are played as a ten, and eights as a sixteen when they cannot split.
        let fives = play([FIVE, FIVE], SIX, all | AllowedActions::SPLIT, Action::Double).unwrap();
        assert_eq!((fives.cell, fives.pair_by_total), (at(ChartTable::Hard, 6, 4), true));
        assert_eq!(play([EIGHT, EIGHT], SIX, all, Action::Stand).unwrap().cell, at(ChartTable::Hard, 12, 4));
        // A log from before events said what was allowed.
        assert_eq!(play([TEN, SIX], TEN, 0, Action::Hit), None);
    }

    #[test]
    fn insurance_result_is_shown_from_the_peek_on() {
        // [FR-VIZ-011] And what each seat shows adds up to its round net.
        let mut live = live_table(MIXED).unwrap();
        let mut view = TableView::new(live.strats.len(), live.table.rules());
        let (mut won, mut lost) = (0, 0);
        while live.round < 2000 {
            let e = live.next_event().unwrap().event;
            view.apply(&e).unwrap();
            if let GameEvent::Peek { blackjack } = e {
                for seat in &view.seats {
                    let expected = (seat.insured == Some(true)).then_some(if blackjack { 1.0 } else { -0.5 });
                    assert_eq!(seat.insurance_net, expected);
                    won += (expected == Some(1.0)) as u32;
                    lost += (expected == Some(-0.5)) as u32;
                }
            }
            if matches!(e, GameEvent::RoundEnd) {
                for (seat, result) in view.seats.iter().zip(&live.last_result().unwrap().seats) {
                    let hands: f64 = seat.hands.iter().map(|h| h.net.unwrap()).sum();
                    let shown = hands + seat.insurance_net.unwrap_or(0.0);
                    assert_eq!(seat.total_net, Some(shown));
                    assert!((shown - result.total_net).abs() < 1e-12);
                    assert_eq!(seat.insurance_net.is_some(), result.insured);
                }
            }
        }
        assert!(won > 10 && lost > 10, "{won} won, {lost} lost");
    }

    #[test]
    fn dealer_soft_total_is_marked() {
        // [FR-VIZ-004]
        use bj_core::card::{ACE, SIX, TEN};
        let mut view = TableView::new(1, &Rules::default());
        let deal = |to, rank| GameEvent::Deal { to, card: Card::new(rank) };
        view.apply(&deal(DealTarget::DealerUp, ACE)).unwrap();
        view.apply(&deal(DealTarget::DealerHole, SIX)).unwrap();
        view.apply(&GameEvent::HoleCardRevealed { card: Card::new(SIX) }).unwrap();
        assert_eq!((view.dealer_total, view.dealer_soft), (17, true));
        view.apply(&GameEvent::DealerDraw { card: Card::new(TEN) }).unwrap();
        assert_eq!((view.dealer_total, view.dealer_soft), (17, false));
        view.apply(&GameEvent::RoundEnd).unwrap();
        view.apply(&deal(DealTarget::Seat(0), ACE)).unwrap();
        assert!(!view.dealer_soft);
    }

    #[test]
    fn table_view_hides_hole_card_until_revealed() {
        // [FR-VIZ-004]
        let mut live = live_table(MIXED).unwrap();
        let mut view = TableView::new(live.strats.len(), live.table.rules());
        loop {
            let e = live.next_event().unwrap();
            view.apply(&e.event).unwrap();
            if let GameEvent::Deal { to: DealTarget::DealerHole, .. } = e.event {
                assert!(view.hole_hidden);
                assert_eq!(view.dealer.len(), 1);
                break;
            }
        }
    }
}
