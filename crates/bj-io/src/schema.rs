//! The columns of the hands, decisions and bets tables, each with the value a row has
//! there. Parquet and CSV files are both written from these lists; what a column
//! means is in SPEC §9.1, §9.2 and §9.5. [FR-IO-001] [FR-IO-002] [FR-IO-030]

use std::collections::HashMap;
use std::sync::Arc;

use arrow::array::*;
use arrow::datatypes::{DataType, Field, Schema};

use bj_sim::rows::{BetRow, DecisionRow, HandRow};

/// What a column may be used for. [FR-IO-020]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Identifies or groups rows.
    Key,
    /// Known to the player at that point.
    Feature,
    /// What the seat did, and how it came to.
    Action,
    /// What another player would have done, or thinks of the actions.
    Reference,
    /// Known only once the round is over, or never shown to the player.
    Outcome,
}

impl Role {
    /// Its name in a Parquet field's metadata, under [`ROLE_KEY`].
    pub fn name(self) -> &'static str {
        match self {
            Role::Key => "key",
            Role::Feature => "feature",
            Role::Action => "action",
            Role::Reference => "reference",
            Role::Outcome => "outcome",
        }
    }
}

/// Metadata key under which each Parquet field stores its role.
pub const ROLE_KEY: &str = "bjsim.role";

type Get<R, T> = fn(&R) -> T;

/// How to read a column's value from a row.
pub(crate) enum Value<R: 'static> {
    /// The same in every row of a file.
    RunId,
    U8(Get<R, u8>),
    U16(Get<R, u16>),
    U32(Get<R, u32>),
    I16(Get<R, i16>),
    F32(Get<R, f32>),
    Bool(Get<R, bool>),
    Str(fn(&R) -> &str),
    OptU8(Get<R, Option<u8>>),
    OptU32(Get<R, Option<u32>>),
    OptF32(Get<R, Option<f32>>),
    OptF64(Get<R, Option<f64>>),
    Cards(fn(&R) -> &[u8]),
    Ranks(fn(&R) -> &[u16; 10]),
}

pub(crate) struct Column<R: 'static> {
    pub name: &'static str,
    pub role: Role,
    pub value: Value<R>,
}

impl<R> Column<R> {
    fn field(&self) -> Field {
        let item = |t| Arc::new(Field::new("item", t, true));
        let (data_type, nullable) = match self.value {
            Value::RunId | Value::Str(_) => (DataType::Utf8, false),
            Value::U8(_) => (DataType::UInt8, false),
            Value::U16(_) => (DataType::UInt16, false),
            Value::U32(_) => (DataType::UInt32, false),
            Value::I16(_) => (DataType::Int16, false),
            Value::F32(_) => (DataType::Float32, false),
            Value::Bool(_) => (DataType::Boolean, false),
            Value::OptU8(_) => (DataType::UInt8, true),
            Value::OptU32(_) => (DataType::UInt32, true),
            Value::OptF32(_) => (DataType::Float32, true),
            Value::OptF64(_) => (DataType::Float64, true),
            Value::Cards(_) => (DataType::List(item(DataType::UInt8)), false),
            Value::Ranks(_) => (DataType::FixedSizeList(item(DataType::UInt16), 10), false),
        };
        let role = HashMap::from([(ROLE_KEY.to_string(), self.role.name().to_string())]);
        Field::new(self.name, data_type, nullable).with_metadata(role)
    }

