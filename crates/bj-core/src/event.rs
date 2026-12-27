use serde::{Deserialize, Serialize};

use crate::action::{Action, AllowedActions};
use crate::card::Card;

/// Where a card is dealt to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DealTarget {
    Seat(u8),
    DealerUp,
    DealerHole,
    /// A card dealt to a specific split hand.
    SeatHand { seat: u8, hand_idx: u8 },
}

/// Outcome of a single player hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Win,
    Loss,
    Push,
    BlackjackWin,
    Surrender,
    Bust,
    DealerBlackjackLoss,
}

/// Events emitted during a round.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum GameEvent {
    Shuffle,
    Burn { card_count: u8 },
    /// Every seat starts a session with this bankroll, in units, and is ruined
    /// with less than the minimum bet. Comes from whoever keeps the bankrolls,
    /// before the bets of the session's first round. [FR-BET-006] [FR-VIZ-009]
    SessionStart { bankroll: f64, min_bet: f64 },
    /// A seat's initial bet, before the deal. Only bets other than one unit are
    /// reported; 0 means the seat sits the round out. [FR-BET-001]
    BetPlaced { seat: u8, amount: f64 },
    Deal { to: DealTarget, card: Card },
    HoleCardRevealed { card: Card },
    InsuranceOffered { seat: u8 },
    InsuranceTaken { seat: u8, taken: bool },
    EvenMoneyOffered { seat: u8 },
    EvenMoneyTaken { seat: u8, taken: bool },
    Peek { blackjack: bool },
    PlayerDecision {
        seat: u8,
        hand_idx: u8,
        action: Action,
        /// What the seat could choose from. Empty in event logs from before it
        /// was recorded.
        #[serde(default)]
        allowed: AllowedActions,
    },
    Split { seat: u8 },
    DealerDraw { card: Card },
    Settle { seat: u8, hand_idx: u8, outcome: Outcome, net: f64 },
    RoundEnd,
}

/// Observer receives game events with no allocation in the hot path. [FR-ENGINE-006]
pub trait Observer {
    fn observe(&mut self, event: &GameEvent);
}

/// No-op observer. `()` implements Observer as a zero-cost no-op.
impl Observer for () {
    #[inline]
    fn observe(&mut self, _event: &GameEvent) {}
}

/// Observer that collects events into a Vec (for testing).
#[derive(Debug, Default)]
pub struct EventLog {
    pub events: Vec<GameEvent>,
}

impl Observer for EventLog {
    fn observe(&mut self, event: &GameEvent) {
        self.events.push(event.clone());
    }
}
