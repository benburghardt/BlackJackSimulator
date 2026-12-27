//! A key that nothing reads is an error, so a typo cannot quietly run a
//! different experiment from the one written down.

use bj_sim::resolve::{resolve_seats, STRATEGIES};
use bj_sim::sweep::{expand_sweep, RunOverrides};
use bj_sim::{ExperimentConfig, Manifest};

const EXPERIMENT: &str = "[experiment]\nname = 'keys'\nrounds = 10\nseed = 1\n";

/// Parse and resolve an experiment: what `run` and `validate` do first.
fn load(text: &str) -> Result<(), String> {
    let config = ExperimentConfig::from_toml(text).map_err(|e| e.to_string())?;
    resolve_seats(&config).map(|_| ()).map_err(|e| e.to_string())
}

fn load_seat(seat: &str) -> Result<(), String> {
    load(&format!("{EXPERIMENT}[[seats]]\n{seat}\n"))
}

#[track_caller]
fn assert_error(result: Result<(), String>, wanted: &[&str]) {
    let error = result.expect_err("loaded");
    for part in wanted {
        assert!(error.contains(part), "no {part:?} in: {error}");
    }
}

// [FR-RUN-002]
#[test]
fn unknown_seat_option_is_rejected_by_name() {
    for (seat, wanted) in [
        ("strategy = 'oracle_shoe'\nobjectve = 'shoe'", &["objectve", "oracle_shoe", "objective, round_cost"][..]),
        ("strategy = 'oracle_shoe'\nparams = { objectve = 'shoe' }", &["objectve", "objective, round_cost"]),
        ("strategy = 'perfect_counter'\nobjective = 'shoe'", &["objective", "perfect_counter"]),
        ("strategy = 'book_card'\nerror_rate = 0.1", &["error_rate", "book_card"]),
        ("strategy = 'basic_computed'\nparams = { strategy = 'random' }", &["'strategy'"]),
        ("strategy = 'explore'\nbase = 'random'\nbase_params = { p_insurence = 0.2 }", &["p_insurence", "random"]),
    ] {
        assert_error(load_seat(seat), wanted);
    }
}

// [FR-RUN-002] [FR-STRAT-021]
#[test]
fn misplaced_seat_option_says_where_it_belongs() {
    assert_error(
        load_seat("strategy = 'noisy'\nbase = 'oracle_shoe'\nobjective = 'round'"),
        &["objective", "belongs in 'base_params'"],
    );
    assert_error(
        load_seat("strategy = 'noisy'\nbase = 'book_card'\nbase_params = { error_rate = 0.1 }"),
        &["error_rate", "beside 'base'"],
    );
    assert_error(
        load_seat("strategy = 'noisy'\nbase = 'random'\nbase_params = { insurance = 'never' }"),
        &["insurance", "belongs on the seat"],
    );
    assert_error(
        load_seat("strategy = 'noisy'\nbase = 'random'\nbase_params = { bettor = 'spread' }"),
        &["bettor", "belongs on the seat"],
    );
}

// [FR-RUN-001]
#[test]
fn seat_params_must_be_a_table() {
    assert_error(load_seat("strategy = 'book_card'\nparams = 3"), &["params", "table"]);
}

// [FR-RUN-002]
#[test]
fn every_strategy_accepts_its_own_options() {
    let given = |option: &str| match option {
        "hit_soft_17" | "choose_bets" => "true",
        "p_insurance" | "error_rate" => "0.1",
        "round_cost" => "1.5",
        "objective" => "'shoe'",
        "mode" => "'exact'",
        "scope" => "'all'",
        "base" => "'random'",
        "base_params" => "{ p_insurance = 0.2 }",
        other => panic!("give {other} a value here"),
    };
    for (strategy, options) in STRATEGIES {
        let options: String = options.iter().map(|o| format!("{o} = {}\n", given(o))).collect();
        load_seat(&format!("strategy = '{strategy}'\n{options}")).unwrap();
    }
    load_seat("strategy = 'illustrious_18'\ninsurance = 'never'\nbettor = 'spread'").unwrap();
}

