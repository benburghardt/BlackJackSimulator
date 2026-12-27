/// Online Welford accumulator for streaming mean/variance. [FR-RUN-005]
#[derive(Debug, Clone)]
pub struct WelfordAccumulator {
    pub count: u64,
    pub mean: f64,
    pub m2: f64,
}

impl WelfordAccumulator {
    pub fn new() -> Self {
        Self {
            count: 0,
            mean: 0.0,
            m2: 0.0,
        }
    }

    /// Push a single observation.
    #[inline]
    pub fn push(&mut self, x: f64) {
        self.count += 1;
        let delta = x - self.mean;
        self.mean += delta / self.count as f64;
        let delta2 = x - self.mean;
        self.m2 += delta * delta2;
    }

    /// Merge another accumulator using Chan's parallel algorithm. [FR-RUN-005]
    pub fn merge(&mut self, other: &WelfordAccumulator) {
        if other.count == 0 {
            return;
        }
        if self.count == 0 {
            *self = other.clone();
            return;
        }
        let combined_count = self.count + other.count;
        let delta = other.mean - self.mean;
        let new_mean =
            self.mean + delta * (other.count as f64 / combined_count as f64);
        let new_m2 = self.m2
            + other.m2
            + delta * delta * (self.count as f64 * other.count as f64 / combined_count as f64);
        self.count = combined_count;
        self.mean = new_mean;
        self.m2 = new_m2;
    }

    /// Population variance.
    pub fn variance(&self) -> f64 {
        if self.count < 2 {
            return 0.0;
        }
        self.m2 / self.count as f64
    }

    /// Sample variance.
    pub fn sample_variance(&self) -> f64 {
        if self.count < 2 {
            return 0.0;
        }
        self.m2 / (self.count - 1) as f64
    }

    /// Standard deviation (population).
    pub fn std_dev(&self) -> f64 {
        self.variance().sqrt()
    }

    /// 95% confidence interval half-width (z=1.96).
    pub fn ci_95_half(&self) -> f64 {
        if self.count < 2 {
            return 0.0;
        }
        1.96 * (self.sample_variance() / self.count as f64).sqrt()
    }
}

impl Default for WelfordAccumulator {
    fn default() -> Self {
        Self::new()
    }
}

/// Totals over independent samples of a seat's net and of its initial bets,
/// enough for net per initial bet with a confidence interval. [FR-BET-009]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BetTotals {
    pub count: u64,
    pub net: f64,
    pub bets: f64,
    pub net_squared: f64,
    pub bets_squared: f64,
    pub net_times_bets: f64,
}

impl BetTotals {
    #[inline]
    pub fn push(&mut self, net: f64, bets: f64) {
        self.count += 1;
        self.net += net;
        self.bets += bets;
        self.net_squared += net * net;
        self.bets_squared += bets * bets;
        self.net_times_bets += net * bets;
    }

    pub fn merge(&mut self, other: &BetTotals) {
        self.count += other.count;
        self.net += other.net;
        self.bets += other.bets;
        self.net_squared += other.net_squared;
        self.bets_squared += other.bets_squared;
        self.net_times_bets += other.net_times_bets;
    }
}

/// A seat's bankroll sessions. All zero without a bankroll. [FR-BET-006]
#[derive(Debug, Clone, Default)]
pub struct SessionAccumulator {
    /// One sample per session.
    pub totals: BetTotals,
    /// Sessions that ended with less than the table minimum.
    pub ruined: u64,
    /// Each session's largest fall from an earlier peak.
    pub drawdown: WelfordAccumulator,
    /// Rounds the seat played in each session.
    pub rounds: WelfordAccumulator,
}

impl SessionAccumulator {
    pub fn merge(&mut self, other: &SessionAccumulator) {
        self.totals.merge(&other.totals);
        self.ruined += other.ruined;
        self.drawdown.merge(&other.drawdown);
        self.rounds.merge(&other.rounds);
    }
}

/// Per-seat accumulator tracking net, hands, and wagered amounts. [FR-RUN-005]
#[derive(Debug, Clone)]
pub struct SeatAccumulator {
    pub net: WelfordAccumulator,
    /// Total net of each shoe played to its cut card. A chunk's last shoe is
    /// left out when the chunk, or a bankroll session, stops short of the cut.
    /// [FR-STRAT-025]
    pub shoe_net: WelfordAccumulator,
    /// One sample per round played. [FR-BET-009]
    pub round_totals: BetTotals,
    pub sessions: SessionAccumulator,
    /// Rounds the seat played, not counting those it sat out.
    pub total_rounds: u64,
    pub total_hands: u64,
    pub total_wagered: f64,

    // Outcome counters [FR-IO-009]
    pub wins: u64,
    pub losses: u64,
    pub pushes: u64,
    pub blackjacks: u64,
    pub busts: u64,
    pub surrenders: u64,
    pub dealer_bj_losses: u64,

    // Action frequency counters [FR-IO-009]
    pub doubles: u64,
    pub splits: u64,

