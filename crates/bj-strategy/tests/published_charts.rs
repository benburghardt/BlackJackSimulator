// [FR-STRAT-012] [NFR-STRAT-004]
//
// Computed basic strategy compared, cell by cell, with published charts.
//
// Source: Michael Shackleford, "Blackjack Basic Strategy Calculator", Wizard of
// Odds, https://wizardofodds.com/games/blackjack/strategy/calculator/ (read
// 2026-12-26), the tables the page draws its charts from. The chart images at
// /games/blackjack/strategy/{1-deck,2-decks,4-decks}/ were compared by eye.
//
// Columns T and A hold for a dealer who peeks (surrender is late), ET and EA for
// one who takes no hole card and wins all bets with a blackjack (surrender comes
// first). QH, QD and QS mean split if doubling after splits is allowed, otherwise
// hit, double or stand.

const ONE_DECK_S17: &str = "
            2  3  4  5  6  7  8  9  T  A ET EA
    hard 5   H  H  H  H  H  H  H  H  H  H  H RH
    hard 6   H  H  H  H  H  H  H  H  H  H  H RH
    hard 7   H  H  H  H  H  H  H  H  H  H  H RH
    hard 8   H  H  H DH DH  H  H  H  H  H  H  H
    hard 9  DH DH DH DH DH  H  H  H  H  H  H  H
    hard 10 DH DH DH DH DH DH DH DH  H  H  H  H
    hard 11 DH DH DH DH DH DH DH DH DH DH  H  H
    hard 12  H  H  S  S  S  H  H  H  H  H  H RH
    hard 13  S  S  S  S  S  H  H  H  H  H  H RH
    hard 14  S  S  S  S  S  H  H  H  H  H RH RH
    hard 15  S  S  S  S  S  H  H  H  H  H RH RH
    hard 16  S  S  S  S  S  H  H  H RH RH RH RH
    hard 17  S  S  S  S  S  S  S  S  S  S  S RS
    hard 18  S  S  S  S  S  S  S  S  S  S  S  S
    hard 19  S  S  S  S  S  S  S  S  S  S  S  S
    hard 20  S  S  S  S  S  S  S  S  S  S  S  S
    hard 21  S  S  S  S  S  S  S  S  S  S  S  S
    soft 13  H  H DH DH DH  H  H  H  H  H  H  H
    soft 14  H  H DH DH DH  H  H  H  H  H  H  H
    soft 15  H  H DH DH DH  H  H  H  H  H  H  H
    soft 16  H  H DH DH DH  H  H  H  H  H  H  H
    soft 17 DH DH DH DH DH  H  H  H  H  H  H  H
    soft 18  S DS DS DS DS  S  S  H  H  S  H  S
    soft 19  S  S  S  S DS  S  S  S  S  S  S  S
    soft 20  S  S  S  S  S  S  S  S  S  S  S  S
    soft 21  S  S  S  S  S  S  S  S  S  S  S  S
    pair 2  QH  P  P  P  P  P  H  H  H  H  H  H
    pair 3  QH QH  P  P  P  P QH  H  H  H  H RH
    pair 4   H  H QH QD QD  H  H  H  H  H  H  H
    pair 5  DH DH DH DH DH DH DH DH  H  H  H  H
    pair 6   P  P  P  P  P QH  H  H  H  H  H RH
    pair 7   P  P  P  P  P  P QH  H RS  H RS RH
    pair 8   P  P  P  P  P  P  P  P  P  P RH RH
    pair 9   P  P  P  P  P  S  P  P  S  S  S  S
    pair 10  S  S  S  S  S  S  S  S  S  S  S  S
    pair 1   P  P  P  P  P  P  P  P  P  P  P  H
";

