//! Per-seat accumulators for Excel summary sheets. [FR-IO-008] [NFR-IO-002]
//!
//! These are only allocated and populated when `excel_summary = true`.

use std::collections::BTreeMap;

use crate::aggregator::{PairAccumulator, WelfordAccumulator};

/// Number of distinct start classes: H4–H20(17) + S13–S21(9) + P2–P10(9) + PA + BJ = 37
pub const NUM_CLASSES: usize = 37;

/// True-count buckets run from `-MAX_TC_BUCKET` to `MAX_TC_BUCKET`.
pub const MAX_TC_BUCKET: i16 = 10;

/// Count bucket for a true count: the nearest integer, clamped. [FR-IO-013]
pub fn tc_bucket(true_count: f32) -> i16 {
    (true_count.round() as i16).clamp(-MAX_TC_BUCKET, MAX_TC_BUCKET)
}

/// Number of dealer up-card columns (2–10, A).
pub const NUM_DEALER_UP: usize = 10;

/// Number of action codes (Hit=0, Stand=1, Double=2, Split=3, Surrender=4).
pub const NUM_ACTIONS: usize = 5;

/// Index in a cell of `action_ev`, after the actions, of the rounds in which early
/// surrender was declined, whatever followed. [FR-IO-012]
pub const DECLINED: usize = NUM_ACTIONS;

/// Fewest samples of an action before it is ranked: with fewer, every round may
/// have ended alike, and the interval would be far too narrow. [FR-IO-012]
pub const MIN_ACTION_SAMPLES: u64 = 100;

/// The mean result of one action in one situation. [FR-IO-012]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActionResult {
    pub ev: f64,
    /// Half the width of the 95% interval; `None` from a single sample.
    pub ci_95_half: Option<f64>,
    pub count: u64,
}

impl ActionResult {
    /// The interval, once there are enough samples for one that can be trusted.
    fn interval(&self) -> Option<(f64, f64)> {
        let half = self.ci_95_half.filter(|_| self.count >= MIN_ACTION_SAMPLES)?;
        Some((self.ev - half, self.ev + half))
    }
}

/// Whether the data support naming a best action. [FR-IO-012]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Its interval lies above those of all other legal actions.
    Clear,
    Overlap,
    /// A legal action has fewer than `MIN_ACTION_SAMPLES`.
    FewSamples,
}

/// The legal actions of one situation, ranked by their results. [FR-IO-012]
#[derive(Debug, Clone, Copy)]
pub struct Ranking {
    /// By action code; `None` for an action with too few samples to rank.
    intervals: [Option<(f64, f64)>; NUM_ACTIONS],
    /// The action with the highest EV of those that can be ranked.
    pub best: Option<usize>,
    pub verdict: Verdict,
}

impl Ranking {
    /// `legal` is a bitmask by action code, and `results` is in the same order.
    pub fn new(results: &[Option<ActionResult>], legal: u8) -> Self {
        let is_legal = |a: &usize| legal & (1 << a) != 0;
        let intervals: [_; NUM_ACTIONS] = std::array::from_fn(|a| {
            results[a].filter(|_| is_legal(&a)).and_then(|r| r.interval())
        });
        let ev = |a: usize| results[a].map_or(f64::NEG_INFINITY, |r| r.ev);
        let best = (0..NUM_ACTIONS).filter(|&a| intervals[a].is_some()).max_by(|&a, &b| ev(a).total_cmp(&ev(b)));
        let mut ranking = Self { intervals, best, verdict: Verdict::FewSamples };
        if (0..NUM_ACTIONS).filter(is_legal).all(|a| intervals[a].is_some()) {
            let clear = (0..NUM_ACTIONS).filter(is_legal).all(|a| Some(a) == best || ranking.is_beaten(a));
            ranking.verdict = if clear { Verdict::Clear } else { Verdict::Overlap };
        }
        ranking
    }

    /// Whether some action's interval lies wholly above this one's.
    fn is_beaten(&self, action: usize) -> bool {
        let Some((_, upper)) = self.intervals[action] else { return false };
        self.intervals.iter().flatten().any(|&(lower, _)| lower > upper)
    }

    /// Whether a chart that plays `action` is right here, or `None` if the data
    /// cannot tell. It can be shown wrong before it is clear what is best.
    pub fn agrees_with(&self, action: usize) -> Option<bool> {
        if self.is_beaten(action) {
            return Some(false);
        }
        (self.verdict == Verdict::Clear && self.best == Some(action)).then_some(true)
    }
}

