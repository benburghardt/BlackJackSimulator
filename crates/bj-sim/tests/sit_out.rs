//! Seats that may bet nothing and only watch. [FR-BET-015] [FR-BET-016]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use bj_sim::aggregator::WelfordAccumulator;
use bj_sim::resolve::resolve_seats;
use bj_sim::{
    expand_sweep, run_experiment, write_event_log, BetRow, Betting, DecisionRow, ExperimentConfig, ExperimentResult,
    HandRow, Manifest, OutputFormat, Player, RunOverrides,
};

const SIT_OUT: &str = "[betting]\nsit_out = true\n";
const FLAT: &str = "strategy = 'basic_computed'";
const KELLY: &str = "strategy = 'illustrious_18'\nbettor = { type = 'kelly', fraction = 2 }";
const FROM_ONE: &str = "strategy = 'basic_computed'\nbettor = { type = 'spread', units = 0, steps = [[1, 1], [2, 4]] }";

fn text(experiment: &str, tables: &str, seats: &[&str]) -> String {
    let seats: String = seats.iter().map(|s| format!("[[seats]]\n{s}\n")).collect();
    format!("[experiment]\nname = 'sit_out'\nseed = 21\n{experiment}\n{tables}\n{seats}")
}

fn load(experiment: &str, tables: &str, seats: &[&str]) -> Result<ExperimentConfig, String> {
    let config = ExperimentConfig::from_toml(&text(experiment, tables, seats)).map_err(|e| e.to_string())?;
    resolve_seats(&config).map_err(|e| e.to_string())?;
    Betting::from_config(&config).map_err(|e| e.to_string())?;
    Ok(config)
}

/// A run with its hand and bet rows, in chunk order.
fn run(config: &ExperimentConfig) -> (ExperimentResult, Vec<HandRow>, Vec<BetRow>) {
    let mut config = config.clone();
    (config.output.hands, config.output.bets) = (OutputFormat::Csv, OutputFormat::Csv);
    let rows = Arc::new(Mutex::new(BTreeMap::new()));
    let sink = Arc::clone(&rows);
    let on_chunk = move |chunk, hands: &[HandRow], _: &[DecisionRow], bets: &[BetRow]| {
        sink.lock().unwrap().insert(chunk, (hands.to_vec(), bets.to_vec()));
        Ok(())
    };
    let result = run_experiment(&config, Some(&on_chunk)).unwrap();
    let rows = std::mem::take(&mut *rows.lock().unwrap());
    let (hands, bets): (Vec<_>, Vec<_>) = rows.into_values().unzip();
    (result, hands.concat(), bets.concat())
}

#[test]
fn the_option_is_off_unless_asked_for_and_is_recorded() {
    let sits_out = |tables| load("rounds = 10", tables, &[FLAT]).unwrap().betting.sit_out;
    assert!(!sits_out("") && !sits_out("[betting]\nmax_bet = 5") && sits_out(SIT_OUT));
    for on in [false, true] {
        let config = load("rounds = 10", &format!("[betting]\nsit_out = {on}"), &[FLAT]).unwrap();
        let resolved = config.resolved().unwrap();
        assert_eq!(resolved["betting"]["sit_out"].as_bool(), Some(on));
        assert_eq!(ExperimentConfig::from_table(resolved).unwrap().betting, config.betting);
    }
    let swept = text("rounds = 10", "[sweep]\n'betting.sit_out' = [false, true]", &[FLAT, FLAT]);
    let points = expand_sweep(&swept, &RunOverrides::default()).unwrap().points;
    assert_eq!(points.iter().map(|p| p.config.betting.sit_out).collect::<Vec<_>>(), [false, true]);

    // Bettors that find no edge go on betting the minimum without it.
    let config = load("rounds = 5000\nchunk_rounds = 500", "[bankroll]", &[FLAT, KELLY]).unwrap();
    let (result, _, bets) = run(&config);
    assert!(bets.iter().all(|b| b.initial_bet >= 1.0));
    let seat = &result.seat_accumulators[1];
    assert_eq!((seat.rounds_sat_out, seat.table_rounds()), (0, seat.total_rounds));
    assert_eq!(seat.table_net().m2.to_bits(), seat.net.m2.to_bits());
}

