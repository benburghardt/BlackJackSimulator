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
fn insurance_answers_are_not_play_actions() {
    // [FR-IO-001] [FR-IO-002]
    let (c, _) = random_table();
    let hands = seat_rounds(&c.hand_rows);
    let mut keys = HashSet::new();
    let mut plays: BTreeMap<(u32, u8, u8), Vec<u8>> = BTreeMap::new();
    let mut answers = HashSet::new();
    for d in &c.decision_rows {
        assert!(keys.insert((d.round_in_chunk, d.seat, d.hand_idx, d.decision_idx)), "repeated key: {d:?}");
        let aces = d.p_cards.contains(&1);
        assert_eq!(d.p_soft, aces && d.p_cards.iter().sum::<u8>() <= 11, "{d:?}");
        assert_eq!(d.p_pair, d.p_cards.len() == 2 && d.p_cards[0] == d.p_cards[1], "{d:?}");
        if d.allowed_mask != 0 {
            assert!(d.action <= 4);
            plays.entry((d.round_in_chunk, d.seat, d.hand_idx)).or_default().push(d.action);
            continue;
        }
        // An insurance or even-money answer: always the seat's first, on its original hand.
        assert_eq!((d.hand_idx, d.decision_idx, d.dealer_up), (0, 0, 1));
        let natural = d.p_total == 21;
        assert!(if natural { [7, 8] } else { [5, 6] }.contains(&d.action), "{d:?}");
        assert_eq!(d.book_action, if natural { 7 } else { 5 }, "book_card always declines");
        if !natural {
            assert_eq!(hands[&(d.round_in_chunk, d.seat)][0].insured, d.action == 6);
        }
        answers.insert(d.action);
    }
    assert_eq!(answers, HashSet::from([5, 6, 7, 8]));

    for h in &c.hand_rows {
        let played = plays.get(&(h.round_in_chunk, h.seat, h.hand_idx)).cloned().unwrap_or_default();
        let letters: String = played.iter().map(|&a| b"HSDPR"[a as usize] as char).collect();
        assert_eq!(h.actions, letters);
        assert_eq!(h.first_action, played.first().copied().unwrap_or(1));
        assert!(h.book_first_action <= 4);
    }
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
fn split_results_are_credited_to_the_pair() {
    // [FR-IO-001] [FR-IO-011] [FR-IO-012]
    let rounds = 20_000;
    let (c, excel) = record(rounds, "decks = 6", &["strategy = \"explore\"\nbase = \"book_card\""]);
    // (class, dealer up) -> (split seat-rounds, their total net)
    let mut splits: BTreeMap<(usize, usize), (u64, f64)> = BTreeMap::new();
    let mut resplits = 0;
    for hands in seat_rounds(&c.hand_rows).values() {
        if hands.len() == 1 {
            continue;
        }
        resplits += (hands.len() > 2) as u32;
        let pair = if hands[0].p_card1 == 1 { "PA".into() } else { format!("P{}", hands[0].p_card1) };
        assert!(hands.iter().all(|h| h.start_class == pair), "{hands:?}");
        assert!(hands[0].actions.starts_with('P'));
        let cell = (start_class_index(&pair).unwrap(), dealer_up_col(hands[0].dealer_up));
        let e = splits.entry(cell).or_default();
        e.0 += 1;
        e.1 += hands.iter().map(|h| h.net as f64).sum::<f64>();
    }
    assert!(resplits > 0);

    let ea = &excel[0];
    let mut total = 0;
    for (class, row) in ea.action_ev.as_ref().unwrap().iter().enumerate() {
        for (up, cell) in row.iter().enumerate() {
            let (n, net) = splits.get(&(class, up)).copied().unwrap_or_default();
            assert_eq!(cell[SPLIT].count, n, "{} column {up}", index_to_class(class));
            assert!((cell[SPLIT].mean * n as f64 - net).abs() < 1e-6);
            total += ea.situation_net[class][up].count;
        }
    }
    // One starting situation per seat and round.
    assert_eq!(total, rounds);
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
