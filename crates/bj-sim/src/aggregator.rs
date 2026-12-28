use serde::{Deserialize, Serialize};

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

/// A result with its 95% confidence interval. A side is `None` when the interval
/// has no end there, or there is too little data to give one. [FR-BET-009]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Estimate {
    pub value: f64,
    pub ci_95_lower: Option<f64>,
    pub ci_95_upper: Option<f64>,
}

impl Estimate {
    fn new(value: f64, half: Option<f64>) -> Self {
        Estimate { value, ci_95_lower: half.map(|h| value - h), ci_95_upper: half.map(|h| value + h) }
    }

    /// A share of independent trials, with the Wilson interval, which also holds
    /// up for shares near 0.
    fn share(hits: u64, trials: u64) -> Self {
        let (n, p) = (trials as f64, hits as f64 / trials as f64);
        let z2 = 1.96f64 * 1.96;
        let center = (p + z2 / (2.0 * n)) / (1.0 + z2 / n);
        let half = 1.96 * (p * (1.0 - p) / n + z2 / (4.0 * n * n)).sqrt() / (1.0 + z2 / n);
        Estimate {
            value: p,
            ci_95_lower: Some((center - half).max(0.0)),
            ci_95_upper: Some((center + half).min(1.0)),
        }
    }
}

/// Estimates total y over total x from independent samples of (y, x).
/// [FR-BET-009]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RatioAccumulator {
    pub count: u64,
    pub y: f64,
    pub x: f64,
    yy: f64,
    xx: f64,
    xy: f64,
}

impl RatioAccumulator {
    #[inline]
    pub fn push(&mut self, y: f64, x: f64) {
        self.count += 1;
        self.y += y;
        self.x += x;
        self.yy += y * y;
        self.xx += x * x;
        self.xy += x * y;
    }

    pub fn merge(&mut self, other: &RatioAccumulator) {
        self.count += other.count;
        self.y += other.y;
        self.x += other.x;
        self.yy += other.yy;
        self.xx += other.xx;
        self.xy += other.xy;
    }

    /// 95% half-width around the ratio, from the spread of y - ratio * x (the
    /// delta method). `None` below two samples.
    pub fn ci_95_half(&self) -> Option<f64> {
        if self.count < 2 || self.x <= 0.0 {
            return None;
        }
        let n = self.count as f64;
        Some(1.96 * (self.residual_squares() * n / (n - 1.0)).sqrt() / self.x)
    }

    /// Sum of squares of y - ratio * x.
    fn residual_squares(&self) -> f64 {
        let ratio = self.y / self.x;
        (self.yy - 2.0 * ratio * self.xy + ratio * ratio * self.xx).max(0.0)
    }
}

/// How the results of two seats at one table move together, from the samples their
/// `RatioAccumulator`s take. [FR-IO-010]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PairAccumulator {
    yy: f64,
    yx: f64,
    xy: f64,
    xx: f64,
}

impl PairAccumulator {
    /// One sample of (y, x) per seat.
    #[inline]
    pub fn push(&mut self, a: (f64, f64), b: (f64, f64)) {
        self.yy += a.0 * b.0;
        self.yx += a.0 * b.1;
        self.xy += a.1 * b.0;
        self.xx += a.1 * b.1;
    }

    pub fn merge(&mut self, other: &PairAccumulator) {
        self.yy += other.yy;
        self.yx += other.yx;
        self.xy += other.xy;
        self.xx += other.xx;
    }

    /// The sums themselves, for comparing two runs.
    pub fn sums(&self) -> [f64; 4] {
        [self.yy, self.yx, self.xy, self.xx]
    }

    /// The ratio of `a` less that of `b`. Seats at one table share the dealer's
    /// cards and tend to win together, which makes their difference surer than two
    /// separate runs would.
    pub fn difference(&self, a: &RatioAccumulator, b: &RatioAccumulator) -> Option<Estimate> {
        if a.x <= 0.0 || b.x <= 0.0 {
            return None;
        }
        let (ra, rb, n) = (a.y / a.x, b.y / b.x, a.count as f64);
        let product = self.yy - rb * self.yx - ra * self.xy + ra * rb * self.xx;
        let squares = a.residual_squares() / (a.x * a.x) + b.residual_squares() / (b.x * b.x)
            - 2.0 * product / (a.x * b.x);
        let half = (a.count >= 2).then(|| 1.96 * (squares.max(0.0) * n / (n - 1.0)).sqrt());
        Some(Estimate::new(ra - rb, half))
    }
}

