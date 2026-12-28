//! Bettors, funds and bankroll sessions in every driver.
//! [FR-BET-001] [FR-BET-002] [FR-BET-006] [FR-BET-007] [NFR-BET-001]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use bj_core::{Action, Decision, GameEvent, Stake, Step, Table};
use bj_sim::aggregator::SeatAccumulator;
use bj_sim::resolve::resolve_seats;
use bj_sim::seed::{chunk_rngs, derive_chunk_seed};
use bj_sim::{
    run_experiment, write_event_log, AgentEnv, BankrollConfig, Betting, BettingConfig, EnvStep,
    ExperimentConfig, ExperimentResult, HandRow, Player, RunReplay,
};
use bj_strategy::{OracleContext, Privileges};
use rand::SeedableRng;
use rand_xoshiro::Xoshiro256PlusPlus;

const BOOK: &str = "strategy = \"book_card\"";
const BOOK_FLAT_5: &str = "strategy = \"book_card\"\nbettor = { type = \"flat\", units = 5 }";
const RANDOM_FLAT_8: &str = "strategy = \"random\"\nbettor = { type = \"flat\", units = 8 }";
const TIGHT: &str = "[rules]\nsurrender = \"late\"\n[bankroll]\nunits = 15\nsession_rounds = 50";

fn text(experiment: &str, tables: &str, seats: &[&str]) -> String {
    let seats: String = seats.iter().map(|s| format!("[[seats]]\n{s}\n")).collect();
    format!("[experiment]\nname = \"betting\"\nseed = 13\n{experiment}\n{tables}\n{seats}")
}

fn load(experiment: &str, tables: &str, seats: &[&str]) -> Result<ExperimentConfig, String> {
    let config =
        ExperimentConfig::from_toml(&text(experiment, tables, seats)).map_err(|e| e.to_string())?;
    resolve_seats(&config).map_err(|e| e.to_string())?;
    Betting::from_config(&config).map_err(|e| e.to_string())?;
    Ok(config)
}

/// Run with rows on. Returns the results and every chunk's hand rows.
fn run(config: &ExperimentConfig) -> (ExperimentResult, BTreeMap<u64, Vec<HandRow>>) {
    let mut config = config.clone();
    config.output.hands = bj_sim::OutputFormat::Csv;
    let rows = Arc::new(Mutex::new(BTreeMap::new()));
    let sink = Arc::clone(&rows);
    let on_chunk = move |chunk, hands: &[HandRow], _: &[bj_sim::DecisionRow], _: &[bj_sim::BetRow]| {
        sink.lock().unwrap().insert(chunk, hands.to_vec());
        Ok(())
    };
    let result = run_experiment(&config, Some(&on_chunk)).unwrap();
    let rows = std::mem::take(&mut *rows.lock().unwrap());
    (result, rows)
}

#[test]
fn fr_bet_001_bets_stay_within_the_table_limits() {
    let short = "rounds = 1000\nchunk_rounds = 500";
    // Without a bettor a seat bets the minimum; with one it bets what it was told.
    let config = load(short, "", &[BOOK, BOOK_FLAT_5]).unwrap();
    let (result, rows) = run(&config);
    assert_eq!(result.seat_accumulators[0].mean_initial_bet(), 1.0);
    assert_eq!(result.seat_accumulators[1].mean_initial_bet(), 5.0);
    for row in rows.values().flatten() {
        let bet = [1.0, 5.0][row.seat as usize];
        assert_eq!(row.bet, if row.doubled { 2.0 * bet } else { bet });
    }
    let limits = "[betting]\nmin_bet = 2\nmax_bet = 20";
    let (result, _) = run(&load(short, limits, &[BOOK]).unwrap());
    assert_eq!(result.seat_accumulators[0].per_bet.x, 2000.0);

    let bettor = |b: &str| format!("{BOOK}\nbettor = {b}");
    assert!(load(short, limits, &[&bettor("{ type = \"flat\", units = 20 }")]).is_ok());
    for (tables, bad, why) in [
        ("", bettor("{ type = \"flat\", units = 13 }"), "1 to 12"),
        ("", bettor("{ type = \"flat\", units = 0 }"), "1 to 12"),
        ("", bettor("{ type = \"flat\", units = 1.5 }"), "whole number"),
        (limits, bettor("{ type = \"flat\", units = 1 }"), "2 to 20"),
        ("", bettor("{ type = \"flat\", bet = 5 }"), "no param 'bet'"),
        ("", bettor("{ units = 5 }"), "type"),
        ("", bettor("\"lucky\""), "lucky"),
        ("", bettor("5"), "name or a table"),
        ("", "strategy = \"noisy\"\nbase = \"book_card\"\nbase_params = { bettor = \"flat\" }".into(), "on the seat"),
        ("[betting]\nmin_bet = 5\nmax_bet = 4", BOOK.into(), "max_bet"),
        ("[betting]\nmin_bet = 0", BOOK.into(), "min_bet"),
        ("[betting]\nmaximum = 4", BOOK.into(), "unknown field"),
        ("[bankroll]\nunit = 4", BOOK.into(), "unknown field"),
        ("[betting]\nmin_bet = 5\n[bankroll]\nunits = 4", BOOK.into(), "minimum bet"),
    ] {
        let err = load(short, tables, &[&bad]).unwrap_err();
        assert!(err.contains(why), "expected {why:?} in {err}");
    }
}

