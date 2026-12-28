//! Collects per-hand, per-decision and per-bet rows during a chunk. [FR-IO-001] [FR-IO-002]

use std::sync::Arc;

use bj_core::action::Action;
use bj_core::card::NUM_VALUES;
use bj_core::table::{RoundResult, SeatResult, Stake};
use bj_core::view::{DecisionView, InsuranceView};
use bj_core::Rules;
use bj_strategy::counter_ev::CounterEv;
use bj_strategy::{BetLimits, RoundEv};

use crate::reference::ReferenceCharts;
use crate::rows::*;
use crate::seed::fold;

/// The table just before a round's deal.
#[derive(Debug, Clone, Copy)]
pub struct RoundStart {
    pub round_in_chunk: u32,
    pub shoe_id: u32,
    pub running_count: i16,
    pub true_count: f32,
    pub cards_remaining: usize,
    pub remaining_by_value: [u16; NUM_VALUES],
    pub limits: BetLimits,
    /// Session within the chunk and round within the session; `None` without a
    /// bankroll. [FR-BET-006]
    pub session: Option<(u32, u32)>,
    /// Rounds a session lasts at most.
    pub session_rounds: Option<u32>,
}

/// One seat's decisions so far this round, enough to link them.
#[derive(Debug, Clone, Default)]
struct SeatTrail {
    /// Rows of this seat's decisions, in order.
    rows: Vec<usize>,
    /// For each hand the seat holds now, the last decision that led to it.
    last: Vec<Option<u8>>,
}

/// The feature columns of a play decision, or with `early_offer` of an early
/// surrender offer. Whatever shows decisions to a player outside the simulator
/// uses these too, so that both see the same. [FR-IO-020] [FR-RUN-017]
pub fn play_features(hand_idx: usize, view: &DecisionView, early_offer: bool, stake: Stake) -> DecisionRow {
    DecisionRow {
        hand_idx: hand_idx as u8,
        decision_kind: if early_offer { DecisionKind::EarlySurrender } else { DecisionKind::Play },
        p_total: view.best_total,
        p_soft: view.is_soft,
        p_pair: view.is_pair,
        p_num_cards: view.num_cards as u8,
        p_cards: view.cards.iter().map(|c| c.value()).collect(),
        is_split_hand: view.is_split_hand,
        split_depth: view.split_depth,
        num_hands: view.num_hands,
        dealer_up: view.dealer_up.value(),
        allowed_mask: if early_offer { EARLY_SURRENDER_MASK } else { view.allowed.bits() as u16 },
        initial_bet: stake.bet as f32,
        bankroll_start: finite(stake, stake.bankroll),
        extra_bets: finite(stake, view.extra_bets as f32),
        rc: view.running_count,
        tc: view.true_count,
        cards_remaining: view.cards_remaining as u16,
        remaining_by_rank: remaining_by_value_to_rank(&view.remaining_by_value),
        ..DecisionRow::default()
    }
}

/// The feature columns of an insurance or even-money offer. [FR-IO-020] [FR-RUN-017]
pub fn insurance_features(view: &InsuranceView, is_even_money: bool, stake: Stake) -> DecisionRow {
    let p_cards: Vec<u8> = view.cards.iter().map(|c| c.value()).collect();
    DecisionRow {
        hand_idx: 0,
        decision_kind: if is_even_money { DecisionKind::EvenMoney } else { DecisionKind::Insurance },
        p_total: view.best_total,
        p_soft: view.best_total > p_cards.iter().sum(),
        p_pair: p_cards.len() == 2 && p_cards[0] == p_cards[1],
        p_num_cards: p_cards.len() as u8,
        p_cards,
        num_hands: 1,
        dealer_up: view.dealer_up.value(),
        allowed_mask: if is_even_money { EVEN_MONEY_MASK } else { INSURANCE_MASK },
        initial_bet: stake.bet as f32,
        bankroll_start: finite(stake, stake.bankroll),
        extra_bets: finite(stake, ((stake.bankroll - stake.bet) / stake.bet) as f32),
        rc: view.running_count,
        tc: view.true_count,
        cards_remaining: view.cards_remaining as u16,
        remaining_by_rank: remaining_by_value_to_rank(&view.remaining_by_value),
        ..DecisionRow::default()
    }
}

