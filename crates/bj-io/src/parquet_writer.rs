//! Parquet file writers for hands and decisions tables. [FR-IO-001] [FR-IO-002] [FR-IO-006]

use std::path::Path;
use std::sync::Arc;

use arrow::array::*;
use arrow::datatypes::*;
use arrow::record_batch::RecordBatch;
use parquet::arrow::ArrowWriter;
use parquet::basic::Compression;
use parquet::file::properties::WriterProperties;

use bj_sim::rows::{HandRow, DecisionRow};
use crate::error::IoError;
use crate::schema;

/// Write a batch of hand rows to a Parquet file with zstd compression. [FR-IO-001]
pub fn write_hands_parquet(path: &Path, rows: &[HandRow]) -> Result<(), IoError> {
    let schema = Arc::new(schema::hands_schema());
    let batch = hands_to_record_batch(rows, &schema)?;

    let props = WriterProperties::builder()
        .set_compression(Compression::ZSTD(Default::default()))
        .build();

    let file = std::fs::File::create(path)?;
    let mut writer = ArrowWriter::try_new(file, schema, Some(props))?;
    writer.write(&batch)?;
    writer.close()?;
    Ok(())
}

/// Write a batch of decision rows to a Parquet file with zstd compression. [FR-IO-002]
pub fn write_decisions_parquet(path: &Path, rows: &[DecisionRow]) -> Result<(), IoError> {
    let schema = Arc::new(schema::decisions_schema());
    let batch = decisions_to_record_batch(rows, &schema)?;

    let props = WriterProperties::builder()
        .set_compression(Compression::ZSTD(Default::default()))
        .build();

    let file = std::fs::File::create(path)?;
    let mut writer = ArrowWriter::try_new(file, schema, Some(props))?;
    writer.write(&batch)?;
    writer.close()?;
    Ok(())
}