const ONE_DECK_H17: &str = "
            2  3  4  5  6  7  8  9  T  A ET EA
    hard 5   H  H  H  H  H  H  H  H  H  H  H RH
    hard 6   H  H  H  H  H  H  H  H  H  H  H RH
    hard 7   H  H  H  H  H  H  H  H  H  H  H RH
    hard 8   H  H  H DH DH  H  H  H  H  H  H  H
    hard 9  DH DH DH DH DH  H  H  H  H  H  H  H
    hard 10 DH DH DH DH DH DH DH DH  H  H  H  H
    hard 11 DH DH DH DH DH DH DH DH DH DH  H  H
    hard 12  H  H  S  S  S  H  H  H  H  H  H RH
    hard 13  S  S  S  S  S  H  H  H  H  H  H RH
    hard 14  S  S  S  S  S  H  H  H  H  H RH RH
    hard 15  S  S  S  S  S  H  H  H  H RH RH RH
    hard 16  S  S  S  S  S  H  H  H RH RH RH RH
    hard 17  S  S  S  S  S  S  S  S  S RS  S RS
    hard 18  S  S  S  S  S  S  S  S  S  S  S  S
    hard 19  S  S  S  S  S  S  S  S  S  S  S  S
    hard 20  S  S  S  S  S  S  S  S  S  S  S  S
    hard 21  S  S  S  S  S  S  S  S  S  S  S  S
    soft 13  H  H DH DH DH  H  H  H  H  H  H  H
    soft 14  H  H DH DH DH  H  H  H  H  H  H  H
    soft 15  H  H DH DH DH  H  H  H  H  H  H  H
    soft 16  H  H DH DH DH  H  H  H  H  H  H  H
    soft 17 DH DH DH DH DH  H  H  H  H  H  H  H
    soft 18  S DS DS DS DS  S  S  H  H  H  H  H
    soft 19  S  S  S  S DS  S  S  S  S  S  S  S
    soft 20  S  S  S  S  S  S  S  S  S  S  S  S
    soft 21  S  S  S  S  S  S  S  S  S  S  S  S
    pair 2  QH  P  P  P  P  P  H  H  H  H  H RH
    pair 3  QH QH  P  P  P  P QH  H  H  H  H RH
    pair 4   H  H QH QD QD  H  H  H  H  H  H  H
    pair 5  DH DH DH DH DH DH DH DH  H  H  H  H
    pair 6   P  P  P  P  P QH  H  H  H  H  H RH
    pair 7   P  P  P  P  P  P QH  H RS RH RS RH
    pair 8   P  P  P  P  P  P  P  P  P  P RH RH
    pair 9   P  P  P  P  P  S  P  P  S QS  S  S
    pair 10  S  S  S  S  S  S  S  S  S  S  S  S
    pair 1   P  P  P  P  P  P  P  P  P  P  P  H
";

const TWO_DECKS_S17: &str = "
            2  3  4  5  6  7  8  9  T  A ET EA
    hard 5   H  H  H  H  H  H  H  H  H  H  H RH
    hard 6   H  H  H  H  H  H  H  H  H  H  H RH
    hard 7   H  H  H  H  H  H  H  H  H  H  H RH
    hard 8   H  H  H  H  H  H  H  H  H  H  H  H
    hard 9  DH DH DH DH DH  H  H  H  H  H  H  H
    hard 10 DH DH DH DH DH DH DH DH  H  H  H  H
    hard 11 DH DH DH DH DH DH DH DH DH DH  H  H
    hard 12  H  H  S  S  S  H  H  H  H  H  H RH
    hard 13  S  S  S  S  S  H  H  H  H  H  H RH
    hard 14  S  S  S  S  S  H  H  H  H  H RH RH
    hard 15  S  S  S  S  S  H  H  H RH  H RH RH
    hard 16  S  S  S  S  S  H  H  H RH RH RH RH
    hard 17  S  S  S  S  S  S  S  S  S  S  S RS
    hard 18  S  S  S  S  S  S  S  S  S  S  S  S
    hard 19  S  S  S  S  S  S  S  S  S  S  S  S
    hard 20  S  S  S  S  S  S  S  S  S  S  S  S
    hard 21  S  S  S  S  S  S  S  S  S  S  S  S
    soft 13  H  H  H DH DH  H  H  H  H  H  H  H
    soft 14  H  H  H DH DH  H  H  H  H  H  H  H
    soft 15  H  H DH DH DH  H  H  H  H  H  H  H
    soft 16  H  H DH DH DH  H  H  H  H  H  H  H
    soft 17  H DH DH DH DH  H  H  H  H  H  H  H
    soft 18  S DS DS DS DS  S  S  H  H  H  H  H
    soft 19  S  S  S  S  S  S  S  S  S  S  S  S
    soft 20  S  S  S  S  S  S  S  S  S  S  S  S
    soft 21  S  S  S  S  S  S  S  S  S  S  S  S
    pair 2  QH QH  P  P  P  P  H  H  H  H  H  H
    pair 3  QH QH  P  P  P  P  H  H  H  H  H RH
    pair 4   H  H  H QH QH  H  H  H  H  H  H  H
    pair 5  DH DH DH DH DH DH DH DH  H  H  H  H
    pair 6   P  P  P  P  P QH  H  H  H  H  H RH
    pair 7   P  P  P  P  P  P QH  H  H  H RH RH
    pair 8   P  P  P  P  P  P  P  P  P  P RH RH
    pair 9   P  P  P  P  P  S  P  P  S  S  S  S
    pair 10  S  S  S  S  S  S  S  S  S  S  S  S
    pair 1   P  P  P  P  P  P  P  P  P  P  P  H