/// Accumulates `HandRow`, `DecisionRow` and `BetRow` vecs for one chunk.
pub struct RoundCollector {
    pub hand_rows: Vec<HandRow>,
    pub decision_rows: Vec<DecisionRow>,
    pub bet_rows: Vec<BetRow>,

    chunk_id: u32,
    config_id: u32,
    chunk_seed: u64,
    strategy_ids: Vec<Arc<str>>,
    table_sees_hidden: bool,
    wants_hands: bool,
    wants_decisions: bool,
    wants_bets: bool,

    // Per-round state:
    round: Option<RoundStart>,
    fold: u8,
    stakes: Vec<Stake>,
    trails: Vec<SeatTrail>,
    /// What this round was worth before its deal.
    round_value: Option<f32>,

    refs: ReferenceCharts,
    /// Values every legal action, when asked for. [FR-IO-022]
    counter_ev: Option<CounterEv>,
    /// Values every round before its deal, when asked for. [FR-IO-030]
    round_ev: Option<RoundEv>,
    shoe_size: usize,
}

impl RoundCollector {
    /// Create a new collector for one chunk.
    pub fn new(chunk_id: u32, refs: ReferenceCharts, shoe_size: usize) -> Self {
        Self {
            hand_rows: Vec::new(),
            decision_rows: Vec::new(),
            bet_rows: Vec::new(),
            chunk_id,
            config_id: 0,
            chunk_seed: 0,
            strategy_ids: Vec::new(),
            table_sees_hidden: false,
            wants_hands: true,
            wants_decisions: true,
            wants_bets: false,
            round: None,
            fold: 0,
            stakes: Vec::new(),
            trails: Vec::new(),
            round_value: None,
            refs,
            counter_ev: None,
            round_ev: None,
            shoe_size,
        }
    }

    /// Tag every row with the sweep point it belongs to. [FR-RUN-011]
    pub fn with_config_id(mut self, config_id: u32) -> Self {
        self.config_id = config_id;
        self
    }

    /// Leave `hand_rows` empty, which saves time when nobody reads them.
    pub fn without_hands(mut self) -> Self {
        self.wants_hands = false;
        self
    }

    /// Also record the perfect counter's EV of every legal action. [FR-IO-022]
    pub fn with_counter_ev(mut self, rules: &Rules) -> Self {
        self.counter_ev = Some(CounterEv::new(rules));
        self
    }

    /// Also fill `bet_rows`, with what each round is worth if given the rules, which
    /// must be ones `RoundEv` takes. [FR-IO-030]
    pub fn with_bets(mut self, value_under: Option<&Rules>) -> Self {
        self.wants_bets = true;
        self.round_ev = value_under.map(|rules| RoundEv::new(rules).expect("checked with the config"));
        self
    }

    /// Leave `decision_rows` empty, and so `hand_rows` too, which are made from them.
    pub fn without_decisions(mut self) -> Self {
        self.wants_decisions = false;
        self.wants_hands = false;
        self
    }

    /// Call before the chunk's first round. `table_sees_hidden` tells whether any
    /// seat sees the hole card or the shoe.
    pub fn begin_chunk(&mut self, chunk_seed: u64, strategy_ids: &[String], table_sees_hidden: bool) {
        self.chunk_seed = chunk_seed;
        self.strategy_ids = strategy_ids.iter().map(|id| id.as_str().into()).collect();
        self.table_sees_hidden = table_sees_hidden;
    }

    /// Call at the start of a round that should be collected.
    pub fn begin_round(&mut self, start: RoundStart) {
        // Rows that share cards or a bankroll must not end up on both sides of a
        // split of this run into training and validation data. A session starts
        // with a fresh shoe, so its rounds share cards with no other. [FR-IO-020]
        let unit = start.session.map_or(start.shoe_id, |(session, _)| session);
        self.fold = fold(self.chunk_seed, unit);
        self.round_value = self.round_ev.as_mut().map(|ev| ev.value(&start.remaining_by_value) as f32);
        self.round = Some(start);
    }