/// Start-class index encoding:
///   H4–H20  → 0–16  (17 classes)
///   S13–S21 → 17–25 (9 classes)
///   P2–P10  → 26–34 (9 classes)
///   PA      → 35
///   BJ      → 36
pub fn start_class_index(class: &str) -> Option<usize> {
    if class == "BJ" {
        return Some(36);
    }
    if class == "PA" {
        return Some(35);
    }
    let (prefix, num_str) = class.split_at(1);
    let num: u8 = num_str.parse().ok()?;
    match prefix {
        "H" if (4..=20).contains(&num) => Some((num - 4) as usize),
        "S" if (13..=21).contains(&num) => Some((num - 13) as usize + 17),
        "P" if (2..=10).contains(&num) => Some((num - 2) as usize + 26),
        _ => None,
    }
}

/// Values of two cards that make a start class, or `None` for a class in which
/// nothing is played. [FR-IO-012]
pub fn class_cards(idx: usize) -> Option<[u8; 2]> {
    match idx as u8 {
        // Two different cards; 4 and 20 are only ever pairs.
        i @ 1..=15 => {
            let total = i + 4;
            let low = if total > 11 { total - 10 } else { 2 };
            Some([low, total - low])
        }
        // Soft 21 is a blackjack.
        i @ 17..=24 => Some([1, i - 15]),
        i @ 26..=34 => Some([i - 24; 2]),
        35 => Some([1, 1]),
        _ => None,
    }
}

/// Reverse mapping from index to start class label.
pub fn index_to_class(idx: usize) -> &'static str {
    const LABELS: [&str; NUM_CLASSES] = [
        "H4", "H5", "H6", "H7", "H8", "H9", "H10", "H11", "H12", "H13",
        "H14", "H15", "H16", "H17", "H18", "H19", "H20",
        "S13", "S14", "S15", "S16", "S17", "S18", "S19", "S20", "S21",
        "P2", "P3", "P4", "P5", "P6", "P7", "P8", "P9", "P10",
        "PA", "BJ",
    ];
    LABELS.get(idx).copied().unwrap_or("??")
}

/// Map dealer up-card value to column index (0–9).
/// 2→0, 3→1, ..., 10→8, Ace(1)→9
pub fn dealer_up_col(value: u8) -> usize {
    if value == 1 { 9 } else { (value - 2) as usize }
}

/// Column header label for dealer up-card column index.
pub fn dealer_up_label(col: usize) -> &'static str {
    const LABELS: [&str; 10] = ["2", "3", "4", "5", "6", "7", "8", "9", "10", "A"];
    LABELS.get(col).copied().unwrap_or("?")
}

/// Per-seat accumulator for Excel summary data. [FR-IO-008]
#[derive(Debug, Clone)]
pub struct ExcelAccumulator {
    /// Mean seat-round net per initial bet by (start_class, dealer_up). [FR-IO-011]
    pub situation_net: Box<[[WelfordAccumulator; NUM_DEALER_UP]; NUM_CLASSES]>,

    /// Net per initial bet by integer true-count bucket. [FR-IO-013]
    pub count_buckets: BTreeMap<i16, WelfordAccumulator>,
    /// Initial bets by the same buckets. [FR-IO-021]
    pub count_bets: BTreeMap<i16, WelfordAccumulator>,
    /// Rounds sat out by choice, by the same buckets. [FR-BET-016]
    pub count_sat_out: BTreeMap<i16, u64>,

    /// This seat with each seat after it, in order. [FR-IO-010]
    pub pairs: Vec<PairAccumulator>,

    /// Per-(situation, action) EV for explore seats. [FR-IO-012]
    /// None for non-explore seats.
    pub action_ev: Option<Box<[[[WelfordAccumulator; NUM_ACTIONS + 1]; NUM_DEALER_UP]; NUM_CLASSES]>>,
}