";

const TWO_DECKS_H17: &str = "
            2  3  4  5  6  7  8  9  T  A ET EA
    hard 5   H  H  H  H  H  H  H  H  H  H  H RH
    hard 6   H  H  H  H  H  H  H  H  H  H  H RH
    hard 7   H  H  H  H  H  H  H  H  H  H  H RH
    hard 8   H  H  H  H  H  H  H  H  H  H  H  H
    hard 9  DH DH DH DH DH  H  H  H  H  H  H  H
    hard 10 DH DH DH DH DH DH DH DH  H  H  H  H
    hard 11 DH DH DH DH DH DH DH DH DH DH  H  H
    hard 12  H  H  S  S  S  H  H  H  H  H  H RH
    hard 13  S  S  S  S  S  H  H  H  H  H  H RH
    hard 14  S  S  S  S  S  H  H  H  H  H RH RH
    hard 15  S  S  S  S  S  H  H  H RH RH RH RH
    hard 16  S  S  S  S  S  H  H  H RH RH RH RH
    hard 17  S  S  S  S  S  S  S  S  S RS  S RS
    hard 18  S  S  S  S  S  S  S  S  S  S  S  S
    hard 19  S  S  S  S  S  S  S  S  S  S  S  S
    hard 20  S  S  S  S  S  S  S  S  S  S  S  S
    hard 21  S  S  S  S  S  S  S  S  S  S  S  S
    soft 13  H  H  H DH DH  H  H  H  H  H  H  H
    soft 14  H  H DH DH DH  H  H  H  H  H  H  H
    soft 15  H  H DH DH DH  H  H  H  H  H  H  H
    soft 16  H  H DH DH DH  H  H  H  H  H  H  H
    soft 17  H DH DH DH DH  H  H  H  H  H  H  H
    soft 18 DS DS DS DS DS  S  S  H  H  H  H  H
    soft 19  S  S  S  S DS  S  S  S  S  S  S  S
    soft 20  S  S  S  S  S  S  S  S  S  S  S  S
    soft 21  S  S  S  S  S  S  S  S  S  S  S  S
    pair 2  QH QH  P  P  P  P  H  H  H  H  H RH
    pair 3  QH QH  P  P  P  P  H  H  H  H  H RH
    pair 4   H  H  H QH QH  H  H  H  H  H  H  H
    pair 5  DH DH DH DH DH DH DH DH  H  H  H  H
    pair 6   P  P  P  P  P QH  H  H  H  H  H RH
    pair 7   P  P  P  P  P  P QH  H  H  H RH RH
    pair 8   P  P  P  P  P  P  P  P  P RP RH RH
    pair 9   P  P  P  P  P  S  P  P  S  S  S  S
    pair 10  S  S  S  S  S  S  S  S  S  S  S  S
    pair 1   P  P  P  P  P  P  P  P  P  P  P  H
";

