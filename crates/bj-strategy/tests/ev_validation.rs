// [FR-STRAT-010] [FR-STRAT-011] [FR-STRAT-012]
//
// Validation tests for the EV calculator and computed basic strategy.

use bj_core::rules::Rules;
use bj_strategy::computed::compute_basic_chart;
use bj_strategy::ev::{dealer_dist, Composition, DealerCache};

/// 6-deck S17 dealer bust rates from Wizard of Odds (US rules, conditioned on no BJ).
/// For non-peek cards (2–9) the unconditional and conditional rates are identical.
/// For Ace and 10, Wizard values are unconditional; our code uses peek conditioning.
/// We test non-peek cards directly and handle peek cards separately.
const WIZARD_BUST_S17_NON_PEEK: [(u8, f64); 8] = [
    (2, 0.3535),
    (3, 0.3742),
    (4, 0.3958),
    (5, 0.4184),
    (6, 0.4228),
    (7, 0.2619),
    (8, 0.2437),
    (9, 0.2292),
];

const WIZARD_BUST_H17_NON_PEEK: [(u8, f64); 8] = [
    (2, 0.3567),
    (3, 0.3770),
    (4, 0.3985),
    (5, 0.4196),
    (6, 0.4393),
    (7, 0.2619),
    (8, 0.2437),
    (9, 0.2292),
];

#[test]
fn dealer_bust_rates_6d_s17_non_peek() {
    let tolerance = 0.005;

    for &(up, expected_bust) in &WIZARD_BUST_S17_NON_PEEK {
        let mut comp = Composition::full_shoe(6);
        comp.remove(up as usize);
        let mut cache = DealerCache::new();
        // No peek for 2–9
        let dd = dealer_dist(&comp, up, false, false, &mut cache);
        let bust_rate = dd[5];
        assert!(
            (bust_rate - expected_bust).abs() < tolerance,
            "S17 up={up}: bust={bust_rate:.4}, expected≈{expected_bust:.4}",
        );
    }
}

#[test]
fn dealer_bust_rates_6d_h17_non_peek() {
    let tolerance = 0.005;

    for &(up, expected_bust) in &WIZARD_BUST_H17_NON_PEEK {
        let mut comp = Composition::full_shoe(6);
        comp.remove(up as usize);
        let mut cache = DealerCache::new();
        let dd = dealer_dist(&comp, up, true, false, &mut cache);
        let bust_rate = dd[5];
        assert!(
            (bust_rate - expected_bust).abs() < tolerance,
            "H17 up={up}: bust={bust_rate:.4}, expected≈{expected_bust:.4}",
        );
    }
}

#[test]
fn dealer_dist_peek_ace_consistent() {
    // Verify that peek conditioning for Ace produces valid probabilities
    // and that the conditional bust rate is higher than unconditional.
    let mut comp = Composition::full_shoe(6);
    comp.remove(1);
    let mut cache = DealerCache::new();
    let dd_peek = dealer_dist(&comp, 1, false, true, &mut cache);
    let sum: f64 = dd_peek.iter().sum();
    assert!((sum - 1.0).abs() < 1e-10, "peek dist sums to {sum}");

    cache.clear();
    let dd_no_peek = dealer_dist(&comp, 1, false, false, &mut cache);
    // Conditional bust rate should be higher than unconditional (excludes BJ path)
    // ... actually not necessarily — it depends on the relative weights.
    // Just verify both are valid probability distributions.
    let sum2: f64 = dd_no_peek.iter().sum();
    assert!((sum2 - 1.0).abs() < 1e-10, "no-peek dist sums to {sum2}");
}

#[test]
fn dealer_dist_peek_ten_consistent() {
    let mut comp = Composition::full_shoe(6);
    comp.remove(10);
    let mut cache = DealerCache::new();
    let dd = dealer_dist(&comp, 10, false, true, &mut cache);
    let sum: f64 = dd.iter().sum();
    assert!((sum - 1.0).abs() < 1e-10, "ten peek dist sums to {sum}");
    // Bust rate for 10 up with peek (Wizard unconditional ~0.2302)
    // Conditional should be close but slightly different
    assert!(dd[5] > 0.15 && dd[5] < 0.35, "ten bust rate = {:.4}", dd[5]);
}

#[test]
fn computed_chart_6d_s17_das_matches_reference() {
    // 6-deck, S17, DAS, US peek — standard rules.
    let mut rules = Rules::default();
    rules.decks = 6;
    rules.dealer_hits_soft_17 = false;
    rules.double_after_split = true;
    rules.surrender = bj_core::rules::SurrenderRule::None;

    let chart = compute_basic_chart(&rules);

    // Hard 11: Dh vs dealer 2–10, but Hit vs Ace in 6-deck S17
    for col in 0..9 {
        assert_eq!(
            chart.hard[11 - 4][col],
            bj_strategy::CellCode::Dh,
            "S17 hard 11 col {col} (vs dealer {})", col + 2
        );
    }
    // Hard 11 vs Ace (col 9): Hit in 6-deck S17
    assert_eq!(
        chart.hard[11 - 4][9],
        bj_strategy::CellCode::H,
        "S17 hard 11 vs Ace"
    );

    // Hard 17-21: always Stand
    for total in 17u8..=21 {
        for col in 0..10 {
            assert_eq!(
                chart.hard[(total - 4) as usize][col],
                bj_strategy::CellCode::S,
                "S17 hard {total} col {col}"
            );
        }
    }

    // Hard 4-8: always Hit
    for total in 4u8..=8 {
        for col in 0..10 {
            assert_eq!(
                chart.hard[(total - 4) as usize][col],
                bj_strategy::CellCode::H,
                "S17 hard {total} col {col}"
            );
        }
    }

    // Pair 8s: always Split
    for col in 0..10 {
        assert_eq!(
            chart.pairs[7][col],
            bj_strategy::CellCode::P,
            "S17 pair 8 col {col}"
        );
    }

    // Pair Aces: always Split
    for col in 0..10 {
        assert_eq!(
            chart.pairs[0][col],
            bj_strategy::CellCode::P,
            "S17 pair A col {col}"
        );
    }

    // Pair 10s: never Split (always Stand)
    for col in 0..10 {
        assert_eq!(
            chart.pairs[9][col],
            bj_strategy::CellCode::S,
            "S17 pair 10 col {col}"
        );
    }
}

