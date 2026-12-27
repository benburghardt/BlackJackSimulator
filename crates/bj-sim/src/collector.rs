//! Collects per-hand and per-decision rows during a chunk. [FR-IO-001] [FR-IO-002]

use bj_core::action::Action;
use bj_core::table::RoundResult;
use bj_core::view::DecisionView;
use bj_strategy::chart::CompiledChart;

use crate::rows::*;

/// Partial decision row, missing final net values that are only known after settlement.
#[derive(Debug, Clone)]
struct PartialDecisionRow {
    chunk_id: u32,
    round_in_chunk: u32,
    seat: u8,
    hand_idx: u8,
    decision_idx: u8,
    strategy_id: String,
    p_total: u8,
    p_soft: bool,
    p_pair: bool,
    p_num_cards: u8,
    p_cards: Vec<u8>,
    dealer_up: u8,
    is_split_hand: bool,
    split_depth: u8,
    allowed_mask: u8,
    action: u8,
    book_action: u8,
    basic_action: u8,
    rc: i16,
    tc: f32,
    cards_remaining: u16,
    remaining_by_rank: [u16; 10],
}

/// Accumulates `HandRow` and `DecisionRow` vecs for one chunk.
pub struct RoundCollector {
    pub hand_rows: Vec<HandRow>,
    pub decision_rows: Vec<DecisionRow>,

    // Per-round transient state:
    partial_decisions: Vec<PartialDecisionRow>,
    round_in_chunk: u32,
    rc_start: i16,
    tc_start: f32,
    cards_remaining_start: u16,
    shoe_id: u32,
    chunk_id: u32,
    config_id: u32,
    collecting_this_round: bool,

    // Book chart for reference column:
    book_chart: CompiledChart,
    das: bool,
    shoe_size: usize,
}

impl RoundCollector {
    /// Create a new collector for one chunk.
    pub fn new(chunk_id: u32, book_chart: CompiledChart, das: bool, shoe_size: usize) -> Self {
        Self {
            hand_rows: Vec::new(),
            decision_rows: Vec::new(),
            partial_decisions: Vec::new(),
            round_in_chunk: 0,
            rc_start: 0,
            tc_start: 0.0,
            cards_remaining_start: 0,
            shoe_id: 0,
            chunk_id,
            config_id: 0,
            collecting_this_round: false,
            book_chart,
            das,
            shoe_size,
        }
    }

    /// Tag every row with the sweep point it belongs to. [FR-RUN-011]
    pub fn with_config_id(mut self, config_id: u32) -> Self {
        self.config_id = config_id;
        self
    }

    /// Call at the start of a round that should be collected.
    pub fn begin_round(
        &mut self,
        round_in_chunk: u32,
        rc: i16,
        tc: f32,
        cards_remaining: usize,
        shoe_id: u32,
    ) {
        self.collecting_this_round = true;
        self.round_in_chunk = round_in_chunk;
        self.rc_start = rc;
        self.tc_start = tc;
        self.cards_remaining_start = cards_remaining as u16;
        self.shoe_id = shoe_id;
        self.partial_decisions.clear();
    }

    /// Call to skip collection for this round.
    pub fn skip_round(&mut self) {
        self.collecting_this_round = false;
    }

    pub fn is_collecting(&self) -> bool {
        self.collecting_this_round
    }

    /// Record a play decision.
    pub fn record_decision(
        &mut self,
        seat: u8,
        hand_idx: u8,
        decision_idx: u8,
        view: &DecisionView,
        action: Action,
        strategy_id: &str,
    ) {
        if !self.collecting_this_round {
            return;
        }

        // Compute book action via chart lookup. [FR-IO-007]
        let splitting_allowed = view.allowed.is_allowed(Action::Split)
            || (view.is_pair && view.num_cards == 2);
        let code = self.book_chart.lookup(view, splitting_allowed);
        let book_action = code.resolve(view.allowed, self.das);

        let remaining_by_rank = remaining_by_value_to_rank(&view.remaining_by_value);

        self.partial_decisions.push(PartialDecisionRow {
            chunk_id: self.chunk_id,
            round_in_chunk: self.round_in_chunk,
            seat,
            hand_idx,
            decision_idx,
            strategy_id: strategy_id.to_string(),
            p_total: view.best_total,
            p_soft: view.is_soft,
            p_pair: view.is_pair,
            p_num_cards: view.num_cards as u8,
            p_cards: view.cards.iter().map(|c| c.value()).collect(),
            dealer_up: view.dealer_up.value(),
            is_split_hand: view.is_split_hand,
            split_depth: view.split_depth,
            allowed_mask: view.allowed.bits(),
            action: action_to_u8(action),
            book_action: action_to_u8(book_action),
            // Not yet wired to basic_computed: currently repeats book_action (see io.md Out of scope).
            basic_action: action_to_u8(book_action),
            rc: view.running_count,
            tc: view.true_count,
            cards_remaining: view.cards_remaining as u16,
            remaining_by_rank,
        });
    }

