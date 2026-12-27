//! A live table for the Phase 2 visualizer (SPEC §15).
//!
//! `LiveTable` plays an experiment's table one event at a time; `TableView`
//! rebuilds what a viewer draws from those events alone, so a replayed event
//! log can be drawn by the same code. Neither knows about Tauri.

use std::collections::VecDeque;

use rand::SeedableRng;
use rand_xoshiro::Xoshiro256PlusPlus;
use serde::{Deserialize, Serialize};

use bj_core::rules::HoleCardRule;
use bj_core::card::NUM_RANKS;
use bj_core::{
    settle, Action, Card, DealTarget, Decision, GameEvent, Hand, HiLoCounter, Observer, Outcome,
    RoundResult, Rules, Step, Table,
};
use bj_strategy::{SeatRng, Strategy};

use crate::betting::Betting;
use crate::chunk::wire_privileges;
use crate::config::ExperimentConfig;
use crate::error::SimError;
use crate::resolve::resolve_seats;
use crate::seed::{derive_chunk_seed, derive_point_seed, splitmix64};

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
        let seat_rngs = (0..strats.len())
            .map(|i| Xoshiro256PlusPlus::seed_from_u64(splitmix64(seed.wrapping_add(i as u64 + 1))))
            .collect();
        let mut shoe_rng = Xoshiro256PlusPlus::seed_from_u64(seed);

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

    /// The result of the last round whose `RoundEnd` has been handed out.
    pub fn last_result(&self) -> Option<&RoundResult> {
        self.last_result.as_ref()
    }

    /// The next event, playing the table forward as far as needed. [FR-VIZ-002]
    pub fn next_event(&mut self) -> LiveEvent {
        while self.queue.is_empty() {
            self.advance();
        }
        let event = self.queue.pop_front().expect("queue is not empty");
        let live = LiveEvent { chunk: self.chunk, round: self.round, event };
        if matches!(live.event, GameEvent::RoundEnd) {
            self.last_result = self.pending_result.take();
            self.round += 1;
        }
        live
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
            Some(Step::NeedDecision { seat, mut view, .. }) => {
                wire_privileges(&self.table, &mut self.strats, &self.seat_rngs, seat, &mut view.hole_card);
                let action = self.strats[seat].decide(&view, &mut self.seat_rngs[seat]);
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

/// One player hand as a viewer draws it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct HandView {
    pub cards: Vec<Card>,
    pub total: u8,
    pub soft: bool,
    /// Decisions taken on this hand, in order.
    pub actions: Vec<Action>,
    pub outcome: Option<Outcome>,
    pub net: Option<f64>,
}

impl HandView {
    fn push(&mut self, card: Card) {
        self.cards.push(card);
        self.recompute();
    }

    fn recompute(&mut self) {
        let mut hand = Hand::new();
        for &c in &self.cards {
            hand.push(c);
        }
        self.total = hand.best_total();
        self.soft = hand.is_soft();
    }
}

/// One seat as a viewer draws it.
#[derive(Debug, Clone, Serialize)]
pub struct SeatView {
    /// The initial bet; 0 when the seat sits the round out. [FR-BET-001]
    pub bet: f64,
    pub hands: Vec<HandView>,
    /// `Some` once the seat was offered insurance.
    pub insured: Option<bool>,
    /// `Some` once the seat was offered even money.
    pub even_money: Option<bool>,
    /// Set at the round's end when the seat was insured.
    pub insurance_net: Option<f64>,
    /// Hands plus insurance; set at the round's end.
    pub total_net: Option<f64>,
}

impl Default for SeatView {
    fn default() -> Self {
        // A bet of one unit has no event.
        SeatView { bet: 1.0, hands: Vec::new(), insured: None, even_money: None, insurance_net: None, total_net: None }
    }
}

/// What a viewer draws, rebuilt from `GameEvent`s alone. [FR-VIZ-004]
#[derive(Debug, Clone, Serialize)]
pub struct TableView {
    /// Index of the round shown, from 0.
    pub round: u64,
    /// Face-up dealer cards, in the order they were dealt or revealed.
    pub dealer: Vec<Card>,
    pub dealer_total: u8,
    /// A face-down hole card is on the table.
    pub hole_hidden: bool,
    pub seats: Vec<SeatView>,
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
    started: bool,
    /// Bets placed for the round about to be dealt, by seat. The view keeps
    /// showing the finished round until the first card.
    #[serde(skip)]
    next_bets: Vec<(usize, f64)>,
    /// The hand a split decision was taken on, until its `Split` event.
    #[serde(skip)]
    pending_split: Option<(usize, usize)>,
}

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
            hole_hidden: false,
            seats: vec![SeatView::default(); num_seats],
            round_over: true,
            shuffles: 0,
            running_count: 0,
            true_count: 0.0,
            cards_remaining: total_cards,
            counter: HiLoCounter::new(),
            total_cards,
            enhc: rules.hole_card == HoleCardRule::Enhc,
            started: false,
            next_bets: Vec::new(),
            pending_split: None,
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
            GameEvent::InsuranceTaken { seat, taken } => self.seats[seat as usize].insured = Some(taken),
            GameEvent::EvenMoneyTaken { seat, taken } => self.seats[seat as usize].even_money = Some(taken),
            GameEvent::Peek { .. } => {}
            GameEvent::PlayerDecision { seat, hand_idx, action } => {
                let (s, h) = (seat as usize, hand_idx as usize);
                self.hand_mut(s, h).actions.push(action);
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
                let mut new_hand = HandView::default();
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

    /// Reject events that name a seat, card or split that cannot be drawn.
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
        if self.started {
            self.round += 1;
        }
        self.started = true;
        self.round_over = false;
        self.dealer.clear();
        self.dealer_total = 0;
        self.hole_hidden = false;
        self.pending_split = None;
        for seat in &mut self.seats {
            *seat = SeatView::default();
        }
        for (seat, bet) in self.next_bets.drain(..) {
            self.seats[seat].bet = bet;
        }
    }

    fn finish_round(&mut self) {
        self.round_over = true;
        let dealer_bj = self.dealer.len() >= 2 && {
            let mut first_two = Hand::new();
            first_two.push(self.dealer[0]);
            first_two.push(self.dealer[1]);
            first_two.is_blackjack()
        };
        for seat in &mut self.seats {
            let insurance =
                (seat.insured == Some(true)).then(|| settle::settle_insurance(seat.bet, dealer_bj));
            let hands: f64 = seat.hands.iter().filter_map(|h| h.net).sum();
            seat.insurance_net = insurance;
            seat.total_net = Some(hands + insurance.unwrap_or(0.0));
        }
    }

    fn dealer_push(&mut self, card: Card) {
        self.dealer.push(card);
        let mut hand = Hand::new();
        for &c in &self.dealer {
            hand.push(c);
        }
        self.dealer_total = hand.best_total();
    }

    fn hand_mut(&mut self, seat: usize, hand_idx: usize) -> &mut HandView {
        let hands = &mut self.seats[seat].hands;
        if hands.len() <= hand_idx {
            hands.resize(hand_idx + 1, HandView::default());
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
            let e = live.next_event();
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

    #[test]
    fn live_table_is_deterministic() {
        // [FR-VIZ-001]
        let mut a = live_table(MIXED).unwrap();
        let mut b = live_table(MIXED).unwrap();
        for _ in 0..5000 {
            let (x, y) = (a.next_event(), b.next_event());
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
            let e = live.next_event();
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
                let e = live.next_event();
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

    #[test]
    fn table_view_hides_hole_card_until_revealed() {
        // [FR-VIZ-004]
        let mut live = live_table(MIXED).unwrap();
        let mut view = TableView::new(live.strats.len(), live.table.rules());
        loop {
            let e = live.next_event();
            view.apply(&e.event).unwrap();
            if let GameEvent::Deal { to: DealTarget::DealerHole, .. } = e.event {
                assert!(view.hole_hidden);
                assert_eq!(view.dealer.len(), 1);
                break;
            }
        }
    }
}
