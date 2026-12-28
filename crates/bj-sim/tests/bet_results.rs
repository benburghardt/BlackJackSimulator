//! The bettors at the table, and the results of FR-BET-009 against known answers.
//! [FR-BET-003] [FR-BET-004] [FR-BET-005] [FR-BET-009]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use bj_sim::aggregator::{RatioAccumulator, SeatAccumulator};
use bj_sim::chunk::run_chunk;
use bj_sim::resolve::resolve_seats;
use bj_sim::{run_experiment, Betting, ExcelAccumulator, ExperimentConfig, HandRow, OutputFormat};

fn config(experiment: &str, tables: &str, seat: &str) -> ExperimentConfig {
    let text = format!("[experiment]\nname = \"b\"\nseed = 21\n{experiment}\n{tables}\n[[seats]]\n{seat}\n");
    ExperimentConfig::from_toml(&text).unwrap()
}

/// One round of a one-seat run, as the hand rows tell it.
struct Round {
    chunk: u64,
    initial_bet: f64,
    net: f64,
    true_count: f32,
}

fn rounds(mut config: ExperimentConfig) -> Vec<Round> {
    config.output.hands = OutputFormat::Csv;
    let rows = Arc::new(Mutex::new(BTreeMap::new()));
    let sink = Arc::clone(&rows);
    let on_chunk = move |chunk, hands: &[HandRow], _: &[bj_sim::DecisionRow], _: &[bj_sim::BetRow]| {
        sink.lock().unwrap().insert(chunk, hands.to_vec());
        Ok(())
    };
    run_experiment(&config, Some(&on_chunk)).unwrap();
    let mut rounds: Vec<Round> = Vec::new();
    for (&chunk, rows) in rows.lock().unwrap().iter() {
        for r in rows {
            let net = r.net as f64 + r.insurance_net as f64;
            if r.hand_idx > 0 {
                rounds.last_mut().unwrap().net += net;
                continue;
            }
            let initial_bet = r.bet as f64 / if r.doubled { 2.0 } else { 1.0 };
            rounds.push(Round { chunk, initial_bet, net, true_count: r.tc_start });
        }
    }
    rounds
}

#[test]
fn fr_bet_003_every_bet_follows_the_count() {
    let step = |count: f32, max: f64| -> f64 {
        let bet: f64 = match count {
            c if c >= 5.0 => 12.0,
            c if c >= 4.0 => 8.0,
            c if c >= 3.0 => 4.0,
            c if c >= 2.0 => 2.0,
            _ => 1.0,
        };
        bet.min(max)
    };
    // A spread asking for more than the table maximum bets the maximum.
    for (tables, max) in [("", 12.0), ("[betting]\nmax_bet = 6", 6.0)] {
        let config = config("rounds = 40_000", tables, "strategy = \"book_card\"\nbettor = \"spread\"");
        let mut seen = BTreeMap::new();
        for r in rounds(config) {
            assert_eq!(r.initial_bet, step(r.true_count, max), "at true count {}", r.true_count);
            *seen.entry(r.initial_bet as u32).or_insert(0) += 1;
        }
        assert_eq!(seen.len(), if max == 6.0 { 4 } else { 5 }, "{seen:?}");
        assert!(seen.values().all(|&n| n > 100), "{seen:?}");
    }
    let custom = "strategy = \"book_card\"\nbettor = { type = \"spread\", units = 2, steps = [[-1.5, 3], [1, 7]] }";
    for r in rounds(config("rounds = 10_000", "", custom)) {
        let want = if r.true_count >= 1.0 { 7.0 } else if r.true_count >= -1.5 { 3.0 } else { 2.0 };
        assert_eq!(r.initial_bet, want);
    }
}