#[test]
fn betting_defaults_are_unlimited_funds_and_one_to_twelve_units() {
    let config = load("rounds = 10", "", &[BOOK]).unwrap();
    assert_eq!(config.betting, BettingConfig::default());
    assert_eq!((config.betting.limits.min, config.betting.limits.max), (1, 12));
    assert_eq!(config.betting.bankroll, None);
}

#[test]
fn fr_bet_006_rounds_must_be_whole_sessions() {
    let default = load("rounds = 1000", "[bankroll]", &[BOOK]).unwrap();
    assert_eq!(default.betting.bankroll, Some(BankrollConfig { units: 200, session_rounds: 500 }));
    for (experiment, session, bad, nearest) in [
        ("rounds = 1200\nchunk_rounds = 500", 500, "rounds = 1200", 1000),
        ("rounds = 1300\nchunk_rounds = 500", 500, "rounds = 1300", 1500),
        ("rounds = 100\nchunk_rounds = 500", 500, "rounds = 100", 500),
        ("rounds = 3000\nchunk_rounds = 1000", 300, "chunk_rounds = 1000", 900),
        ("rounds = 1000\nchunk_rounds = 200", 500, "chunk_rounds = 200", 500),
    ] {
        let err =
            load(experiment, &format!("[bankroll]\nsession_rounds = {session}"), &[BOOK]).unwrap_err();
        assert!(err.contains(bad) && err.ends_with(&format!("nearest valid value is {nearest}")), "{err}");
    }
    assert!(load("rounds = 1000", "[bankroll]\nsession_rounds = 0", &[BOOK]).is_err());
}

/// One seat's sessions, as the test below works them out.
#[derive(Default, Debug)]
struct Expected {
    sessions: u64,
    ruined: u64,
    rounds: u64,
    net: f64,
    bets: f64,
    drawdown: f64,
}

/// Follow every seat's money through the recorded rows alone and check the
/// layout of ADR-0008 against them. [FR-BET-006] [FR-BET-007]
#[test]
fn fr_bet_006_sessions_follow_the_layout() {
    const UNITS: f64 = 40.0;
    const LENGTH: u32 = 100;
    let net_of = |hands: &[&HandRow]| -> f64 {
        // Rows are f32; the money is in tenths.
        let net: f64 = hands.iter().map(|r| r.net as f64 + r.insurance_net as f64).sum();
        (net * 10.0).round() / 10.0
    };
    for (seats, payout) in
        [(vec![BOOK_FLAT_5], 1.2), (vec![BOOK_FLAT_5, RANDOM_FLAT_8, BOOK_FLAT_5], 1.5)]
    {
        let tables = format!(
            "[rules]\nsurrender = \"late\"\nblackjack_payout = {payout}\n\
             [bankroll]\nunits = {UNITS}\nsession_rounds = {LENGTH}"
        );
        // The last chunk is shorter.
        let config = load("rounds = 25_000\nchunk_rounds = 2000", &tables, &seats).unwrap();
        let (result, chunks) = run(&config);
        assert_eq!(chunks.len(), 13);
        let n = seats.len();
        let mut expected: Vec<Expected> = (0..n).map(|_| Expected::default()).collect();
        let (mut table_rounds, mut sat_out, mut short_bets) = (0, 0, 0);

        for (&chunk, rows) in &chunks {
            let mut rounds: BTreeMap<u32, Vec<&HandRow>> = BTreeMap::new();
            for row in rows {
                rounds.entry(row.round_in_chunk).or_default().push(row);
            }
            // No gaps: a round in which nobody could bet is never dealt.
            assert_eq!(*rounds.keys().last().unwrap() as usize + 1, rounds.len());
            table_rounds += rounds.len() as u64;

            let mut money = vec![UNITS; n];
            let mut peak = money.clone();
            let mut fall = vec![0.0f64; n];
            let (mut in_session, mut sessions, mut shoe) = (0, 0, None);
            for round in rounds.values() {
                if in_session == 0 {
                    assert_ne!(shoe, Some(round[0].shoe_id), "a session starts on a fresh shoe");
                }
                shoe = Some(round[0].shoe_id);
                in_session += 1;
                let active = money.iter().filter(|&&m| m >= 1.0).count();
                assert_eq!(round[0].seats_active as usize, active);
                for seat in 0..n {
                    let hands: Vec<_> =
                        round.iter().copied().filter(|r| r.seat as usize == seat).collect();
                    if money[seat] < 1.0 {
                        assert!(hands.is_empty(), "a ruined seat plays on");
                        sat_out += 1;
                        continue;
                    }
                    let wanted = [5.0, 8.0, 5.0][seat];
                    let bet = hands[0].bet as f64 / if hands[0].doubled { 2.0 } else { 1.0 };
                    assert_eq!(bet, money[seat].floor().min(wanted));
                    short_bets += (bet < wanted) as u32;
                    let insurance = if hands[0].insured { bet / 2.0 } else { 0.0 };
                    let staked = hands.iter().map(|r| r.bet as f64).sum::<f64>() + insurance;
                    assert!(staked <= money[seat], "staked {staked} of {}", money[seat]);

                    let net = net_of(&hands);
                    expected[seat].rounds += 1;
                    expected[seat].net += net;
                    expected[seat].bets += bet;
                    money[seat] = ((money[seat] + net) * 10.0).round() / 10.0;
                    peak[seat] = peak[seat].max(money[seat]);
                    fall[seat] = fall[seat].max(peak[seat] - money[seat]);
                }
                if in_session == LENGTH || money.iter().all(|&m| m < 1.0) {
                    sessions += 1;
                    in_session = 0;
                    for seat in 0..n {
                        expected[seat].sessions += 1;
                        expected[seat].ruined += (money[seat] < 1.0) as u64;
                        expected[seat].drawdown += std::mem::take(&mut fall[seat]);
                    }
                    money.fill(UNITS);
                    peak.fill(UNITS);
                }
            }
            assert_eq!(in_session, 0, "a session was cut short");
            assert_eq!(sessions, if chunk == 12 { 10 } else { 20 });
        }

        assert_eq!(result.total_rounds, table_rounds);
        for (e, a) in expected.iter().zip(&result.seat_accumulators) {
            let close = |x: f64, y: f64| assert!((x - y).abs() < 1e-3, "{x} {y} {e:?}");
            let s = &a.sessions;
            assert_eq!((s.count(), s.ruined, a.total_rounds), (e.sessions, e.ruined, e.rounds));
            assert_eq!((s.count(), a.per_bet.count), (250, e.rounds));
            assert_eq!(a.shoe_net.count, 0, "finished shoes are a biased sample");
            close(s.per_bet.y, e.net);
            close(a.per_bet.y, e.net);
            close(s.per_bet.x, e.bets);
            close(a.per_bet.x, e.bets);
            close(s.drawdown.mean * 250.0, e.drawdown);
            close(s.per_round.x, e.rounds as f64);
            assert!(s.ruined > 20, "{}", s.ruined);
        }
        assert!(table_rounds < 25_000 && short_bets > 20);
        assert_eq!(sat_out > 100, n > 1);
    }
}

