//! Arrow schemas for hands and decisions tables.

use std::sync::Arc;

use arrow::datatypes::{DataType, Field, Schema};

/// Arrow schema for the hands table (SPEC §9.1). [FR-IO-001]
pub fn hands_schema() -> Schema {
    Schema::new(vec![
        Field::new("config_id", DataType::UInt32, false),
        Field::new("chunk_id", DataType::UInt32, false),
        Field::new("round_in_chunk", DataType::UInt32, false),
        Field::new("shoe_id", DataType::UInt32, false),
        Field::new("seat", DataType::UInt8, false),
        Field::new("strategy_id", DataType::Utf8, false),
        Field::new("hand_idx", DataType::UInt8, false),
        Field::new("split_depth", DataType::UInt8, false),
        Field::new("p_card1", DataType::UInt8, false),
        Field::new("p_card2", DataType::UInt8, false),
        Field::new("p_cards", DataType::List(Arc::new(Field::new("item", DataType::UInt8, true))), false),
        Field::new("p_final_total", DataType::UInt8, false),
        Field::new("p_soft_final", DataType::Boolean, false),
        Field::new("dealer_up", DataType::UInt8, false),
        Field::new("dealer_hole", DataType::UInt8, false),
        Field::new("dealer_cards", DataType::List(Arc::new(Field::new("item", DataType::UInt8, true))), false),
        Field::new("dealer_final_total", DataType::UInt8, false),
        Field::new("dealer_bust", DataType::Boolean, false),
        Field::new("dealer_bj", DataType::Boolean, false),
        Field::new("start_class", DataType::Utf8, false),
        Field::new("actions", DataType::Utf8, false),
        Field::new("first_action", DataType::UInt8, false),
        Field::new("doubled", DataType::Boolean, false),
        Field::new("surrendered", DataType::Boolean, false),
        Field::new("is_bj", DataType::Boolean, false),
        Field::new("insured", DataType::Boolean, false),
        Field::new("insurance_net", DataType::Float32, false),
        Field::new("bet", DataType::Float32, false),
        Field::new("net", DataType::Float32, false),
        Field::new("outcome", DataType::UInt8, false),
        Field::new("book_first_action", DataType::UInt8, false),
        Field::new("rc_start", DataType::Int16, false),
        Field::new("tc_start", DataType::Float32, false),
        Field::new("cards_remaining_start", DataType::UInt16, false),
        Field::new("penetration_start", DataType::Float32, false),
        Field::new("seats_active", DataType::UInt8, false),
    ])
}

/// Arrow schema for the decisions table (SPEC §9.2). [FR-IO-002]
pub fn decisions_schema() -> Schema {
    Schema::new(vec![
        Field::new("config_id", DataType::UInt32, false),
        Field::new("chunk_id", DataType::UInt32, false),
        Field::new("round_in_chunk", DataType::UInt32, false),
        Field::new("seat", DataType::UInt8, false),
        Field::new("hand_idx", DataType::UInt8, false),
        Field::new("decision_idx", DataType::UInt8, false),
        Field::new("strategy_id", DataType::Utf8, false),
        Field::new("p_total", DataType::UInt8, false),
        Field::new("p_soft", DataType::Boolean, false),
        Field::new("p_pair", DataType::Boolean, false),
        Field::new("p_num_cards", DataType::UInt8, false),
        Field::new("p_cards", DataType::List(Arc::new(Field::new("item", DataType::UInt8, true))), false),
        Field::new("dealer_up", DataType::UInt8, false),
        Field::new("is_split_hand", DataType::Boolean, false),
        Field::new("split_depth", DataType::UInt8, false),
        Field::new("allowed_mask", DataType::UInt8, false),
        Field::new("action", DataType::UInt8, false),
        Field::new("book_action", DataType::UInt8, false),
        Field::new("basic_action", DataType::UInt8, false),
        Field::new("rc", DataType::Int16, false),
        Field::new("tc", DataType::Float32, false),
        Field::new("cards_remaining", DataType::UInt16, false),
        Field::new(
            "remaining_by_rank",
            DataType::FixedSizeList(
                Arc::new(Field::new("item", DataType::UInt16, true)),
                10,
            ),
            false,
        ),
        Field::new("hand_net", DataType::Float32, false),
        Field::new("round_seat_net", DataType::Float32, false),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hands_schema_field_count() {
        let s = hands_schema();
        assert_eq!(s.fields().len(), 36);
    }

    #[test]
    fn decisions_schema_field_count() {
        let s = decisions_schema();
        assert_eq!(s.fields().len(), 25);
    }
}