impl ExcelAccumulator {
    pub fn new(is_explore: bool) -> Self {
        Self {
            situation_net: Box::new(std::array::from_fn(|_| {
                std::array::from_fn(|_| WelfordAccumulator::new())
            })),
            count_buckets: BTreeMap::new(),
            count_bets: BTreeMap::new(),
            count_sat_out: BTreeMap::new(),
            pairs: Vec::new(),
            action_ev: if is_explore {
                Some(Box::new(std::array::from_fn(|_| {
                    std::array::from_fn(|_| std::array::from_fn(|_| WelfordAccumulator::new()))
                })))
            } else {
                None
            },
        }
    }

    /// The result of each action in a cell of `action_ev`, by action code, then of
    /// declining early surrender.
    ///
    /// Early surrender is chosen before the peek, while a seat that declines it
    /// only gets to play when the dealer has no blackjack. So that all are over the
    /// same rounds, the plays' EVs there include their share of the rounds that a
    /// blackjack ended. [FR-IO-012]
    pub fn action_results(&self, class: usize, dealer_up: usize) -> [Option<ActionResult>; NUM_ACTIONS + 1] {
        let Some(cell) = self.action_ev.as_ref().map(|t| &t[class][dealer_up]) else {
            return [None; NUM_ACTIONS + 1];
        };
        const SURRENDER: usize = NUM_ACTIONS - 1;
        let total = |acc: &WelfordAccumulator| acc.count as f64 * acc.mean;
        let declined = &cell[DECLINED];
        let n = declined.count as f64;
        let ended = n - cell[..SURRENDER].iter().map(|a| a.count as f64).sum::<f64>();
        let ended_net = total(declined) - cell[..SURRENDER].iter().map(total).sum::<f64>();
        std::array::from_fn(|action| {
            let acc = &cell[action];
            let mut ev = acc.mean;
            let mut variance = acc.sample_variance() / acc.count as f64;
            if n > 0.0 && action < SURRENDER {
                let share = ended / n;
                // How far a round a blackjack ended is from one that was played.
                let gap = if ended > 0.0 { acc.mean - ended_net / ended } else { 0.0 };
                ev = (acc.mean * (n - ended) + ended_net) / n;
                variance = (1.0 - share).powi(2) * variance + gap * gap * share * (1.0 - share) / n;
            }
            (acc.count > 0).then_some(ActionResult {
                ev,
                ci_95_half: (acc.count > 1).then(|| 1.96 * variance.sqrt()),
                count: acc.count,
            })
        })
    }