fn fingerprint(seats: &[SeatAccumulator]) -> String {
    format!("{seats:?}") // floats print exactly
}

/// [NFR-BET-001] [NFR-RUN-002]
#[test]
fn nfr_bet_001_results_do_not_depend_on_threads() {
    let results = |threads| {
        let experiment = format!("rounds = 4_000\nchunk_rounds = 200\nthreads = {threads}");
        let seats = [BOOK_FLAT_5, "strategy = \"random\"", "strategy = \"perfect_counter\""];
        let (result, rows) = run(&load(&experiment, TIGHT, &seats).unwrap());
        (result.total_rounds, fingerprint(&result.seat_accumulators), format!("{rows:?}"))
    };
    let one = results(1);
    for threads in [4, 16] {
        assert!(results(threads) == one, "{threads} threads differ");
    }
}

/// Any chunk replayed alone gives the rows the run recorded, bets and all,
/// oracles included. [NFR-BET-001] [FR-IO-005]
#[test]
fn nfr_bet_001_replay_reproduces_every_round() {
    let seats = [BOOK_FLAT_5, "strategy = \"oracle_shoe\"", "strategy = \"oracle_hole\"\nbettor = \"flat\""];
    replay_reproduces(load("rounds = 550\nchunk_rounds = 200", TIGHT, &seats).unwrap());
    // Bets planned with the plays, with and without a bankroll. [FR-BET-011]
    let rounds = "rounds = 100\nchunk_rounds = 50";
    replay_reproduces(load(rounds, TIGHT, &[BETTING_ORACLE]).unwrap());
    replay_reproduces(load(rounds, TIGHT, &[SHOE_ORACLE_FLAT_5]).unwrap());
    replay_reproduces(load(rounds, "", &[BETTING_ORACLE, BOOK_FLAT_5]).unwrap());
}

fn replay_reproduces(config: ExperimentConfig) {
    let (_, chunks) = run(&config);
    let run_replay = RunReplay::new(config).unwrap();
    for (&chunk, rows) in chunks.iter().rev() {
        let mut replay = run_replay.at_chunk(chunk).unwrap();
        let mut replayed = Vec::new();
        while let Some(e) = replay.next_event().unwrap() {
            if e.chunk != chunk {
                break;
            }
            if matches!(e.event, GameEvent::RoundEnd) {
                for (seat, s) in replay.last_result().unwrap().seats.iter().enumerate() {
                    replayed.extend(
                        s.hands.iter().map(|h| (e.round as u32, seat as u8, h.bet as f32, h.net as f32)),
                    );
                }
            }
        }
        let recorded: Vec<_> = rows.iter().map(|r| (r.round_in_chunk, r.seat, r.bet, r.net)).collect();
        assert_eq!(replayed, recorded, "chunk {chunk}");
    }
}

/// Seat 0's initial bet in a round, from the regenerated result.
fn bet_in(config: &ExperimentConfig, chunk: u64, round: u64) -> f64 {
    let mut replay = RunReplay::new(config.clone()).unwrap().at_chunk(chunk).unwrap();
    while let Some(e) = replay.next_event().unwrap() {
        if e.round == round && matches!(e.event, GameEvent::RoundEnd) {
            break;
        }
    }
    replay.last_result().unwrap().seats[0].bet
}