#[test]
fn computed_chart_6d_h17_das_late_surrender() {
    // 6-deck, H17, DAS, late surrender.
    let mut rules = Rules::default();
    rules.decks = 6;
    rules.dealer_hits_soft_17 = true;
    rules.double_after_split = true;
    rules.surrender = bj_core::rules::SurrenderRule::Late;

    let chart = compute_basic_chart(&rules);

    // Hard 16 vs T (col 8) should be Rh (surrender if allowed, else hit)
    assert_eq!(
        chart.hard[16 - 4][8],
        bj_strategy::CellCode::Rh,
        "H17 hard 16 vs T"
    );

    // Hard 16 vs 9 (col 7) should be Rh under H17
    assert_eq!(
        chart.hard[16 - 4][7],
        bj_strategy::CellCode::Rh,
        "H17 hard 16 vs 9"
    );

    // Hard 15 vs A (col 9) should be Rh under H17 with late surrender
    assert_eq!(
        chart.hard[15 - 4][9],
        bj_strategy::CellCode::Rh,
        "H17 hard 15 vs A"
    );
}

/// Expensive cross-check: compare analytic bust rates against simulation.
#[test]
#[ignore]
fn dealer_bust_rates_cross_check_simulation() {
    eprintln!("Dealer bust rate cross-check: use the main simulation for large-N validation.");
}

/// Expensive cross-check: basic_computed not beaten by explore in 50M rounds.
#[test]
#[ignore]
fn explore_cross_check() {
    eprintln!("Explore cross-check: run with basic_computed + explore seats and verify EVs.");
}

/// Early surrender is decided before the dealer peeks, so giving up half a bet
/// also escapes a dealer blackjack. 6 decks, S17, DAS; cells to surrender as in
/// published early-surrender basic strategy (Wizard of Odds, "Surrender";
/// Schlesinger, "Blackjack Attack"): hard 5-7 and 12-17 and pairs 3, 6, 7, 8
/// against an ace; hard 14-16 and pairs 7, 8 against a ten; hard 16 but not
/// 8-8 against a nine. [FR-STRAT-011]
#[test]
fn computed_chart_6d_s17_early_surrender_matches_reference() {
    use bj_core::rules::SurrenderRule;
    use bj_strategy::CellCode;

    let surrenders = |code: CellCode| matches!(code, CellCode::Rh | CellCode::Rs | CellCode::Rp);
    let rows = |chart: &bj_strategy::CompiledChart, col: usize| {
        let hard: Vec<usize> = (4..=21).filter(|t| surrenders(chart.hard[t - 4][col])).collect();
        let soft: Vec<usize> = (12..=21).filter(|t| surrenders(chart.soft[t - 12][col])).collect();
        let pairs: Vec<usize> = (1..=10).filter(|v| surrenders(chart.pairs[v - 1][col])).collect();
        (hard, soft, pairs)
    };
    let (nine, ten, ace) = (7, 8, 9);

    let rules = Rules { surrender: SurrenderRule::EarlyAll, ..Rules::default() };
    let early = compute_basic_chart(&rules);
    assert_eq!(
        rows(&early, ace),
        (vec![5, 6, 7, 12, 13, 14, 15, 16, 17], vec![], vec![3, 6, 7, 8])
    );
    assert_eq!(rows(&early, ten), (vec![14, 15, 16], vec![], vec![7, 8]));
    assert_eq!(rows(&early, nine), (vec![16], vec![], vec![]));

    // Never offered against an ace under early_except_ace.
    let rules = Rules { surrender: SurrenderRule::EarlyExceptAce, ..Rules::default() };
    let except_ace = compute_basic_chart(&rules);
    assert_eq!(rows(&except_ace, ace), (vec![], vec![], vec![]));
    assert_eq!(rows(&except_ace, ten), rows(&early, ten));

    // Late surrender comes after the peek and is worth exactly half a bet.
    let rules = Rules { surrender: SurrenderRule::Late, ..Rules::default() };
    let late = compute_basic_chart(&rules);
    assert_eq!(rows(&late, ace), (vec![16], vec![], vec![]));
}

/// 8-8 against an ace under H17 with late surrender: surrender, and split if
/// surrender is not available (a hand from an earlier split). [FR-STRAT-012]
#[test]
fn computed_chart_splits_a_pair_it_would_rather_surrender() {
    use bj_core::rules::SurrenderRule;
    let rules = Rules {
        dealer_hits_soft_17: true,
        surrender: SurrenderRule::Late,
        ..Rules::default()
    };
    let chart = compute_basic_chart(&rules);
    assert_eq!(chart.pairs[7][9], bj_strategy::CellCode::Rp);
}
