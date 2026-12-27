//! What the row and Excel accumulators record for a run, checked against each other.

use std::collections::{BTreeMap, HashSet};

use bj_core::GameEvent;
use bj_sim::aggregator::SeatAccumulator;
use bj_sim::chunk::run_chunk;
use bj_sim::excel_aggregator::{dealer_up_col, index_to_class, start_class_index, DECLINED, NUM_ACTIONS};
use bj_sim::resolve::resolve_seats;
use bj_sim::rows::{DecisionKind, EARLY_SURRENDER_DECLINED, EARLY_SURRENDER_MASK, EVEN_MONEY_MASK, INSURANCE_MASK};
use bj_sim::{
    Betting, ExcelAccumulator, ExperimentConfig, HandRow, LiveTable, ReferenceCharts, RoundCollector,
    TableView,
};

const SPLIT: usize = 3;
const SURRENDER: u8 = 4;
/// `first_action` and `book_first_action` of a hand that made no play decision.
const NONE: u8 = 9;

fn config(rounds: u64, rules: &str, seats: &[&str]) -> ExperimentConfig {
    let seats: String = seats.iter().map(|s| format!("[[seats]]\n{s}\n")).collect();
    let text = format!("[experiment]\nname = \"records\"\nrounds = {rounds}\nseed = 5\n[rules]\n{rules}\n{seats}");
    ExperimentConfig::from_toml(&text).unwrap()
}

/// Play one chunk, recording rows and Excel accumulators.
fn record(rounds: u64, rules: &str, seats: &[&str]) -> (RoundCollector, Vec<ExcelAccumulator>) {
    let (collector, excel, _) = record_config(&config(rounds, rules, seats));
    (collector, excel)
}

fn record_config(
    config: &ExperimentConfig,
) -> (RoundCollector, Vec<ExcelAccumulator>, Vec<SeatAccumulator>) {
    let rounds = config.rounds;
    let strategies = resolve_seats(config).unwrap();
    let shoe_size = config.rules.decks as usize * 52;
    let refs = ReferenceCharts::for_rules(&config.rules);
    let mut collector = RoundCollector::new(0, refs.clone(), shoe_size);
    let mut excel: Vec<_> = strategies.iter().map(|_| ExcelAccumulator::new(true)).collect();
    let result = run_chunk(
        &config.rules, &strategies, &Betting::from_config(config).unwrap(), config.seed, 0, rounds,
        Some(&mut collector), 1, Some(&mut excel), Some(&refs),
    );
    (collector, excel, result.seat_accumulators)
}

fn random_table(even_money: bool) -> (RoundCollector, Vec<ExcelAccumulator>) {
    let seat = "strategy = \"random\"\np_insurance = 0.5";
    let rules = format!("decks = 6\nsurrender = \"late\"\neven_money_offered = {even_money}");
    record(20_000, &rules, &[seat, seat])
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
    check_insurance_answers(true);
}

#[test]
fn a_blackjack_answers_insurance_when_even_money_is_off() {
    // [FR-ENGINE-011]
    check_insurance_answers(false);
}