/// The viewer moves through chunks whose length only play reveals, from a log
/// and from the run itself, and shows each seat's bet. [FR-BET-006] [FR-VIZ-006]
#[test]
fn viewer_handles_chunks_that_end_early() {
    let toml = text("rounds = 600\nchunk_rounds = 200", TIGHT, &[BOOK_FLAT_5]);
    let config = ExperimentConfig::from_toml(&toml).unwrap();
    let (result, chunks) = run(&config);
    let mut log = Vec::new();
    write_event_log(&config, u64::MAX, &mut log).unwrap();
    let log = String::from_utf8(log).unwrap();
    assert!(log.starts_with("{\"bjsim_events\":3"), "{}", &log[..40]);
    let now = chrono::Utc::now();
    let manifest = bj_sim::Manifest::build(&config, &result, now, now, 1, toml).to_json();
    let lengths: Vec<u64> =
        chunks.values().map(|r| r.last().unwrap().round_in_chunk as u64 + 1).collect();
    assert!(lengths.len() == 3 && lengths.iter().all(|&n| n < 200), "{lengths:?}");

    for (name, text) in [("events.jsonl", &log), ("manifest.json", &manifest)] {
        let drawn = |p: &Player| {
            let f = p.frame();
            serde_json::to_string(&(f.chunk, f.view)).unwrap()
        };
        let mut p = Player::open(name, text).unwrap();
        for (chunk, length) in (0..).zip(&lengths) {
            let last = length - 1;
            p.goto(chunk, last).unwrap();
            assert_eq!(p.frame().view.seats[0].bet, bet_in(&config, chunk, last), "{name}");
            let before = drawn(&p);
            let err = p.goto(chunk, last + 1).unwrap_err().to_string();
            assert!(err.ends_with(&format!("(last round is {last})")), "{name}: {err}");
            assert_eq!(drawn(&p), before, "{name}: a refused jump must not move");
        }
        // Back over a chunk boundary lands on the shorter chunk's last event.
        p.goto(1, 0).unwrap();
        while p.frame().chunk == 1 {
            p.back().unwrap();
        }
        let view = p.frame().view;
        assert!(view.round_over && view.round == lengths[0] - 1, "{name}: {}", view.round);
    }
}

/// Every row's hand, bet and session is the one the viewer shows, from a log and
/// from the run. [FR-VIZ-009] [FR-VIZ-004] [FR-IO-019]
#[test]
fn viewer_shows_the_recorded_hands_and_bankrolls() {
    const RANDOM: &str = "strategy = \"random\"\np_insurance = 0.5\nbettor = { type = \"flat\", units = 3 }";
    const MARTINGALE: &str = "strategy = \"illustrious_18\"\nbettor = \"martingale\"";
    const ORACLE: &str = "strategy = \"oracle_shoe\"\nobjective = \"shoe\"\nchoose_bets = true";
    let funds = "[bankroll]\nunits = 20\nsession_rounds = 25";
    let limits = "[betting]\nmax_bet = 8";
    let early = "[rules]\nsurrender = \"early_all\"\neven_money_offered = true\nblackjack_payout = 1.2";
    for (tables, seats) in [
        (format!("{early}\n{limits}\n{funds}"), vec![RANDOM, BOOK_FLAT_5, MARTINGALE]),
        (format!("[rules]\nsurrender = \"late\"\nhole_card = \"enhc\"\n{limits}\n{funds}"), vec![RANDOM, MARTINGALE]),
        (format!("[rules]\ndecks = 1\n{limits}\n{funds}"), vec![ORACLE]),
        (format!("{early}\n{limits}"), vec![RANDOM, MARTINGALE]),
    ] {
        let toml = text("rounds = 200\nchunk_rounds = 100", &tables, &seats);
        let config = ExperimentConfig::from_toml(&toml).unwrap();
        let (result, chunks) = run(&config);
        let mut log = Vec::new();
        write_event_log(&config, u64::MAX, &mut log).unwrap();
        let now = chrono::Utc::now();
        let manifest = bj_sim::Manifest::build(&config, &result, now, now, 1, toml).to_json();

        for (name, file) in [("events.jsonl", String::from_utf8(log).unwrap()), ("manifest.json", manifest)] {
            let mut p = Player::open(name, &file).unwrap();
            let mut rows = chunks.values().flatten().peekable();
            let mut before = Vec::new();
            while !p.frame().at_end {
                let e = p.step(1).unwrap().remove(0);
                let view = p.frame().view;
                if !view.round_over {
                    before = view.seats.iter().map(|s| s.balance).collect();
                }
                if !matches!(e.event, GameEvent::RoundEnd) {
                    continue;
                }
                for (s, seat) in view.seats.iter().enumerate() {
                    for (h, hand) in seat.hands.iter().enumerate() {
                        let r = rows.next().unwrap();
                        let at = (r.chunk_id as u64, r.round_in_chunk as u64, r.seat as usize, r.hand_idx as usize);
                        assert_eq!(at, (e.chunk, view.round, s, h), "{name}");
                        assert_eq!(r.p_final_total, hand.total);
                        assert_eq!((r.initial_bet, r.bet), (seat.bet as f32, hand.bet as f32), "{at:?}");
                        assert_eq!((r.net, r.insured), (hand.net.unwrap() as f32, seat.insured == Some(true)));
                        let session = view.session.as_ref();
                        assert_eq!(r.session_in_chunk, session.map(|s| s.number as u32));
                        assert_eq!(r.round_in_session, session.map(|s| s.round as u32));
                        assert_eq!(r.bankroll_start, session.map(|_| before[s]), "{at:?}");
                    }
                }
            }
            assert!(rows.next().is_none(), "{name}");
        }
    }
}

