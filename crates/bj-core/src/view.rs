use crate::action::AllowedActions;
use crate::card::{Card, NUM_VALUES};
use crate::hand::HandCards;

/// Read-only snapshot for a strategy's `decide()` call.
#[derive(Debug, Clone)]
pub struct DecisionView {
    pub cards: HandCards,
    pub best_total: u8,
    pub hard_total: u8,
    pub is_soft: bool,
    pub is_pair: bool,
    pub num_cards: usize,
    pub is_split_hand: bool,
    pub split_depth: u8,
    /// Hands the seat holds now, this one included. [FR-STRAT-026]
    pub num_hands: u8,
    pub dealer_up: Card,
    pub allowed: AllowedActions,
    pub cards_remaining: usize,
    pub remaining_by_value: [u16; NUM_VALUES],
    pub running_count: i16,
    pub true_count: f32,
    // Privileged fields (populated only when requested via Strategy::privileges).
    pub hole_card: Option<Card>,
}

/// Read-only snapshot for insurance / even-money decisions.
#[derive(Debug, Clone)]
pub struct InsuranceView {
    pub cards: HandCards,
    pub best_total: u8,
    pub is_blackjack: bool,
    pub dealer_up: Card,
    pub cards_remaining: usize,
    pub remaining_by_value: [u16; NUM_VALUES],
    pub running_count: i16,
    pub true_count: f32,
    pub hole_card: Option<Card>,
}
