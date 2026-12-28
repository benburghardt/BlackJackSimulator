//! What the tables must hold to analyze a run's bets, and to learn from its
//! decisions without the simulator.

use std::collections::{BTreeMap, HashMap, HashSet};

use bj_core::card::Card;
use bj_core::shoe::Shoe;
use bj_core::{Action, Decision, Rules, Step, Table};
use bj_sim::chunk::run_chunk;
use bj_sim::collector::RoundStart;
use bj_sim::resolve::resolve_seats;
use bj_sim::rows::{ActionEvs, DecisionKind, EARLY_SURRENDER_DECLINED};
use bj_sim::seed::NUM_FOLDS;
use bj_sim::{
    run_experiment, Betting, DecisionRow, ExperimentConfig, HandRow, ReferenceCharts, RoundCollector,
};
use rand::{seq::SliceRandom, Rng, SeedableRng};
use rand_xoshiro::Xoshiro256PlusPlus;

const SPLIT: u8 = 3;
const SURRENDER: u8 = 4;
const EXPLORE_ALL: &str = "strategy = \"explore\"\nbase = \"dealer_mimic\"\nscope = \"all\"";
const BANKROLL: &str = "[bankroll]\nunits = 40\nsession_rounds = 100";
const EARLY: &str = "surrender = \"early_all\"\nresplit_aces = true";

fn config(rounds: u64, rules: &str, extra: &str, seats: &[&str]) -> ExperimentConfig {
    let seats: String = seats.iter().map(|s| format!("[[seats]]\n{s}\n")).collect();
    ExperimentConfig::from_toml(&format!(
        "[experiment]\nname = \"training\"\nrounds = {rounds}\nseed = 11\n[rules]\n{rules}\n{extra}\n{seats}"
    ))
    .unwrap()
}

fn collect(config: &ExperimentConfig, collector: RoundCollector) -> RoundCollector {
    let mut collector = collector;
    let strategies = resolve_seats(config).unwrap();
    run_chunk(
        &config.rules, &strategies, &Betting::from_config(config).unwrap(), config.seed, 0, config.rounds,
        Some(&mut collector), 1, None, None,
    );
    collector
}

fn collector(config: &ExperimentConfig) -> RoundCollector {
    RoundCollector::new(0, ReferenceCharts::for_rules(&config.rules), config.rules.shoe_size())
}

/// Rows of each seat's rounds, in order.
fn by_seat_round<T>(rows: &[T], key: impl Fn(&T) -> (u8, u32)) -> BTreeMap<(u8, u32), Vec<&T>> {
    let mut out: BTreeMap<_, Vec<&T>> = BTreeMap::new();
    for r in rows {
        out.entry(key(r)).or_default().push(r);
    }
    out
}

fn hands_of(rows: &[HandRow]) -> BTreeMap<(u8, u32), Vec<&HandRow>> {
    by_seat_round(rows, |h| (h.seat, h.round_in_chunk))
}