    /// Call once the bets are placed, before the first decision. [FR-IO-019]
    pub fn set_stakes(&mut self, stakes: &[Stake]) {
        self.stakes.clear();
        self.stakes.extend_from_slice(stakes);
        self.trails.resize_with(stakes.len(), SeatTrail::default);
        for trail in &mut self.trails {
            trail.rows.clear();
            trail.last.clear();
            trail.last.push(None);
        }
    }

    /// Call to skip collection for this round.
    pub fn skip_round(&mut self) {
        self.round = None;
    }

    pub fn is_collecting(&self) -> bool {
        self.round.is_some()
    }

    /// Record a play decision, or with `early_offer` the answer to an early
    /// surrender offer, where any action but `Surrender` declines. `probability`
    /// is the chance the strategy had of picking `action`. [FR-IO-019] [FR-IO-020]
    pub fn record_decision(
        &mut self,
        seat: usize,
        hand_idx: usize,
        view: &DecisionView,
        action: Action,
        probability: f64,
        early_offer: bool,
    ) {
        if !self.wants_decisions {
            return;
        }
        let code = |action| if early_offer { early_surrender_to_u8(action) } else { action_to_u8(action) };
        let evs = self.counter_ev.as_mut().map(|ev| {
            let values = ev.action_values(view);
            let ev_of = |action| values.get(action).map(|v| v as f32);
            if early_offer {
                let declined = Action::ALL.into_iter().filter(|a| *a != Action::Surrender);
                ActionEvs {
                    surrender: ev_of(Action::Surrender),
                    decline: declined.filter_map(ev_of).reduce(f32::max),
                    ..ActionEvs::default()
                }
            } else {
                ActionEvs {
                    hit: ev_of(Action::Hit),
                    stand: ev_of(Action::Stand),
                    double: ev_of(Action::Double),
                    split: ev_of(Action::Split),
                    surrender: ev_of(Action::Surrender),
                    ..ActionEvs::default()
                }
            }
        });
        self.push_decision(seat, DecisionRow {
            action: code(action),
            action_prob: probability as f32,
            book_action: code(self.refs.book_action(view)),
            basic_action: code(self.refs.basic_action(view)),
            evs: evs.unwrap_or_default(),
            ..play_features(hand_idx, view, early_offer, self.stakes[seat])
        });
    }

    /// Record an insurance or even-money answer. `probability` is the chance the
    /// strategy had of giving it. [FR-IO-002] [FR-IO-020]
    pub fn record_insurance_decision(
        &mut self,
        seat: usize,
        view: &InsuranceView,
        taken: bool,
        is_even_money: bool,
        probability: f64,
    ) {
        if !self.wants_decisions {
            return;
        }
        // Neither reference chart takes either bet. [FR-IO-007] [FR-IO-017]
        let declined = insurance_to_u8(is_even_money, false);
        let evs = self.counter_ev.as_ref().map(|ev| {
            let (decline, take) = ev.insurance_values(view, is_even_money);
            ActionEvs { decline: Some(decline as f32), take: Some(take as f32), ..ActionEvs::default() }
        });
        self.push_decision(seat, DecisionRow {
            action: insurance_to_u8(is_even_money, taken),
            action_prob: probability as f32,
            book_action: declined,
            basic_action: declined,
            evs: evs.unwrap_or_default(),
            ..insurance_features(view, is_even_money, self.stakes[seat])
        });
    }