fn check_insurance_answers(even_money: bool) {
    let (c, _) = random_table(even_money);
    let hands = seat_rounds(&c.hand_rows);
    let mut keys = HashSet::new();
    let mut plays: BTreeMap<(u32, u8, u8), Vec<u8>> = BTreeMap::new();
    let mut answers = HashSet::new();
    for d in &c.decision_rows {
        assert!(keys.insert((d.round_in_chunk, d.seat, d.decision_idx)), "repeated key: {d:?}");
        assert_ne!(d.allowed_mask & (1 << d.action), 0, "{d:?}");
        let aces = d.p_cards.contains(&1);
        assert_eq!(d.p_soft, aces && d.p_cards.iter().sum::<u8>() <= 11, "{d:?}");
        assert_eq!(d.p_pair, d.p_cards.len() == 2 && d.p_cards[0] == d.p_cards[1], "{d:?}");
        if d.decision_kind == DecisionKind::Play {
            assert!(d.action <= 4);
            plays.entry((d.round_in_chunk, d.seat, d.hand_idx)).or_default().push(d.action);
            continue;
        }
        // An insurance or even-money answer: always the seat's first, on its original hand.
        assert_eq!((d.hand_idx, d.decision_idx, d.dealer_up), (0, 0, 1));
        let natural = even_money && d.p_total == 21;
        let (kind, mask) = match natural {
            true => (DecisionKind::EvenMoney, EVEN_MONEY_MASK),
            false => (DecisionKind::Insurance, INSURANCE_MASK),
        };
        assert_eq!((d.decision_kind, d.allowed_mask), (kind, mask));
        assert!(if natural { [7, 8] } else { [5, 6] }.contains(&d.action), "{d:?}");
        assert_eq!(d.book_action, if natural { 7 } else { 5 }, "book_card always declines");
        if !natural {
            assert_eq!(hands[&(d.round_in_chunk, d.seat)][0].insured, d.action == 6);
        }
        answers.insert(d.action);
    }
    let expected: &[u8] = if even_money { &[5, 6, 7, 8] } else { &[5, 6] };
    assert_eq!(answers, expected.iter().copied().collect());

    for h in &c.hand_rows {
        let played = plays.get(&(h.round_in_chunk, h.seat, h.hand_idx)).cloned().unwrap_or_default();
        let letters: String = played.iter().map(|&a| b"HSDPR"[a as usize] as char).collect();
        assert_eq!(h.actions, letters);
        assert_eq!(h.first_action, played.first().copied().unwrap_or(NONE));
        assert_eq!(h.book_first_action == NONE, played.is_empty());
        assert!(h.book_first_action <= 4 || h.book_first_action == NONE);
        if h.is_bj || h.dealer_bj {
            assert_eq!((h.first_action, h.book_first_action), (NONE, NONE), "nobody played: {h:?}");
        }
    }
}