    /// The column's values as an Arrow array.
    pub(crate) fn array(&self, run_id: &str, rows: &[R]) -> ArrayRef {
        match self.value {
            Value::RunId => Arc::new(StringArray::from_iter_values(rows.iter().map(|_| run_id))),
            Value::Str(get) => Arc::new(StringArray::from_iter_values(rows.iter().map(get))),
            Value::U8(get) => Arc::new(UInt8Array::from_iter_values(rows.iter().map(get))),
            Value::U16(get) => Arc::new(UInt16Array::from_iter_values(rows.iter().map(get))),
            Value::U32(get) => Arc::new(UInt32Array::from_iter_values(rows.iter().map(get))),
            Value::I16(get) => Arc::new(Int16Array::from_iter_values(rows.iter().map(get))),
            Value::F32(get) => Arc::new(Float32Array::from_iter_values(rows.iter().map(get))),
            Value::Bool(get) => Arc::new(BooleanArray::from_iter(rows.iter().map(|r| Some(get(r))))),
            Value::OptU8(get) => Arc::new(UInt8Array::from_iter(rows.iter().map(get))),
            Value::OptU32(get) => Arc::new(UInt32Array::from_iter(rows.iter().map(get))),
            Value::OptF32(get) => Arc::new(Float32Array::from_iter(rows.iter().map(get))),
            Value::OptF64(get) => Arc::new(Float64Array::from_iter(rows.iter().map(get))),
            Value::Cards(get) => {
                let mut lists = ListBuilder::new(UInt8Builder::with_capacity(rows.len() * 3));
                for r in rows {
                    lists.values().append_slice(get(r));
                    lists.append(true);
                }
                Arc::new(lists.finish())
            }
            Value::Ranks(get) => {
                let values = UInt16Builder::with_capacity(rows.len() * 10);
                let mut lists = FixedSizeListBuilder::with_capacity(values, 10, rows.len());
                for r in rows {
                    lists.values().append_slice(get(r));
                    lists.append(true);
                }
                Arc::new(lists.finish())
            }
        }
    }

    /// One row's value as CSV text: empty when missing, lists as `10,6,5`.
    pub(crate) fn text(&self, run_id: &str, row: &R) -> String {
        fn or_empty<T: ToString>(value: Option<T>) -> String {
            value.map_or_else(String::new, |v| v.to_string())
        }
        fn joined<T: ToString>(values: &[T]) -> String {
            values.iter().map(T::to_string).collect::<Vec<_>>().join(",")
        }
        match self.value {
            Value::RunId => run_id.to_string(),
            Value::Str(get) => get(row).to_string(),
            Value::U8(get) => get(row).to_string(),
            Value::U16(get) => get(row).to_string(),
            Value::U32(get) => get(row).to_string(),
            Value::I16(get) => get(row).to_string(),
            Value::F32(get) => get(row).to_string(),
            Value::Bool(get) => get(row).to_string(),
            Value::OptU8(get) => or_empty(get(row)),
            Value::OptU32(get) => or_empty(get(row)),
            Value::OptF32(get) => or_empty(get(row)),
            Value::OptF64(get) => or_empty(get(row)),
            Value::Cards(get) => joined(get(row)),
            Value::Ranks(get) => joined(get(row)),
        }
    }
}

/// `name: Role, Value(expression over the row r);` per column, in file order.
macro_rules! columns {
    ($row:ty; $($name:literal $role:ident $kind:ident $(= $value:expr)?;)+) => {
        &[$(Column::<$row> { name: $name, role: Role::$role, value: columns!(@ $kind $($value)?) }),+]
    };
    (@ RunId) => { Value::RunId };
    (@ $kind:ident $value:expr) => { Value::$kind($value) };
}