    /// Fill in the columns every kind of decision shares, and link the row to the
    /// decision it follows from.
    fn push_decision(&mut self, seat: usize, row: DecisionRow) {
        let Some(start) = self.round else { return };
        let trail = &mut self.trails[seat];
        let idx = trail.rows.len() as u8;
        let hand = row.hand_idx as usize;
        let previous = trail.last[hand].replace(idx);
        // The engine puts the new hand right after the one that was split.
        if row.decision_kind == DecisionKind::Play && row.action == action_to_u8(Action::Split) {
            trail.last.insert(hand + 1, Some(idx));
        }
        trail.rows.push(self.decision_rows.len());
        self.decision_rows.push(DecisionRow {
            config_id: self.config_id,
            chunk_id: self.chunk_id,
            shoe_id: start.shoe_id,
            session_in_chunk: start.session.map(|(session, _)| session),
            round_in_chunk: start.round_in_chunk,
            seat: seat as u8,
            decision_idx: idx,
            prev_decision_idx: previous,
            fold: self.fold,
            strategy_id: self.strategy_ids[seat].clone(),
            table_sees_hidden: self.table_sees_hidden,
            ..row
        });
    }

    /// Call after a round completes. Builds the hand rows and fills in the
    /// outcomes of the round's decisions.
    pub fn finish_round(&mut self, result: &RoundResult) {
        let Some(start) = self.round.take() else { return };

        for (s, seat_result) in result.seats.iter().enumerate() {
            self.fill_outcomes(s, seat_result);
        }
        if self.wants_hands {
            self.push_hands(start, result);
        }
        if self.wants_bets {
            self.push_bets(start, result);
        }
    }

    /// The bet rows of a round. A seat that sat it out by choice has one with a bet of
    /// 0, and a ruined one, which had no choice, has none. [FR-IO-030] [FR-BET-016]
    fn push_bets(&mut self, start: RoundStart, result: &RoundResult) {
        let penetration_start = 1.0 - (start.cards_remaining as f32 / self.shoe_size as f32);
        let seats_active = self.stakes.iter().filter(|stake| stake.bet > 0.0).count() as u8;
        let asked = |stake: &Stake| stake.bet > 0.0 || stake.sits_out_by_choice();
        for (seat, stake) in self.stakes.iter().enumerate().filter(|(_, stake)| asked(stake)) {
            self.bet_rows.push(BetRow {
                config_id: self.config_id,
                chunk_id: self.chunk_id,
                shoe_id: start.shoe_id,
                session_in_chunk: start.session.map(|(session, _)| session),
                round_in_session: start.session.map(|(_, round)| round),
                round_in_chunk: start.round_in_chunk,
                seat: seat as u8,
                fold: self.fold,
                table_sees_hidden: self.table_sees_hidden,
                strategy_id: self.strategy_ids[seat].clone(),
                min_bet: start.limits.min,
                max_bet: start.limits.max,
                bankroll_start: finite(*stake, stake.bankroll),
                rounds_left: start.session.zip(start.session_rounds).map(|((_, round), all)| all - round),
                rc_start: start.running_count,
                tc_start: start.true_count,
                cards_remaining_start: start.cards_remaining as u16,
                penetration_start,
                remaining_by_rank: remaining_by_value_to_rank(&start.remaining_by_value),
                seats_active,
                initial_bet: stake.bet as f32,
                round_ev: self.round_value,
                net: result.seats[seat].total_net as f32,
            });
        }
    }