/// Every strategy that deviates at random, with early surrender on. A seat that
/// declines is asked again, and what it answered when declining is no play.
#[test]
fn only_plays_that_took_effect_are_recorded() {
    // [FR-IO-001] [FR-IO-002] [FR-IO-009] [FR-IO-012]
    for surrender in ["early_all", "early_except_ace"] {
        let config = config(
            10_000,
            &format!("surrender = \"{surrender}\""),
            &[
                "strategy = \"random\"\np_insurance = 0.5",
                "strategy = \"explore\"\nbase = \"book_card\"",
                "strategy = \"noisy\"\nbase = \"book_card\"\nerror_rate = 0.5",
            ],
        );
        let (c, excel, seats) = record_config(&config);

        // The engine's own events say what was played.
        let mut table = LiveTable::at_chunk(&config, 0).unwrap();
        let mut view = TableView::new(3, &config.rules);
        let mut played = BTreeMap::new();
        while table.round() < config.rounds {
            let live = table.next_event().unwrap();
            view.apply(&live.event).unwrap();
            if matches!(live.event, GameEvent::RoundEnd) {
                for (s, seat) in view.seats.iter().enumerate() {
                    for (h, hand) in seat.hands.iter().enumerate() {
                        let codes: Vec<u8> =
                            hand.actions.iter().map(|&a| bj_sim::rows::action_to_u8(a)).collect();
                        played.insert((live.round as u32, s as u8, h as u8), codes);
                    }
                }
            }
        }

        let mut plays: BTreeMap<_, Vec<u8>> = BTreeMap::new();
        let mut offers = [0; 3];
        for d in &c.decision_rows {
            let hand = (d.round_in_chunk, d.seat, d.hand_idx);
            assert_ne!(d.allowed_mask & (1 << d.action), 0, "{d:?}");
            if d.decision_kind == DecisionKind::EarlySurrender {
                // [FR-IO-019]
                assert_eq!((d.decision_idx, d.hand_idx, d.allowed_mask), (0, 0, EARLY_SURRENDER_MASK));
                assert!([SURRENDER, EARLY_SURRENDER_DECLINED].contains(&d.action));
                assert!([SURRENDER, EARLY_SURRENDER_DECLINED].contains(&d.book_action));
                offers[d.seat as usize] += 1;
            }
            if d.action <= SURRENDER {
                plays.entry(hand).or_default().push(d.action);
            }
        }
        // Everyone without a blackjack gets the offer, dealer blackjack or not.
        for (s, n) in offers.into_iter().enumerate() {
            let asked = |h: &&HandRow| {
                h.seat == s as u8 && h.hand_idx == 0 && !h.is_bj && (surrender == "early_all" || h.dealer_up != 1)
            };
            assert_eq!(n, c.hand_rows.iter().filter(asked).count());
        }

        let mut surrenders = [0; 3];
        // (seat, class, dealer up, action) -> seat-rounds
        let mut firsts: BTreeMap<(u8, usize, usize, usize), u64> = BTreeMap::new();
        // The same without the action, for declined offers.
        let mut declined: BTreeMap<(u8, usize, usize), (u64, f64)> = BTreeMap::new();
        let declines: HashSet<_> = c
            .decision_rows
            .iter()
            .filter(|d| d.action == EARLY_SURRENDER_DECLINED)
            .map(|d| (d.round_in_chunk, d.seat))
            .collect();
        for hands in seat_rounds(&c.hand_rows).values() {
            let h = hands[0];
            if declines.contains(&(h.round_in_chunk, h.seat)) {
                let class = start_class_index(&h.start_class).unwrap();
                let e = declined.entry((h.seat, class, dealer_up_col(h.dealer_up))).or_default();
                e.0 += 1;
                e.1 += hands.iter().map(|h| h.net as f64).sum::<f64>();
            }
        }
        let mut compared = [(0, 0); 3];
        for h in &c.hand_rows {
            let key = (h.round_in_chunk, h.seat, h.hand_idx);
            let engine = &played[&key];
            assert_eq!(plays.get(&key).unwrap_or(&vec![]), engine, "{surrender}: {h:?}");
            let letters: String = engine.iter().map(|&a| b"HSDPR"[a as usize] as char).collect();
            assert_eq!(h.actions, letters);
            assert_eq!(h.first_action, engine.first().copied().unwrap_or(NONE));
            assert_eq!(h.surrendered, engine.contains(&SURRENDER));
            surrenders[h.seat as usize] += h.surrendered as u32;
            if h.first_action != NONE {
                let (n, same) = &mut compared[h.seat as usize];
                *n += 1;
                *same += (h.first_action == h.book_first_action) as u64;
                if h.hand_idx == 0 {
                    let class = start_class_index(&h.start_class).unwrap();
                    let cell = (h.seat, class, dealer_up_col(h.dealer_up), h.first_action as usize);
                    *firsts.entry(cell).or_default() += 1;
                }
            }
        }
        assert!(surrenders.iter().all(|&n| n > 0), "{surrenders:?}");

        for (s, ea) in excel.iter().enumerate() {
            for (class, row) in ea.action_ev.as_ref().unwrap().iter().enumerate() {
                for (up, cell) in row.iter().enumerate() {
                    for (action, acc) in cell[..NUM_ACTIONS].iter().enumerate() {
                        let n = firsts.get(&(s as u8, class, up, action)).copied().unwrap_or(0);
                        assert_eq!(acc.count, n, "seat {s} {} column {up}", index_to_class(class));
                    }
                    let (n, net) = declined.get(&(s as u8, class, up)).copied().unwrap_or_default();
                    assert_eq!(cell[DECLINED].count, n);
                    assert!((cell[DECLINED].mean * n as f64 - net).abs() < 1e-6);
                }
            }
            assert_eq!((seats[s].book_comparisons, seats[s].book_agreements), compared[s]);
        }
    }
}

/// The rules where `book_card` and `basic_computed` part ways most.
const H17_SURRENDER: &str = "dealer_hits_soft_17 = true\nsurrender = \"late\"";

