//! CSV file writers for hands and decisions tables. [FR-IO-001] [FR-IO-002]

use std::path::Path;

use bj_sim::rows::{HandRow, DecisionRow};
use crate::error::IoError;

/// Serialize a list of u8 values as a quoted comma-separated string, e.g. "10,6,5".
fn list_to_csv(vals: &[u8]) -> String {
    vals.iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

/// Serialize a list of u16 values as a quoted comma-separated string.
fn list_u16_to_csv(vals: &[u16]) -> String {
    vals.iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

/// Write hand rows to a CSV file. [FR-IO-001]
pub fn write_hands_csv(path: &Path, rows: &[HandRow]) -> Result<(), IoError> {
    let mut wtr = csv::Writer::from_path(path)?;

    // Header
    wtr.write_record([
        "config_id", "chunk_id", "round_in_chunk", "shoe_id", "seat", "strategy_id",
        "hand_idx", "split_depth", "p_card1", "p_card2", "p_cards",
        "p_final_total", "p_soft_final", "dealer_up", "dealer_hole",
        "dealer_cards", "dealer_final_total", "dealer_bust", "dealer_bj",
        "start_class", "actions", "first_action", "doubled", "surrendered",
        "is_bj", "insured", "insurance_net", "bet", "net", "outcome",
        "book_first_action", "rc_start", "tc_start", "cards_remaining_start",
        "penetration_start", "seats_active",
    ])?;

    for r in rows {
        wtr.write_record(&[
            r.config_id.to_string(),
            r.chunk_id.to_string(),
            r.round_in_chunk.to_string(),
            r.shoe_id.to_string(),
            r.seat.to_string(),
            r.strategy_id.clone(),
            r.hand_idx.to_string(),
            r.split_depth.to_string(),
            r.p_card1.to_string(),
            r.p_card2.to_string(),
            list_to_csv(&r.p_cards),
            r.p_final_total.to_string(),
            r.p_soft_final.to_string(),
            r.dealer_up.to_string(),
            r.dealer_hole.to_string(),
            list_to_csv(&r.dealer_cards),
            r.dealer_final_total.to_string(),
            r.dealer_bust.to_string(),
            r.dealer_bj.to_string(),
            r.start_class.clone(),
            r.actions.clone(),
            r.first_action.to_string(),
            r.doubled.to_string(),
            r.surrendered.to_string(),
            r.is_bj.to_string(),
            r.insured.to_string(),
            r.insurance_net.to_string(),
            r.bet.to_string(),
            r.net.to_string(),
            r.outcome.to_string(),
            r.book_first_action.to_string(),
            r.rc_start.to_string(),
            r.tc_start.to_string(),
            r.cards_remaining_start.to_string(),
            r.penetration_start.to_string(),
            r.seats_active.to_string(),
        ])?;
    }

    wtr.flush()?;
    Ok(())
}

/// Write decision rows to a CSV file. [FR-IO-002]
pub fn write_decisions_csv(path: &Path, rows: &[DecisionRow]) -> Result<(), IoError> {
    let mut wtr = csv::Writer::from_path(path)?;

    wtr.write_record([
        "config_id", "chunk_id", "round_in_chunk", "seat", "hand_idx", "decision_idx",
        "strategy_id", "p_total", "p_soft", "p_pair", "p_num_cards",
        "p_cards", "dealer_up", "is_split_hand", "split_depth",
        "allowed_mask", "action", "book_action", "basic_action",
        "rc", "tc", "cards_remaining", "remaining_by_rank",
        "hand_net", "round_seat_net",
    ])?;

    for r in rows {
        wtr.write_record(&[
            r.config_id.to_string(),
            r.chunk_id.to_string(),
            r.round_in_chunk.to_string(),
            r.seat.to_string(),
            r.hand_idx.to_string(),
            r.decision_idx.to_string(),
            r.strategy_id.clone(),
            r.p_total.to_string(),
            r.p_soft.to_string(),
            r.p_pair.to_string(),
            r.p_num_cards.to_string(),
            list_to_csv(&r.p_cards),
            r.dealer_up.to_string(),
            r.is_split_hand.to_string(),
            r.split_depth.to_string(),
            r.allowed_mask.to_string(),
            r.action.to_string(),
            r.book_action.to_string(),
            r.basic_action.to_string(),
            r.rc.to_string(),
            r.tc.to_string(),
            r.cards_remaining.to_string(),
            list_u16_to_csv(&r.remaining_by_rank),
            r.hand_net.to_string(),
            r.round_seat_net.to_string(),
        ])?;
    }

    wtr.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_hand_row() -> HandRow {
        HandRow {
            config_id: 0,
            chunk_id: 0, round_in_chunk: 5, shoe_id: 1,
            seat: 0, strategy_id: "book_card".to_string(),
            hand_idx: 0, split_depth: 0,
            p_card1: 10, p_card2: 6,
            p_cards: vec![10, 6, 10],
            p_final_total: 26, p_soft_final: false,
            dealer_up: 7, dealer_hole: 10,
            dealer_cards: vec![7, 10],
            dealer_final_total: 17, dealer_bust: false, dealer_bj: false,
            start_class: "H16".to_string(), actions: "H".to_string(),
            first_action: 0, doubled: false, surrendered: false,
            is_bj: false, insured: false, insurance_net: 0.0,
            bet: 1.0, net: -1.0, outcome: 5,
            book_first_action: 0,
            rc_start: 2, tc_start: 0.5,
            cards_remaining_start: 280, penetration_start: 0.1,
            seats_active: 1,
        }
    }

    #[test]
    fn csv_hands_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hands.csv");
        let rows = vec![sample_hand_row(); 3];
        write_hands_csv(&path, &rows).unwrap();

        // Read back
        let content = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 4); // header + 3 rows
        assert!(lines[0].starts_with("config_id,chunk_id,"));
    }

    #[test]
    fn csv_list_formatting() {
        assert_eq!(list_to_csv(&[10, 6, 5]), "10,6,5");
        assert_eq!(list_to_csv(&[]), "");
        assert_eq!(list_u16_to_csv(&[24, 24, 24]), "24,24,24");
    }
}