/// SPEC §9.1. [FR-IO-001] [FR-IO-019]
pub(crate) const HANDS: &[Column<HandRow>] = columns! { HandRow;
    "run_id" Key RunId;
    "config_id" Key U32 = |r| r.config_id;
    "chunk_id" Key U32 = |r| r.chunk_id;
    "shoe_id" Key U32 = |r| r.shoe_id;
    "session_in_chunk" Key OptU32 = |r| r.session_in_chunk;
    "round_in_session" Key OptU32 = |r| r.round_in_session;
    "round_in_chunk" Key U32 = |r| r.round_in_chunk;
    "seat" Key U8 = |r| r.seat;
    "hand_idx" Key U8 = |r| r.hand_idx;
    "fold" Key U8 = |r| r.fold;
    "table_sees_hidden" Key Bool = |r| r.table_sees_hidden;
    "strategy_id" Action Str = |r| &r.strategy_id;
    "initial_bet" Feature F32 = |r| r.initial_bet;
    "bankroll_start" Feature OptF64 = |r| r.bankroll_start;
    "rc_start" Feature I16 = |r| r.rc_start;
    "tc_start" Feature F32 = |r| r.tc_start;
    "cards_remaining_start" Feature U16 = |r| r.cards_remaining_start;
    "penetration_start" Feature F32 = |r| r.penetration_start;
    "seats_active" Feature U8 = |r| r.seats_active;
    "split_depth" Outcome U8 = |r| r.split_depth;
    "p_card1" Outcome U8 = |r| r.p_card1;
    "p_card2" Outcome U8 = |r| r.p_card2;
    "p_cards" Outcome Cards = |r| &r.p_cards;
    "p_final_total" Outcome U8 = |r| r.p_final_total;
    "p_soft_final" Outcome Bool = |r| r.p_soft_final;
    "dealer_up" Outcome U8 = |r| r.dealer_up;
    "dealer_hole" Outcome U8 = |r| r.dealer_hole;
    "dealer_cards" Outcome Cards = |r| &r.dealer_cards;
    "dealer_final_total" Outcome U8 = |r| r.dealer_final_total;
    "dealer_bust" Outcome Bool = |r| r.dealer_bust;
    "dealer_bj" Outcome Bool = |r| r.dealer_bj;
    "start_class" Outcome Str = |r| &r.start_class;
    "actions" Outcome Str = |r| &r.actions;
    "first_action" Outcome U8 = |r| r.first_action;
    "book_first_action" Outcome U8 = |r| r.book_first_action;
    "doubled" Outcome Bool = |r| r.doubled;
    "surrendered" Outcome Bool = |r| r.surrendered;
    "is_bj" Outcome Bool = |r| r.is_bj;
    "insured" Outcome Bool = |r| r.insured;
    "insurance_net" Outcome F32 = |r| r.insurance_net;
    "bet" Outcome F32 = |r| r.bet;
    "net" Outcome F32 = |r| r.net;
    "outcome" Outcome U8 = |r| r.outcome;
};

