//! What the row and Excel accumulators record for a run, checked against each other.

use std::collections::{BTreeMap, HashSet};

use bj_sim::chunk::run_chunk;
use bj_sim::excel_aggregator::{dealer_up_col, index_to_class, start_class_index};
use bj_sim::resolve::resolve_seats;
use bj_sim::{ExcelAccumulator, ExperimentConfig, HandRow, RoundCollector};

const SPLIT: usize = 3;

/// Play one chunk, recording rows and Excel accumulators.
fn record(rounds: u64, rules: &str, seats: &[&str]) -> (RoundCollector, Vec<ExcelAccumulator>) {
    let seats: String = seats.iter().map(|s| format!("[[seats]]\n{s}\n")).collect();
    let text = format!("[experiment]\nname = \"records\"\nrounds = {rounds}\nseed = 5\n[rules]\n{rules}\n{seats}");
    let config = ExperimentConfig::from_toml(&text).unwrap();
    let strategies = resolve_seats(&config).unwrap();
    let shoe_size = config.rules.decks as usize * 52;
    let mut collector =
        RoundCollector::new(0, bj_strategy::book_card(), config.rules.double_after_split, shoe_size);
    let mut excel: Vec<_> = strategies.iter().map(|_| ExcelAccumulator::new(true)).collect();
    run_chunk(
        &config.rules, &strategies, config.seed, 0, rounds,
        Some(&mut collector), 1, Some(&mut excel), None,
    );
    (collector, excel)
}

fn random_table() -> (RoundCollector, Vec<ExcelAccumulator>) {
    let seat = "strategy = \"random\"\np_insurance = 0.5";
    record(20_000, "decks = 6\nsurrender = \"late\"", &[seat, seat])
}

/// Hand rows grouped by the seat and round they belong to, in hand order.
fn seat_rounds(rows: &[HandRow]) -> BTreeMap<(u32, u8), Vec<&HandRow>> {
    let mut out: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for r in rows {
        out.entry((r.round_in_chunk, r.seat)).or_default().push(r);
    }
    out
}

#[test]
fn insurance_is_recorded_once_per_seat() {
    // [FR-IO-001]
    let (c, _) = random_table();
    let seat_net: BTreeMap<_, _> =
        c.decision_rows.iter().map(|d| ((d.round_in_chunk, d.seat), d.round_seat_net)).collect();
    let mut insured_splits = 0;
    for (key, hands) in seat_rounds(&c.hand_rows) {
        if hands[0].insured && hands.len() > 1 {
            insured_splits += 1;
        }
        assert!(hands[1..].iter().all(|h| !h.insured && h.insurance_net == 0.0));
        if let Some(net) = seat_net.get(&key) {
            assert_eq!(hands.iter().map(|h| h.net + h.insurance_net).sum::<f32>(), *net);
        }
    }
    assert!(insured_splits > 0);
}

#[test]
fn true_count_buckets_are_clamped() {
    // [FR-IO-013]
    let (c, excel) = record(20_000, "decks = 1\npenetration = 0.9", &["strategy = \"book_card\""]);
    let beyond = |lo: f32, hi: f32| c.hand_rows.iter().any(|h| h.tc_start > lo && h.tc_start < hi);
    assert!(beyond(11.0, 99.0) && beyond(-99.0, -11.0));
    let buckets = &excel[0].count_buckets;
    assert_eq!(buckets.keys().next(), Some(&-10));
    assert_eq!(buckets.keys().last(), Some(&10));
    assert_eq!(buckets.values().map(|b| b.count).sum::<u64>(), 20_000);
}