/// A seat's bankroll sessions, one sample each. All zero without a bankroll.
/// [FR-BET-006] [FR-BET-009]
#[derive(Debug, Clone, Default)]
pub struct SessionAccumulator {
    /// Net over initial bets.
    pub per_bet: RatioAccumulator,
    /// Net over rounds at the table, those sat out by choice included. [FR-BET-016]
    pub per_round: RatioAccumulator,
    /// Net over rounds played. Empty where nobody may sit out.
    pub per_round_played: RatioAccumulator,
    /// Sessions that ended with less than the table minimum.
    pub ruined: u64,
    /// Each session's largest fall from an earlier peak.
    pub drawdown: WelfordAccumulator,
}

impl SessionAccumulator {
    pub fn count(&self) -> u64 {
        self.per_round.count
    }

    pub fn merge(&mut self, other: &SessionAccumulator) {
        self.per_bet.merge(&other.per_bet);
        self.per_round.merge(&other.per_round);
        self.per_round_played.merge(&other.per_round_played);
        self.ruined += other.ruined;
        self.drawdown.merge(&other.drawdown);
    }

    /// Share of sessions that ended in ruin. [FR-BET-009]
    pub fn risk_of_ruin(&self) -> Option<Estimate> {
        (self.count() > 0).then(|| Estimate::share(self.ruined, self.count()))
    }

    /// Mean over sessions of the largest fall from an earlier peak. [FR-BET-009]
    pub fn mean_drawdown(&self) -> Option<Estimate> {
        let half = (self.count() > 1).then(|| self.drawdown.ci_95_half());
        (self.count() > 0).then(|| Estimate::new(self.drawdown.mean, half))
    }
}

/// Per-seat accumulator tracking net, hands, and wagered amounts. [FR-RUN-005]
#[derive(Debug, Clone)]
pub struct SeatAccumulator {
    /// Net of each round played. Results are per round at the table: see `table_net`.
    pub net: WelfordAccumulator,
    /// Total net of each shoe played to its cut card. A chunk's last shoe is
    /// left out when the chunk stops short of the cut. Empty with a bankroll.
    /// [FR-STRAT-025]
    pub shoe_net: WelfordAccumulator,
    /// Net over initial bets, one sample per round played. [FR-BET-009]
    pub per_bet: RatioAccumulator,
    pub sessions: SessionAccumulator,
    /// Rounds the seat played, not counting those it sat out.
    pub total_rounds: u64,
    /// Rounds it had money for and sat out by choice. [FR-BET-016]
    pub rounds_sat_out: u64,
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
            per_bet: RatioAccumulator::default(),
            sessions: SessionAccumulator::default(),
            total_rounds: 0,
            rounds_sat_out: 0,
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

    /// Rounds the seat was at the table with money to bet. [FR-BET-016]
    pub fn table_rounds(&self) -> u64 {
        self.total_rounds + self.rounds_sat_out
    }

    /// The net per round at the table: one sat out by choice counts as 0, since it
    /// took the time of a round. The same as `net` where nobody sits out. [FR-BET-016]
    pub fn table_net(&self) -> WelfordAccumulator {
        let mut net = self.net.clone();
        net.merge(&WelfordAccumulator { count: self.rounds_sat_out, mean: 0.0, m2: 0.0 });
        net
    }

    /// The net per round played, without those sat out. [FR-BET-016]
    pub fn net_per_round_played(&self) -> Option<Estimate> {
        let half = match self.sessions.count() {
            0 => (self.net.count > 1).then(|| self.net.ci_95_half()),
            _ => self.sessions.per_round_played.ci_95_half(),
        };
        (self.net.count > 0).then(|| Estimate::new(self.net.mean, half))
    }

    /// Mean initial bet per round played: exactly 1 when every bet was one unit.
    /// [FR-BET-008]
    pub fn mean_initial_bet(&self) -> f64 {
        if self.per_bet.count == 0 {
            return 1.0;
        }
        self.per_bet.x / self.per_bet.count as f64
    }

