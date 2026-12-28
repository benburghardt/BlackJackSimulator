//! Row structs for per-hand, per-decision and per-bet data output. [FR-IO-001] [FR-IO-002]

use std::sync::Arc;

use bj_core::action::Action;
use bj_core::event::Outcome;

/// One row per player hand (split hands each get their own row). What each column
/// means is in SPEC §9.1. `run_id` is added by the writer. [FR-IO-023]
#[derive(Debug, Clone)]
pub struct HandRow {
    pub config_id: u32,
    pub chunk_id: u32,
    pub shoe_id: u32,
    /// `None` without a bankroll, as are the other optional money columns.
    /// [FR-IO-019]
    pub session_in_chunk: Option<u32>,
    pub round_in_session: Option<u32>,
    pub round_in_chunk: u32,
    pub seat: u8,
    pub hand_idx: u8,
    pub fold: u8,
    pub table_sees_hidden: bool,
    pub strategy_id: Arc<str>,
    pub initial_bet: f32,
    pub bankroll_start: Option<f64>,
    pub split_depth: u8,
    pub p_card1: u8,
    pub p_card2: u8,
    pub p_cards: Vec<u8>,
    pub p_final_total: u8,
    pub p_soft_final: bool,
    pub dealer_up: u8,
    pub dealer_hole: u8,
    pub dealer_cards: Vec<u8>,
    pub dealer_final_total: u8,
    pub dealer_bust: bool,
    pub dealer_bj: bool,
    pub start_class: String,
    pub actions: String,
    /// Code from [`action_to_u8`], or [`NO_ACTION`].
    pub first_action: u8,
    pub doubled: bool,
    pub surrendered: bool,
    pub is_bj: bool,
    pub insured: bool,
    pub insurance_net: f32,
    pub bet: f32,
    pub net: f32,
    pub outcome: u8,
    /// Code from [`action_to_u8`], or [`NO_ACTION`].
    pub book_first_action: u8,
    pub rc_start: i16,
    pub tc_start: f32,
    pub cards_remaining_start: u16,
    pub penetration_start: f32,
    pub seats_active: u8,
}

/// One row per bet, for a seat and round. All but the net was known before the
/// deal. What each column means is in SPEC §9.5. `run_id` is added by the writer.
/// [FR-IO-030]
#[derive(Debug, Clone)]
pub struct BetRow {
    pub config_id: u32,
    pub chunk_id: u32,
    pub shoe_id: u32,
    pub session_in_chunk: Option<u32>,
    pub round_in_session: Option<u32>,
    pub round_in_chunk: u32,
    pub seat: u8,
    pub fold: u8,
    pub table_sees_hidden: bool,
    pub strategy_id: Arc<str>,
    pub min_bet: u32,
    pub max_bet: u32,
    pub bankroll_start: Option<f64>,
    /// Of the session, this one included.
    pub rounds_left: Option<u32>,
    pub rc_start: i16,
    pub tc_start: f32,
    pub cards_remaining_start: u16,
    pub penetration_start: f32,
    pub remaining_by_rank: [u16; 10],
    pub seats_active: u8,
    pub initial_bet: f32,
    pub round_ev: Option<f32>,
    pub net: f32,
}

/// What a decision was about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DecisionKind {
    #[default]
    Play,
    Insurance,
    EvenMoney,
    /// The offer before the peek: surrender, or decline and play on. [FR-IO-019]
    EarlySurrender,
}

impl DecisionKind {
    /// Its name in the tables.
    pub fn name(self) -> &'static str {
        match self {
            DecisionKind::Play => "play",
            DecisionKind::Insurance => "insurance",
            DecisionKind::EvenMoney => "even_money",
            DecisionKind::EarlySurrender => "early_surrender",
        }
    }
}

/// The perfect counter's EV of each legal action, in initial bets; all `None`
/// unless asked for. [FR-IO-022]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ActionEvs {
    pub hit: Option<f32>,
    pub stand: Option<f32>,
    pub double: Option<f32>,
    pub split: Option<f32>,
    pub surrender: Option<f32>,
    /// Declining insurance, even money or early surrender.
    pub decline: Option<f32>,
    /// Taking insurance or even money.
    pub take: Option<f32>,
}

/// One row per decision point. What each column means is in SPEC §9.2. The
/// `out_` columns are known only once the round is over. `run_id` is added by the
/// writer. [FR-IO-020] [FR-IO-023]
#[derive(Debug, Clone, Default)]
pub struct DecisionRow {
    pub config_id: u32,
    pub chunk_id: u32,
    pub shoe_id: u32,
    pub session_in_chunk: Option<u32>,
    pub round_in_chunk: u32,
    pub seat: u8,
    pub decision_idx: u8,
    pub prev_decision_idx: Option<u8>,
    pub hand_idx: u8,
    pub fold: u8,
    pub strategy_id: Arc<str>,
    pub table_sees_hidden: bool,
    pub decision_kind: DecisionKind,
    pub p_total: u8,
    pub p_soft: bool,
    pub p_pair: bool,
    pub p_num_cards: u8,
    pub p_cards: Vec<u8>,
    pub is_split_hand: bool,
    pub split_depth: u8,
    pub num_hands: u8,
    pub dealer_up: u8,
    /// Bit k is set when the action with code k is legal.
    pub allowed_mask: u16,
    pub initial_bet: f32,
    pub bankroll_start: Option<f64>,
    pub extra_bets: Option<f32>,
    pub rc: i16,
    pub tc: f32,
    pub cards_remaining: u16,
    pub remaining_by_rank: [u16; 10],
    pub action: u8,
    pub action_prob: f32,
    pub book_action: u8,
    pub basic_action: u8,
    pub evs: ActionEvs,
    pub out_reward: f32,
    pub out_return: f32,
    pub out_terminal: bool,
    pub out_round_done: bool,
    pub out_hand_net: f32,
    pub out_seat_net: f32,
}