/// Twelve rounds in two sessions, written by the simulator as it was at the end
/// of M13: version 2, which does not mention the bankroll of 12 units. Two
/// `random` seats bet 5 units and 1 unit, with blackjacks paying 6:5.
const M13_LOG: &str = include_str!("fixtures/m13_bankroll_events.jsonl");

/// Nothing here depends on dealing the same cards again. [FR-IO-016] [FR-VIZ-007]
/// [FR-VIZ-009]
#[test]
fn a_log_written_by_m13_still_plays() {
    let mut p = Player::open("events.jsonl", M13_LOG).unwrap();
    assert!(!p.bankrolls_known());
    let mut won = [0.0; 2];
    let mut sat_out = Vec::new();
    while !p.frame().at_end {
        let e = p.step(1).unwrap().remove(0);
        match e.event {
            GameEvent::Settle { seat, net, .. } => won[seat as usize] += net,
            GameEvent::InsuranceTaken { taken: true, .. } => panic!("the check below leaves insurance out"),
            GameEvent::RoundEnd => {
                let view = p.frame().view;
                assert!(view.session.is_none());
                for (seat, won) in view.seats.iter().zip(won) {
                    assert!((seat.balance - won).abs() < 1e-9 && !seat.ruined);
                }
                if view.seats[0].bet == 0.0 {
                    sat_out.push(view.round);
                }
            }
            _ => {}
        }
    }
    // Ruined in both sessions, and back in between.
    assert_eq!(sat_out, [3, 4, 5, 9, 10, 11]);
    // One line over both sessions, since the log does not tell them apart.
    let chart = p.balance_chart(0, false, 600).unwrap();
    assert_eq!((chart.bankroll, chart.to, chart.stretches.len()), (None, 12, 1));
}

/// A live table deals on past its experiment's rounds, sessions and all, so
/// every round of a full chunk can be jumped to. [FR-VIZ-006] [FR-BET-006]
#[test]
fn live_table_has_no_early_end() {
    for tables in ["", TIGHT] {
        let toml = text("rounds = 50\nchunk_rounds = 200", tables, &[BOOK_FLAT_5]);
        let mut p = Player::open("live.toml", &toml).unwrap();
        for round in [199, 60, 0] {
            p.goto(0, round).unwrap();
            assert_eq!(p.frame().view.round, round);
        }
        assert!(p.goto(0, 200).is_err());
    }
}

/// The agent's seat bets, runs short, sits out and starts over exactly as the
/// same player's seat does in a run. [FR-BET-001] [FR-BET-006] [FR-RUN-013]
#[test]
fn agent_environment_bets_like_a_run() {
    let mimic = "strategy = \"dealer_mimic\"\nbettor = { type = \"flat\", units = 5 }";
    let tables = "[bankroll]\nunits = 15\nsession_rounds = 50";
    let config = load("rounds = 5000\nchunk_rounds = 5000", tables, &[mimic, BOOK_FLAT_5]).unwrap();
    let (result, chunks) = run(&config);
    assert!(result.seat_accumulators[0].sessions.ruined > 10);
    // dealer_mimic never splits or insures, so a row is a round.
    let nets: Vec<f64> = chunks[&0].iter().filter(|r| r.seat == 0).map(|r| r.net as f64).collect();

    let mut seats = config.seats.clone();
    seats[0].strategy = "agent".into();
    let mut env =
        AgentEnv::with_betting(config.rules.clone(), seats, config.betting, config.seed).unwrap();
    let mut played = 0;
    loop {
        let mut obs = env.reset().unwrap();
        let index = (played + env.skipped_rounds) as usize;
        if index >= nets.len() {
            break;
        }
        let reward = loop {
            let action = if obs.features.p_total < 17 { Action::Hit } else { Action::Stand };
            match env.step(action).unwrap() {
                EnvStep::Decision(next) => obs = next,
                EnvStep::Done { reward, .. } => break reward,
            }
        };
        assert_eq!(reward, nets[index], "round {index}");
        played += 1;
    }
    assert!(played > 500, "{played}");
}

const SHOE_ORACLE: &str = "strategy = \"oracle_shoe\"\nobjective = \"shoe\"";
const SHOE_ORACLE_FLAT_5: &str =
    "strategy = \"oracle_shoe\"\nobjective = \"shoe\"\nbettor = { type = \"flat\", units = 5 }";
const BETTING_ORACLE: &str = "strategy = \"oracle_shoe\"\nobjective = \"shoe\"\nchoose_bets = true";