#[test]
fn fr_bet_004_and_005_bets_follow_the_money_and_the_results() {
    const LENGTH: usize = 200;
    let tables = |units| format!("[rules]\nsurrender = \"late\"\n[bankroll]\nunits = {units}\nsession_rounds = {LENGTH}");
    let experiment = "rounds = 40_000\nchunk_rounds = 2_000";

    for (bettor, units) in [("kelly", 1000.0), ("martingale", 60.0)] {
        let config = config(experiment, &tables(units), &format!("strategy = \"book_card\"\nbettor = \"{bettor}\""));
        let (mut chunk, mut played) = (u64::MAX, 0);
        let (mut money, mut next) = (units, 1.0);
        let (mut raised, mut restarts) = (0, 0);
        for r in rounds(config) {
            if r.chunk != chunk || played == LENGTH || money < 1.0 {
                (chunk, played, money) = (r.chunk, 0, units);
                restarts += (next > 1.0) as u32;
                next = 1.0;
            }
            let wanted = if bettor == "kelly" {
                let edge = -0.005 + 0.005 * r.true_count as f64;
                (0.5 * money * edge / 1.32 + 1e-9).floor().clamp(1.0, 12.0)
            } else {
                next
            };
            assert_eq!(r.initial_bet, wanted.min(money.floor()), "{bettor} with {money} at {}", r.true_count);
            raised += (wanted > 1.0) as u32;
            if r.net.abs() > 1e-6 {
                next = if r.net > 0.0 { 1.0 } else { (next * 2.0f64).min(12.0) };
            }
            money += r.net;
            played += 1;
        }
        assert!(raised > 1_000, "{bettor} raised its bet only {raised} times");
        assert!(bettor == "kelly" || restarts > 20, "{restarts} sessions ended in a losing streak");
    }
}

#[test]
fn bettor_settings_are_checked_at_load() {
    let error = |tables: &str, bettor: &str| {
        let config = config("rounds = 500\nchunk_rounds = 500", tables, &format!("strategy = \"book_card\"\nbettor = {bettor}"));
        Betting::from_config(&config).err().map(|e| e.to_string())
    };
    // [FR-BET-004]
    assert!(error("", "\"kelly\"").unwrap().contains("needs a [bankroll]"));
    assert_eq!(error("[bankroll]", "\"kelly\""), None);
    assert!(error("[bankroll]", "{ type = \"kelly\", edge_per_count = -0.005 }").unwrap().contains("edge_per_count"));
    assert_eq!(error("[bankroll]", "{ type = \"kelly\", edge_per_count = 0 }"), None);
    // [FR-BET-003] The bet must not fall as the count rises, within the limits.
    let limits = "[betting]\nmin_bet = 5\nmax_bet = 10";
    for (tables, spread, falls) in [
        ("", "units = 5", Some("from 5 to 2 at a true count of 2")),
        ("", "steps = [[2, 4], [3, 3]]", Some("from 4 to 3 at a true count of 3")),
        ("", "units = 5, steps = [[2, 5], [3, 12]]", None),
        ("", "units = 2", None),
        // Every bet here is raised to the table minimum or cut to the maximum.
        (limits, "units = 5", None),
        (limits, "steps = [[2, 12], [3, 11]]", None),
        (limits, "units = 9", Some("from 9 to 5 at a true count of 2")),
    ] {
        let found = error(tables, &format!("{{ type = \"spread\", {spread} }}"));
        match falls {
            Some(why) => assert!(found.as_ref().is_some_and(|e| e.contains(why)), "{spread}: {found:?}"),
            None => assert_eq!(found, None, "{spread}"),
        }
    }
    assert_eq!(error("[bankroll]", "{ type = \"kelly\", fraction = 1, base_edge = -0.004, edge_per_count = 0.006 }"), None);
    for bettor in [
        "{ type = \"kelly\", fraction = 0 }",
        "{ type = \"kelly\", fraction = \"half\" }",
        "{ type = \"kelly\", units = 2 }",
        "{ type = \"spread\", steps = [[3, 4], [2, 2]] }",
        "{ type = \"spread\", steps = [[2, 2], [2, 4]] }",
        "{ type = \"spread\", steps = [[2, 0]] }",
        "{ type = \"spread\", steps = [[2, 1.5]] }",
        "{ type = \"spread\", steps = [2, 4] }",
        "{ type = \"spread\", units = 13 }",
        "{ type = \"martingale\", steps = [] }",
        "{ type = \"martingale\", units = 0 }",
    ] {
        assert!(error("[bankroll]", bettor).unwrap().contains("bettor: "), "{bettor}");
    }
}