fn hands_to_record_batch(rows: &[HandRow], schema: &Arc<Schema>) -> Result<RecordBatch, IoError> {
    let len = rows.len();

    let mut config_id = UInt32Builder::with_capacity(len);
    let mut chunk_id = UInt32Builder::with_capacity(len);
    let mut round_in_chunk = UInt32Builder::with_capacity(len);
    let mut shoe_id = UInt32Builder::with_capacity(len);
    let mut seat = UInt8Builder::with_capacity(len);
    let mut strategy_id = StringBuilder::with_capacity(len, len * 10);
    let mut hand_idx = UInt8Builder::with_capacity(len);
    let mut split_depth = UInt8Builder::with_capacity(len);
    let mut p_card1 = UInt8Builder::with_capacity(len);
    let mut p_card2 = UInt8Builder::with_capacity(len);
    let mut p_cards_builder = ListBuilder::new(UInt8Builder::with_capacity(len * 3));
    let mut p_final_total = UInt8Builder::with_capacity(len);
    let mut p_soft_final = BooleanBuilder::with_capacity(len);
    let mut dealer_up = UInt8Builder::with_capacity(len);
    let mut dealer_hole = UInt8Builder::with_capacity(len);
    let mut dealer_cards_builder = ListBuilder::new(UInt8Builder::with_capacity(len * 3));
    let mut dealer_final_total = UInt8Builder::with_capacity(len);
    let mut dealer_bust = BooleanBuilder::with_capacity(len);
    let mut dealer_bj = BooleanBuilder::with_capacity(len);
    let mut start_class = StringBuilder::with_capacity(len, len * 4);
    let mut actions = StringBuilder::with_capacity(len, len * 4);
    let mut first_action = UInt8Builder::with_capacity(len);
    let mut doubled = BooleanBuilder::with_capacity(len);
    let mut surrendered = BooleanBuilder::with_capacity(len);
    let mut is_bj = BooleanBuilder::with_capacity(len);
    let mut insured = BooleanBuilder::with_capacity(len);
    let mut insurance_net = Float32Builder::with_capacity(len);
    let mut bet = Float32Builder::with_capacity(len);
    let mut net = Float32Builder::with_capacity(len);
    let mut outcome = UInt8Builder::with_capacity(len);
    let mut book_first_action = UInt8Builder::with_capacity(len);
    let mut rc_start = Int16Builder::with_capacity(len);
    let mut tc_start = Float32Builder::with_capacity(len);
    let mut cards_remaining_start = UInt16Builder::with_capacity(len);
    let mut penetration_start = Float32Builder::with_capacity(len);
    let mut seats_active = UInt8Builder::with_capacity(len);

    for r in rows {
        config_id.append_value(r.config_id);
        chunk_id.append_value(r.chunk_id);
        round_in_chunk.append_value(r.round_in_chunk);
        shoe_id.append_value(r.shoe_id);
        seat.append_value(r.seat);
        strategy_id.append_value(&r.strategy_id);
        hand_idx.append_value(r.hand_idx);
        split_depth.append_value(r.split_depth);
        p_card1.append_value(r.p_card1);
        p_card2.append_value(r.p_card2);

        let values = p_cards_builder.values();
        for &v in &r.p_cards { values.append_value(v); }
        p_cards_builder.append(true);

        p_final_total.append_value(r.p_final_total);
        p_soft_final.append_value(r.p_soft_final);
        dealer_up.append_value(r.dealer_up);
        dealer_hole.append_value(r.dealer_hole);

        let values = dealer_cards_builder.values();
        for &v in &r.dealer_cards { values.append_value(v); }
        dealer_cards_builder.append(true);

        dealer_final_total.append_value(r.dealer_final_total);
        dealer_bust.append_value(r.dealer_bust);
        dealer_bj.append_value(r.dealer_bj);
        start_class.append_value(&r.start_class);
        actions.append_value(&r.actions);
        first_action.append_value(r.first_action);
        doubled.append_value(r.doubled);
        surrendered.append_value(r.surrendered);
        is_bj.append_value(r.is_bj);
        insured.append_value(r.insured);
        insurance_net.append_value(r.insurance_net);
        bet.append_value(r.bet);
        net.append_value(r.net);
        outcome.append_value(r.outcome);
        book_first_action.append_value(r.book_first_action);
        rc_start.append_value(r.rc_start);
        tc_start.append_value(r.tc_start);
        cards_remaining_start.append_value(r.cards_remaining_start);
        penetration_start.append_value(r.penetration_start);
        seats_active.append_value(r.seats_active);
    }

    let batch = RecordBatch::try_new(schema.clone(), vec![
        Arc::new(config_id.finish()),
        Arc::new(chunk_id.finish()),
        Arc::new(round_in_chunk.finish()),
        Arc::new(shoe_id.finish()),
        Arc::new(seat.finish()),
        Arc::new(strategy_id.finish()),
        Arc::new(hand_idx.finish()),
        Arc::new(split_depth.finish()),
        Arc::new(p_card1.finish()),
        Arc::new(p_card2.finish()),
        Arc::new(p_cards_builder.finish()),
        Arc::new(p_final_total.finish()),
        Arc::new(p_soft_final.finish()),
        Arc::new(dealer_up.finish()),
        Arc::new(dealer_hole.finish()),
        Arc::new(dealer_cards_builder.finish()),
        Arc::new(dealer_final_total.finish()),
        Arc::new(dealer_bust.finish()),
        Arc::new(dealer_bj.finish()),
        Arc::new(start_class.finish()),
        Arc::new(actions.finish()),
        Arc::new(first_action.finish()),
        Arc::new(doubled.finish()),
        Arc::new(surrendered.finish()),
        Arc::new(is_bj.finish()),
        Arc::new(insured.finish()),
        Arc::new(insurance_net.finish()),
        Arc::new(bet.finish()),
        Arc::new(net.finish()),
        Arc::new(outcome.finish()),
        Arc::new(book_first_action.finish()),
        Arc::new(rc_start.finish()),
        Arc::new(tc_start.finish()),
        Arc::new(cards_remaining_start.finish()),
        Arc::new(penetration_start.finish()),
        Arc::new(seats_active.finish()),
    ])?;
    Ok(batch)
}