/// SPEC §9.2. [FR-IO-002] [FR-IO-019] [FR-IO-020] [FR-IO-022]
pub(crate) const DECISIONS: &[Column<DecisionRow>] = columns! { DecisionRow;
    "run_id" Key RunId;
    "config_id" Key U32 = |r| r.config_id;
    "chunk_id" Key U32 = |r| r.chunk_id;
    "shoe_id" Key U32 = |r| r.shoe_id;
    "session_in_chunk" Key OptU32 = |r| r.session_in_chunk;
    "round_in_chunk" Key U32 = |r| r.round_in_chunk;
    "seat" Key U8 = |r| r.seat;
    "decision_idx" Key U8 = |r| r.decision_idx;
    "prev_decision_idx" Key OptU8 = |r| r.prev_decision_idx;
    "hand_idx" Key U8 = |r| r.hand_idx;
    "fold" Key U8 = |r| r.fold;
    "table_sees_hidden" Key Bool = |r| r.table_sees_hidden;
    "decision_kind" Feature Str = |r| r.decision_kind.name();
    "p_total" Feature U8 = |r| r.p_total;
    "p_soft" Feature Bool = |r| r.p_soft;
    "p_pair" Feature Bool = |r| r.p_pair;
    "p_num_cards" Feature U8 = |r| r.p_num_cards;
    "p_cards" Feature Cards = |r| &r.p_cards;
    "is_split_hand" Feature Bool = |r| r.is_split_hand;
    "split_depth" Feature U8 = |r| r.split_depth;
    "num_hands" Feature U8 = |r| r.num_hands;
    "dealer_up" Feature U8 = |r| r.dealer_up;
    "allowed_mask" Feature U16 = |r| r.allowed_mask;
    "initial_bet" Feature F32 = |r| r.initial_bet;
    "bankroll_start" Feature OptF64 = |r| r.bankroll_start;
    "extra_bets" Feature OptF32 = |r| r.extra_bets;
    "rc" Feature I16 = |r| r.rc;
    "tc" Feature F32 = |r| r.tc;
    "cards_remaining" Feature U16 = |r| r.cards_remaining;
    "remaining_by_rank" Feature Ranks = |r| &r.remaining_by_rank;
    "strategy_id" Action Str = |r| &r.strategy_id;
    "action" Action U8 = |r| r.action;
    "action_prob" Action F32 = |r| r.action_prob;
    "book_action" Reference U8 = |r| r.book_action;
    "basic_action" Reference U8 = |r| r.basic_action;
    "ev_hit" Reference OptF32 = |r| r.evs.hit;
    "ev_stand" Reference OptF32 = |r| r.evs.stand;
    "ev_double" Reference OptF32 = |r| r.evs.double;
    "ev_split" Reference OptF32 = |r| r.evs.split;
    "ev_surrender" Reference OptF32 = |r| r.evs.surrender;
    "ev_decline" Reference OptF32 = |r| r.evs.decline;
    "ev_take" Reference OptF32 = |r| r.evs.take;
    "out_reward" Outcome F32 = |r| r.out_reward;
    "out_return" Outcome F32 = |r| r.out_return;
    "out_terminal" Outcome Bool = |r| r.out_terminal;
    "out_round_done" Outcome Bool = |r| r.out_round_done;
    "out_hand_net" Outcome F32 = |r| r.out_hand_net;
    "out_seat_net" Outcome F32 = |r| r.out_seat_net;
};

/// SPEC §9.5. [FR-IO-030]
pub(crate) const BETS: &[Column<BetRow>] = columns! { BetRow;
    "run_id" Key RunId;
    "config_id" Key U32 = |r| r.config_id;
    "chunk_id" Key U32 = |r| r.chunk_id;
    "shoe_id" Key U32 = |r| r.shoe_id;
    "session_in_chunk" Key OptU32 = |r| r.session_in_chunk;
    "round_in_session" Key OptU32 = |r| r.round_in_session;
    "round_in_chunk" Key U32 = |r| r.round_in_chunk;
    "seat" Key U8 = |r| r.seat;
    "fold" Key U8 = |r| r.fold;
    "table_sees_hidden" Key Bool = |r| r.table_sees_hidden;
    "min_bet" Feature U32 = |r| r.min_bet;
    "max_bet" Feature U32 = |r| r.max_bet;
    "bankroll_start" Feature OptF64 = |r| r.bankroll_start;
    "rounds_left" Feature OptU32 = |r| r.rounds_left;
    "rc_start" Feature I16 = |r| r.rc_start;
    "tc_start" Feature F32 = |r| r.tc_start;
    "cards_remaining_start" Feature U16 = |r| r.cards_remaining_start;
    "penetration_start" Feature F32 = |r| r.penetration_start;
    "remaining_by_rank" Feature Ranks = |r| &r.remaining_by_rank;
    "seats_active" Feature U8 = |r| r.seats_active;
    "strategy_id" Action Str = |r| &r.strategy_id;
    "initial_bet" Action F32 = |r| r.initial_bet;
    "round_ev" Reference OptF32 = |r| r.round_ev;
    "net" Outcome F32 = |r| r.net;
};

/// A feature's value, for callers that want it outside a table.
#[derive(Debug, Clone, PartialEq)]
pub enum FeatureValue<'a> {
    /// `None` where the table has a null.
    Number(Option<f64>),
    Text(&'a str),
    List(Vec<u16>),
}

