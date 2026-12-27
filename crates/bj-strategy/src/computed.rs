// [FR-STRAT-012]

use bj_core::rules::{HoleCardRule, Rules};

use crate::chart::CompiledChart;
use crate::ev::{
    action_evs, dealer_dist, ev_split, pair_cell_code, ActionEvs, Composition, DealerCache, PlayerCache,
    PlayerState,
};

/// Compute a basic strategy chart from the given rules.
///
/// For each dealer up-card and hand class, computes the optimal action using
/// EV calculation on the full shoe minus the visible initial cards. A hard total
/// is averaged over the two-card hands that make it. [FR-STRAT-012]
pub fn compute_basic_chart(rules: &Rules) -> CompiledChart {
    solve(rules, None)
}

/// The EVs behind one chart cell, per initial bet. [FR-STRAT-011]
#[derive(Debug, Clone)]
pub struct CellEvs {
    /// Best total. A pair of aces is a soft 12.
    pub total: u8,
    pub soft: bool,
    /// A cell of the pair rows, for a hand that may be split.
    pub pair: bool,
    /// Ace is 1.
    pub dealer_up: u8,
    pub evs: ActionEvs,
    /// For pairs.
    pub split: Option<f64>,
}

/// The EVs that `compute_basic_chart` weighs, for every cell it fills.
pub fn compute_cell_evs(rules: &Rules) -> Vec<CellEvs> {
    let mut cells = Vec::new();
    solve(rules, Some(&mut cells));
    cells
}

fn solve(rules: &Rules, mut cells: Option<&mut Vec<CellEvs>>) -> CompiledChart {
    let mut chart = CompiledChart {
        id: "basic_computed".to_string(),
        name: "Computed Basic Strategy".to_string(),
        ..CompiledChart::default()
    };

    let mut dealer_cache = DealerCache::new();

    for up_value in 1u8..=10 {
        let col = if up_value == 1 { 9 } else { (up_value - 2) as usize };

        // Peek conditioning: US peek means dealer checked for BJ on A or 10.
        let peek_no_bj = rules.hole_card == HoleCardRule::UsPeek
            && (up_value == 1 || up_value == 10);
        let h17 = rules.dealer_hits_soft_17;

        // --- Pairs: value 1(A)–10 ---
        for pair_value in 1u8..=10 {
            let idx = (pair_value - 1) as usize;

            let mut comp = Composition::full_shoe(rules.decks);
            comp.remove(pair_value as usize);
            comp.remove(pair_value as usize);
            comp.remove(up_value as usize);

            let dd = dealer_dist(&comp, up_value, h17, peek_no_bj, &mut dealer_cache);

            let mut player_cache = PlayerCache::new();
            let code =
                pair_cell_code(pair_value, &comp, up_value, &dd, rules, &mut player_cache);
            chart.pairs[idx][col] = code;
            if let Some(cells) = &mut cells {
                let pair = PlayerState { hard_total: pair_value * 2, is_soft: pair_value == 1, num_cards: 2 };
                cells.push(CellEvs {
                                        total: pair.best_total(),
                    soft: pair.is_soft,
                    pair: true,
                    dealer_up: up_value,
                    evs: action_evs(pair, &comp, up_value, &dd, rules, &mut player_cache),
                    split: Some(ev_split(pair_value, &comp, up_value, &dd, rules, &mut player_cache)),
                });
            }
        }

        // --- Soft hands: 12–21 (A + N where N = total - 11) ---
        for soft_total in 12u8..=21 {
            let idx = (soft_total - 12) as usize;
            let other = soft_total - 11; // A(1) + other = soft total when A counts as 11

            let mut comp = Composition::full_shoe(rules.decks);
            comp.remove(1); // Ace
            comp.remove(other as usize);
            comp.remove(up_value as usize);

            let dd = dealer_dist(&comp, up_value, h17, peek_no_bj, &mut dealer_cache);

            let player = PlayerState {
                hard_total: 1 + other,
                is_soft: true,
                num_cards: 2,
            };
            let mut player_cache = PlayerCache::new();
            let evs = action_evs(player, &comp, up_value, &dd, rules, &mut player_cache);
            chart.soft[idx][col] = evs.best_code();
            if let Some(cells) = &mut cells {
                cells.push(CellEvs {
                    total: soft_total,
                    soft: true,
                    pair: false,
                    dealer_up: up_value,
                    evs,
                    split: None,
                });
            }
        }

        // --- Hard hands: 4–20 (no two cards make a hard 21, which always stands) ---
        for hard_total in 4u8..=20 {
            let idx = (hard_total - 4) as usize;
            let pairs = &chart.pairs;
            let hands = hard_hands(hard_total, |v| pairs[(v - 1) as usize][col].is_split());

            // A chart has one cell for all of them, so average each action over
            // the hands, weighted by how often each is dealt against this
            // up-card (and, after a peek, by how often play then goes on).
            let mut evs = ActionEvs::ZERO;
            let mut weights = 0.0;
            for (c1, c2) in hands {
                let mut comp = Composition::full_shoe(rules.decks);
                comp.remove(up_value as usize);
                let mut weight = comp.prob(c1 as usize);
                comp.remove(c1 as usize);
                weight *= comp.prob(c2 as usize) * if c1 == c2 { 1.0 } else { 2.0 };
                comp.remove(c2 as usize);
                if weight == 0.0 {
                    continue;
                }
                if peek_no_bj {
                    weight *= 1.0 - comp.prob(if up_value == 1 { 10 } else { 1 });
                }

                let dd = dealer_dist(&comp, up_value, h17, peek_no_bj, &mut dealer_cache);
                let player = PlayerState { hard_total, is_soft: false, num_cards: 2 };
                let hand_evs =
                    action_evs(player, &comp, up_value, &dd, rules, &mut PlayerCache::new());
                evs.add_weighted(&hand_evs, weight);
                weights += weight;
            }
            chart.hard[idx][col] = evs.best_code();
            if let Some(cells) = &mut cells {
                let mut mean = ActionEvs::ZERO;
                mean.add_weighted(&evs, 1.0 / weights);
                cells.push(CellEvs {
                    total: hard_total,
                    soft: false,
                    pair: false,
                    dealer_up: up_value,
                    evs: mean,
                    split: None,
                });
            }
        }
    }

    chart
}