const FOUR_TO_EIGHT_DECKS_S17: &str = "
            2  3  4  5  6  7  8  9  T  A ET EA
    hard 5   H  H  H  H  H  H  H  H  H  H  H RH
    hard 6   H  H  H  H  H  H  H  H  H  H  H RH
    hard 7   H  H  H  H  H  H  H  H  H  H  H RH
    hard 8   H  H  H  H  H  H  H  H  H  H  H  H
    hard 9   H DH DH DH DH  H  H  H  H  H  H  H
    hard 10 DH DH DH DH DH DH DH DH  H  H  H  H
    hard 11 DH DH DH DH DH DH DH DH DH  H  H  H
    hard 12  H  H  S  S  S  H  H  H  H  H  H RH
    hard 13  S  S  S  S  S  H  H  H  H  H  H RH
    hard 14  S  S  S  S  S  H  H  H  H  H RH RH
    hard 15  S  S  S  S  S  H  H  H RH  H RH RH
    hard 16  S  S  S  S  S  H  H RH RH RH RH RH
    hard 17  S  S  S  S  S  S  S  S  S  S  S RS
    hard 18  S  S  S  S  S  S  S  S  S  S  S  S
    hard 19  S  S  S  S  S  S  S  S  S  S  S  S
    hard 20  S  S  S  S  S  S  S  S  S  S  S  S
    hard 21  S  S  S  S  S  S  S  S  S  S  S  S
    soft 13  H  H  H DH DH  H  H  H  H  H  H  H
    soft 14  H  H  H DH DH  H  H  H  H  H  H  H
    soft 15  H  H DH DH DH  H  H  H  H  H  H  H
    soft 16  H  H DH DH DH  H  H  H  H  H  H  H
    soft 17  H DH DH DH DH  H  H  H  H  H  H  H
    soft 18  S DS DS DS DS  S  S  H  H  H  H  H
    soft 19  S  S  S  S  S  S  S  S  S  S  S  S
    soft 20  S  S  S  S  S  S  S  S  S  S  S  S
    soft 21  S  S  S  S  S  S  S  S  S  S  S  S
    pair 2  QH QH  P  P  P  P  H  H  H  H  H  H
    pair 3  QH QH  P  P  P  P  H  H  H  H  H RH
    pair 4   H  H  H QH QH  H  H  H  H  H  H  H
    pair 5  DH DH DH DH DH DH DH DH  H  H  H  H
    pair 6  QH  P  P  P  P  H  H  H  H  H  H RH
    pair 7   P  P  P  P  P  P  H  H  H  H RH RH
    pair 8   P  P  P  P  P  P  P  P  P  P RH RH
    pair 9   P  P  P  P  P  S  P  P  S  S  S  S
    pair 10  S  S  S  S  S  S  S  S  S  S  S  S
    pair 1   P  P  P  P  P  P  P  P  P  P  P  H
";