/// Map an Action to a u8 enum code.
pub fn action_to_u8(action: Action) -> u8 {
    match action {
        Action::Hit => 0,
        Action::Stand => 1,
        Action::Double => 2,
        Action::Split => 3,
        Action::Surrender => 4,
    }
}

/// Code of an insurance or even-money answer in the `action` columns of the
/// decisions table, apart from the play codes of [`action_to_u8`]. [FR-IO-002]
pub fn insurance_to_u8(is_even_money: bool, taken: bool) -> u8 {
    match (is_even_money, taken) {
        (false, false) => 5,
        (false, true) => 6,
        (true, false) => 7,
        (true, true) => 8,
    }
}

/// `first_action` and `book_first_action` of a hand that made no play decision,
/// such as a blackjack or a hand the dealer's blackjack ended. [FR-IO-001]
pub const NO_ACTION: u8 = 9;

/// `action` of an early surrender offer that was declined. [FR-IO-019]
pub const EARLY_SURRENDER_DECLINED: u8 = 10;

/// Code of the answer to an early surrender offer: anything but `Surrender`
/// declines it. [FR-IO-019]
pub fn early_surrender_to_u8(action: Action) -> u8 {
    match action {
        Action::Surrender => action_to_u8(Action::Surrender),
        _ => EARLY_SURRENDER_DECLINED,
    }
}

/// `allowed_mask` where the choice is not between plays. [FR-IO-020]
pub const INSURANCE_MASK: u16 = 1 << 5 | 1 << 6;
pub const EVEN_MONEY_MASK: u16 = 1 << 7 | 1 << 8;
pub const EARLY_SURRENDER_MASK: u16 = 1 << 4 | 1 << EARLY_SURRENDER_DECLINED;

/// Map an Action to its single-character code.
pub fn action_to_char(action: Action) -> char {
    match action {
        Action::Hit => 'H',
        Action::Stand => 'S',
        Action::Double => 'D',
        Action::Split => 'P',
        Action::Surrender => 'R',
    }
}

/// Map an Outcome to a u8 enum code.
pub fn outcome_to_u8(outcome: Outcome) -> u8 {
    match outcome {
        Outcome::Win => 0,
        Outcome::Loss => 1,
        Outcome::Push => 2,
        Outcome::BlackjackWin => 3,
        Outcome::Surrender => 4,
        Outcome::Bust => 5,
        Outcome::DealerBlackjackLoss => 6,
    }
}

/// Compute the start class string for a hand. e.g. "H16", "S18", "P8", "BJ"
///
/// A split hand has the class of the pair it came from, which its first card
/// identifies: only equal values split, resplits included. [FR-IO-001]
pub fn compute_start_class(
    card1_value: u8,
    _card2_value: u8,
    best_total: u8,
    is_soft: bool,
    is_pair: bool,
    is_blackjack: bool,
    is_split_hand: bool,
) -> String {
    if is_blackjack && !is_split_hand {
        return "BJ".to_string();
    }
    if is_pair || is_split_hand {
        // Use the card value for the pair label
        let v = card1_value;
        if v == 1 {
            return "PA".to_string();
        }
        return format!("P{v}");
    }
    if is_soft {
        return format!("S{best_total}");
    }
    format!("H{best_total}")
}

/// Map `remaining_by_value[1..=10]` to `[u16; 10]` (index 0 = Ace, index 9 = Ten).
pub fn remaining_by_value_to_rank(remaining_by_value: &[u16; 11]) -> [u16; 10] {
    let mut out = [0u16; 10];
    // remaining_by_value is indexed by card value: [0_unused, 1=Ace, 2, ..., 10]
    // out: [Ace, 2, 3, ..., 10]
    out.copy_from_slice(&remaining_by_value[1..11]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_roundtrip() {
        for &a in &Action::ALL {
            let code = action_to_u8(a);
            let ch = action_to_char(a);
            assert!(code <= 4);
            assert!("HSDPR".contains(ch));
        }
    }

    #[test]
    fn outcome_codes() {
        assert_eq!(outcome_to_u8(Outcome::Win), 0);
        assert_eq!(outcome_to_u8(Outcome::DealerBlackjackLoss), 6);
    }

    #[test]
    fn start_class_blackjack() {
        assert_eq!(compute_start_class(1, 10, 21, true, false, true, false), "BJ");
    }

    #[test]
    fn start_class_pair() {
        assert_eq!(compute_start_class(8, 8, 16, false, true, false, false), "P8");
        assert_eq!(compute_start_class(1, 1, 12, true, true, false, false), "PA");
    }

    // [FR-IO-001]
    #[test]
    fn start_class_split_hand_keeps_its_pair() {
        assert_eq!(compute_start_class(8, 10, 18, false, false, false, true), "P8");
        assert_eq!(compute_start_class(8, 8, 16, false, true, false, true), "P8");
        assert_eq!(compute_start_class(1, 10, 21, true, false, false, true), "PA");
    }

    #[test]
    fn start_class_soft() {
        assert_eq!(compute_start_class(1, 7, 18, true, false, false, false), "S18");
    }

    #[test]
    fn start_class_hard() {
        assert_eq!(compute_start_class(10, 6, 16, false, false, false, false), "H16");
    }

    #[test]
    fn remaining_by_rank_mapping() {
        let mut rbv = [0u16; 11];
        rbv[1] = 24; // Aces
        rbv[10] = 96; // Tens
        let rbr = remaining_by_value_to_rank(&rbv);
        assert_eq!(rbr[0], 24); // Ace
        assert_eq!(rbr[9], 96); // Ten
    }
}