/// The name and value of every feature column of the decisions table.
/// [FR-RUN-017] [FR-IO-020]
pub fn decision_features(row: &DecisionRow) -> Vec<(&'static str, FeatureValue<'_>)> {
    use FeatureValue::*;
    let features = DECISIONS.iter().filter(|c| c.role == Role::Feature);
    features
        .map(|c| {
            let value = match c.value {
                Value::RunId => unreachable!("a key"),
                Value::Str(get) => Text(get(row)),
                Value::U8(get) => Number(Some(get(row).into())),
                Value::U16(get) => Number(Some(get(row).into())),
                Value::U32(get) => Number(Some(get(row).into())),
                Value::I16(get) => Number(Some(get(row).into())),
                Value::F32(get) => Number(Some(get(row).into())),
                Value::Bool(get) => Number(Some(get(row).into())),
                Value::OptU8(get) => Number(get(row).map(f64::from)),
                Value::OptU32(get) => Number(get(row).map(f64::from)),
                Value::OptF32(get) => Number(get(row).map(f64::from)),
                Value::OptF64(get) => Number(get(row)),
                Value::Cards(get) => List(get(row).iter().map(|&v| v.into()).collect()),
                Value::Ranks(get) => List(get(row).to_vec()),
            };
            (c.name, value)
        })
        .collect()
}

pub(crate) fn schema_of<R>(columns: &[Column<R>]) -> Schema {
    Schema::new(columns.iter().map(Column::field).collect::<Vec<_>>())
}

/// Arrow schema for the hands table. Each field's metadata holds its role.
pub fn hands_schema() -> Schema {
    schema_of(HANDS)
}

/// Arrow schema for the decisions table. Each field's metadata holds its role.
pub fn decisions_schema() -> Schema {
    schema_of(DECISIONS)
}

/// Arrow schema for the bets table. Each field's metadata holds its role.
pub fn bets_schema() -> Schema {
    schema_of(BETS)
}

/// Name and role of each column of `"hands"`, `"decisions"` or `"bets"`. [FR-IO-020]
pub fn column_roles(table: &str) -> Option<Vec<(&'static str, Role)>> {
    fn roles<R>(columns: &[Column<R>]) -> Vec<(&'static str, Role)> {
        columns.iter().map(|c| (c.name, c.role)).collect()
    }
    match table {
        "hands" => Some(roles(HANDS)),
        "decisions" => Some(roles(DECISIONS)),
        "bets" => Some(roles(BETS)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // [FR-IO-020]
    #[test]
    fn outcomes_can_be_told_by_name_and_by_metadata() {
        for (name, role) in column_roles("decisions").unwrap() {
            assert_eq!(name.starts_with("out_"), role == Role::Outcome, "{name}");
            assert_eq!(decisions_schema().field_with_name(name).unwrap().metadata()[ROLE_KEY], role.name());
        }
        assert!(column_roles("shoes").is_none());
    }

    /// SPEC §9 is where the columns are explained, so it must know them all, in
    /// this order and with these roles.
    #[test]
    fn the_spec_lists_these_columns() {
        // [FR-IO-001] [FR-IO-002] [FR-IO-020] [FR-IO-030]
        let spec = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../SPEC.md")).unwrap();
        let section = |from: &str, to: &str| {
            let start = spec.find(from).unwrap();
            &spec[start..start + spec[start..].find(to).unwrap()]
        };
        for (table, text) in [("hands", section("### 9.1", "### 9.2")), ("decisions", section("### 9.2", "### 9.3")), ("bets", section("### 9.5", "\n---"))] {
            let mut listed = Vec::new();
            for line in text.lines().filter(|l| l.starts_with("| `")) {
                let cells: Vec<_> = line.split('|').map(str::trim).collect();
                for name in cells[1].split(", ") {
                    listed.push((name.trim_matches('`').to_string(), cells[3].to_string()));
                }
            }
            let columns: Vec<_> = column_roles(table)
                .unwrap()
                .iter()
                .map(|(name, role)| (name.to_string(), role.name().to_string()))
                .collect();
            assert_eq!(listed, columns, "{table}");
        }
    }
}