fn decisions_of(rows: &[DecisionRow]) -> BTreeMap<(u8, u32), Vec<&DecisionRow>> {
    by_seat_round(rows, |d| (d.seat, d.round_in_chunk))
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

/// The bets, sessions and bankrolls can be followed from the rows alone.
#[test]
fn rows_tell_the_bet_the_session_and_the_bankroll() {
    // [FR-IO-019]
    let spread = format!("{EXPLORE_ALL}\nbettor = \"spread\"");
    let c = config(10_000, "decks = 1\npenetration = 0.8", BANKROLL, &[&spread, "strategy = \"book_card\"\nbettor = { type = \"flat\", units = 3 }"]);
    let rows = collect(&c, collector(&c));
    let mut bets = HashSet::new();
    let mut ruined = 0;
    for seat in 0..2u8 {
        // (session, round in session, bankroll after)
        let mut last: Option<(u32, u32, f64)> = None;
        for (_, hands) in hands_of(&rows.hand_rows).iter().filter(|(k, _)| k.0 == seat) {
            let h = hands[0];
            assert!(hands.iter().all(|o| (o.initial_bet, o.bankroll_start) == (h.initial_bet, h.bankroll_start)));
            let (session, round) = (h.session_in_chunk.unwrap(), h.round_in_session.unwrap());
            let start = h.bankroll_start.unwrap();
            match last {
                Some((s, r, money)) if s == session => {
                    assert_eq!(round, r + 1);
                    assert!((start - money).abs() < 1e-9);
                }
                _ => {
                    assert_eq!((session, round, start), (last.map_or(0, |l| l.0 + 1), 0, 40.0));
                    ruined += last.is_some_and(|l| l.1 < 99 && l.2 < 1.0) as u32;
                }
            }
            let wanted: f32 = if seat == 1 {
                3.0
            } else {
                match h.tc_start {
                    tc if tc < 2.0 => 1.0,
                    tc if tc < 3.0 => 2.0,
                    tc if tc < 4.0 => 4.0,
                    tc if tc < 5.0 => 8.0,
                    _ => 12.0,
                }
            };
            assert_eq!(h.initial_bet, wanted.min(start.floor() as f32));
            bets.insert((seat, h.initial_bet as u32));
            let net: f64 = hands.iter().map(|h| (h.net + h.insurance_net) as f64).sum();
            last = Some((session, round, ((start + net) * 10.0).round() / 10.0));
        }
        assert_eq!(last.unwrap().0, 99, "every session is there");
    }
    assert!(ruined > 20 && bets.len() >= 6, "{ruined} {bets:?}");

    // Decisions carry the same, so a state's stake is known without a join.
    let hands = hands_of(&rows.hand_rows);
    for d in &rows.decision_rows {
        let h = hands[&(d.seat, d.round_in_chunk)][0];
        assert_eq!(
            (d.session_in_chunk, d.initial_bet, d.bankroll_start, d.shoe_id, d.fold),
            (h.session_in_chunk, h.initial_bet, h.bankroll_start, h.shoe_id, h.fold)
        );
        let left = (d.bankroll_start.unwrap() as f32 - d.initial_bet) / d.initial_bet;
        assert!(d.extra_bets.unwrap() <= left + 1e-4);
    }

    let unlimited = config(200, "", "", &["strategy = \"book_card\""]);
    let rows = collect(&unlimited, collector(&unlimited));
    assert!(rows.hand_rows.iter().all(|h| {
        (h.session_in_chunk, h.round_in_session, h.bankroll_start, h.initial_bet) == (None, None, None, 1.0)
    }));
    assert!(rows.decision_rows.iter().all(|d| d.extra_bets.is_none() && d.bankroll_start.is_none()));
}

/// A decision's return is what followed from it, a split's every hand it made.
#[test]
fn returns_add_up_along_the_links() {
    // [FR-IO-020]
    let seats = [
        "strategy = \"random\"\np_insurance = 0.5\nbettor = \"spread\"",
        "strategy = \"random\"\nbettor = { type = \"flat\", units = 5 }",
    ];
    for rules in [
        format!("{EARLY}\neven_money_offered = true"),
        "resplit_aces = true\nhole_card = \"enhc\"\nenhc_lose = \"original_bet_only\"".to_string(),
    ] {
        let c = config(60_000, &rules, "", &seats);
        let rows = collect(&c, collector(&c));
        let hands = hands_of(&rows.hand_rows);
        let (mut resplits, mut terminals, mut insured_splits) = (0, 0, 0);
        for (key, ds) in decisions_of(&rows.decision_rows) {
            let hands = &hands[&key];
            let bet = hands[0].initial_bet;
            let seat_net: f32 = hands.iter().map(|h| h.net + h.insurance_net).sum();
            for (i, d) in ds.iter().enumerate() {
                assert_eq!(d.decision_idx as usize, i);
                assert_eq!(d.prev_decision_idx.is_none(), i == 0, "{d:?}");
                assert!(d.prev_decision_idx.is_none_or(|p| p < d.decision_idx));
                assert_eq!(d.out_round_done, i + 1 == ds.len());
                assert!(close(d.out_seat_net, seat_net));
                let next: Vec<_> = ds.iter().filter(|n| n.prev_decision_idx == Some(d.decision_idx)).collect();
                assert_eq!(d.out_terminal, next.is_empty());
                assert!(next.len() <= 1 || (d.action == SPLIT && next.len() == 2));
                assert!(close(d.out_return, d.out_reward + next.iter().map(|n| n.out_return).sum::<f32>()));
                terminals += d.out_terminal as u32;
            }
            assert!(close(ds[0].out_return * bet, seat_net), "{ds:?}");
            assert!(close(ds.iter().map(|d| d.out_reward).sum::<f32>() * bet, seat_net));

            // A split of the original hand: every hand of the round. A later one:
            // the hands from its own up to the first that a sibling split made.
            let splits: Vec<_> = ds.iter().filter(|d| d.action == SPLIT).collect();
            if let Some(first) = splits.first() {
                let play_net: f32 = hands.iter().map(|h| h.net).sum();
                assert!(close(first.out_return * bet, play_net));
                insured_splits += (hands[0].insurance_net != 0.0) as u32;
            }
            // The last split's hands are its own two.
            if let (Some(last), true) = (splits.last(), splits.len() > 1) {
                resplits += 1;
                let h = last.hand_idx as usize;
                assert!(close(last.out_return * bet, hands[h].net + hands[h + 1].net), "{ds:?} {hands:?}");
            }
        }
        assert!(resplits > 100 && terminals > 60_000, "{resplits} {terminals}");
        assert_eq!(insured_splits > 0, rules.contains("early"));
    }
}

/// The recorded chance of each action is how often it is taken.
#[test]
fn recorded_probabilities_match_the_play() {
    // [FR-IO-020] [FR-IO-019]
    let seats = [
        "strategy = \"random\"\np_insurance = 0.3",
        EXPLORE_ALL,
        "strategy = \"explore\"\nbase = \"book_card\"",
        "strategy = \"noisy\"\nbase = \"book_card\"\nerror_rate = 0.2",
        "strategy = \"noisy\"\nbase = \"random\"\nerror_rate = 0.2",
        "strategy = \"book_card\"\ninsurance = { p = 0.6 }",
        "strategy = \"book_card\"",
    ];
    let c = config(40_000, EARLY, "", &seats);
    let rows = collect(&c, collector(&c));
    // If p is the chance of the action taken, then 1/p averages the number of
    // actions with any chance at all, state by state: a check of every probability
    // at once that needs no second copy of the policies.
    let mut sums: HashMap<(u8, DecisionKind, u16), (f64, f64, f64)> = HashMap::new();
    for d in &rows.decision_rows {
        assert!(d.action_prob > 0.0 && d.action_prob <= 1.0, "{d:?}");
        let legal = d.allowed_mask.count_ones() as f64;
        let early = d.decision_kind == DecisionKind::EarlySurrender;
        let first = !d.is_split_hand && d.p_num_cards == 2;
        let choices = match (d.seat, d.decision_kind) {
            (6, _) => 1.0,
            (5, DecisionKind::Insurance) => 2.0,
            (5, _) => 1.0,
            (1, DecisionKind::Insurance) | (2, DecisionKind::Insurance) => 1.0,
            (2, DecisionKind::Play) if !first => 1.0,
            _ => legal,
        };
        assert!(choices == 1.0 || d.action_prob < 1.0);
        let sum = sums.entry((d.seat, d.decision_kind, d.allowed_mask)).or_default();
        let excess = 1.0 / d.action_prob as f64 - choices;
        sum.0 += 1.0;
        sum.1 += excess;
        sum.2 += excess * excess;
        if d.seat == 1 && !early && d.decision_kind == DecisionKind::Play {
            assert!(close(d.action_prob, 1.0 / legal as f32));
        }
    }
    for (key, (n, sum, squares)) in sums {
        if n > 200.0 {
            assert!((sum / n).abs() <= 4.5 * squares.sqrt() / n + 1e-6, "{key:?}: {} of {n}", sum / n);
        }
    }
}

/// Recording draws no random numbers and leaves no trace in the results.
#[test]
fn recording_does_not_change_the_play() {
    // [NFR-IO-001] [FR-IO-020] [FR-IO-022]
    let seats = [
        "strategy = \"noisy\"\nbase = \"oracle_shoe\"\nerror_rate = 0.3",
        "strategy = \"random\"",
        "strategy = \"noisy\"\nbase = \"explore\"\nbase_params = { base = \"random\" }\nerror_rate = 0.3",
    ];
    let mut c = config(300, EARLY, "", &seats);
    let play = |c: &ExperimentConfig, write: bool| {
        let writer: &bj_sim::ChunkWriterFn = &|_, _, _, _| Ok(());
        let r = run_experiment(c, write.then_some(writer)).unwrap();
        r.seat_accumulators.iter().map(|a| (a.net.mean, a.net.m2, a.total_hands)).collect::<Vec<_>>()
    };
    let silent = play(&c, false);
    c.output.decisions = bj_sim::OutputFormat::Parquet;
    assert_eq!(play(&c, true), silent);
    c.output.counter_ev = true;
    assert_eq!(play(&c, true), silent);
}

/// Play one round on a stacked shoe, recording it. Decisions follow the cards the
/// player sees, so two shoes that look alike to the player are played alike.
fn play_stacked(rules: &Rules, order: Vec<Card>) -> Vec<DecisionRow> {
    let mut coll = RoundCollector::new(0, ReferenceCharts::for_rules(rules), rules.shoe_size())
        .with_counter_ev(rules);
    let mut table = Table::with_shoe(rules.clone(), Shoe::from_order(order));
    coll.begin_chunk(1, &["seat".to_string()], false);
    coll.begin_round(RoundStart {
        round_in_chunk: 0,
        shoe_id: 0,
        running_count: 0,
        true_count: 0.0,
        cards_remaining: table.shoe().cards_remaining(),
        session: None,
        remaining_by_value: *table.shoe().remaining_by_value(),
        limits: Default::default(),
        session_rounds: None,
    });
    coll.set_stakes(&[bj_core::table::Stake::UNIT]);
    let mut step = table.begin_round(&mut ());
    loop {
        step = match step {
            Step::NeedDecision { hand_idx, view, .. } => {
                let early = table.is_early_surrender_offer();
                let action = match view.best_total {
                    _ if view.allowed.is_allowed(Action::Split) => Action::Split,
                    0..=16 => Action::Hit,
                    _ => Action::Stand,
                };
                coll.record_decision(0, hand_idx, &view, action, 1.0, early);
                table.apply(Decision::Play(action), &mut ())
            }
            Step::NeedInsurance { view, .. } => {
                coll.record_insurance_decision(0, &view, false, false, 1.0);
                table.apply(Decision::Insurance(false), &mut ())
            }
            Step::NeedEvenMoney { .. } => unreachable!("not offered"),
            Step::RoundComplete(result) => {
                coll.finish_round(&result);
                return coll.decision_rows;
            }
        };
    }
}

/// Everything in a row but its outcome.
fn without_outcomes(row: &DecisionRow) -> String {
    let row = DecisionRow {
        out_reward: 0.0,
        out_return: 0.0,
        out_terminal: false,
        out_round_done: false,
        out_hand_net: 0.0,
        out_seat_net: 0.0,
        ..row.clone()
    };
    format!("{row:?}")
}

/// Swap the hole card, and reorder the cards still to come: nothing but the
/// outcome columns may tell, up to the first card that is seen to differ.
#[test]
fn only_outcomes_depend_on_hidden_cards() {
    // [FR-IO-020] [FR-ENGINE-002]
    let mut rng = Xoshiro256PlusPlus::seed_from_u64(3);
    let mut outcomes_differ = 0;
    let mut compared = 0;
    for rules in ["surrender = \"early_all\"", "surrender = \"late\"", "hole_card = \"enhc\""] {
        let rules = config(1, &format!("decks = 1\n{rules}"), "", &["strategy = \"random\""]).rules;
        for _ in 0..300 {
            let mut order: Vec<Card> = (0..13).flat_map(|r| [Card::new(r); 4]).collect();
            order.shuffle(&mut rng);
            // Dealt in the order player, up-card, player, hole card. Under ENHC
            // there is none yet, so the swap leaves the order as it was.
            let original = play_stacked(&rules, order.clone());

            let mut hole = order.clone();
            let us_peek = rules.hole_card == bj_core::rules::HoleCardRule::UsPeek;
            hole.swap(3, if us_peek { rng.gen_range(30..52) } else { 3 });
            let hole = play_stacked(&rules, hole);
            // A dealer blackjack ends the round early, as the player gets to see.
            for (a, b) in original.iter().zip(&hole) {
                assert_eq!(without_outcomes(a), without_outcomes(b));
                compared += 1;
                outcomes_differ += (a.out_return != b.out_return) as u32;
            }

            let mut later = order.clone();
            later[4..].shuffle(&mut rng);
            let later = play_stacked(&rules, later);
            for (a, b) in original.iter().zip(&later) {
                assert_eq!(without_outcomes(a), without_outcomes(b));
                if a.action <= SURRENDER && a.decision_kind == DecisionKind::Play {
                    break; // the next card is in sight
                }
            }
        }
    }
    assert!(compared > 1_000 && outcomes_differ > 200, "{compared} {outcomes_differ}");
}

/// The perfect counter plays the best of the values recorded beside its plays.
#[test]
fn counter_evs_cover_the_legal_actions() {
    // [FR-IO-022]
    for rules in [EARLY, "surrender = \"late\"\neven_money_offered = true", "hole_card = \"enhc\""] {
        let c = config(400, rules, "", &["strategy = \"perfect_counter\"", "strategy = \"random\""]);
        let rows = collect(&c, collector(&c).with_counter_ev(&c.rules));
        let mut kinds = HashSet::new();
        for d in &rows.decision_rows {
            let e = &d.evs;
            let by_code = |code: u8| match code {
                0 => e.hit,
                1 => e.stand,
                2 => e.double,
                3 => e.split,
                4 => e.surrender,
                5 | 7 | EARLY_SURRENDER_DECLINED => e.decline,
                _ => e.take,
            };
            let mut best = f32::NEG_INFINITY;
            let mut given = 0;
            for code in (0..=EARLY_SURRENDER_DECLINED).filter(|c| d.allowed_mask & (1 << c) != 0) {
                best = best.max(by_code(code).unwrap_or_else(|| panic!("no EV for {code}: {d:?}")));
                given += 1;
            }
            let all = [e.hit, e.stand, e.double, e.split, e.surrender, e.decline, e.take];
            assert_eq!(all.iter().flatten().count(), given, "only legal actions: {d:?}");
            if d.seat == 0 {
                assert!(by_code(d.action).unwrap() >= best - 1e-6, "{d:?}");
            }
            kinds.insert(d.decision_kind);
        }
        assert_eq!(kinds.len(), if rules.contains("enhc") { 1 } else { 3 }, "{kinds:?}");
    }

    let c = config(100, EARLY, "", &["strategy = \"random\""]);
    assert!(collect(&c, collector(&c)).decision_rows.iter().all(|d| d.evs == ActionEvs::default()));
    let text = "[experiment]\nname = \"x\"\nrounds = 1\nseed = 1\n[[seats]]\nstrategy = \"random\"\n\
                [output]\nhands = \"csv\"\ncounter_ev = true";
    assert!(ExperimentConfig::from_toml(text).unwrap_err().to_string().contains("decisions"));
}

/// The workbook compares surrendering early with plays over the same rounds.
#[test]
fn action_evs_count_the_blackjacks_a_declined_offer_risks() {
    // [FR-IO-012]
    use bj_sim::excel_aggregator::{dealer_up_col, start_class_index, DECLINED};
    let evs = |surrender: &str| {
        let mut c = config(400_000, &format!("surrender = \"{surrender}\""), "", &["strategy = \"explore\"\nbase = \"book_card\"\nbettor = { type = \"flat\", units = 4 }"]);
        c.output.excel_summary = true;
        run_experiment(&c, None).unwrap().excel_accumulators.unwrap().remove(0)
    };
    let (early, late) = (evs("early_all"), evs("late"));
    let mut compared = 0;
    for class in ["H15", "H16", "H12"].map(|c| start_class_index(c).unwrap()) {
        for (up, blackjack) in [(10, 4.0 / 52.0), (1, 16.0 / 52.0), (6, 0.0)] {
            let up = dealer_up_col(up);
            let cell = &early.action_ev.as_ref().unwrap()[class][up];
            let results = early.action_results(class, up);
            let values: Vec<_> = results[..=SURRENDER as usize].iter().map(|r| r.map(|r| r.ev)).collect();
            assert_eq!(values[SURRENDER as usize], Some(-0.5));
            // Weighted by how often each play was chosen, they give the EV of declining.
            let plays = &cell[..SURRENDER as usize];
            let n: f64 = plays.iter().map(|a| a.count as f64).sum();
            let mean: f64 = plays.iter().zip(&values).map(|(a, v)| a.count as f64 / n * v.unwrap_or(0.0)).sum();
            assert!((mean - cell[DECLINED].mean).abs() < 1e-9);
            // Late surrender gives the plays' EVs after the peek; before it, they
            // lose the bet to a blackjack.
            let after = late.action_ev.as_ref().unwrap()[class][up].clone();
            for action in 0..SURRENDER as usize {
                let (Some(before), a) = (values[action], &after[action]) else { continue };
                let expected = (1.0 - blackjack) * a.mean - blackjack;
                // The interval counts the blackjacks too: both runs' errors, in one unit.
                let half = results[action].unwrap().ci_95_half.unwrap();
                assert!(half > 0.9 * (1.0 - blackjack) * early.action_ev.as_ref().unwrap()[class][up][action].ci_95_half());
                let se = (half / 1.96).hypot((1.0 - blackjack) * a.ci_95_half() / 1.96);
                assert!((before - expected).abs() < 4.5 * se, "{class} {up} {action}: {before} {expected}");
                compared += 1;
            }
        }
    }
    assert!(compared >= 27);
}

/// Rounds that share cards or a bankroll share a fold, in every run that deals them.
/// The rounds of one shoe, or of one session, by their unit's number: the fold of
/// each unit, and the cards every round of it showed.
fn units(rows: &[HandRow]) -> BTreeMap<u32, (u8, Vec<Vec<u8>>)> {
    let mut units: BTreeMap<u32, (u8, Vec<Vec<u8>>)> = BTreeMap::new();
    let mut last = None;
    for h in rows {
        let (fold, rounds) = units.entry(h.session_in_chunk.unwrap_or(h.shoe_id)).or_insert((h.fold, vec![]));
        assert_eq!(*fold, h.fold, "a shoe or session lies in two folds");
        if last.replace(h.round_in_chunk) != Some(h.round_in_chunk) {
            rounds.push(h.dealer_cards.clone());
        }
        rounds.last_mut().unwrap().extend(&h.p_cards);
    }
    units
}

/// The opening of a shoe or session, long enough that two alike were dealt the
/// same cards.
fn openings(units: &BTreeMap<u32, (u8, Vec<Vec<u8>>)>) -> HashMap<Vec<Vec<u8>>, u8> {
    let long = units.values().filter(|(_, rounds)| rounds.len() >= 5);
    long.map(|(fold, rounds)| (rounds[..5].to_vec(), *fold)).collect()
}

/// No cards are in two folds of a run, nor in two runs with seeds of their own.
/// [FR-IO-020]
#[test]
fn folds_share_no_cards_within_a_run_or_across_seeds() {
    for extra in ["", BANKROLL] {
        let deal = |seed: u64| {
            let mut c = config(50_000, "decks = 1", extra, &["strategy = \"book_card\""]);
            c.seed = seed;
            let rows = collect(&c, collector(&c));
            let mut shoes: HashMap<u32, u8> = HashMap::new();
            for h in &rows.hand_rows {
                assert_eq!(*shoes.entry(h.shoe_id).or_insert(h.fold), h.fold, "a shoe lies in two folds");
            }
            units(&rows.hand_rows)
        };
        let (a, b) = (deal(11), deal(12));
        let (cards, others) = (openings(&a), openings(&b));
        // Alike openings would have collapsed into one entry.
        assert!(cards.len() > 300 && cards.len() == a.values().filter(|(_, rounds)| rounds.len() >= 5).count());
        assert!(cards.keys().all(|opening| !others.contains_key(opening)));

        let mut counts = [0u32; NUM_FOLDS as usize];
        for (fold, _) in a.values() {
            counts[*fold as usize] += 1;
        }
        let n = a.len() as f64;
        assert!(counts.iter().all(|&c| (c as f64 - n / 10.0).abs() < 4.5 * (n * 0.09).sqrt()), "{counts:?}");
    }
}

/// Why runs that are pooled need different seeds: with a bankroll, two runs with
/// one seed reach the same shoe in different sessions, so its rounds can be for
/// training in one and for validation in the other. [FR-IO-020]
#[test]
fn folds_do_not_hold_across_runs_with_one_seed() {
    let shoes = |seat: &str| {
        let c = config(50_000, "decks = 1", BANKROLL, &[seat]);
        let mut shoes: BTreeMap<u32, (u8, Vec<u8>)> = BTreeMap::new();
        for h in collect(&c, collector(&c)).hand_rows {
            // The first round's cards say which shoe it is, whoever plays.
            shoes.entry(h.shoe_id).or_insert((h.fold, vec![h.p_card1, h.dealer_up, h.p_card2, h.dealer_hole]));
        }
        shoes
    };
    let (a, b) = (shoes("strategy = \"book_card\""), shoes("strategy = \"random\"\nbettor = \"martingale\""));
    let same = a.iter().filter_map(|(id, (fold, cards))| Some((fold, cards, b.get(id)?)));
    let (mut dealt_alike, mut in_other_folds) = (0, 0);
    for (fold, cards, (other_fold, other_cards)) in same {
        dealt_alike += (cards == other_cards) as u32;
        in_other_folds += (cards == other_cards && fold != other_fold) as u32;
    }
    assert!(dealt_alike > 300 && in_other_folds > 100, "{in_other_folds} of {dealt_alike}");
}

#[test]
fn tables_with_a_seat_that_sees_hidden_cards_are_marked() {
    // [FR-IO-020] [FR-BET-011]
    for (other, sees) in [
        ("\"oracle_hole\"", true),
        ("\"noisy\"\nerror_rate = 0.1\nbase = \"oracle_hole\"", true),
        ("\"explore\"\nbase = \"oracle_hole\"", true),
        ("\"oracle_shoe\"", true),
        ("\"oracle_shoe\"\nobjective = \"shoe\"\nchoose_bets = true", true),
        ("\"perfect_counter\"", false),
    ] {
        let c = config(50, "", "", &["strategy = \"book_card\"", &format!("strategy = {other}")]);
        let rows = collect(&c, collector(&c));
        assert!(rows.decision_rows.iter().all(|d| d.table_sees_hidden == sees), "{other}");
        assert!(rows.hand_rows.iter().all(|h| h.table_sees_hidden == sees), "{other}");
    }

    // Its bets tell of the cards to come, which is why its rows need the mark.
    let c = config(400, "", "", &["strategy = \"oracle_shoe\"\nobjective = \"shoe\"\nchoose_bets = true"]);
    let rows = collect(&c, collector(&c));
    let won = |big: bool| {
        let nets = rows.hand_rows.iter().filter(|h| (h.initial_bet > 1.0) == big).map(|h| h.net / h.initial_bet);
        let (n, sum) = nets.fold((0.0, 0.0), |(n, s), x| (n + 1.0, s + x));
        assert!(n > 30.0);
        sum / n
    };
    assert!(won(true) > won(false) + 0.5);
}

/// Runs with nearby seeds can be combined, and one can validate another: no round
/// of one is in the other. [FR-RUN-003] [FR-IO-020]
#[test]
fn nearby_seeds_deal_different_rounds() {
    let mut seen = HashSet::new();
    for seed in 1..=5 {
        let mut c = config(2_000, "", "", &["strategy = \"random\""]);
        c.seed = seed;
        for chunk in 0..10 {
            let strategies = resolve_seats(&c).unwrap();
            let mut rows = collector(&c);
            let betting = Betting::from_config(&c).unwrap();
            run_chunk(&c.rules, &strategies, &betting, seed, chunk, 40, Some(&mut rows), 1, None, None);
            let dealt: Vec<_> = rows.hand_rows.iter().take(20).map(|h| (h.p_card1, h.p_card2, h.dealer_up)).collect();
            assert!(seen.insert(dealt), "seed {seed} repeats chunk {chunk}");
        }
    }
}

/// Hand rows nobody asked for are not built, and leaving them out changes no
/// decision row. [FR-IO-003]
#[test]
fn decisions_are_the_same_without_hands() {
    let rows = |hands: &str| {
        let output = format!("[output]\ndecisions = \"parquet\"\nhands = \"{hands}\"");
        let c = config(500, EARLY, &output, &[EXPLORE_ALL, "strategy = \"book_card\""]);
        let seen = std::sync::Arc::new(std::sync::Mutex::new((0, String::new())));
        let sink = seen.clone();
        let writer = move |_, hands: &[HandRow], decisions: &[DecisionRow], _: &[bj_sim::BetRow]| {
            *sink.lock().unwrap() = (hands.len(), format!("{decisions:?}"));
            Ok(())
        };
        run_experiment(&c, Some(&writer)).unwrap();
        let rows = seen.lock().unwrap().clone();
        rows
    };
    let (with, without) = (rows("parquet"), rows("none"));
    assert!(with.0 >= 1000 && without.0 == 0);
    assert!(with.1.len() > 1000 && with.1 == without.1);
}

/// Declined offers appear whether or not the dealer turned out to have blackjack,
/// so surrendering and declining are compared over the same rounds.
#[test]
fn declined_offers_make_surrender_comparable() {
    // [FR-IO-019]
    let c = config(60_000, EARLY, "", &["strategy = \"random\"\np_insurance = 0.0"]);
    let rows = collect(&c, collector(&c));
    let hands = hands_of(&rows.hand_rows);
    let share = |action: u8| {
        let offers = rows.decision_rows.iter().filter(|d| {
            d.decision_kind == DecisionKind::EarlySurrender && d.action == action && [1, 10].contains(&d.dealer_up)
        });
        let (mut n, mut blackjacks) = (0.0, 0.0);
        for d in offers {
            n += 1.0;
            let dealer_bj = hands[&(d.seat, d.round_in_chunk)][0].dealer_bj;
            blackjacks += dealer_bj as u32 as f64;
            if d.action == SURRENDER {
                assert_eq!(d.out_return, -0.5);
            } else if dealer_bj {
                assert_eq!((d.out_return, d.out_terminal), (-1.0, d.out_round_done));
            }
        }
        (blackjacks / n, (0.13 * 0.87 / n).sqrt())
    };
    let ((taken, a), (declined, b)) = (share(SURRENDER), share(EARLY_SURRENDER_DECLINED));
    assert!((taken - declined).abs() < 4.0 * a.hypot(b), "{taken} {declined}");
    assert!(declined > 0.1);
}
