//! What each `[[seats]]` option of SPEC §6.5 changes at the table.

use bj_sim::chunk::run_chunk;
use bj_sim::excel_aggregator::{dealer_up_col, start_class_index};
use bj_sim::resolve::resolve_seats;
use bj_sim::{
    run_experiment, DecisionRow, ExperimentConfig, ReferenceCharts, RoundCollector, SimError,
};

const HIT: u8 = 0;
const STAND: u8 = 1;

fn config(rules: &str, seat: &str) -> ExperimentConfig {
    let text = format!(
        "[experiment]\nname = \"options\"\nrounds = 1\nseed = 5\n[rules]\n{rules}\n[[seats]]\n{seat}\n"
    );
    ExperimentConfig::from_toml(&text).unwrap()
}

/// Every decision one seat makes in `rounds` rounds.
fn decisions(rounds: u64, rules: &str, seat: &str) -> Vec<DecisionRow> {
    let config = config(rules, seat);
    let strategies = resolve_seats(&config).unwrap();
    let refs = ReferenceCharts::for_rules(&config.rules);
    let mut collector = RoundCollector::new(0, refs, config.rules.shoe_size());
    run_chunk(&config.rules, &strategies, config.seed, 0, rounds, Some(&mut collector), 1, None, None);
    collector.decision_rows
}

fn load_error(seat: &str) -> String {
    match resolve_seats(&config("", seat)) {
        Err(e @ SimError::Strategy(_)) => e.to_string(),
        Err(e) => panic!("{seat}: unexpected kind of error: {e}"),
        Ok(_) => panic!("{seat}: loaded"),
    }
}

/// Of the insurance offers (`yes` = 6) or even-money offers (`yes` = 8), the share taken.
fn share_taken(rows: &[DecisionRow], yes: u8) -> f64 {
    let offers: Vec<_> = rows.iter().filter(|r| r.action == yes || r.action == yes - 1).collect();
    assert!(offers.len() > 50, "only {} offers", offers.len());
    offers.iter().filter(|r| r.action == yes).count() as f64 / offers.len() as f64
}

const EVEN_MONEY: &str = "even_money_offered = true";

/// `hit` / total over the plays that match `which`.
fn share_hit(rows: &[DecisionRow], which: impl Fn(&DecisionRow) -> bool) -> f64 {
    let plays: Vec<_> = rows.iter().filter(|r| r.allowed_mask != 0 && which(r)).collect();
    assert!(plays.len() > 50, "only {} plays", plays.len());
    plays.iter().filter(|r| r.action == HIT).count() as f64 / plays.len() as f64
}

fn soft_17(r: &DecisionRow) -> bool {
    r.p_soft && r.p_total == 17
}

#[test]
fn probabilities_outside_zero_to_one_are_rejected() {
    // [FR-STRAT-007] [FR-STRAT-019]
    assert!(load_error("strategy = \"random\"\np_insurance = 1.5").contains("p_insurance"));
    let e = load_error("strategy = \"noisy\"\nbase = \"book_card\"\nerror_rate = -0.1");
    assert!(e.contains("error_rate"), "{e}");
}

// [FR-STRAT-018]
#[test]
fn explore_first_decision_leaves_split_hands_to_the_base() {
    for scope in ["", "\nscope = \"first_decision\""] {
        let rows = decisions(20_000, "", &format!("strategy = \"explore\"\nbase = \"book_card\"{scope}"));
        let (mut on_split, mut off_book) = (0, 0);
        for r in rows.iter().filter(|r| r.allowed_mask != 0) {
            if r.is_split_hand {
                on_split += 1;
            }
            if r.is_split_hand || r.p_num_cards > 2 {
                assert_eq!(r.action, r.book_action, "{r:?}");
            } else {
                off_book += (r.action != r.book_action) as u32;
            }
        }
        assert!(on_split > 300 && off_book > 5_000, "{on_split} {off_book}");
    }
}

// [FR-STRAT-018]
#[test]
fn explore_all_randomizes_every_play_but_not_insurance() {
    let rows = decisions(20_000, "", "strategy = \"explore\"\nbase = \"book_card\"\nscope = \"all\"");
    // Each kind of play book_card would always answer one way.
    let hard = |r: &DecisionRow, lo, hi| !r.p_soft && r.p_total >= lo && r.p_total <= hi;
    let later = share_hit(&rows, |r| r.p_num_cards > 2 && hard(r, 17, 20));
    let on_split = share_hit(&rows, |r| r.is_split_hand && r.p_num_cards > 2 && hard(r, 17, 20));
    assert!((0.45..0.55).contains(&later), "{later}");
    assert!((0.3..0.7).contains(&on_split), "{on_split}");
    assert!(rows.iter().any(|r| r.is_split_hand && r.p_num_cards == 2 && r.action != r.book_action));
    assert_eq!(share_taken(&rows, 6), 0.0);
}