#[test]
fn basic_action_is_what_basic_computed_plays() {
    // [FR-IO-017]
    let seats = ["strategy = \"basic_computed\"", "strategy = \"book_card\"", "strategy = \"random\""];
    let (c, _) = record(20_000, H17_SURRENDER, &seats);
    let mut charts_differ = [0; 3];
    for d in &c.decision_rows {
        match d.seat {
            0 => assert_eq!(d.basic_action, d.action, "{d:?}"),
            1 => assert_eq!(d.book_action, d.action, "{d:?}"),
            _ => {}
        }
        assert_ne!(d.allowed_mask & (1 << d.basic_action), 0, "{d:?}");
        if d.decision_kind == DecisionKind::Insurance {
            // Neither chart insures, whatever the seat answered.
            assert_eq!((d.basic_action, d.book_action), (5, 5));
        } else {
            charts_differ[d.seat as usize] += (d.basic_action != d.book_action) as u32;
        }
    }
    assert!(charts_differ.iter().all(|&n| n > 100), "{charts_differ:?}");
}

#[test]
fn basic_agreement_compares_first_plays() {
    // [FR-IO-018]
    let seats = ["strategy = \"basic_computed\"", "strategy = \"book_card\"", "strategy = \"random\""];
    let (c, _, acc) = record_config(&config(20_000, H17_SURRENDER, &seats));
    let mut expected = [(0, 0); 3];
    let mut seen = HashSet::new();
    for d in c.decision_rows.iter().filter(|d| d.decision_kind == DecisionKind::Play) {
        if seen.insert((d.round_in_chunk, d.seat, d.hand_idx)) {
            let (n, same) = &mut expected[d.seat as usize];
            *n += 1;
            *same += (d.action == d.basic_action) as u64;
        }
    }
    for (a, e) in acc.iter().zip(expected) {
        assert_eq!((a.basic_comparisons, a.basic_agreements), e);
    }
    let rate = |i: usize| acc[i].basic_agreements as f64 / acc[i].basic_comparisons as f64;
    assert_eq!(rate(0), 1.0);
    assert!(rate(1) > 0.85 && rate(1) < 1.0 && rate(2) < 0.6, "{} {}", rate(1), rate(2));
}

/// Split aces that may be split again but not hit are offered Stand or Split.
#[test]
fn resplit_ace_offers_are_recorded() {
    // [FR-IO-001] [FR-IO-002] [FR-ENGINE-007]
    let seat = "strategy = \"random\"";
    let (c, _) = record(100_000, "resplit_aces = true", &[seat, seat]);
    let mut offers = BTreeMap::new();
    for d in &c.decision_rows {
        if d.is_split_hand && d.p_cards[0] == 1 {
            assert_eq!((&d.p_cards[..], d.allowed_mask), (&[1, 1][..], 0b01010), "{d:?}");
            assert!([1, 3].contains(&d.action) && [1, 3].contains(&d.book_action), "{d:?}");
            // A hand that splits and draws yet another ace is asked again.
            offers.entry((d.round_in_chunk, d.seat, d.hand_idx)).or_insert((d.prev_decision_idx, d.action));
        }
    }
    let count = |a| offers.values().filter(|x| x.1 == a).count();
    assert!(count(1) > 10 && count(3) > 10, "{offers:?}");

    // The round's first decision is on hand 0 and splits, so a later hand's
    // first decision is an offer or nothing.
    for h in c.hand_rows.iter().filter(|h| h.split_depth > 0 && h.p_card1 == 1 && h.hand_idx > 0) {
        let offer = offers.get(&(h.round_in_chunk, h.seat, h.hand_idx)).map(|x| x.1);
        assert_eq!(h.first_action, offer.unwrap_or(NONE), "{h:?}");
        assert_eq!(h.actions.is_empty(), offer.is_none());
        assert_eq!(h.start_class, "PA");
    }
}

#[test]
fn insurance_is_recorded_once_per_seat() {
    // [FR-IO-001]
    let (c, _) = random_table(false);
    let seat_net: BTreeMap<_, _> =
        c.decision_rows.iter().map(|d| ((d.round_in_chunk, d.seat), d.out_seat_net)).collect();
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