#[test]
fn a_table_needs_a_seat_that_always_plays() {
    let bank = "[betting]\nsit_out = true\n[bankroll]";
    let check = |tables: &str, seats: &[&str]| load("rounds = 500", tables, seats);
    for seats in [&[KELLY][..], &[KELLY, FROM_ONE]] {
        let error = check(bank, seats).unwrap_err();
        assert!(error.contains("no other seat always plays") && error.contains("Add a seat"), "{error}");
    }
    let martingale = format!("{FLAT}\nbettor = 'martingale'");
    let spread = format!("{FLAT}\nbettor = 'spread'");
    for other in [FLAT, &martingale, &spread] {
        check(bank, &[KELLY, other]).unwrap();
        check(bank, &[other]).unwrap();
    }

    let zero = |bettor: &str| check(bank, &[FLAT, &format!("{FLAT}\nbettor = {bettor}")]);
    for (bettor, why) in [
        ("{ type = 'flat', units = 0 }", "1 to 12"),
        ("{ type = 'martingale', units = 0 }", "1 to 12"),
        ("{ type = 'spread', units = 0, steps = [] }", "never bets"),
        ("{ type = 'spread', units = 0, steps = [[1, 0], [2, 3]] }", "at least 1"),
    ] {
        let error = zero(bettor).unwrap_err();
        assert!(error.contains(why), "{error}");
    }
    let error = check("", &[FLAT, FROM_ONE]).unwrap_err();
    assert!(error.contains("sit_out = true"), "{error}");
}

/// Its plan needs to know who gets cards in the rounds to come.
#[test]
fn a_whole_shoe_oracle_refuses_neighbours_that_may_sit_out() {
    let oracle = "strategy = 'oracle_shoe'\nobjective = 'shoe'";
    let error = load("rounds = 10", SIT_OUT, &[oracle, FROM_ONE, FLAT]).unwrap_err();
    assert!(error.contains("bettor of seat 1 may sit rounds out"), "{error}");
    load("rounds = 10", SIT_OUT, &[oracle, FLAT]).unwrap();
    load("rounds = 10", SIT_OUT, &["strategy = 'oracle_shoe'", FROM_ONE, FLAT]).unwrap();
}