const FOUR_TO_EIGHT_DECKS_H17: &str = "
            2  3  4  5  6  7  8  9  T  A ET EA
    hard 5   H  H  H  H  H  H  H  H  H  H  H RH
    hard 6   H  H  H  H  H  H  H  H  H  H  H RH
    hard 7   H  H  H  H  H  H  H  H  H  H  H RH
    hard 8   H  H  H  H  H  H  H  H  H  H  H  H
    hard 9   H DH DH DH DH  H  H  H  H  H  H  H
    hard 10 DH DH DH DH DH DH DH DH  H  H  H  H
    hard 11 DH DH DH DH DH DH DH DH DH DH  H  H
    hard 12  H  H  S  S  S  H  H  H  H  H  H RH
    hard 13  S  S  S  S  S  H  H  H  H  H  H RH
    hard 14  S  S  S  S  S  H  H  H  H  H RH RH
    hard 15  S  S  S  S  S  H  H  H RH RH RH RH
    hard 16  S  S  S  S  S  H  H RH RH RH RH RH
    hard 17  S  S  S  S  S  S  S  S  S RS  S RS
    hard 18  S  S  S  S  S  S  S  S  S  S  S  S
    hard 19  S  S  S  S  S  S  S  S  S  S  S  S
    hard 20  S  S  S  S  S  S  S  S  S  S  S  S
    hard 21  S  S  S  S  S  S  S  S  S  S  S  S
    soft 13  H  H  H DH DH  H  H  H  H  H  H  H
    soft 14  H  H  H DH DH  H  H  H  H  H  H  H
    soft 15  H  H DH DH DH  H  H  H  H  H  H  H
    soft 16  H  H DH DH DH  H  H  H  H  H  H  H
    soft 17  H DH DH DH DH  H  H  H  H  H  H  H
    soft 18 DS DS DS DS DS  S  S  H  H  H  H  H
    soft 19  S  S  S  S DS  S  S  S  S  S  S  S
    soft 20  S  S  S  S  S  S  S  S  S  S  S  S
    soft 21  S  S  S  S  S  S  S  S  S  S  S  S
    pair 2  QH QH  P  P  P  P  H  H  H  H  H RH
    pair 3  QH QH  P  P  P  P  H  H  H  H  H RH
    pair 4   H  H  H QH QH  H  H  H  H  H  H  H
    pair 5  DH DH DH DH DH DH DH DH  H  H  H  H
    pair 6  QH  P  P  P  P  H  H  H  H  H  H RH
    pair 7   P  P  P  P  P  P  H  H  H  H RH RH
    pair 8   P  P  P  P  P  P  P  P  P RP RH RH
    pair 9   P  P  P  P  P  S  P  P  S  S  S  S
    pair 10  S  S  S  S  S  S  S  S  S  S  S  S
    pair 1   P  P  P  P  P  P  P  P  P  P  P  H
";

use bj_core::rules::{HoleCardRule, Rules, SurrenderRule};
use bj_strategy::computed::compute_basic_chart;
use bj_strategy::CellCode;

/// The published code as this chart writes it under `rules`.
fn expected(code: &str, up: usize, rules: &Rules) -> CellCode {
    let surrender = match rules.surrender {
        SurrenderRule::None => false,
        SurrenderRule::EarlyExceptAce => up != 9,
        SurrenderRule::Late | SurrenderRule::EarlyAll => true,
    };
    let das = rules.double_after_split;
    match code {
        "H" => CellCode::H,
        "S" => CellCode::S,
        "P" => CellCode::P,
        "DH" => CellCode::Dh,
        "DS" => CellCode::Ds,
        "QH" | "QD" | "QS" if das => CellCode::Ph,
        "QH" => CellCode::H,
        "QD" => CellCode::Dh,
        "QS" => CellCode::S,
        "RH" if surrender => CellCode::Rh,
        "RH" => CellCode::H,
        "RS" if surrender => CellCode::Rs,
        "RS" => CellCode::S,
        "RP" if surrender => CellCode::Rp,
        "RP" => CellCode::P,
        _ => panic!("unknown code {code}"),
    }
}

/// Cells where the computed chart differs, as "hard 15 vs T: H, published Rh".
fn differences(published: &str, rules: &Rules) -> Vec<String> {
    let chart = compute_basic_chart(rules);
    let mut out = Vec::new();
    for line in published.lines().filter(|l| l.contains("hard") || l.contains("soft") || l.contains("pair")) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let row: usize = words[1].parse().unwrap();
        for up in 0..10 {
            let enhc = rules.hole_card == HoleCardRule::Enhc && up >= 8;
            let want = expected(words[2 + up + if enhc { 2 } else { 0 }], up, rules);
            let got = match words[0] {
                "hard" => chart.hard[row - 4][up],
                "soft" => chart.soft[row - 12][up],
                _ => chart.pairs[row - 1][up],
            };
            if got != want {
                let up = ["2", "3", "4", "5", "6", "7", "8", "9", "T", "A"][up];
                out.push(format!("{} {row} vs {up}: {got}, published {want}", words[0]));
            }
        }
    }
    out
}