    /// Record an insurance or even-money decision.
    pub fn record_insurance_decision(
        &mut self,
        seat: u8,
        decision_idx: u8,
        taken: bool,
        is_even_money: bool,
        strategy_id: &str,
        view: &bj_core::view::InsuranceView,
    ) {
        if !self.collecting_this_round {
            return;
        }

        // Insurance/even-money doesn't have a book_action mapping in the chart.
        // We record action=0 for decline, action=1 for accept.
        let action_code = if taken { 1 } else { 0 };
        let remaining_by_rank = remaining_by_value_to_rank(&view.remaining_by_value);

        // Use special decision_idx encoding: insurance decisions use the passed idx.
        let _ = is_even_money; // We don't need to differentiate in the row.

        self.partial_decisions.push(PartialDecisionRow {
            chunk_id: self.chunk_id,
            round_in_chunk: self.round_in_chunk,
            seat,
            hand_idx: 0,
            decision_idx,
            strategy_id: strategy_id.to_string(),
            p_total: view.best_total,
            p_soft: false,
            p_pair: false,
            p_num_cards: view.cards.len() as u8,
            p_cards: view.cards.iter().map(|c| c.value()).collect(),
            dealer_up: view.dealer_up.value(),
            is_split_hand: false,
            split_depth: 0,
            allowed_mask: 0,
            action: action_code,
            book_action: action_code, // no reference for insurance
            basic_action: action_code,
            rc: view.running_count,
            tc: view.true_count,
            cards_remaining: view.cards_remaining as u16,
            remaining_by_rank,
        });
    }

    /// Call after a round completes. Builds HandRow entries and backfills decision nets.
    pub fn finish_round(
        &mut self,
        result: &RoundResult,
        strategy_ids: &[String],
    ) {
        if !self.collecting_this_round {
            return;
        }

        let penetration_start = 1.0 - (self.cards_remaining_start as f32 / self.shoe_size as f32);
        let seats_active = result.seats.len() as u8;

        let dealer_cards: Vec<u8> = result.dealer_cards.iter().map(|c| c.value()).collect();
        let dealer_hole = if result.dealer_cards.len() >= 2 {
            result.dealer_cards[1].value()
        } else {
            0
        };

        // Build hand rows and collect per-seat/hand net for backfill.
        // Map: (seat, hand_idx) -> (hand_net, round_seat_net)
        let mut hand_nets: Vec<(u8, u8, f32, f32)> = Vec::new();

        for (s, seat_result) in result.seats.iter().enumerate() {
            let strategy_id = &strategy_ids[s];

            // Collect the first action for the seat's first hand from partial decisions.
            // Build an action string per hand.
            let mut hand_action_strings: Vec<String> = vec![String::new(); seat_result.hands.len()];
            let mut hand_first_actions: Vec<Option<u8>> = vec![None; seat_result.hands.len()];
            let mut hand_book_first_actions: Vec<Option<u8>> = vec![None; seat_result.hands.len()];

            for pd in &self.partial_decisions {
                if pd.seat == s as u8 && (pd.hand_idx as usize) < seat_result.hands.len() {
                    let hi = pd.hand_idx as usize;
                    // Reconstruct action char from code
                    let ch = match pd.action {
                        0 => 'H',
                        1 => 'S',
                        2 => 'D',
                        3 => 'P',
                        4 => 'R',
                        _ => '?',
                    };
                    hand_action_strings[hi].push(ch);
                    if hand_first_actions[hi].is_none() {
                        hand_first_actions[hi] = Some(pd.action);
                        hand_book_first_actions[hi] = Some(pd.book_action);
                    }
                }
            }

            for (h, hand_result) in seat_result.hands.iter().enumerate() {
                let p_cards: Vec<u8> = hand_result.cards.iter().map(|c| c.value()).collect();
                let p_card1 = p_cards.first().copied().unwrap_or(0);
                let p_card2 = if p_cards.len() >= 2 { p_cards[1] } else { 0 };

                // Compute best_total and is_soft from the final hand
                let hard_total: u8 = p_cards.iter().sum();
                let has_ace = p_cards.contains(&1);
                let best_total = if has_ace && hard_total + 10 <= 21 {
                    hard_total + 10
                } else {
                    hard_total
                };
                let is_soft = has_ace && hard_total + 10 <= 21;

                // Start class is based on first two cards
                let (sc_best, sc_soft, sc_pair) = if p_cards.len() >= 2 {
                    let ht: u8 = p_card1 + p_card2;
                    let sc_has_ace = p_card1 == 1 || p_card2 == 1;
                    let sc_best = if sc_has_ace && ht + 10 <= 21 { ht + 10 } else { ht };
                    let sc_soft = sc_has_ace && ht + 10 <= 21;
                    let sc_pair = p_card1 == p_card2;
                    (sc_best, sc_soft, sc_pair)
                } else {
                    (p_card1, false, false)
                };

                let start_class = compute_start_class(
                    p_card1,
                    p_card2,
                    sc_best,
                    sc_soft,
                    sc_pair,
                    hand_result.is_blackjack,
                    hand_result.is_split_hand,
                );

                let first_action = hand_first_actions.get(h).copied().flatten().unwrap_or(1); // default: Stand
                let book_first_action = hand_book_first_actions.get(h).copied().flatten().unwrap_or(1);
                let actions = hand_action_strings.get(h).cloned().unwrap_or_default();

                hand_nets.push((
                    s as u8,
                    h as u8,
                    hand_result.net as f32,
                    seat_result.total_net as f32,
                ));

                self.hand_rows.push(HandRow {
                    config_id: self.config_id,
                    chunk_id: self.chunk_id,
                    round_in_chunk: self.round_in_chunk,
                    shoe_id: self.shoe_id,
                    seat: s as u8,
                    strategy_id: strategy_id.clone(),
                    hand_idx: h as u8,
                    split_depth: hand_result.split_depth,
                    p_card1,
                    p_card2,
                    p_cards,
                    p_final_total: best_total,
                    p_soft_final: is_soft,
                    dealer_up: result.dealer_cards[0].value(),
                    dealer_hole,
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
                    rc_start: self.rc_start,
                    tc_start: self.tc_start,
                    cards_remaining_start: self.cards_remaining_start,
                    penetration_start,
                    seats_active,
                });
            }
        }

        // Backfill decision rows with hand_net and round_seat_net.
        for pd in self.partial_decisions.drain(..) {
            let (hand_net, round_seat_net) = hand_nets
                .iter()
                .find(|(s, h, _, _)| *s == pd.seat && *h == pd.hand_idx)
                .map(|(_, _, hn, rsn)| (*hn, *rsn))
                .unwrap_or((0.0, 0.0));

            self.decision_rows.push(DecisionRow {
                config_id: self.config_id,
                chunk_id: pd.chunk_id,
                round_in_chunk: pd.round_in_chunk,
                seat: pd.seat,
                hand_idx: pd.hand_idx,
                decision_idx: pd.decision_idx,
                strategy_id: pd.strategy_id,
                p_total: pd.p_total,
                p_soft: pd.p_soft,
                p_pair: pd.p_pair,
                p_num_cards: pd.p_num_cards,
                p_cards: pd.p_cards,
                dealer_up: pd.dealer_up,
                is_split_hand: pd.is_split_hand,
                split_depth: pd.split_depth,
                allowed_mask: pd.allowed_mask,
                action: pd.action,
                book_action: pd.book_action,
                basic_action: pd.basic_action,
                rc: pd.rc,
                tc: pd.tc,
                cards_remaining: pd.cards_remaining,
                remaining_by_rank: pd.remaining_by_rank,
                hand_net,
                round_seat_net,
            });
        }

        self.collecting_this_round = false;
    }