    /// Merge another accumulator into this one.
    pub fn merge(&mut self, other: &ExcelAccumulator) {
        for (row_self, row_other) in self.situation_net.iter_mut().zip(other.situation_net.iter()) {
            for (acc_self, acc_other) in row_self.iter_mut().zip(row_other.iter()) {
                acc_self.merge(acc_other);
            }
        }

        for (mine, theirs) in [
            (&mut self.count_buckets, &other.count_buckets),
            (&mut self.count_bets, &other.count_bets),
        ] {
            for (&bucket, acc_other) in theirs {
                mine.entry(bucket).or_default().merge(acc_other);
            }
        }
        for (&bucket, rounds) in &other.count_sat_out {
            *self.count_sat_out.entry(bucket).or_default() += rounds;
        }

        self.pairs.resize_with(self.pairs.len().max(other.pairs.len()), Default::default);
        for (pair, other) in self.pairs.iter_mut().zip(&other.pairs) {
            pair.merge(other);
        }

        if let (Some(ref mut self_ev), Some(ref other_ev)) = (&mut self.action_ev, &other.action_ev) {
            for (row_s, row_o) in self_ev.iter_mut().zip(other_ev.iter()) {
                for (col_s, col_o) in row_s.iter_mut().zip(row_o.iter()) {
                    for (acc_s, acc_o) in col_s.iter_mut().zip(col_o.iter()) {
                        acc_s.merge(acc_o);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_index_roundtrip() {
        for idx in 0..NUM_CLASSES {
            let label = index_to_class(idx);
            assert_eq!(start_class_index(label), Some(idx), "failed for {label}");
        }
    }

    #[test]
    fn class_index_known_values() {
        assert_eq!(start_class_index("H4"), Some(0));
        assert_eq!(start_class_index("H20"), Some(16));
        assert_eq!(start_class_index("S13"), Some(17));
        assert_eq!(start_class_index("S21"), Some(25));
        assert_eq!(start_class_index("P2"), Some(26));
        assert_eq!(start_class_index("P10"), Some(34));
        assert_eq!(start_class_index("PA"), Some(35));
        assert_eq!(start_class_index("BJ"), Some(36));
    }

    #[test]
    fn class_cards_make_their_class() {
        use crate::rows::compute_start_class;
        for idx in 0..NUM_CLASSES {
            let Some([a, b]) = class_cards(idx) else {
                assert!(["H4", "H20", "S21", "BJ"].contains(&index_to_class(idx)));
                continue;
            };
            let soft = a == 1;
            let total = a + b + if soft { 10 } else { 0 };
            assert_eq!(compute_start_class(a, b, total, soft, a == b, false, false), index_to_class(idx));
        }
    }

    fn result(ev: f64, half: f64, count: u64) -> Option<ActionResult> {
        Some(ActionResult { ev, ci_95_half: Some(half), count })
    }

    // [FR-IO-012]
    #[test]
    fn a_best_action_needs_samples_and_intervals_apart() {
        let (hit, stand, double) = (result(0.1, 0.05, 500), result(0.3, 0.05, 500), result(-0.5, 0.1, 500));
        let r = Ranking::new(&[hit, stand, double, None, None], 0b111);
        assert_eq!((r.best, r.verdict), (Some(1), Verdict::Clear));
        assert_eq!([0, 1, 2].map(|a| r.agrees_with(a)), [Some(false), Some(true), Some(false)]);

        // Too close to call; doubling is already shown to be wrong.
        let r = Ranking::new(&[result(0.25, 0.05, 500), stand, double, None, None], 0b111);
        assert_eq!((r.best, r.verdict), (Some(1), Verdict::Overlap));
        assert_eq!([0, 1, 2].map(|a| r.agrees_with(a)), [None, None, Some(false)]);

        // A few lucky rounds, or none, of a legal action leave it open.
        for rare in [result(1.0, 0.0, 5), None] {
            let r = Ranking::new(&[hit, stand, rare, None, None], 0b111);
            assert_eq!((r.best, r.verdict), (Some(1), Verdict::FewSamples));
            assert_eq!([0, 1, 2].map(|a| r.agrees_with(a)), [Some(false), None, None]);
        }
        // An action the rules forbid does not.
        let r = Ranking::new(&[hit, stand, None, None, None], 0b011);
        assert_eq!(r.verdict, Verdict::Clear);
        let r = Ranking::new(&[None; NUM_ACTIONS], 0b011);
        assert_eq!((r.best, r.verdict), (None, Verdict::FewSamples));
    }

    #[test]
    fn class_index_invalid() {
        assert_eq!(start_class_index("H3"), None);
        assert_eq!(start_class_index("H21"), None);
        assert_eq!(start_class_index("S12"), None);
        assert_eq!(start_class_index("P1"), None);
        assert_eq!(start_class_index("XX"), None);
    }

    #[test]
    fn dealer_up_col_mapping() {
        assert_eq!(dealer_up_col(2), 0);
        assert_eq!(dealer_up_col(10), 8);
        assert_eq!(dealer_up_col(1), 9); // Ace
    }

    #[test]
    fn merge_situation_net() {
        let mut a = ExcelAccumulator::new(false);
        let mut b = ExcelAccumulator::new(false);
        a.situation_net[0][0].push(1.0);
        b.situation_net[0][0].push(3.0);
        a.merge(&b);
        assert_eq!(a.situation_net[0][0].count, 2);
        assert!((a.situation_net[0][0].mean - 2.0).abs() < 1e-10);
    }

    #[test]
    fn merge_count_buckets() {
        let mut a = ExcelAccumulator::new(false);
        let mut b = ExcelAccumulator::new(false);
        a.count_buckets.entry(0).or_default().push(1.0);
        b.count_buckets.entry(0).or_default().push(3.0);
        b.count_buckets.entry(2).or_default().push(5.0);
        a.merge(&b);
        assert_eq!(a.count_buckets[&0].count, 2);
        assert_eq!(a.count_buckets[&2].count, 1);
    }

    #[test]
    fn merge_action_ev() {
        let mut a = ExcelAccumulator::new(true);
        let mut b = ExcelAccumulator::new(true);
        a.action_ev.as_mut().unwrap()[0][0][0].push(1.0);
        b.action_ev.as_mut().unwrap()[0][0][0].push(3.0);
        a.merge(&b);
        assert_eq!(a.action_ev.as_ref().unwrap()[0][0][0].count, 2);
    }
}
