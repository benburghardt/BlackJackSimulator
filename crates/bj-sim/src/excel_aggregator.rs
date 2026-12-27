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

    /// EV of each action in a cell of `action_ev`, by action code.
    ///
    /// Early surrender is chosen before the peek, while a seat that declines it
    /// only gets to play when the dealer has no blackjack. So that all are over the
    /// same rounds, the plays' EVs there include their share of the rounds that a
    /// blackjack ended. [FR-IO-012]
    pub fn action_evs(&self, class: usize, dealer_up: usize) -> [Option<f64>; NUM_ACTIONS] {
        let Some(cell) = self.action_ev.as_ref().map(|t| &t[class][dealer_up]) else {
            return [None; NUM_ACTIONS];
        };
        const SURRENDER: usize = NUM_ACTIONS - 1;
        let total = |acc: &WelfordAccumulator| acc.count as f64 * acc.mean;
        let declined = &cell[DECLINED];
        let ended = declined.count as f64 - cell[..SURRENDER].iter().map(|a| a.count as f64).sum::<f64>();
        let ended_net = total(declined) - cell[..SURRENDER].iter().map(total).sum::<f64>();
        std::array::from_fn(|action| {
            let acc = &cell[action];
            let ev = match declined.count {
                n if n > 0 && action != SURRENDER => {
                    (acc.mean * (n as f64 - ended) + ended_net) / n as f64
                }
                _ => acc.mean,
            };
            (acc.count > 0).then_some(ev)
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
