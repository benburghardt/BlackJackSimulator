// [FR-BET-001]

use bj_core::card::NUM_VALUES;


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
    /// Unseen cards by value, the burned ones among them.
    pub remaining_by_value: [u16; NUM_VALUES],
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
    /// limits, and down to what the bankroll covers. 0 sits the round out where
    /// the table allows that, and is raised to the minimum elsewhere. [FR-BET-015]
    fn bet(&mut self, view: &BetView) -> u32;

    /// Whether `bet` can be 0. Other seats rely on one that says no to keep the
    /// cards coming. [FR-BET-015]
    fn may_sit_out(&self) -> bool {
        false
    }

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

/// Bets by the Hi-Lo true count. [FR-BET-003]
#[derive(Debug, Clone)]
pub struct SpreadBettor {
    /// The bet below the first step; 0 sits those rounds out. [FR-BET-015]
    base: u32,
    /// (true count, bet) from the lowest count up. A step holds from its count
    /// until the next one's.
    steps: Vec<(f32, u32)>,
}

impl SpreadBettor {
    pub const DEFAULT_STEPS: [(f32, u32); 4] = [(2.0, 2), (3.0, 4), (4.0, 8), (5.0, 12)];

    /// `steps` must be in ascending order of count.
    pub fn new(base: u32, steps: Vec<(f32, u32)>) -> Self {
        debug_assert!(steps.windows(2).all(|w| w[0].0 < w[1].0));
        Self { base, steps }
    }
}

impl Bettor for SpreadBettor {
    fn bet(&mut self, view: &BetView) -> u32 {
        let reached = self.steps.iter().rev().find(|(count, _)| view.true_count >= *count);
        reached.map_or(self.base, |&(_, units)| units)
    }

    fn may_sit_out(&self) -> bool {
        self.base == 0
    }
}

/// Bets a fraction of the Kelly bet for the money it has. [FR-BET-004]
#[derive(Debug, Clone)]
pub struct KellyBettor {
    pub fraction: f64,
    /// The player's edge at a true count of 0.
    pub base_edge: f64,
    pub edge_per_count: f64,
}

impl KellyBettor {
    /// Variance of one hand at a bet of 1 (SPEC §1.3).
    const VARIANCE: f64 = 1.32;
}

impl Default for KellyBettor {
    fn default() -> Self {
        Self { fraction: 0.5, base_edge: -0.005, edge_per_count: 0.005 }
    }
}

impl Bettor for KellyBettor {
    fn bet(&mut self, view: &BetView) -> u32 {
        // Not `view.true_count`: an `f32` can fall short of a whole count.
        let count = match view.cards_remaining {
            0 => 0.0,
            cards => view.running_count as f64 * 52.0 / cards as f64,
        };
        let edge = self.base_edge + self.edge_per_count * count;
        if edge <= 0.0 {
            return 0;
        }
        let units = self.fraction * view.bankroll * edge / Self::VARIANCE;
        // Float error must not take a unit off a bet that comes out whole. A share
        // below one unit is still a bet: only no edge is worth sitting out.
        ((units + 1e-9).floor() as u32).max(1)
    }

    fn may_sit_out(&self) -> bool {
        true
    }
}

/// Doubles its bet after every loss, until a win. [FR-BET-005]
#[derive(Debug, Clone)]
pub struct MartingaleBettor {
    base: u32,
    max: u32,
    next: u32,
}

impl MartingaleBettor {
    pub fn new(base: u32, max: u32) -> Self {
        Self { base, max, next: base }
    }
}

impl Bettor for MartingaleBettor {
    fn bet(&mut self, _view: &BetView) -> u32 {
        self.next
    }

    fn round_ended(&mut self, net: f64) {
        if net > 0.0 {
            self.next = self.base;
        } else if net < 0.0 {
            self.next = self.next.saturating_mul(2).min(self.max);
        }
    }