/// [FR-BET-009]
#[test]
fn fr_bet_009_estimates_match_hand_calculation() {
    // Net 3, -1, 2 on bets of 2, 1, 5: the ratio is 0.5, the residuals 2, -1.5
    // and -0.5, so the half-width is 1.96 * sqrt(6.5 * 3 / 2) / 8.
    let mut ratio = RatioAccumulator::default();
    ratio.push(3.0, 2.0);
    assert_eq!(ratio.ci_95_half(), None);
    ratio.push(-1.0, 1.0);
    let mut rest = RatioAccumulator::default();
    rest.push(2.0, 5.0);
    ratio.merge(&rest);
    assert!((ratio.ci_95_half().unwrap() - 1.96 * (6.5f64 * 1.5).sqrt() / 8.0).abs() < 1e-12);

    let mut seat = SeatAccumulator::new();
    assert_eq!((seat.return_per_initial_bet(), seat.n0(), seat.score()), (None, None, None));
    assert_eq!((seat.sessions.risk_of_ruin(), seat.sessions.mean_drawdown()), (None, None));
    // Equal bets: the same answer as the plain mean.
    for net in [2.0, -2.0, 4.0, 0.0] {
        seat.net.push(net);
        seat.per_bet.push(net, 2.0);
    }
    let r = seat.return_per_initial_bet().unwrap();
    assert_eq!(r.value, 0.5);
    assert!((r.ci_95_upper.unwrap() - 0.5 - seat.net.ci_95_half() / 2.0).abs() < 1e-12);
    // Mean 1, sample variance 20/3, and an interval that takes in 0.
    let (n0, score) = (seat.n0().unwrap(), seat.score().unwrap());
    assert!((n0.value - 20.0 / 3.0).abs() < 1e-12 && (score.value - 150_000.0).abs() < 1e-6);
    assert!(n0.ci_95_lower.unwrap() < n0.value && n0.ci_95_upper.is_none());
    assert!(score.ci_95_lower == Some(0.0) && score.ci_95_upper.unwrap() > score.value);
    // Blank once the seat does not win on average.
    seat.net.push(-4.0);
    assert_eq!((seat.n0(), seat.score()), (None, None));

    // Blank too when the nets cancel out, though their floating-point mean is
    // just above 0. A real gain of one push-breaking tenth is not.
    let mut even = SeatAccumulator::new();
    for net in [0.1, 0.2, -0.3] {
        even.net.push(net);
    }
    assert!(even.net.mean > 0.0, "{}", even.net.mean);
    assert_eq!((even.n0(), even.score()), (None, None));
    let mut barely = SeatAccumulator::new();
    for i in 0..1_000_000 {
        barely.net.push(if i % 2 == 0 { 1.0 } else { -1.0 });
    }
    barely.net.push(0.1);
    assert!(barely.n0().is_some());

    // One ruin in ten: the published Wilson interval is 1.8% to 40.4%.
    for i in 0..10 {
        seat.sessions.per_round.push(0.0, 1.0);
        seat.sessions.ruined += (i == 0) as u64;
    }
    let ruin = seat.sessions.risk_of_ruin().unwrap();
    assert_eq!(ruin.value, 0.1);
    assert!((ruin.ci_95_lower.unwrap() - 0.0179).abs() < 1e-4, "{ruin:?}");
    assert!((ruin.ci_95_upper.unwrap() - 0.4042).abs() < 1e-4, "{ruin:?}");
}