// [FR-RUN-009]
#[test]
fn sweep_over_an_unknown_seat_option_fails() {
    for form in ["base = 'book_card'", "params = { base = 'book_card' }"] {
        let load = |key: &str, values: &str| {
            let text = format!(
                "{EXPERIMENT}[[seats]]\nstrategy = 'noisy'\n{form}\n[sweep]\n\"seats[0].params.{key}\" = {values}\n"
            );
            let sweep = expand_sweep(&text, &RunOverrides::default()).map_err(|e| e.to_string())?;
            sweep.points.iter().try_for_each(|p| resolve_seats(&p.config).map(|_| ())).map_err(|e| e.to_string())
        };
        load("error_rate", "[0.1, 0.2]").unwrap();
        assert_error(load("eror_rate", "[0.1, 0.2]"), &["eror_rate"]);
        // Written flat beside `strategy`, these would replace what the seat is.
        assert_error(load("strategy", "['random']"), &["strategy"]);
        assert_error(load("params", "[{ error_rate = 0.1 }]"), &["params"]);
    }
}

// [FR-RUN-001]
#[test]
fn unknown_section_or_key_is_rejected_by_name() {
    let seats = "[[seats]]\nstrategy = 'book_card'\n";
    load(&format!("{EXPERIMENT}{seats}[output]\nexcel_summary = false\n")).unwrap();
    for (text, key) in [
        (format!("{EXPERIMENT}{seats}[outputs]\nhands = 'csv'\n"), "outputs"),
        (format!("{EXPERIMENT}{seats}[output]\nhand = 'csv'\n"), "hand"),
        (format!("{EXPERIMENT}chunks = 10\n{seats}"), "chunks"),
        (format!("{EXPERIMENT}{seats}[rules]\ndeck = 2\n"), "deck"),
        (format!("{EXPERIMENT}{seats}[betting]\nmax_bets = 5\n"), "max_bets"),
        (format!("{EXPERIMENT}{seats}[bankroll]\nunit = 200\n"), "unit"),
        (format!("{EXPERIMENT}{seats}[rules]\nseats = 3\n"), "seats"),
    ] {
        assert_error(load(&text), &[&format!("`{key}`")]);
    }
    load(&format!("{EXPERIMENT}{seats}[rules]\nseats = 1\n")).unwrap();
}

// [FR-ENGINE-007]
#[test]
fn penetration_must_be_a_number() {
    let text = format!("{EXPERIMENT}[[seats]]\nstrategy = 'book_card'\n[rules]\npenetration = nan\n");
    assert_error(load(&text), &["penetration"]);
}

/// The config text a run stores loads again, sweeps and overrides included.
/// [FR-IO-005]
#[test]
fn stored_config_loads_again() {
    let text = format!(
        "{EXPERIMENT}[rules]\nseats = 2\n[[seats]]\nstrategy = 'explore'\n\
         params = {{ base = 'noisy', base_params = {{ base = 'random', error_rate = 0.1 }} }}\n\
         [[seats]]\nstrategy = 'dealer_mimic'\ninsurance = {{ p = 0.5 }}\n\
         [sweep]\n\"rules.decks\" = [1, 6]\n\"seats[1].params.hit_soft_17\" = [true]\n"
    );
    let overrides = RunOverrides {
        rounds: Some(20),
        seed: Some(3),
        threads: Some(1),
        out_dir: Some("out".into()),
        events_jsonl_rounds: Some(2),
    };
    for point in expand_sweep(&text, &overrides).unwrap().points {
        let result = bj_sim::run_experiment(&point.config, None).unwrap();
        let now = chrono::Utc::now();
        let manifest = Manifest::build(&point.config, &result, now, now, 1, point.config_toml.clone());
        let config = Manifest::from_json(&manifest.to_json()).unwrap().config().unwrap();
        assert_eq!(config.config_id, point.config_id);
        assert_eq!(resolve_seats(&config).unwrap().len(), 2);
    }
}