    // Insurance counters [FR-IO-009]
    pub insurance_taken: u64,
    pub insurance_won: u64,

    // Book agreement counters [FR-IO-009]
    pub book_agreements: u64,
    pub book_comparisons: u64,

    // basic_computed agreement counters [FR-IO-018]
    pub basic_agreements: u64,
    pub basic_comparisons: u64,
}

impl SeatAccumulator {
    pub fn new() -> Self {
        Self {
            net: WelfordAccumulator::new(),
            shoe_net: WelfordAccumulator::new(),
            round_totals: BetTotals::default(),
            sessions: SessionAccumulator::default(),
            total_rounds: 0,
            total_hands: 0,
            total_wagered: 0.0,
            wins: 0,
            losses: 0,
            pushes: 0,
            blackjacks: 0,
            busts: 0,
            surrenders: 0,
            dealer_bj_losses: 0,
            doubles: 0,
            splits: 0,
            insurance_taken: 0,
            insurance_won: 0,
            book_agreements: 0,
            book_comparisons: 0,
            basic_agreements: 0,
            basic_comparisons: 0,
        }
    }

    /// Mean initial bet per round played: exactly 1 when every bet was one unit.
    /// [FR-BET-008]
    pub fn mean_initial_bet(&self) -> f64 {
        if self.round_totals.count == 0 {
            return 1.0;
        }
        self.round_totals.bets / self.round_totals.count as f64
    }

    /// Merge another seat accumulator.
    pub fn merge(&mut self, other: &SeatAccumulator) {
        self.net.merge(&other.net);
        self.shoe_net.merge(&other.shoe_net);
        self.round_totals.merge(&other.round_totals);
        self.sessions.merge(&other.sessions);
        self.total_rounds += other.total_rounds;
        self.total_hands += other.total_hands;
        self.total_wagered += other.total_wagered;
        self.wins += other.wins;
        self.losses += other.losses;
        self.pushes += other.pushes;
        self.blackjacks += other.blackjacks;
        self.busts += other.busts;
        self.surrenders += other.surrenders;
        self.dealer_bj_losses += other.dealer_bj_losses;
        self.doubles += other.doubles;
        self.splits += other.splits;
        self.insurance_taken += other.insurance_taken;
        self.insurance_won += other.insurance_won;
        self.book_agreements += other.book_agreements;
        self.book_comparisons += other.book_comparisons;
        self.basic_agreements += other.basic_agreements;
        self.basic_comparisons += other.basic_comparisons;
    }
}

impl Default for SeatAccumulator {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn welford_basic() {
        let mut acc = WelfordAccumulator::new();
        let data = [2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0];
        for &x in &data {
            acc.push(x);
        }
        assert_eq!(acc.count, 8);
        assert!((acc.mean - 5.0).abs() < 1e-10);
        // Population variance = 4.0
        assert!((acc.variance() - 4.0).abs() < 1e-10);
    }

    #[test]
    fn welford_merge() {
        let data = [2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0];

        // Single accumulator.
        let mut single = WelfordAccumulator::new();
        for &x in &data {
            single.push(x);
        }

        // Split into two and merge.
        let mut a = WelfordAccumulator::new();
        let mut b = WelfordAccumulator::new();
        for &x in &data[..4] {
            a.push(x);
        }
        for &x in &data[4..] {
            b.push(x);
        }
        a.merge(&b);

        assert_eq!(a.count, single.count);
        assert!((a.mean - single.mean).abs() < 1e-10);
        assert!((a.m2 - single.m2).abs() < 1e-10);
    }

    #[test]
    fn welford_merge_empty() {
        let mut a = WelfordAccumulator::new();
        a.push(5.0);
        let b = WelfordAccumulator::new();
        a.merge(&b);
        assert_eq!(a.count, 1);
        assert!((a.mean - 5.0).abs() < 1e-10);
    }

    #[test]
    fn welford_merge_into_empty() {
        let mut a = WelfordAccumulator::new();
        let mut b = WelfordAccumulator::new();
        b.push(5.0);
        a.merge(&b);
        assert_eq!(a.count, 1);
        assert!((a.mean - 5.0).abs() < 1e-10);
    }

    #[test]
    fn ci_95() {
        let mut acc = WelfordAccumulator::new();
        for i in 0..1000 {
            acc.push(i as f64);
        }
        let half = acc.ci_95_half();
        assert!(half > 0.0);
        assert!(half < 100.0); // sanity
    }

    #[test]
    fn seat_accumulator_merge() {
        let mut a = SeatAccumulator::new();
        a.net.push(1.0);
        a.total_rounds = 10;
        a.total_hands = 12;
        a.total_wagered = 100.0;

        let mut b = SeatAccumulator::new();
        b.net.push(2.0);
        b.total_rounds = 20;
        b.total_hands = 24;
        b.total_wagered = 200.0;

        a.merge(&b);
        assert_eq!(a.total_rounds, 30);
        assert_eq!(a.total_hands, 36);
        assert!((a.total_wagered - 300.0).abs() < 1e-10);
        assert_eq!(a.net.count, 2);
    }
}