/// An oracle that chooses its bets has the results its rows give: ruin,
/// drawdown, and the return on the bets it really made. [FR-BET-009] [FR-BET-011]
#[test]
fn fr_bet_009_results_follow_an_oracles_chosen_bets() {
    const LENGTH: usize = 40;
    const UNITS: f64 = 1.0; // little enough that even the oracle goes broke
    let seat = "strategy = \"oracle_shoe\"\nobjective = \"shoe\"\nchoose_bets = true";
    let tables = format!("[bankroll]\nunits = {UNITS}\nsession_rounds = {LENGTH}");
    let config = config("rounds = 8_000\nchunk_rounds = 2_000", &tables, seat);
    let result = run_experiment(&config, None).unwrap().seat_accumulators.remove(0);

    let (mut net, mut bets, mut played) = (0.0, 0.0, 0u64);
    let (mut sessions, mut ruined, mut falls) = (0, 0, 0.0);
    let (mut money, mut peak, mut fall, mut length) = (UNITS, UNITS, 0.0f64, 0);
    let mut sizes = std::collections::BTreeSet::new();
    for r in rounds(config) {
        assert!((1.0..=12.0).contains(&r.initial_bet) && r.initial_bet <= money);
        sizes.insert(r.initial_bet as u32);
        net += r.net;
        bets += r.initial_bet;
        played += 1;
        length += 1;
        money = ((money + r.net) * 10.0).round() / 10.0;
        peak = peak.max(money);
        fall = fall.max(peak - money);
        if length == LENGTH || money < 1.0 {
            sessions += 1;
            ruined += (money < 1.0) as u64;
            falls += fall;
            (money, peak, fall, length) = (UNITS, UNITS, 0.0, 0);
        }
    }
    assert_eq!((sessions, length), (200, 0));
    assert!(sizes.len() > 4 && ruined > 5, "bets {sizes:?}, {ruined} ruined");
    let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-6 * b.abs().max(1.0), "{a} {b}");
    assert_eq!((result.sessions.count(), result.sessions.ruined, result.total_rounds), (200, ruined, played));
    close(result.sessions.risk_of_ruin().unwrap().value, ruined as f64 / 200.0);
    close(result.sessions.mean_drawdown().unwrap().value, falls / 200.0);
    close(result.return_per_initial_bet().unwrap().value, net / bets);
    close(result.mean_initial_bet(), bets / played as f64);
}