// [FR-STRAT-018]
#[test]
fn explore_rejects_an_unknown_scope() {
    let e = load_error("strategy = \"explore\"\nbase = \"book_card\"\nscope = \"first\"");
    assert!(e.contains("first_decision") && e.contains("all"), "{e}");
}

// [FR-STRAT-019]
#[test]
fn random_takes_insurance_half_the_time_by_default() {
    let rows = decisions(20_000, EVEN_MONEY, "strategy = \"random\"");
    for yes in [6, 8] {
        let share = share_taken(&rows, yes);
        assert!((0.4..0.6).contains(&share), "{share}");
    }
    let rows = decisions(20_000, EVEN_MONEY, "strategy = \"random\"\np_insurance = 0.0");
    assert_eq!((share_taken(&rows, 6), share_taken(&rows, 8)), (0.0, 0.0));
}

// [FR-STRAT-020]
#[test]
fn dealer_mimic_follows_the_table_on_soft_17() {
    for (table, param, hits) in [
        (true, "", 1.0),
        (false, "", 0.0),
        (true, "\nhit_soft_17 = false", 0.0),
        (false, "\nhit_soft_17 = true", 1.0),
    ] {
        let rules = format!("dealer_hits_soft_17 = {table}");
        let rows = decisions(10_000, &rules, &format!("strategy = \"dealer_mimic\"{param}"));
        assert_eq!(share_hit(&rows, soft_17), hits, "{rules} {param}");
        assert!(rows.iter().filter(|r| r.allowed_mask != 0).all(|r| [HIT, STAND].contains(&r.action)));
    }
}

// [FR-STRAT-021]
#[test]
fn noisy_and_explore_configure_their_base() {
    for wrapper in ["strategy = \"noisy\"\nerror_rate = 0.0", "strategy = \"explore\""] {
        let later = |r: &DecisionRow| soft_17(r) && r.p_num_cards > 2;
        for hit in [true, false] {
            let seat = format!("{wrapper}\nbase = \"dealer_mimic\"\nbase_params = {{ hit_soft_17 = {hit} }}");
            let rows = decisions(30_000, &format!("dealer_hits_soft_17 = {}", !hit), &seat);
            assert_eq!(share_hit(&rows, later), hit as u8 as f64, "{seat}");
        }
        let seat = format!("{wrapper}\nbase = \"random\"\nbase_params = {{ p_insurance = 1.0 }}");
        assert_eq!(share_taken(&decisions(6_000, "", &seat), 6), 1.0, "{seat}");
    }
    // Bases nest, and the `params` table form reaches the base as well.
    let seat = "strategy = \"noisy\"\nparams = { error_rate = 0.0, base = \"explore\", base_params = \
                { base = \"random\", base_params = { p_insurance = 1.0 } } }";
    assert_eq!(share_taken(&decisions(6_000, "", seat), 6), 1.0);
}

// [FR-STRAT-021]
#[test]
fn bad_base_params_are_rejected() {
    let e = load_error("strategy = \"explore\"\nbase = \"random\"\nbase_params = 3");
    assert!(e.contains("base_params"), "{e}");
    let e = load_error("strategy = \"explore\"\nbase = \"random\"\nbase_params = { p_insurance = \"no\" }");
    assert!(e.contains("p_insurance"), "{e}");
}

// [FR-STRAT-018] Basic strategy splits 8-8 against a 6, so exploring must rank it
// first. It ranked below standing while split hands were randomized too.
#[test]
#[ignore = "statistical: 40M rounds, run with --release"]
fn explore_ranks_splitting_eights_against_a_six_first() {
    let text = "[experiment]\nname = \"eights\"\nrounds = 40_000_000\nseed = 18\nchunk_rounds = 100_000\n\
                [[seats]]\nstrategy = \"explore\"\nbase = \"basic_computed\"\n[output]\nexcel_summary = true\n";
    let result = run_experiment(&ExperimentConfig::from_toml(text).unwrap(), None).unwrap();
    let excel = &result.excel_accumulators.unwrap()[0];
    let cell = &excel.action_ev.as_ref().unwrap()[start_class_index("P8").unwrap()][dealer_up_col(6)];
    let split = &cell[3];
    for (action, other) in cell[..3].iter().enumerate() {
        let margin = split.mean - other.mean;
        let error = split.ci_95_half().hypot(other.ci_95_half()) / 1.96;
        eprintln!("action {action}: {:.4}, split {:.4}, difference {:.1} errors", other.mean, split.mean, margin / error);
        assert!(margin > 5.0 * error);
    }
}