    /// The hand rows of a round. [FR-IO-001]
    fn push_hands(&mut self, start: RoundStart, result: &RoundResult) {
        let penetration_start = 1.0 - (start.cards_remaining as f32 / self.shoe_size as f32);
        let seats_active = result.seats.iter().filter(|s| !s.hands.is_empty()).count() as u8;
        let dealer_cards: Vec<u8> = result.dealer_cards.iter().map(|c| c.value()).collect();

        for (s, seat_result) in result.seats.iter().enumerate() {
            let mut plays = vec![(String::new(), None); seat_result.hands.len()];
            for &row in &self.trails[s].rows {
                let d = &self.decision_rows[row];
                // Insurance, even-money and early-surrender answers are not
                // plays, except for a surrender that was taken. [FR-IO-001]
                if let Some(action) = Action::ALL.get(d.action as usize) {
                    let (letters, first) = &mut plays[d.hand_idx as usize];
                    letters.push(action_to_char(*action));
                    first.get_or_insert((d.action, d.book_action));
                }
            }

            let stake = self.stakes[s];
            for (h, hand_result) in seat_result.hands.iter().enumerate() {
                let p_cards: Vec<u8> = hand_result.cards.iter().map(|c| c.value()).collect();
                let p_card1 = p_cards.first().copied().unwrap_or(0);
                let p_card2 = p_cards.get(1).copied().unwrap_or(0);
                let (p_final_total, p_soft_final) = best_total(&p_cards);
                // Start class is based on first two cards
                let (start_total, start_soft) = best_total(&p_cards[..p_cards.len().min(2)]);
                let start_class = compute_start_class(
                    p_card1,
                    p_card2,
                    start_total,
                    start_soft,
                    p_card1 == p_card2,
                    hand_result.is_blackjack,
                    hand_result.is_split_hand,
                );
                let (actions, first) = std::mem::take(&mut plays[h]);
                let (first_action, book_first_action) = first.unwrap_or((NO_ACTION, NO_ACTION));

                self.hand_rows.push(HandRow {
                    config_id: self.config_id,
                    chunk_id: self.chunk_id,
                    shoe_id: start.shoe_id,
                    session_in_chunk: start.session.map(|(session, _)| session),
                    round_in_session: start.session.map(|(_, round)| round),
                    round_in_chunk: start.round_in_chunk,
                    seat: s as u8,
                    hand_idx: h as u8,
                    fold: self.fold,
                    table_sees_hidden: self.table_sees_hidden,
                    strategy_id: self.strategy_ids[s].clone(),
                    initial_bet: stake.bet as f32,
                    bankroll_start: stake.bankroll.is_finite().then_some(stake.bankroll),
                    split_depth: hand_result.split_depth,
                    p_card1,
                    p_card2,
                    p_cards,
                    p_final_total,
                    p_soft_final,
                    dealer_up: dealer_cards[0],
                    dealer_hole: dealer_cards.get(1).copied().unwrap_or(0),
                    dealer_cards: dealer_cards.clone(),
                    dealer_final_total: result.dealer_total,
                    dealer_bust: result.dealer_total > 21,
                    dealer_bj: result.dealer_blackjack,
                    start_class,
                    actions,
                    first_action,
                    doubled: hand_result.doubled,
                    surrendered: hand_result.surrendered,
                    is_bj: hand_result.is_blackjack,
                    // Once per seat, so that summing rows does not double-count. [FR-IO-001]
                    insured: h == 0 && seat_result.insured,
                    insurance_net: if h == 0 { seat_result.insurance_net as f32 } else { 0.0 },
                    bet: hand_result.bet as f32,
                    net: hand_result.net as f32,
                    outcome: outcome_to_u8(hand_result.outcome),
                    book_first_action,
                    rc_start: start.running_count,
                    tc_start: start.true_count,
                    cards_remaining_start: start.cards_remaining as u16,
                    penetration_start,
                    seats_active,
                });
            }
        }
    }

    /// The outcome columns of one seat's decisions. [FR-IO-020]
    ///
    /// A decision's reward is what was settled before any further decision: the
    /// nets of the hands it was the last to touch, and the insurance bet. Its
    /// return adds the returns of the decisions that follow from it, so that of a
    /// split covers every hand it made.
    fn fill_outcomes(&mut self, seat: usize, result: &SeatResult) {
        let trail = &self.trails[seat];
        let mut rewards = vec![0.0; trail.rows.len()];
        for (hand, last) in result.hands.iter().zip(&trail.last) {
            if let Some(last) = last {
                rewards[*last as usize] += hand.net;
            }
        }
        for (reward, &row) in rewards.iter_mut().zip(&trail.rows) {
            if self.decision_rows[row].decision_kind == DecisionKind::Insurance {
                *reward += result.insurance_net;
            }
        }
        let mut returns = rewards.clone();
        let mut continued = vec![false; returns.len()];
        for (i, &row) in trail.rows.iter().enumerate().rev() {
            let d = &mut self.decision_rows[row];
            if let Some(previous) = d.prev_decision_idx {
                returns[previous as usize] += returns[i];
                continued[previous as usize] = true;
            }
            d.out_reward = (rewards[i] / result.bet) as f32;
            d.out_return = (returns[i] / result.bet) as f32;
            d.out_terminal = !continued[i];
            d.out_round_done = i + 1 == trail.rows.len();
            d.out_hand_net = result.hands[d.hand_idx as usize].net as f32;
            d.out_seat_net = result.total_net as f32;
        }
    }
}