/// A plan for the whole shoe follows only its own money, so with a bankroll the
/// oracle must play alone; and it sets its own bets only as part of such a plan.
/// [FR-BET-011] [FR-BET-007] [FR-STRAT-025]
#[test]
fn whole_shoe_oracle_loads_only_where_its_plan_holds() {
    let rounds = "rounds = 1000\nchunk_rounds = 500";
    let round = "strategy = \"oracle_shoe\"\nobjective = \"round\"";
    let with = |seat: &str, param: &str| format!("{seat}\n{param}");
    for (tables, seats) in [
        ("[bankroll]", vec![SHOE_ORACLE]),
        ("[bankroll]", vec![SHOE_ORACLE_FLAT_5]),
        ("[bankroll]", vec![BETTING_ORACLE]),
        ("[bankroll]", vec![&with(BETTING_ORACLE, "insurance = \"never\"")]),
        ("[bankroll]", vec![round, BOOK]),
        ("", vec![SHOE_ORACLE_FLAT_5, BOOK]),
        ("", vec![BETTING_ORACLE, BOOK]),
        ("", vec![&with(BETTING_ORACLE, "round_cost = 1.5")]),
        ("", vec![&with(round, "choose_bets = false")]),
        ("", vec![&with(SHOE_ORACLE, "bettor = \"spread\""), BOOK]),
        ("", vec![&with(SHOE_ORACLE, "bettor = \"martingale\"")]),
        ("", vec![BETTING_ORACLE, "strategy = \"book_card\"\nbettor = \"spread\""]),
        ("[bankroll]", vec![&with(round, "bettor = \"kelly\"")]),
    ] {
        load(rounds, tables, &seats).unwrap_or_else(|e| panic!("{tables} {seats:?}: {e}"));
    }
    for (tables, seats, why) in [
        ("[bankroll]", vec![SHOE_ORACLE, BOOK], "only alone"),
        ("[bankroll]", vec![BOOK, BETTING_ORACLE], "only alone"),
        ("[bankroll]", vec![&with(SHOE_ORACLE, "round_cost = 1.5")], "round_cost"),
        ("", vec![&with(round, "choose_bets = true")], "needs objective"),
        ("", vec!["strategy = \"oracle_shoe\"\nchoose_bets = true"], "needs objective"),
        ("", vec![&with(BETTING_ORACLE, "bettor = \"flat\"")], "only one"),
        ("", vec![&with(SHOE_ORACLE, "choose_bets = 1")], "choose_bets"),
        ("", vec![BETTING_ORACLE, "strategy = \"random\""], "cannot be predicted"),
        ("[bankroll]", vec![&with(SHOE_ORACLE, "bettor = \"spread\"")], "every later bet"),
        ("[bankroll]", vec![&with(SHOE_ORACLE, "bettor = \"kelly\"")], "every later bet"),
        ("[bankroll]", vec![&with(SHOE_ORACLE, "bettor = \"martingale\"")], "every later bet"),
        // Where nothing would read it, the option is unknown. [FR-RUN-002]
        ("", vec![&with(BOOK, "choose_bets = true")], "unknown option 'choose_bets' for book_card"),
        ("", vec!["strategy = \"oracle_hole\"\nchoose_bets = true"], "unknown option 'choose_bets'"),
        ("", vec!["strategy = \"noisy\"\nbase = \"oracle_shoe\"\nchoose_bets = true"], "belongs in 'base_params'"),
        (
            "",
            vec!["strategy = \"noisy\"\nbase = \"oracle_shoe\"\nbase_params = { objective = \"shoe\", choose_bets = true }"],
            "cannot be predicted",
        ),
    ] {
        let err = load(rounds, tables, &seats).unwrap_err();
        assert!(err.contains(why), "expected {why:?} in {err}");
    }
}

/// With unlimited funds a whole-shoe oracle counts every round alike, so a
/// bettor that changes its bets changes only what each round is worth: the plays
/// and the nets per unit are those of flat bets. [FR-STRAT-025] [FR-BET-003]
/// [FR-BET-005] [FR-BET-011]
#[test]
fn shoe_oracle_plays_alike_whatever_its_bettor_bets() {
    let hands = |bettor: &str| {
        let seat = format!("{SHOE_ORACLE}\nbettor = \"{bettor}\"");
        let config = load("rounds = 12000\nchunk_rounds = 1000", "[rules]\nsurrender = \"late\"", &[&seat, BOOK]);
        let (_, chunks) = run(&config.unwrap());
        let mut bets = std::collections::BTreeSet::new();
        let hands: Vec<_> = chunks
            .values()
            .flatten()
            .filter(|r| r.seat == 0)
            .scan(1.0, |initial, r| {
                if r.hand_idx == 0 {
                    *initial = r.bet / if r.doubled { 2.0 } else { 1.0 };
                    bets.insert(*initial as u32);
                }
                let per_unit = (r.net / *initial, r.insurance_net / *initial, r.bet / *initial);
                Some((r.round_in_chunk, r.hand_idx, per_unit))
            })
            .collect();
        (hands, bets.len())
    };
    let (flat, one) = hands("flat");
    assert_eq!(one, 1);
    for bettor in ["spread", "martingale"] {
        let (varied, bets) = hands(bettor);
        assert!(bets >= 4, "{bettor} made only {bets} different bets");
        assert_eq!(varied, flat, "{bettor}");
    }
}