/// The two-card hands `(c1, c2)`, `c1 <= c2`, that are played by a hard total's
/// row: a pair that is split has a row of its own, unless it is the only way to
/// make the total (hard 4).
fn hard_hands(total: u8, is_split: impl Fn(u8) -> bool) -> Vec<(u8, u8)> {
    let mut hands: Vec<(u8, u8)> = (2..=total / 2)
        .map(|c1| (c1, total - c1))
        .filter(|&(_, c2)| c2 <= 10)
        .collect();
    if hands.len() > 1 {
        hands.retain(|&(c1, c2)| c1 != c2 || !is_split(c1));
    }
    hands
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cell::CellCode;

    #[test]
    fn hard_rows_cover_every_hand_they_play() {
        assert_eq!(hard_hands(15, |_| true), [(5, 10), (6, 9), (7, 8)]);
        assert_eq!(hard_hands(16, |v| v == 8), [(6, 10), (7, 9)]);
        assert_eq!(hard_hands(8, |_| false), [(2, 6), (3, 5), (4, 4)]);
        assert_eq!(hard_hands(4, |_| true), [(2, 2)]);
        assert_eq!(hard_hands(20, |_| false), [(10, 10)]);
    }

    #[test]
    fn compute_chart_basic_sanity() {
        let rules = Rules::default();
        let chart = compute_basic_chart(&rules);

        // Hard 17+ should be Stand vs most dealer cards (basic strategy)
        for col in 0..10 {
            assert_eq!(
                chart.hard[17 - 4][col],
                CellCode::S,
                "hard 17 col {col}"
            );
        }

        // Hard 11 should be Dh (double if allowed, else hit) for most columns
        // At minimum it should not be S
        for col in 0..10 {
            assert_ne!(chart.hard[11 - 4][col], CellCode::S, "hard 11 col {col}");
        }
    }

    /// Restricted doubling is for hard totals only, so no soft cell doubles.
    /// Two decks and H17 double soft 19 against a six when any two cards may.
    /// [FR-STRAT-012]
    #[test]
    fn restricted_doubling_leaves_soft_cells_undoubled() {
        use bj_core::rules::DoubleOn;
        let doubles = |double_on| {
            let rules =
                Rules { decks: 2, dealer_hits_soft_17: true, double_on, ..Rules::default() };
            let soft = compute_basic_chart(&rules).soft;
            soft.iter().flatten().filter(|c| matches!(c, CellCode::Dh | CellCode::Ds)).count()
        };
        assert!(doubles(DoubleOn::AnyTwo) > 0);
        assert_eq!(doubles(DoubleOn::NineToEleven), 0);
        assert_eq!(doubles(DoubleOn::TenEleven), 0);
    }

    /// The EVs shown are those the chart was chosen by. [FR-STRAT-011]
    #[test]
    fn cell_evs_are_the_charts() {
        let rules = Rules { surrender: bj_core::rules::SurrenderRule::Late, ..Rules::default() };
        let chart = compute_basic_chart(&rules);
        let cells = compute_cell_evs(&rules);
        assert_eq!(cells.len(), 10 * (10 + 10 + 17));
        for c in cells {
            let col = if c.dealer_up == 1 { 9 } else { c.dealer_up as usize - 2 };
            let row = if c.soft { c.total - 12 } else { c.total - 4 } as usize;
            if !c.pair {
                let cell = if c.soft { chart.soft[row][col] } else { chart.hard[row][col] };
                assert_eq!(cell, c.evs.best_code(), "{c:?}");
                continue;
            }
            let value = if c.soft { 1 } else { c.total / 2 };
            let others = [Some(c.evs.stand), Some(c.evs.hit), c.evs.double, c.evs.surrender];
            let best = others.into_iter().flatten().fold(f64::MIN, f64::max);
            let cell = chart.pairs[value as usize - 1][col];
            // `Rp` surrenders and splits only where it cannot.
            let splits = cell.is_split() && cell != CellCode::Rp;
            assert_eq!(splits, c.split.unwrap() > best, "{c:?}");
        }
    }

    #[test]
    fn compute_chart_has_id() {
        let rules = Rules::default();
        let chart = compute_basic_chart(&rules);
        assert_eq!(chart.id, "basic_computed");
    }
}
