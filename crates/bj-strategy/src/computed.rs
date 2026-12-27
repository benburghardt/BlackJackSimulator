// [FR-STRAT-012]

use bj_core::rules::{HoleCardRule, Rules};

use crate::chart::CompiledChart;
use crate::ev::{
    best_action, dealer_dist, pair_cell_code, Composition, DealerCache, PlayerCache, PlayerState,
};

/// Compute a basic strategy chart from the given rules.
///
/// For each dealer up-card and hand class, computes the optimal action using
/// exact EV calculation against an infinite-deck approximation based on the
/// full shoe minus the visible initial cards.
pub fn compute_basic_chart(rules: &Rules) -> CompiledChart {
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

        // --- Hard hands: 4–21 ---
        for hard_total in 4u8..=21 {
            let idx = (hard_total - 4) as usize;

            // Canonical two-card decomposition: minimize gap.
            let (c1, c2) = canonical_hard(hard_total);
            let mut comp = Composition::full_shoe(rules.decks);
            comp.remove(c1 as usize);
            comp.remove(c2 as usize);
            comp.remove(up_value as usize);

            let dd = dealer_dist(&comp, up_value, h17, peek_no_bj, &mut dealer_cache);

            let player = PlayerState {
                hard_total,
                is_soft: false,
                num_cards: 2,
            };
            let mut player_cache = PlayerCache::new();
            let (code, _) = best_action(player, &comp, up_value, &dd, rules, &mut player_cache);
            chart.hard[idx][col] = code;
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
            let (code, _) = best_action(player, &comp, up_value, &dd, rules, &mut player_cache);
            chart.soft[idx][col] = code;
        }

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
        }
    }

    chart
}

/// Canonical two-card hard hand decomposition: two cards with minimal value gap.
/// For hard totals ≤ 20, we split as evenly as possible using values 2–10.
/// Returns (card1, card2) where card1 ≤ card2.
fn canonical_hard(total: u8) -> (u8, u8) {
    // For totals 4–20: split evenly with values 2–10
    // Total 21: 10 + ace would be soft, so use 10 + hard approach
    // We need two non-ace cards that sum to total (hard hand = no ace counted as 11)
    if total <= 20 {
        let half = total / 2;
        let _other = total - half;
        // Clamp to valid card values 2–10
        let c1 = half.clamp(2, 10);
        let c2 = total - c1;
        if (2..=10).contains(&c2) {
            return (c1.min(c2), c1.max(c2));
        }
        // If that doesn't work, try different splits
        for a in 2u8..=10 {
            let b = total.saturating_sub(a);
            if (2..=10).contains(&b) {
                return (a.min(b), a.max(b));
            }
        }
    }
    // Hard 21: 10 + ace (hard_total=11, treated as hard with ace=1 not counted as 11)
    // But we want a true hard 21 without soft ace. Use 10+ace but mark as hard.
    // Actually for hard 21, it must include an ace counted as 1: e.g., A+10+10
    // But we only have 2 cards. Hard 21 with 2 cards = impossible without ace.
    // A+T is soft 21 (blackjack). Let's use T+A with hard_total = 11.
    // This edge case: hard 21 is really A(1)+T(10)+... multi-card.
    // For the 2-card canonical decomposition, hard 21 doesn't exist naturally.
    // We'll use 10+ace(1) = hard total 11, but the player state has hard_total=21.
    // Best to just use 10+ace here; the player state is what matters.
    (1, 10)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cell::CellCode;

    #[test]
    fn canonical_hard_decomposition() {
        // Hard 10: 5+5
        let (a, b) = canonical_hard(10);
        assert_eq!(a + b, 10);
        assert!(a >= 2 && b <= 10);

        // Hard 4: 2+2
        let (a, b) = canonical_hard(4);
        assert_eq!((a, b), (2, 2));

        // Hard 20: 10+10
        let (a, b) = canonical_hard(20);
        assert_eq!((a, b), (10, 10));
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

    #[test]
    fn compute_chart_has_id() {
        let rules = Rules::default();
        let chart = compute_basic_chart(&rules);
        assert_eq!(chart.id, "basic_computed");
    }
}