/// Every bet and decision of a lone seat, to the end of its session or shoe.
fn best_total(table: &Table, money: f64, left: u64, bets: (u32, u32)) -> f64 {
    if left == 0 || money < 1.0 || table.needs_shuffle() {
        return 0.0;
    }
    let most = bets.1.min(money as u32);
    let mut best = f64::NEG_INFINITY;
    for bet in bets.0.min(most)..=most {
        let mut t = table.clone();
        let step = t.begin_round_with(&[Stake { bet: bet as f64, bankroll: money }], &mut ());
        let mut open = vec![(t, step)];
        while let Some((t, step)) = open.pop() {
            let options: Vec<Decision> = match step {
                Step::RoundComplete(result) => {
                    let net = result.seats[0].total_net;
                    let money = ((money + net) * 10.0).round() / 10.0;
                    best = best.max(net + best_total(&t, money, left - 1, bets));
                    continue;
                }
                Step::NeedDecision { view, .. } => {
                    Action::ALL.into_iter().filter(|&a| view.allowed.is_allowed(a)).map(Decision::Play).collect()
                }
                Step::NeedInsurance { .. } => vec![Decision::Insurance(true), Decision::Insurance(false)],
                Step::NeedEvenMoney { .. } => vec![Decision::EvenMoney(true), Decision::EvenMoney(false)],
            };
            for d in options {
                let mut t = t.clone();
                let next = t.apply(d, &mut ());
                open.push((t, next));
            }
        }
    }
    best
}

/// In a run, sessions that end before the cut card are played for the most that
/// session could give: the plan is told the real money, bets and rounds left.
/// [FR-BET-011] [FR-BET-006]
#[test]
fn oracle_makes_the_most_of_every_short_session() {
    const MONEY: u32 = 7;
    let tables = format!(
        "[rules]\nsurrender = \"late\"\nblackjack_payout = 1.2\n[betting]\nmax_bet = 4\n\
         [bankroll]\nunits = {MONEY}\nsession_rounds = 2"
    );
    let flat_3 = SHOE_ORACLE_FLAT_5.replace('5', "3");
    for (seat, bets) in [(BETTING_ORACLE, (1, 4)), (flat_3.as_str(), (3, 3))] {
        let config = load("rounds = 200\nchunk_rounds = 200", &tables, &[seat]).unwrap();
        let (_, chunks) = run(&config);
        let mut nets = vec![0.0; 100];
        let mut session = 0;
        let mut money = MONEY as f64;
        let mut rounds: BTreeMap<u32, f64> = BTreeMap::new();
        for r in &chunks[&0] {
            *rounds.entry(r.round_in_chunk).or_default() += r.net as f64 + r.insurance_net as f64;
        }
        let mut played = 0;
        for net in rounds.values() {
            nets[session] += net;
            money += net;
            played += 1;
            if played == 2 || money < 0.95 {
                (session, money, played) = (session + 1, MONEY as f64, 0);
            }
        }
        assert_eq!(session, 100);

        let mut shoe_rng = Xoshiro256PlusPlus::seed_from_u64(derive_chunk_seed(config.seed, 0));
        let mut table = Table::new(config.rules.clone());
        for (session, net) in nets.iter().enumerate() {
            table.shuffle_and_burn(&mut shoe_rng, &mut ());
            let best = best_total(&table, MONEY as f64, 2, bets);
            assert!((net - best).abs() < 1e-3, "{seat}, session {session}: {net}, best {best}");
        }
    }
}

/// [FR-BET-011] [NFR-BET-001] [NFR-RUN-002]
#[test]
fn planned_bets_do_not_depend_on_threads() {
    let tight = "[bankroll]\nunits = 6\nsession_rounds = 50";
    for (tables, seats) in [
        ("", vec![BETTING_ORACLE, BOOK_FLAT_5]),
        (tight, vec![BETTING_ORACLE]),
        (tight, vec![SHOE_ORACLE_FLAT_5]),
    ] {
        let results = |threads| {
            let experiment = format!("rounds = 600\nchunk_rounds = 50\nthreads = {threads}");
            let (result, rows) = run(&load(&experiment, tables, &seats).unwrap());
            (fingerprint(&result.seat_accumulators), format!("{rows:?}"))
        };
        let one = results(1);
        for threads in [4, 16] {
            assert!(results(threads) == one, "{tables} {seats:?}: {threads} threads differ");
        }
    }
}

/// With the option off, naming it changes nothing. [FR-BET-011]
#[test]
fn choosing_bets_is_off_by_default() {
    let results = |seat: &str| {
        let config = load("rounds = 300\nchunk_rounds = 300", "", &[seat, BOOK]).unwrap();
        fingerprint(&run_experiment(&config, None).unwrap().seat_accumulators)
    };
    let off = results(SHOE_ORACLE);
    assert_eq!(off, results(&format!("{SHOE_ORACLE}\nchoose_bets = false")));
    assert_ne!(off, results(BETTING_ORACLE));
}