    /// 95% half-width around the mean net per round at the table. Rounds of one bankroll
    /// session depend on each other, so then the session is the sample.
    /// [FR-BET-009]
    pub fn mean_net_ci_half(&self) -> f64 {
        if self.sessions.count() > 0 {
            self.sessions.per_round.ci_95_half().unwrap_or(0.0)
        } else {
            self.table_net().ci_95_half()
        }
    }

    /// Net and initial bets of each independent sample: a round, or with a
    /// bankroll a session. [FR-BET-009]
    pub fn bet_samples(&self) -> &RatioAccumulator {
        if self.sessions.count() > 0 { &self.sessions.per_bet } else { &self.per_bet }
    }

    /// Total net over total initial bets. [FR-BET-009]
    pub fn return_per_initial_bet(&self) -> Option<Estimate> {
        let sample = self.bet_samples();
        (self.per_bet.count > 0)
            .then(|| Estimate::new(self.net.mean / self.mean_initial_bet(), sample.ci_95_half()))
    }

    /// Rounds until the expected win equals one standard deviation: variance over
    /// squared mean of the net per round at the table. `None` unless the seat wins on average,
    /// and not by the same amount every round. [FR-BET-009]
    ///
    /// The interval follows from the one of the mean, by far the larger source of
    /// error. It has no upper end when the mean may be 0.
    pub fn n0(&self) -> Option<Estimate> {
        let net = self.table_net();
        let (mean, variance) = (net.mean, net.sample_variance());
        // Nets that cancel out leave a mean of rounding error, about 1e-16 of
        // their deviation. A real gain is far above this margin.
        let deviation = variance.sqrt();
        if net.count < 2 || mean <= 1e-12 * deviation || deviation <= 1e-12 * mean {
            return None;
        }
        let half = self.mean_net_ci_half();
        Some(Estimate {
            value: variance / (mean * mean),
            ci_95_lower: Some(variance / (mean + half).powi(2)),
            ci_95_upper: (mean > half).then(|| variance / (mean - half).powi(2)),
        })
    }

    /// 1,000,000 over [`n0`](Self::n0). [FR-BET-009]
    pub fn score(&self) -> Option<Estimate> {
        let n0 = self.n0()?;
        Some(Estimate {
            value: 1e6 / n0.value,
            ci_95_lower: Some(n0.ci_95_upper.map_or(0.0, |n| 1e6 / n)),
            ci_95_upper: n0.ci_95_lower.map(|n| 1e6 / n),
        })
    }

    /// Merge another seat accumulator.
    pub fn merge(&mut self, other: &SeatAccumulator) {
        self.net.merge(&other.net);
        self.shoe_net.merge(&other.shoe_net);
        self.per_bet.merge(&other.per_bet);
        self.sessions.merge(&other.sessions);
        self.total_rounds += other.total_rounds;
        self.rounds_sat_out += other.rounds_sat_out;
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

    // [FR-IO-010]
    #[test]
    fn pair_difference_uses_what_the_seats_share() {
        let nets = [(1.0, 1.0), (-1.0, -1.0), (1.5, -1.0), (-1.0, -2.0), (0.0, 1.0), (2.0, 1.0)];
        let (mut a, mut b) = (RatioAccumulator::default(), RatioAccumulator::default());
        let (mut left, mut right) = (PairAccumulator::default(), PairAccumulator::default());
        let mut paired = WelfordAccumulator::new();
        for (i, (x, y)) in nets.into_iter().enumerate() {
            a.push(x, 1.0);
            b.push(y, 1.0);
            if i < 2 { &mut left } else { &mut right }.push((x, 1.0), (y, 1.0));
            paired.push(x - y);
        }
        left.merge(&right);
        // With one unit bet by both, it is the interval of the paired differences.
        let d = left.difference(&a, &b).unwrap();
        assert!((d.value - paired.mean).abs() < 1e-12);
        assert!((d.ci_95_upper.unwrap() - d.value - paired.ci_95_half()).abs() < 1e-12);
        // A seat that always bets and wins twice as much has the same return.
        let mut twice = RatioAccumulator::default();
        let mut pair = PairAccumulator::default();
        for (x, _) in nets {
            twice.push(2.0 * x, 2.0);
            pair.push((x, 1.0), (2.0 * x, 2.0));
        }
        let d = pair.difference(&a, &twice).unwrap();
        assert!(d.value.abs() < 1e-12 && d.ci_95_upper.unwrap() < 1e-7);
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