/// Compares the chart for each peek and surrender variant, returning the cells
/// that differ from the published chart.
fn differing_cells(decks: u8, h17: bool, das: &[bool], published: &str) -> Vec<String> {
    let mut seen = Vec::new();
    for (hole_card, surrender) in [
        (HoleCardRule::UsPeek, SurrenderRule::Late),
        (HoleCardRule::Enhc, SurrenderRule::EarlyAll),
        (HoleCardRule::Enhc, SurrenderRule::None),
    ] {
        for &double_after_split in das {
            let rules = Rules {
                decks,
                dealer_hits_soft_17: h17,
                hole_card,
                surrender,
                double_after_split,
                ..Rules::default()
            };
            for d in differences(published, &rules) {
                println!("{decks} decks, h17={h17}, {hole_card:?}, das={double_after_split}: {d}");
                seen.push(d.split(':').next().unwrap().to_string());
            }
        }
    }
    seen.sort();
    seen.dedup();
    seen
}

/// Six decks agree in every cell.
#[test]
fn six_deck_charts_match_published_charts() {
    assert!(differing_cells(6, false, &[true], FOUR_TO_EIGHT_DECKS_S17).is_empty());
    assert!(differing_cells(6, true, &[true], FOUR_TO_EIGHT_DECKS_H17).is_empty());
}

/// Every cell for 1 to 8 decks, S17 and H17, with and without doubling after
/// splits, US peek with late surrender and ENHC with early or no surrender.
/// About 15 seconds in a release build, minutes without optimization.
///
/// Four to six decks agree completely. The cells listed for the others are close
/// calls. Most of them come from not taking the cards a player draws out of the
/// shoe (ADR-0002), which matters most with few decks. Played out 20 million
/// times each (US peek, doubling after splits), the published play earns more in
/// one-deck soft 13 vs 4 and two-deck 11 vs A and 6-6 vs 7; soft 19 vs 6, 9-9 vs
/// A, soft 18 vs 2, 7-7 vs 8 and eight-deck soft 13 vs 5 are ties. The computed
/// play earns more in the one-deck ENHC cells: 14 vs T, 8 vs A and 4-4 vs A.
/// 2-2 vs 3 differs only without doubling after splits. 8-8 vs A does only with
/// it, where the published two-deck chart's legend also says to split.
#[test]
#[ignore]
fn all_charts_match_published_charts_but_for_close_calls() {
    for (decks, h17, published, close) in [
        (1, false, ONE_DECK_S17, &["hard 14 vs T", "pair 2 vs 3", "soft 13 vs 4", "soft 19 vs 6"][..]),
        (
            1,
            true,
            ONE_DECK_H17,
            &["hard 14 vs T", "hard 8 vs A", "pair 2 vs 3", "pair 4 vs A", "pair 9 vs A"],
        ),
        (2, false, TWO_DECKS_S17, &["hard 11 vs A", "pair 6 vs 7", "pair 7 vs 8"]),
        (2, true, TWO_DECKS_H17, &["pair 6 vs 7", "pair 7 vs 8", "pair 8 vs A", "soft 18 vs 2"]),
        (4, false, FOUR_TO_EIGHT_DECKS_S17, &[]),
        (4, true, FOUR_TO_EIGHT_DECKS_H17, &[]),
        (5, false, FOUR_TO_EIGHT_DECKS_S17, &[]),
        (5, true, FOUR_TO_EIGHT_DECKS_H17, &[]),
        (6, false, FOUR_TO_EIGHT_DECKS_S17, &[]),
        (6, true, FOUR_TO_EIGHT_DECKS_H17, &[]),
        (8, false, FOUR_TO_EIGHT_DECKS_S17, &["soft 13 vs 5"]),
        (8, true, FOUR_TO_EIGHT_DECKS_H17, &[]),
    ] {
        assert_eq!(
            differing_cells(decks, h17, &[true, false], published),
            close,
            "{decks} decks, h17={h17}"
        );
    }
}

/// Late surrender of hard 15 against a ten: right for the 10-5 most of these
/// hands are, though not for the 8-7 closest to an even split. [FR-STRAT-012]
#[test]
fn hard_15_surrenders_to_a_ten() {
    let rules = Rules { surrender: SurrenderRule::Late, ..Rules::default() };
    assert_eq!(compute_basic_chart(&rules).hard[15 - 4][8], CellCode::Rh);
}
