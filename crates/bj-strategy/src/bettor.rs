// [FR-BET-001]

/// The smallest and largest initial bet the table takes, in units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BetLimits {
    pub min: u32,
    pub max: u32,
}

impl Default for BetLimits {
    fn default() -> Self {
        BetLimits { min: 1, max: 12 }
    }
}

/// What a bettor may know when it bets: nothing about cards still to come.
#[derive(Debug, Clone, Copy)]
pub struct BetView {
    /// The money the seat has, in units; infinite without a bankroll.
    pub bankroll: f64,
    pub limits: BetLimits,
    pub running_count: i16,
    pub true_count: f32,
    pub cards_remaining: usize,
}

/// Enables cloning `Box<dyn Bettor>`.
pub trait CloneBettor {
    fn clone_box(&self) -> Box<dyn Bettor>;
}

impl<T: Bettor + Clone + 'static> CloneBettor for T {
    fn clone_box(&self) -> Box<dyn Bettor> {
        Box::new(self.clone())
    }
}

impl Clone for Box<dyn Bettor> {
    fn clone(&self) -> Self {
        self.clone_box()
    }
}

/// Chooses a seat's initial bet, apart from the strategy that plays its hands.
/// [FR-BET-001]
///
/// Every chunk starts from a fresh copy, and results are only reproducible if
/// the bets follow from what the bettor was told since then. [NFR-BET-001]
pub trait Bettor: Send + CloneBettor {
    /// The bet for the next round, in units. The driver moves it into the table
    /// limits, and down to what the bankroll covers.
    fn bet(&mut self, view: &BetView) -> u32;

    /// The bet it wants every round, if that never changes. An oracle planning a
    /// bankroll must know its bets in advance (`FR-BET-011`).
    fn fixed_units(&self) -> Option<u32> {
        None
    }

    /// The seat's total net of the round it last bet on, splits, doubles and
    /// insurance included. Not called for rounds it sits out.
    fn round_ended(&mut self, _net: f64) {}

    /// A new session begins, with a fresh shoe and a full bankroll. [FR-BET-006]
    fn session_started(&mut self) {}
}

/// Bets the same every round. [FR-BET-002]
#[derive(Debug, Clone)]
pub struct FlatBettor {
    units: u32,
}

impl FlatBettor {
    pub fn new(units: u32) -> Self {
        Self { units }
    }
}

impl Bettor for FlatBettor {
    fn bet(&mut self, _view: &BetView) -> u32 {
        self.units
    }

    fn fixed_units(&self) -> Option<u32> {
        Some(self.units)
    }
}