/// `value` for a seat with a bankroll; without one the funds are unlimited.
fn finite<T>(stake: Stake, value: T) -> Option<T> {
    stake.bankroll.is_finite().then_some(value)
}

/// Best total of these card values, and whether it is soft.
fn best_total(cards: &[u8]) -> (u8, bool) {
    let hard: u8 = cards.iter().sum();
    let soft = cards.contains(&1) && hard + 10 <= 21;
    (if soft { hard + 10 } else { hard }, soft)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bj_core::card::{Card, NUM_VALUES};
    use bj_core::action::AllowedActions;
    use bj_core::view::DecisionView;

    fn make_test_view(cards: &[u8], dealer_up: u8) -> DecisionView {
        let card_objs: Vec<Card> = cards.iter().map(|&r| Card::new(r)).collect();
        let mut hand = bj_core::Hand::new();
        for &c in &card_objs {
            hand.push(c);
        }
        DecisionView {
            cards: card_objs.into(),
            best_total: hand.best_total(),
            hard_total: hand.hard_total(),
            is_soft: hand.is_soft(),
            is_pair: hand.is_pair(),
            num_cards: hand.num_cards(),
            is_split_hand: false,
            split_depth: 0,
            num_hands: 1,
            extra_bets: f64::INFINITY,
            dealer_up: Card::new(dealer_up),
            allowed: AllowedActions::new(AllowedActions::HIT | AllowedActions::STAND),
            cards_remaining: 300,
            remaining_by_value: [0; NUM_VALUES],
            running_count: 0,
            true_count: 0.0,
            hole_card: None,
        }
    }

    #[test]
    fn collector_record_and_finish() {
        use bj_core::card::*;
        use bj_core::event::Outcome;
        use bj_core::table::{HandResult, SeatResult, RoundResult};
        use smallvec::smallvec;

        let refs = ReferenceCharts::for_rules(&bj_core::Rules::default());
        let mut collector = RoundCollector::new(0, refs, 312);

        collector.begin_chunk(1, &["book_card".to_string()], false);
        collector.begin_round(RoundStart {
            round_in_chunk: 0,
            shoe_id: 0,
            running_count: 0,
            true_count: 0.0,
            cards_remaining: 300,
            remaining_by_value: [0; NUM_VALUES],
            limits: BetLimits::default(),
            session: None,
            session_rounds: None,
        });
        collector.set_stakes(&[Stake::UNIT]);
        assert!(collector.is_collecting());

        let view = make_test_view(&[TEN, SIX], TWO);
        collector.record_decision(0, 0, &view, Action::Hit, 1.0, false);

        let result = RoundResult {
            seats: smallvec![SeatResult {
                bet: 1.0,
                hands: smallvec![HandResult {
                    outcome: Outcome::Bust,
                    net: -1.0,
                    cards: smallvec![Card::new(TEN), Card::new(SIX), Card::new(TEN)],
                    bet: 1.0,
                    doubled: false,
                    surrendered: false,
                    is_split_hand: false,
                    split_depth: 0,
                    is_blackjack: false,
                }],
                insurance_net: 0.0,
                even_money_taken: false,
                insured: false,
                total_net: -1.0,
            }],
            dealer_cards: smallvec![Card::new(TWO), Card::new(TEN)],
            dealer_total: 12,
            dealer_blackjack: false,
            shuffled: false,
        };

        collector.finish_round(&result);

        assert_eq!(collector.hand_rows.len(), 1);
        assert_eq!(collector.decision_rows.len(), 1);
        assert_eq!(collector.hand_rows[0].outcome, outcome_to_u8(Outcome::Bust));
        let d = &collector.decision_rows[0];
        assert_eq!((d.out_hand_net, d.out_reward, d.out_return), (-1.0, -1.0, -1.0));
        assert!(d.out_terminal && d.out_round_done);
    }
}