    fn session_started(&mut self) {
        self.next = self.base;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(bankroll: f64, true_count: f32) -> BetView {
        BetView { true_count, ..counted(bankroll, 0, 200) }
    }

    /// The table a seat sees with `cards_remaining` cards left.
    fn counted(bankroll: f64, running_count: i16, cards_remaining: usize) -> BetView {
        let true_count = running_count as f32 / (cards_remaining as f32 / 52.0);
        let remaining_by_value = [0; NUM_VALUES];
        BetView { bankroll, limits: BetLimits::default(), running_count, true_count, cards_remaining, remaining_by_value }
    }

    #[test]
    fn fr_bet_003_a_step_applies_once_its_count_is_reached() {
        let mut spread = SpreadBettor::new(1, SpreadBettor::DEFAULT_STEPS.to_vec());
        for (count, bet) in [
            (-7.0, 1), (0.0, 1), (1.9, 1), (1.9999, 1), (2.0, 2), (2.99, 2), (3.0, 4), (3.9, 4),
            (4.0, 8), (4.99, 8), (5.0, 12), (30.0, 12),
        ] {
            assert_eq!(spread.bet(&view(f64::INFINITY, count)), bet, "true count {count}");
        }
        assert_eq!(SpreadBettor::new(3, vec![]).bet(&view(100.0, 9.0)), 3);
    }

    #[test]
    fn fr_bet_015_only_bettors_that_can_bet_nothing_say_so() {
        let mut from_one = SpreadBettor::new(0, vec![(1.0, 1), (2.0, 5)]);
        assert_eq!([0.9, 1.0, 2.0].map(|count| from_one.bet(&view(100.0, count))), [0, 1, 5]);
        assert!(from_one.may_sit_out() && KellyBettor::default().may_sit_out());
        assert!(!SpreadBettor::new(1, vec![]).may_sit_out());
        assert!(!FlatBettor::new(1).may_sit_out() && !MartingaleBettor::new(1, 12).may_sit_out());
    }

    #[test]
    fn fr_bet_004_kelly_bets_the_fraction_of_bankroll_times_edge_over_variance() {
        let mut half = KellyBettor::default();
        // 1000 x (-0.5% + 0.5% x count) / 1.32 / 2
        for (half_count, bet) in [(-6, 0), (2, 0), (3, 1), (4, 1), (6, 3), (8, 5), (10, 7), (14, 11)] {
            assert_eq!(half.bet(&counted(1000.0, half_count, 104)), bet, "true count {half_count} / 2");
        }
        // The note in FR-BET-004: at 200 units, no more than the minimum until about +7.
        assert_eq!(half.bet(&counted(200.0, 31, 260)), 1); // +6.2
        assert_eq!(half.bet(&counted(200.0, 63, 520)), 2); // +6.3
        // It follows the current bankroll, and a bet that comes out whole is kept.
        assert_eq!(half.bet(&counted(500.0, 5, 52)), 3);
        let mut full = KellyBettor { fraction: 1.0, base_edge: 0.0, edge_per_count: 0.01 };
        for units in 1..=12 {
            assert_eq!(full.bet(&counted(132.0 * units as f64, 1, 52)), units);
        }
        // 2 x 33 x 6% / 1.32 = 3 at +13, which the `f32` count puts just below.
        let mut double = KellyBettor { fraction: 2.0, ..KellyBettor::default() };
        assert!(counted(33.0, 1, 4).true_count < 13.0);
        assert_eq!(double.bet(&counted(33.0, 1, 4)), 3);
        assert_eq!(double.bet(&counted(33.0, 0, 0)), 0);
    }

    #[test]
    fn fr_bet_005_martingale_doubles_after_a_loss_up_to_the_maximum() {
        let mut m = MartingaleBettor::new(1, 12);
        let mut bets = |nets: &[f64]| -> Vec<u32> {
            nets.iter()
                .map(|&net| {
                    let bet = m.bet(&view(100.0, 0.0));
                    m.round_ended(net);
                    bet
                })
                .collect()
        };
        assert_eq!(bets(&[-1.0, -2.0, -4.0, -8.0, -12.0, -12.0, 12.0]), [1, 2, 4, 8, 12, 12, 12]);
        // Back to the base after a win, held by a push; losing half is a loss.
        assert_eq!(bets(&[-1.0, 0.0, 0.0, -1.0, 1.0, -0.5]), [1, 2, 2, 2, 4, 1]);
        assert_eq!(m.bet(&view(100.0, 0.0)), 2);
        m.session_started();
        assert_eq!(m.bet(&view(100.0, 0.0)), 1);

        let mut five = MartingaleBettor::new(5, 100);
        five.round_ended(-5.0);
        five.round_ended(-10.0);
        assert_eq!(five.bet(&view(1000.0, 0.0)), 20);
    }
}