const EVERY_STRATEGY: [&str; 14] = [
    BOOK,
    "strategy = \"basic_computed\"",
    "strategy = \"dealer_mimic\"",
    "strategy = \"random\"",
    "strategy = \"noisy\"\nbase = \"basic_computed\"\nerror_rate = 0.1",
    "strategy = \"explore\"\nbase = \"basic_computed\"",
    "strategy = \"explore\"\nbase = \"book_card\"\nscope = \"all\"",
    "strategy = \"oracle_hole\"",
    "strategy = \"oracle_hole\"\nmode = \"exact\"",
    "strategy = \"oracle_shoe\"",
    SHOE_ORACLE,
    "strategy = \"oracle_shoe\"\nobjective = \"shoe\"\nround_cost = 1.5",
    "strategy = \"perfect_counter\"",
    "strategy = \"perfect_counter\"\ninsurance = \"always\"",
];

/// Chunk 0 as it was driven before bets existed: shuffle when due, deal, ask.
fn nets_without_betting(config: &ExperimentConfig) -> Vec<Vec<u64>> {
    let mut strategies = resolve_seats(config).unwrap();
    let seed = derive_chunk_seed(config.seed, 0);
    let (mut shoe_rng, mut rngs) = chunk_rngs(seed, strategies.len());
    let mut table = Table::new(config.rules.clone());
    table.shuffle_and_burn(&mut shoe_rng, &mut ());
    let mut nets = vec![Vec::new(); strategies.len()];
    for _ in 0..config.rounds {
        if table.needs_shuffle() {
            table.shuffle_and_burn(&mut shoe_rng, &mut ());
        }
        let mut step = table.begin_round(&mut ());
        let result = loop {
            let seat = match step {
                Step::RoundComplete(result) => break result,
                Step::NeedDecision { seat, .. }
                | Step::NeedInsurance { seat, .. }
                | Step::NeedEvenMoney { seat, .. } => seat,
            };
            if strategies[seat].privileges().contains(Privileges::SHOE_ORDER) {
                let context = OracleContext {
                    table: table.clone(),
                    strategies: strategies.clone(),
                    seat_rngs: rngs.clone(),
                    my_seat: seat,
                };
                strategies[seat].set_oracle_context(context);
            }
            let hole = bj_strategy::visible_hole_card(&*strategies[seat], &table);
            let (strategy, rng) = (&mut strategies[seat], &mut rngs[seat]);
            let decision = match step {
                Step::NeedDecision { mut view, .. } => {
                    view.hole_card = hole;
                    Decision::Play(strategy.decide(&view, rng))
                }
                Step::NeedInsurance { mut view, .. } => {
                    view.hole_card = hole;
                    Decision::Insurance(strategy.insurance(&view, rng))
                }
                Step::NeedEvenMoney { mut view, .. } => {
                    view.hole_card = hole;
                    Decision::EvenMoney(strategy.even_money(&view, rng))
                }
                Step::RoundComplete(_) => unreachable!(),
            };
            step = table.apply(decision, &mut ());
        };
        for (nets, seat) in nets.iter_mut().zip(&result.seats) {
            nets.push(seat.total_net.to_bits());
        }
    }
    nets
}

/// With no bankroll and one-unit bets, every strategy's nets are bit for bit
/// those of a driver that knows nothing of bets, and naming the flat bettor
/// changes nothing. [FR-BET-002] [FR-BET-006]
#[test]
fn unlimited_one_unit_bets_change_nothing() {
    let rounds = "rounds = 120\nchunk_rounds = 120";
    for seat in EVERY_STRATEGY {
        for rules in [
            "[rules]\nsurrender = \"late\"\neven_money_offered = true",
            "[rules]\nblackjack_payout = 1.2\nhole_card = \"enhc\"\nenhc_lose = \"original_bet_only\"",
        ] {
            let config = load(rounds, rules, &[seat, BOOK]).unwrap();
            let mut replay = RunReplay::new(config.clone()).unwrap();
            let mut nets = vec![Vec::new(); 2];
            while let Some(e) = replay.next_event().unwrap() {
                assert!(!matches!(e.event, GameEvent::BetPlaced { .. }));
                if matches!(e.event, GameEvent::RoundEnd) {
                    for (nets, seat) in nets.iter_mut().zip(&replay.last_result().unwrap().seats) {
                        nets.push(seat.total_net.to_bits());
                    }
                }
            }
            assert_eq!(nets, nets_without_betting(&config), "{seat} {rules}");

            let named = load(rounds, rules, &[&format!("{seat}\nbettor = \"flat\""), BOOK]).unwrap();
            let results = |c| fingerprint(&run_experiment(&c, None).unwrap().seat_accumulators);
            assert_eq!(results(config), results(named));
        }
    }
}

/// Every strategy plays on whatever its bankroll leaves it, without asking for
/// a play the table does not allow. [FR-BET-007]
#[test]
fn fr_bet_007_every_strategy_plays_within_its_bankroll() {
    for seat in EVERY_STRATEGY.iter().filter(|s| !s.contains("round_cost")) {
        let seat = format!("{seat}\nbettor = {{ type = \"flat\", units = 4 }}");
        let tables = "[rules]\nsurrender = \"late\"\n[bankroll]\nunits = 6\nsession_rounds = 20";
        let config = load("rounds = 600\nchunk_rounds = 200", tables, &[&seat]).unwrap();
        let (_, chunks) = run(&config);
        assert!(chunks.values().flatten().any(|r| r.bet < 4.0), "{seat}: never short of money");
    }
}