fn decisions_to_record_batch(rows: &[DecisionRow], schema: &Arc<Schema>) -> Result<RecordBatch, IoError> {
    let len = rows.len();

    let mut config_id = UInt32Builder::with_capacity(len);
    let mut chunk_id = UInt32Builder::with_capacity(len);
    let mut round_in_chunk = UInt32Builder::with_capacity(len);
    let mut seat_col = UInt8Builder::with_capacity(len);
    let mut hand_idx = UInt8Builder::with_capacity(len);
    let mut decision_idx = UInt8Builder::with_capacity(len);
    let mut strategy_id = StringBuilder::with_capacity(len, len * 10);
    let mut p_total = UInt8Builder::with_capacity(len);
    let mut p_soft = BooleanBuilder::with_capacity(len);
    let mut p_pair = BooleanBuilder::with_capacity(len);
    let mut p_num_cards = UInt8Builder::with_capacity(len);
    let mut p_cards_builder = ListBuilder::new(UInt8Builder::with_capacity(len * 3));
    let mut dealer_up = UInt8Builder::with_capacity(len);
    let mut is_split_hand = BooleanBuilder::with_capacity(len);
    let mut split_depth = UInt8Builder::with_capacity(len);
    let mut allowed_mask = UInt8Builder::with_capacity(len);
    let mut action = UInt8Builder::with_capacity(len);
    let mut book_action = UInt8Builder::with_capacity(len);
    let mut basic_action = UInt8Builder::with_capacity(len);
    let mut rc = Int16Builder::with_capacity(len);
    let mut tc = Float32Builder::with_capacity(len);
    let mut cards_remaining = UInt16Builder::with_capacity(len);
    let mut remaining_builder = FixedSizeListBuilder::new(UInt16Builder::with_capacity(len * 10), 10);
    let mut hand_net = Float32Builder::with_capacity(len);
    let mut round_seat_net = Float32Builder::with_capacity(len);

    for r in rows {
        config_id.append_value(r.config_id);
        chunk_id.append_value(r.chunk_id);
        round_in_chunk.append_value(r.round_in_chunk);
        seat_col.append_value(r.seat);
        hand_idx.append_value(r.hand_idx);
        decision_idx.append_value(r.decision_idx);
        strategy_id.append_value(&r.strategy_id);
        p_total.append_value(r.p_total);
        p_soft.append_value(r.p_soft);
        p_pair.append_value(r.p_pair);
        p_num_cards.append_value(r.p_num_cards);

        let values = p_cards_builder.values();
        for &v in &r.p_cards { values.append_value(v); }
        p_cards_builder.append(true);

        dealer_up.append_value(r.dealer_up);
        is_split_hand.append_value(r.is_split_hand);
        split_depth.append_value(r.split_depth);
        allowed_mask.append_value(r.allowed_mask);
        action.append_value(r.action);
        book_action.append_value(r.book_action);
        basic_action.append_value(r.basic_action);
        rc.append_value(r.rc);
        tc.append_value(r.tc);
        cards_remaining.append_value(r.cards_remaining);

        let values = remaining_builder.values();
        for &v in &r.remaining_by_rank { values.append_value(v); }
        remaining_builder.append(true);

        hand_net.append_value(r.hand_net);
        round_seat_net.append_value(r.round_seat_net);
    }

    let batch = RecordBatch::try_new(schema.clone(), vec![
        Arc::new(config_id.finish()),
        Arc::new(chunk_id.finish()),
        Arc::new(round_in_chunk.finish()),
        Arc::new(seat_col.finish()),
        Arc::new(hand_idx.finish()),
        Arc::new(decision_idx.finish()),
        Arc::new(strategy_id.finish()),
        Arc::new(p_total.finish()),
        Arc::new(p_soft.finish()),
        Arc::new(p_pair.finish()),
        Arc::new(p_num_cards.finish()),
        Arc::new(p_cards_builder.finish()),
        Arc::new(dealer_up.finish()),
        Arc::new(is_split_hand.finish()),
        Arc::new(split_depth.finish()),
        Arc::new(allowed_mask.finish()),
        Arc::new(action.finish()),
        Arc::new(book_action.finish()),
        Arc::new(basic_action.finish()),
        Arc::new(rc.finish()),
        Arc::new(tc.finish()),
        Arc::new(cards_remaining.finish()),
        Arc::new(remaining_builder.finish()),
        Arc::new(hand_net.finish()),
        Arc::new(round_seat_net.finish()),
    ])?;
    Ok(batch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sample_hand_row() -> HandRow {
        HandRow {
            config_id: 0,
            chunk_id: 0, round_in_chunk: 0, shoe_id: 0,
            seat: 0, strategy_id: "test".to_string(),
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
            rc_start: 0, tc_start: 0.0,
            cards_remaining_start: 300, penetration_start: 0.04,
            seats_active: 1,
        }
    }

    fn sample_decision_row() -> DecisionRow {
        DecisionRow {
            config_id: 0,
            chunk_id: 0, round_in_chunk: 0,
            seat: 0, hand_idx: 0, decision_idx: 0,
            strategy_id: "test".to_string(),
            p_total: 16, p_soft: false, p_pair: false,
            p_num_cards: 2, p_cards: vec![10, 6],
            dealer_up: 7, is_split_hand: false, split_depth: 0,
            allowed_mask: 3, action: 0, book_action: 0, basic_action: 0,
            rc: 0, tc: 0.0, cards_remaining: 300,
            remaining_by_rank: [24; 10],
            hand_net: -1.0, round_seat_net: -1.0,
        }
    }

    #[test]
    fn parquet_hands_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hands.parquet");
        let rows = vec![sample_hand_row(); 5];
        write_hands_parquet(&path, &rows).unwrap();
        assert!(path.exists());
        let metadata = fs::metadata(&path).unwrap();
        assert!(metadata.len() > 0);

        // Read back and verify row count.
        let file = fs::File::open(&path).unwrap();
        let reader = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(file).unwrap();
        let reader = reader.build().unwrap();
        let total: usize = reader.map(|b| b.unwrap().num_rows()).sum();
        assert_eq!(total, 5);
    }

    #[test]
    fn parquet_decisions_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("decisions.parquet");
        let rows = vec![sample_decision_row(); 3];
        write_decisions_parquet(&path, &rows).unwrap();
        assert!(path.exists());

        let file = fs::File::open(&path).unwrap();
        let reader = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(file).unwrap();
        let reader = reader.build().unwrap();
        let total: usize = reader.map(|b| b.unwrap().num_rows()).sum();
        assert_eq!(total, 3);
    }
}