/// Run chunks as separate small experiments, on every core. Wins, pushes and
/// naturals are only counted with `outcomes`, as for a run with a workbook.
fn chunks(config: &ExperimentConfig, count: u64, outcomes: bool) -> Vec<SeatAccumulator> {
    let threads = std::thread::available_parallelism().unwrap().get() as u64;
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|t| {
                scope.spawn(move || {
                    let strategies = resolve_seats(config).unwrap();
                    let betting = Betting::from_config(config).unwrap();
                    (t..count)
                        .step_by(threads as usize)
                        .map(|c| {
                            let rounds = config.chunk_rounds;
                            let mut excel = vec![ExcelAccumulator::new(false)];
                            let excel = outcomes.then_some(&mut excel);
                            let mut r = run_chunk(
                                &config.rules, &strategies, &betting, config.seed, c, rounds, None, 1, excel, None,
                            );
                            r.seat_accumulators.remove(0)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        workers.into_iter().flat_map(|w| w.join().unwrap()).collect()
    })
}

fn pooled(parts: &[SeatAccumulator]) -> SeatAccumulator {
    let mut all = SeatAccumulator::new();
    parts.iter().for_each(|p| all.merge(p));
    all
}

/// `dealer_mimic` never doubles, splits or insures, so a round nets -1, 0, 1 or
/// 1.5 bets, and the exact chance of ruin follows from how often each happens:
/// step the odds of every (money, next bet) through a session. [FR-BET-009]
/// [FR-BET-005] [FR-BET-006]
#[test]
#[ignore = "statistical, run with --release"]
fn fr_bet_009_risk_of_ruin_matches_the_exact_answer() {
    const LENGTH: usize = 100;
    let seat = |bettor: &str| format!("strategy = \"dealer_mimic\"\nbettor = \"{bettor}\"");

    let mut odds = [0.0f64; 4]; // of -1, 0, 1, 1.5
    let free = config("rounds = 1\nchunk_rounds = 100_000", "", &seat("flat"));
    let base = pooled(&chunks(&free, 1_000, true));
    let n = base.total_rounds as f64;
    let (y, won_naturals) = (base.per_bet.y, base.blackjacks as f64);
    // Wins (naturals included) from the net: wins - losses + naturals / 2.
    odds[3] = won_naturals / n;
    odds[0] = (n - base.pushes as f64 - (y - won_naturals * 0.5 + (n - base.pushes as f64)) / 2.0) / n;
    odds[1] = base.pushes as f64 / n;
    odds[2] = 1.0 - odds[0] - odds[1] - odds[3];
    eprintln!("odds of -1, 0, 1, 1.5: {odds:.5?}");
    assert!(odds.iter().all(|&p| p > 0.04));
    assert!((odds[2] + 1.5 * odds[3] - odds[0] - y / n).abs() < 1e-9);

    for (bettor, units) in [("flat", 10), ("flat", 20), ("martingale", 40), ("martingale", 100)] {
        // Money in half units; the next bet to its odds.
        let mut state: BTreeMap<(u32, u32), f64> = BTreeMap::from([((2 * units, 1), 1.0)]);
        let mut ruin = 0.0;
        for _ in 0..LENGTH {
            let mut after = BTreeMap::new();
            for (&(money, next), &p) in &state {
                let bet = next.min(money / 2);
                let doubled = if bettor == "flat" { 1 } else { (next * 2).min(12) };
                for (outcome, (money, next)) in
                    [(money - 2 * bet, doubled), (money, next), (money + 2 * bet, 1), (money + 3 * bet, 1)].into_iter().enumerate()
                {
                    if money < 2 {
                        ruin += p * odds[outcome];
                    } else {
                        *after.entry((money, next)).or_insert(0.0) += p * odds[outcome];
                    }
                }
            }
            state = after;
        }

        let tables = format!("[bankroll]\nunits = {units}\nsession_rounds = {LENGTH}");
        let config = config("rounds = 10_000\nchunk_rounds = 10_000", &tables, &seat(bettor));
        let all = pooled(&chunks(&config, 4_000, false));
        let simulated = all.sessions.risk_of_ruin().unwrap();
        let error = (simulated.ci_95_upper.unwrap() - simulated.ci_95_lower.unwrap()) / 3.92;
        let off = (simulated.value - ruin) / error;
        eprintln!("{bettor} from {units}: exact {ruin:.5}, simulated {:.5}, {off:.1} errors off", simulated.value);
        assert!(off.abs() < 4.0);

        // Doubling up neither gains nor loses per unit bet.
        let per_bet = all.return_per_initial_bet().unwrap();
        let error = (per_bet.ci_95_upper.unwrap() - per_bet.value) / 1.96;
        let off = (per_bet.value - y / n) / error;
        eprintln!("  return per initial bet {:.5}, flat {:.5}, {off:.1} errors off", per_bet.value, y / n);
        assert!(off.abs() < 4.0);
    }
}

/// Doubling after losses wins nothing back: with a fresh shoe every round, the
/// return per initial bet is that of flat bets. From one shoe it can be a few
/// hundredths of a percent better, because losing rounds take more low cards
/// out, so its larger bets meet slightly better counts. [FR-BET-005] [FR-BET-008]
#[test]
#[ignore = "statistical, run with --release"]
fn fr_bet_005_martingale_returns_what_flat_bets_do() {
    let returns = |bettor: &str| {
        let seat = format!("strategy = \"basic_computed\"\nbettor = \"{bettor}\"");
        let mut config = config("rounds = 1\nchunk_rounds = 100_000", "[rules]\nsurrender = \"late\"", &seat);
        // Below what a config accepts: the cut card comes out in every round.
        config.rules.penetration = 0.01;
        let all = pooled(&chunks(&config, 4_000, false));
        assert_eq!(all.shoe_net.count, all.total_rounds);
        let r = all.return_per_initial_bet().unwrap();
        (r.value, (r.ci_95_upper.unwrap() - r.value) / 1.96)
    };
    let (flat, martingale) = (returns("flat"), returns("martingale"));
    let off = (martingale.0 - flat.0) / flat.1.hypot(martingale.1);
    eprintln!("flat {flat:.6?}, martingale {martingale:.6?}: {off:.1} errors apart");
    assert!(off.abs() < 4.0);
}

/// Of many small experiments, 95% should have an interval that holds the true
/// value, which all of them together give closely enough. [FR-BET-009]
#[test]
#[ignore = "statistical, run with --release"]
fn fr_bet_009_intervals_cover_the_true_value() {
    let bank = |units| format!("[rules]\npenetration = 0.85\n[bankroll]\nunits = {units}\nsession_rounds = 100");
    let mut failures = Vec::new();
    for (name, seat, tables, count) in [
        ("flat", "strategy = \"book_card\"", bank(20), 2_000),
        ("spread", "strategy = \"book_card\"\nbettor = \"spread\"", bank(60), 2_000),
        ("kelly", "strategy = \"book_card\"\nbettor = \"kelly\"", bank(1000), 2_000),
        ("martingale", "strategy = \"book_card\"\nbettor = \"martingale\"", bank(60), 2_000),
        ("spread, no bankroll", "strategy = \"book_card\"\nbettor = \"spread\"", "[rules]\npenetration = 0.85".into(), 2_000),
        // A clear winner, so that N0 and SCORE exist in every experiment.
        ("winner", "strategy = \"oracle_hole\"\nbettor = { type = \"flat\", units = 2 }", bank(60), 1_000),
    ] {
        let config = config("rounds = 10_000\nchunk_rounds = 10_000", &tables, seat);
        let parts = chunks(&config, count, false);
        let truth = pooled(&parts);
        let mut check = |what: &str, of: &dyn Fn(&SeatAccumulator) -> Option<bj_sim::aggregator::Estimate>| {
            let Some(truth) = of(&truth) else { return };
            // Too few ruins for an interval of 100 sessions to mean much.
            if what == "risk of ruin" && !(0.02..=0.98).contains(&truth.value) {
                return;
            }
            let held = parts
                .iter()
                .filter(|p| {
                    let Some(e) = of(p) else { return false };
                    e.ci_95_lower.is_none_or(|l| l <= truth.value) && e.ci_95_upper.is_none_or(|u| truth.value <= u)
                })
                .count();
            let share = held as f64 / count as f64;
            eprintln!("{name}: {what} {:.5}, held by {:.1}%", truth.value, share * 100.0);
            if !(0.925..=0.975).contains(&share) {
                failures.push(format!("{name}, {what}: {share}"));
            }
        };
        check("mean net", &|a| {
            let half = a.mean_net_ci_half();
            Some(bj_sim::aggregator::Estimate {
                value: a.net.mean,
                ci_95_lower: Some(a.net.mean - half),
                ci_95_upper: Some(a.net.mean + half),
            })
        });
        check("return per initial bet", &|a| a.return_per_initial_bet());
        check("risk of ruin", &|a| a.sessions.risk_of_ruin());
        check("mean drawdown", &|a| a.sessions.mean_drawdown());
        if name == "winner" {
            check("N0", &|a| a.n0());
            check("SCORE", &|a| a.score());
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}