/// Everything about who bets, what they know and how it adds up, worked out from the
/// rows alone.
#[test]
fn seats_sit_out_without_an_edge_and_go_on_counting() {
    for bankroll in ["[bankroll]\nunits = 150\nsession_rounds = 250", ""] {
        let (tables, seats) = (format!("{SIT_OUT}{bankroll}"), [KELLY, FLAT, FROM_ONE]);
        let seats = if bankroll.is_empty() { &seats[1..] } else { &seats[..] };
        let config = load("rounds = 20000\nchunk_rounds = 5000", &tables, seats).unwrap();
        let (result, hands, bets) = run(&config);
        let kelly = |seat: u8| !bankroll.is_empty() && seat == 0;

        // The card values each round showed, by which the next count is known.
        let mut played: BTreeMap<_, Vec<&HandRow>> = BTreeMap::new();
        for h in &hands {
            played.entry((h.chunk_id, h.round_in_chunk)).or_default().push(h);
        }
        let mut nets = vec![(WelfordAccumulator::new(), WelfordAccumulator::new()); seats.len()];
        let mut previous: Option<&BetRow> = None;
        for b in &bets {
            let round = &played[&(b.chunk_id, b.round_in_chunk)];
            let mine: Vec<_> = round.iter().filter(|h| h.seat == b.seat).collect();
            let edge = -0.005 + 0.005 * (b.rc_start as f64 * 52.0 / b.cards_remaining_start as f64);
            let none = if kelly(b.seat) { edge <= 0.0 } else { b.seat as usize == seats.len() - 1 && b.tc_start < 1.0 };
            assert_eq!(b.initial_bet == 0.0, none, "{b:?}");
            assert_eq!(mine.is_empty(), none);
            let (at_table, while_playing) = &mut nets[b.seat as usize];
            at_table.push(b.net as f64);
            if none {
                assert_eq!(b.net, 0.0);
            } else {
                while_playing.push(b.net as f64);
            }
            let active = round.iter().map(|h| h.seat).collect::<std::collections::BTreeSet<_>>().len();
            assert_eq!(b.seats_active as usize, active);

            if let Some(p) = previous.filter(|p| p.round_in_chunk + 1 == b.round_in_chunk && p.shoe_id == b.shoe_id) {
                let round = &played[&(p.chunk_id, p.round_in_chunk)];
                let split_or_not = round.iter().flat_map(|h| &h.p_cards).chain(&round[0].dealer_cards);
                let shown: i16 = split_or_not
                    .map(|v| match v {
                        2..=6 => 1,
                        7..=9 => 0,
                        _ => -1,
                    })
                    .sum();
                assert_eq!(p.rc_start + shown, b.rc_start, "the count goes on, whoever plays");
            }
            previous = Some(b);
        }

        for (acc, (at_table, while_playing)) in result.seat_accumulators.iter().zip(&nets) {
            let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-6 * b.abs().max(1e-3), "{a} against {b}");
            assert_eq!((acc.table_rounds(), acc.total_rounds), (at_table.count, while_playing.count));
            assert_eq!(acc.rounds_sat_out, at_table.count - while_playing.count);
            close(acc.table_net().mean, at_table.mean);
            close(acc.table_net().std_dev(), at_table.std_dev());
            close(acc.net_per_round_played().unwrap().value, while_playing.mean);
            if let Some(score) = acc.score() {
                close(score.value, 1e6 * at_table.mean.powi(2) / at_table.sample_variance());
            }
            if bankroll.is_empty() {
                close(acc.mean_net_ci_half(), at_table.ci_95_half());
            } else {
                close(acc.sessions.per_round.x, at_table.count as f64);
                close(acc.sessions.per_round_played.x, while_playing.count as f64);
            }
        }
        let watched = result.seat_accumulators.iter().map(|a| a.rounds_sat_out).collect::<Vec<_>>();
        let share = *watched.last().unwrap() as f64 / result.total_rounds as f64;
        assert!((0.5..0.95).contains(&share), "{watched:?} of {}", result.total_rounds);

        // The manifest says what its numbers are averages over.
        let now = chrono::Utc::now();
        let manifest = Manifest::build(&config, &result, now, now, 1, String::new());
        let manifest = Manifest::from_json(&manifest.to_json()).unwrap();
        for (seat, acc) in manifest.seats.iter().zip(&result.seat_accumulators) {
            let s = seat.sit_out.as_ref().unwrap();
            assert_eq!((s.rounds_played, s.rounds_sat_out), (acc.total_rounds, acc.rounds_sat_out));
            assert_eq!(seat.total_rounds, s.rounds_played + s.rounds_sat_out);
            let per_played = s.net_per_round_played.unwrap().value;
            assert!((seat.mean_net * seat.total_rounds as f64 - per_played * s.rounds_played as f64).abs() < 1e-6);
        }
    }
}

/// Then nobody else gets cards, so waiting would be for nothing.
#[test]
fn once_the_other_seat_is_ruined_everyone_with_money_must_bet() {
    let other = "strategy = 'random'\nbettor = { type = 'flat', units = 4 }";
    let patient = "strategy = 'basic_computed'\nbettor = { type = 'spread', units = 0, steps = [[90, 1]] }";
    let tables = format!("{SIT_OUT}[bankroll]\nunits = 40\nsession_rounds = 100");
    let config = load("rounds = 10000\nchunk_rounds = 1000", &tables, &[patient, other]).unwrap();
    let (result, _, bets) = run(&config);
    let mut rounds: BTreeMap<_, [Option<f32>; 2]> = BTreeMap::new();
    for b in &bets {
        rounds.entry((b.chunk_id, b.round_in_chunk)).or_default()[b.seat as usize] = Some(b.initial_bet);
    }
    let (mut alone, mut watched) = (0, 0);
    for [patient, other] in rounds.values() {
        match (patient, other) {
            (Some(bet), None) => alone += (*bet == 1.0) as u64,
            (Some(bet), Some(_)) => watched += (*bet == 0.0) as u64,
            // Only a seat forced to bet can be ruined, and that is when it is alone.
            (None, _) => panic!("the patient seat was ruined first"),
        }
    }
    let seat = &result.seat_accumulators[0];
    assert_eq!((seat.total_rounds, seat.rounds_sat_out), (alone, watched));
    assert_eq!(alone + watched, rounds.len() as u64);
    assert!(alone > 1000 && watched > 1000, "{alone} alone, {watched} watched");
    assert_eq!(seat.sessions.count(), 100);
    assert!(result.seat_accumulators[1].sessions.ruined > 50);
}