    /// Update the shoe ID (call when a shuffle occurs).
    pub fn set_shoe_id(&mut self, shoe_id: u32) {
        self.shoe_id = shoe_id;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bj_core::card::{Card, NUM_VALUES};
    use bj_core::action::AllowedActions;
    use bj_core::view::DecisionView;
    use bj_strategy::book_card;

    fn make_test_view(cards: &[u8], dealer_up: u8) -> DecisionView {
        let card_objs: Vec<Card> = cards.iter().map(|&r| Card::new(r)).collect();
        let mut hand = bj_core::Hand::new();
        for &c in &card_objs {
            hand.push(c);
        }
        DecisionView {
            cards: card_objs,
            best_total: hand.best_total(),
            hard_total: hand.hard_total(),
            is_soft: hand.is_soft(),
            is_pair: hand.is_pair(),
            num_cards: hand.num_cards(),
            is_split_hand: false,
            split_depth: 0,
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

        let chart = book_card();
        let mut collector = RoundCollector::new(0, chart, true, 312);

        collector.begin_round(0, 0, 0.0, 300, 0);
        assert!(collector.is_collecting());

        let view = make_test_view(&[TEN, SIX], TWO);
        collector.record_decision(0, 0, 0, &view, Action::Hit, "book_card");

        let result = RoundResult {
            seats: vec![SeatResult {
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

        collector.finish_round(&result, &["book_card".to_string()]);

        assert_eq!(collector.hand_rows.len(), 1);
        assert_eq!(collector.decision_rows.len(), 1);
        assert_eq!(collector.hand_rows[0].outcome, outcome_to_u8(Outcome::Bust));
        assert!((collector.decision_rows[0].hand_net - (-1.0)).abs() < 1e-6);
    }
}
