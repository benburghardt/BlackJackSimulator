//! Verify every cell of book_card.toml matches SPEC §6.3. [FR-STRAT-004]

use bj_strategy::cell::CellCode;
use bj_strategy::loader::book_card;

/// Helper: parse a row of space-separated cell codes.
fn row(s: &str) -> [CellCode; 10] {
    let codes: Vec<CellCode> = s
        .split_whitespace()
        .map(|c| c.parse().unwrap())
        .collect();
    assert_eq!(codes.len(), 10, "expected 10 columns, got {}", codes.len());
    let mut arr = [CellCode::H; 10];
    arr.copy_from_slice(&codes);
    arr
}

#[test]
fn book_card_hard_table() {
    let chart = book_card();

    // Columns: 2 3 4 5 6 7 8 9 T A
    // Hard 4–8: all Hit
    for total in 4u8..=8 {
        let idx = (total - 4) as usize;
        assert_eq!(chart.hard[idx], row("H  H  H  H  H  H  H  H  H  H"), "hard {total}");
    }
    // Hard 9
    assert_eq!(chart.hard[5], row("H  Dh Dh Dh Dh H  H  H  H  H"), "hard 9");
    // Hard 10
    assert_eq!(chart.hard[6], row("Dh Dh Dh Dh Dh Dh Dh Dh H  H"), "hard 10");
    // Hard 11
    assert_eq!(chart.hard[7], row("Dh Dh Dh Dh Dh Dh Dh Dh Dh Dh"), "hard 11");
    // Hard 12
    assert_eq!(chart.hard[8], row("H  H  S  S  S  H  H  H  H  H"), "hard 12");
    // Hard 13–16
    for total in 13u8..=16 {
        let idx = (total - 4) as usize;
        assert_eq!(chart.hard[idx], row("S  S  S  S  S  H  H  H  H  H"), "hard {total}");
    }
    // Hard 17–21
    for total in 17u8..=21 {
        let idx = (total - 4) as usize;
        assert_eq!(chart.hard[idx], row("S  S  S  S  S  S  S  S  S  S"), "hard {total}");
    }
}

#[test]
fn book_card_soft_table() {
    let chart = book_card();

    // Soft 12 (A-A that can't split): Hit
    assert_eq!(chart.soft[0], row("H  H  H  H  H  H  H  H  H  H"), "soft 12");
    // Soft 13–17 (A-2 through A-6): same pattern
    for total in 13u8..=17 {
        let idx = (total - 12) as usize;
        assert_eq!(chart.soft[idx], row("H  H  Dh Dh Dh H  H  H  H  H"), "soft {total}");
    }
    // Soft 18 (A-7)
    assert_eq!(chart.soft[6], row("S  Ds Ds Ds Ds S  S  H  H  H"), "soft 18");
    // Soft 19–21
    for total in 19u8..=21 {
        let idx = (total - 12) as usize;
        assert_eq!(chart.soft[idx], row("S  S  S  S  S  S  S  S  S  S"), "soft {total}");
    }
}

#[test]
fn book_card_pairs_table() {
    let chart = book_card();

    // A-A (index 0)
    assert_eq!(chart.pairs[0], row("P  P  P  P  P  P  P  P  P  P"), "pair A");
    // 2-2 (index 1)
    assert_eq!(chart.pairs[1], row("H  H  P  P  P  P  H  H  H  H"), "pair 2");
    // 3-3 (index 2)
    assert_eq!(chart.pairs[2], row("H  H  P  P  P  P  H  H  H  H"), "pair 3");
    // 4-4 (index 3)
    assert_eq!(chart.pairs[3], row("H  H  H  H  H  H  H  H  H  H"), "pair 4");
    // 5-5 (index 4): never split, play as hard 10
    assert_eq!(chart.pairs[4], row("Dh Dh Dh Dh Dh Dh Dh Dh H  H"), "pair 5");
    // 6-6 (index 5)
    assert_eq!(chart.pairs[5], row("P  P  P  P  P  H  H  H  H  H"), "pair 6");
    // 7-7 (index 6)
    assert_eq!(chart.pairs[6], row("P  P  P  P  P  H  H  H  H  H"), "pair 7");
    // 8-8 (index 7)
    assert_eq!(chart.pairs[7], row("P  P  P  P  P  P  P  P  P  P"), "pair 8");
    // 9-9 (index 8)
    assert_eq!(chart.pairs[8], row("P  P  P  P  P  S  P  P  S  S"), "pair 9");
    // T-T (index 9): never split
    assert_eq!(chart.pairs[9], row("S  S  S  S  S  S  S  S  S  S"), "pair 10");
}