/// [NFR-BET-001]
#[test]
fn sitting_out_is_the_same_on_any_number_of_threads() {
    let tables = format!("{SIT_OUT}[bankroll]\nunits = 60\nsession_rounds = 250");
    let with = |threads| {
        let experiment = format!("rounds = 20000\nchunk_rounds = 1000\nthreads = {threads}");
        let (result, hands, bets) = run(&load(&experiment, &tables, &[KELLY, FLAT, FROM_ONE]).unwrap());
        format!("{:?} {hands:?} {bets:?}", result.seat_accumulators)
    };
    assert!(with(1) == with(4));
}

/// The viewer, a replay and an event log show who watched, and keep them apart from
/// the ruined. [FR-VIZ-009] [FR-VIZ-010] [FR-IO-005] [FR-IO-016]
#[test]
fn a_viewer_shows_a_seat_that_sat_out() {
    let tables = format!("{SIT_OUT}[bankroll]\nunits = 40\nsession_rounds = 250");
    let bold = "strategy = 'random'\nbettor = { type = 'flat', units = 4 }";
    let config = text("rounds = 1000\nchunk_rounds = 500", &tables, &[FROM_ONE, bold, FLAT]);
    let config = ExperimentConfig::from_toml(&config).unwrap();
    let (_, _, bets) = run(&config);
    let bets: BTreeMap<_, _> = bets.iter().map(|b| ((b.chunk_id as u64, b.round_in_chunk as u64, b.seat), b)).collect();
    let mut log = Vec::new();
    write_event_log(&config, 1000, &mut log).unwrap();
    let log = String::from_utf8(log).unwrap();
    assert!(log.contains(r#"{"BetPlaced":{"seat":0,"amount":0.0}}"#));

    let mut player = Player::open("events.jsonl", &log).unwrap();
    let (mut watched, mut ruined, mut rounds) = (0, 0, 0);
    while !player.frame().at_end {
        player.step(1).unwrap();
        let frame = player.frame();
        if !frame.view.round_over || frame.view.seats[0].total_net.is_none() {
            continue;
        }
        let key = (frame.chunk, frame.view.round);
        for (s, seat) in frame.view.seats.iter().enumerate() {
            match bets.get(&(key.0, key.1, s as u8)) {
                Some(b) => {
                    assert_eq!(seat.bet, b.initial_bet as f64);
                    assert_eq!(seat.hands.is_empty(), seat.bet == 0.0);
                    assert!((seat.balance - b.bankroll_start.unwrap() - b.net as f64).abs() < 1e-4);
                    if seat.bet == 0.0 {
                        assert!(!seat.ruined);
                        watched += 1;
                    }
                }
                None => {
                    assert!(seat.ruined && seat.bet == 0.0);
                    ruined += 1;
                }
            }
        }
        rounds += 1;
    }
    assert!(watched > 500 && ruined > 100, "{watched} watched, {ruined} ruined of {rounds}");
    // The line of a seat that watches goes on, level, to the end of the session.
    let chart = player.balance_chart(0, false, 10_000).unwrap();
    assert_eq!(chart.stretches.len(), 2);
    for stretch in &chart.stretches {
        assert_eq!(stretch.points.len(), 251, "a point for every round");
        assert!(!stretch.ruined);
    }
}
