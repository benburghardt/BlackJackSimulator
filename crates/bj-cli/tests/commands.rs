//! `bjsim validate` and `bjsim bench` as a user runs them.

use std::path::Path;
use std::process::{Command, Output};

fn bjsim(args: &[&str]) -> Output {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    Command::new(env!("CARGO_BIN_EXE_bjsim")).args(args).current_dir(root).output().unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

// [FR-RUN-015]
#[test]
fn validate_accepts_a_shipped_experiment() {
    let out = bjsim(&["validate", "experiments/example.toml"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains("valid"));
}

/// A seat that watched is told from one that played, wherever a run is reported.
/// [FR-BET-015] [FR-BET-016]
#[test]
fn run_and_replay_say_which_rounds_were_sat_out() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("sit_out");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let (path, out) = (folder.join("c.toml"), folder.join("run"));
    let (path, out) = (path.to_str().unwrap(), out.to_str().unwrap());
    let text = |sit_out| {
        format!(
            "[experiment]\nname = 's'\nrounds = 20000\nseed = 1\n[betting]\nsit_out = {sit_out}\n\
             [[seats]]\nstrategy = 'basic_computed'\nbettor = 'kelly'\n[[seats]]\nstrategy = 'basic_computed'\n\
             [bankroll]\n[output]\nevents_jsonl_rounds = 1\n"
        )
    };
    std::fs::write(path, text(false)).unwrap();
    let off = folder.join("off");
    assert!(!stderr(&bjsim(&["run", path, "--out", off.to_str().unwrap()])).contains("sat out"));

    std::fs::write(path, text(true)).unwrap();
    let report = stderr(&bjsim(&["run", path, "--out", out]));
    assert!(report.contains("at the table for 20000 rounds: played "), "{report}");
    assert!(report.contains("per round at the table") && report.contains("per round played: mean_net="), "{report}");
    let first = bjsim(&["replay", "--run", out, "--chunk", "0", "--round", "0"]);
    let first = String::from_utf8_lossy(&first.stdout).into_owned();
    // The count is 0 in the first round, so the counter waits.
    assert_eq!(first.matches("\"sat_out\": true").count(), 1, "{first}");
}

// [FR-RUN-015]
#[test]
fn validate_fails_with_the_message_of_run() {
    let bad = Path::new(env!("CARGO_TARGET_TMPDIR")).join("bad.toml");
    for (seat, why) in [
        ("strategy = \"nobody\"", "unknown strategy"),
        ("strategy = \"book_card\"\nbettor = \"nobody\"", "bettor: unknown type"),
    ] {
        let text = format!("[experiment]\nname = \"bad\"\nrounds = 10\nseed = 1\n[[seats]]\n{seat}\n");
        std::fs::write(&bad, text).unwrap();
        let path = bad.to_str().unwrap();
        let (validate, run) = (bjsim(&["validate", path]), bjsim(&["run", path]));
        assert!(!validate.status.success() && !run.status.success());
        assert!(stderr(&validate).contains(why), "{}", stderr(&validate));
        assert_eq!(stderr(&validate), stderr(&run));
    }
}

// [FR-RUN-015] [FR-RUN-001] [FR-RUN-002] [FR-RUN-009]
#[test]
fn validate_rejects_keys_that_nothing_reads() {
    let check = |name: &str, rest: &str| {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        std::fs::write(&path, format!("[experiment]\nname = 'k'\nrounds = 10\nseed = 1\n{rest}")).unwrap();
        let out = bjsim(&["validate", path.to_str().unwrap()]);
        assert!(!out.status.success(), "{rest}");
        stderr(&out)
    };
    let error = check("option.toml", "[[seats]]\nstrategy = 'oracle_shoe'\nobjectve = 'shoe'\n");
    assert!(error.contains("objectve") && error.contains("objective"), "{error}");
    let error = check("rule.toml", "[rules]\ndeck = 2\n[[seats]]\nstrategy = 'book_card'\n");
    assert!(error.contains("`deck`"), "{error}");
    let sweep = "[[seats]]\nstrategy = 'book_card'\n[sweep]\n'seats[0].params.error_rate' = [0.1, 0.2]\n";
    let error = check("sweep.toml", sweep);
    assert!(error.contains("sweep point 0") && error.contains("error_rate"), "{error}");
}

/// Whether an oracle's bets can be planned is checked for every sweep point.
/// [FR-RUN-015] [FR-RUN-009] [FR-BET-011]
#[test]
fn validate_checks_an_oracles_bets_at_every_sweep_point() {
    let validate = |name: &str, seat: &str, sweep: &str| {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let text = format!(
            "[experiment]\nname = 'o'\nrounds = 500\nseed = 1\nchunk_rounds = 500\n[bankroll]\n\
             [[seats]]\nstrategy = 'oracle_shoe'\nobjective = 'shoe'\n{seat}\n[sweep]\n{sweep}\n"
        );
        std::fs::write(&path, text).unwrap();
        let out = bjsim(&["validate", path.to_str().unwrap()]);
        (out.status.success(), stderr(&out))
    };
    let sweep = "'seats[0].params.choose_bets' = [false, true]\n'betting.max_bet' = [4, 12]\n'bankroll.units' = [5, 200]";
    let (valid, error) = validate("oracle.toml", "", sweep);
    assert!(valid, "{error}");
    for (name, seat, sweep, why) in [
        ("oracle_kelly.toml", "", "'seats[0].params.bettor' = ['flat', 'kelly']", "every later bet"),
        ("oracle_both.toml", "bettor = 'flat'", "'seats[0].params.choose_bets' = [false, true]", "only one"),
    ] {
        let (valid, error) = validate(name, seat, sweep);
        assert!(!valid && error.contains(why) && error.contains("point 1"), "{error}");
    }
}

// [FR-RUN-016]
#[test]
fn bench_prints_rounds_per_second() {
    let out = bjsim(&["bench", "--strategy", "dealer_mimic"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(text.starts_with("dealer_mimic: ") && text.contains(" rounds/sec"), "{text}");
}

// [FR-STRAT-029]
#[test]
fn a_trained_model_is_validated_timed_and_described() {
    const MODEL: &str = "strategies/trained_6d_s17.json";
    let out = bjsim(&["validate", "experiments/trained_player.toml"]);
    assert!(out.status.success(), "{}", stderr(&out));

    let text = String::from_utf8_lossy(&bjsim(&["bench", "--strategy", MODEL]).stdout).into_owned();
    assert!(text.contains(" rounds/sec") && text.contains("the model's own rules"), "{text}");

    let out = bjsim(&["strategy", "show", MODEL]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    for part in ["trained_6d_s17", "no chart", "sha256: ", "decks = 6", "surrender = \"late\"", "held_out"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    let out = bjsim(&["strategy", "diff", "book_card", MODEL]);
    assert!(!out.status.success() && stderr(&out).contains("no chart"), "{}", stderr(&out));
    let missing = bjsim(&["strategy", "show", "missing.json"]);
    assert!(stderr(&missing).contains("missing.json"), "{}", stderr(&missing));
}

/// The dollar value adds dollars to what is shown and changes nothing else.
/// [FR-BET-009] [FR-BET-010]
#[test]
fn run_reports_betting_results_and_dollars() {
    let run = |name: &str, betting: &str| {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let text = format!(
            "[experiment]\nname = \"m\"\nrounds = 5000\nseed = 1\nchunk_rounds = 1000\n{betting}\n\
             [bankroll]\nunits = 30\nsession_rounds = 100\n[[seats]]\nstrategy = \"book_card\"\n"
        );
        std::fs::write(&path, text).unwrap();
        let out = bjsim(&["run", path.to_str().unwrap()]);
        assert!(out.status.success(), "{}", stderr(&out));
        let manifest = bj_sim::Manifest::from_json(&String::from_utf8_lossy(&out.stdout)).unwrap();
        (stderr(&out), manifest)
    };
    let (units, plain) = run("units.toml", "");
    let (dollars, priced) = run("dollars.toml", "[betting]\ndollars_per_unit = 25");
    for text in [&units, &dollars] {
        assert!(text.contains("per initial bet (mean 1.000") && text.contains("50 sessions of"), "{text}");
        assert!(text.contains("risk of ruin: ") && text.contains("mean drawdown: "), "{text}");
    }
    assert!(!units.contains('$'), "{units}");
    let drawdown = plain.seats[0].sessions.as_ref().unwrap().mean_drawdown.value;
    assert!(dollars.contains(&format!("mean drawdown: {drawdown:.2} (${:.2})", 25.0 * drawdown)), "{dollars}");
    assert_eq!(priced.experiment.dollars_per_unit, Some(25.0));
    let seats = |m: &bj_sim::Manifest| serde_json::to_string(&m.seats).unwrap();
    assert_eq!(seats(&plain), seats(&priced));

    let bad = Path::new(env!("CARGO_TARGET_TMPDIR")).join("free.toml");
    std::fs::write(&bad, "[experiment]\nname = \"m\"\nrounds = 10\nseed = 1\n[betting]\ndollars_per_unit = 0\n[[seats]]\nstrategy = \"book_card\"\n").unwrap();
    assert!(stderr(&bjsim(&["validate", bad.to_str().unwrap()])).contains("dollars_per_unit"));
}

/// With the same win every round there is no deviation, so N0 and SCORE have no
/// value. [FR-BET-009] [FR-RUN-007] [FR-VIZ-007]
#[test]
fn a_run_that_wins_the_same_every_round_can_be_opened_again() {
    let text = |seed: u64| {
        format!(
            "[experiment]\nname = 'same'\nrounds = 2\nseed = {seed}\nchunk_rounds = 1\n\
             [bankroll]\nunits = 20\nsession_rounds = 1\n[[seats]]\nstrategy = 'book_card'\n\
             [output]\nhands = 'csv'\n"
        )
    };
    let seed = (0..200)
        .find(|&seed| {
            let config = bj_sim::ExperimentConfig::from_toml(&text(seed)).unwrap();
            let net = &bj_sim::run_experiment(&config, None).unwrap().seat_accumulators[0].net;
            net.mean > 0.0 && net.variance() == 0.0
        })
        .unwrap();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("same");
    let config = Path::new(env!("CARGO_TARGET_TMPDIR")).join("same.toml");
    std::fs::write(&config, text(seed)).unwrap();
    let out = bjsim(&["run", config.to_str().unwrap(), "--out", dir.to_str().unwrap()]);
    assert!(out.status.success() && !stderr(&out).contains("SCORE"), "{}", stderr(&out));

    let out = bjsim(&["replay", "--run", dir.to_str().unwrap(), "--chunk", "1", "--round", "0"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let manifest = std::fs::read_to_string(dir.join("manifest.json")).unwrap();
    bj_sim::Player::open("manifest.json", &manifest).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A used directory is refused, a fresh one is not, and replay still reads it.
/// [FR-IO-024] [FR-IO-005]
#[test]
fn run_refuses_a_directory_with_a_run_in_it() {
    let tmp = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("used-{}", std::process::id()));
    let dir = tmp.to_str().unwrap();
    let run = || bjsim(&["run", "experiments/example.toml", "--rounds", "100", "--out", dir]);
    let first = run();
    assert!(first.status.success(), "{}", stderr(&first));
    let second = run();
    assert!(!second.status.success() && stderr(&second).contains(dir), "{}", stderr(&second));
    let replay = bjsim(&["replay", "--run", dir, "--chunk", "0", "--round", "5"]);
    assert!(replay.status.success(), "{}", stderr(&replay));
    std::fs::remove_dir_all(tmp).unwrap();
}

/// Messages say what to do next. [FR-RUN-002] [FR-RUN-015]
#[test]
fn a_wrong_strategy_is_named_with_what_would_work() {
    let error = |seat: &str| {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("wrong_strategy.toml");
        let text = format!("[experiment]\nname = 'w'\nrounds = 10\nseed = 1\n[[seats]]\n{seat}\n");
        std::fs::write(&path, text).unwrap();
        stderr(&bjsim(&["validate", path.to_str().unwrap()]))
    };
    let missing = "charts/none.toml";
    for seat in [format!("strategy = '{missing}'"), format!("strategy = 'noisy'\nbase = '{missing}'")] {
        assert!(error(&seat).contains(missing), "{}", error(&seat));
    }
    for seat in ["strategy = 'nobody'", "strategy = 'explore'\nbase = 'nobody'"] {
        let error = error(seat);
        assert!(error.contains("\"nobody\"") && error.contains(".toml"), "{error}");
        for (name, _) in bj_sim::resolve::STRATEGIES {
            assert!(error.contains(&format!("\"{name}\"")), "{name}: {error}");
        }
    }
}

/// [FR-STRAT-009]
#[test]
fn strategy_show_explains_what_it_cannot_print() {
    for (name, _) in bj_sim::resolve::STRATEGIES {
        let out = bjsim(&["strategy", "show", name]);
        let error = stderr(&out);
        match *name {
            "book_card" => assert!(out.status.success(), "{error}"),
            "basic_computed" => assert!(error.contains("strategy compute") && !error.contains("requires"), "{error}"),
            _ => assert!(error.contains("no chart") && !error.contains("unknown"), "{error}"),
        }
        assert_eq!(out.status.success(), *name == "book_card");
    }
    assert!(stderr(&bjsim(&["strategy", "show", "nobody"])).contains("unknown strategy"));
    let diff = stderr(&bjsim(&["strategy", "diff", "book_card", "basic_computed"]));
    assert!(diff.contains("requires --rules"), "{diff}");
}

/// [FR-IO-005] [FR-RUN-011]
#[test]
fn replaying_a_sweeps_top_folder_points_to_its_points() {
    let tmp = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("sweep-{}", std::process::id()));
    let config = Path::new(env!("CARGO_TARGET_TMPDIR")).join("sweep_replay.toml");
    let text = "[experiment]\nname = 's'\nrounds = 10\nseed = 1\n[[seats]]\nstrategy = 'book_card'\n\
                [output]\nhands = 'csv'\n[sweep]\n'rules.decks' = [1, 2]\n";
    std::fs::write(&config, text).unwrap();
    let run = bjsim(&["run", config.to_str().unwrap(), "--out", tmp.to_str().unwrap()]);
    assert!(run.status.success(), "{}", stderr(&run));
    let replay = |dir: &Path| bjsim(&["replay", "--run", dir.to_str().unwrap(), "--chunk", "0", "--round", "0"]);
    let top = replay(&tmp);
    assert!(!top.status.success() && stderr(&top).contains("point-000"), "{}", stderr(&top));
    assert!(replay(&tmp.join("point-001")).status.success());
    std::fs::remove_dir_all(tmp).unwrap();
}

/// Rules files may leave keys out, as an experiment may. [FR-STRAT-013] [FR-STRAT-014]
#[test]
fn rules_files_are_filled_in_as_an_experiment_is() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let compute = |name: &str, text: &str| {
        let (rules, chart) = (dir.join(format!("{name}.toml")), dir.join(format!("{name}_chart.toml")));
        std::fs::write(&rules, text).unwrap();
        let _ = std::fs::remove_file(&chart);
        let args = ["strategy", "compute", "--rules", rules.to_str().unwrap(), "-o", chart.to_str().unwrap()];
        let out = bjsim(&args);
        let diff = bjsim(&["strategy", "diff", "book_card", "basic_computed", "--rules", rules.to_str().unwrap()]);
        assert_eq!(out.status.success(), diff.status.success(), "{text}");
        std::fs::read_to_string(&chart).map_err(|_| stderr(&out))
    };
    let experiment = "[experiment]\nname = 'r'\nrounds = 10\nseed = 1\n[[seats]]\nstrategy = 'book_card'\n";
    let rules = "decks = 2\nsurrender = 'late'\n";
    let expected = compute("rules_experiment", &format!("{experiment}[rules]\n{rules}")).unwrap();
    assert_eq!(compute("rules_bare", rules).unwrap(), expected);
    assert_eq!(compute("rules_table", &format!("[rules]\n{rules}")).unwrap(), expected);
    assert_ne!(compute("rules_other", "decks = 2\n").unwrap(), expected);

    for (name, text, wrong) in [
        ("rules_typo_bare", "deck = 2\n", "`deck`"),
        ("rules_typo_table", "[rules]\ndeck = 2\n", "`deck`"),
        ("rules_typo_section", "[rule]\ndecks = 2\n", "`rule`"),
        ("rules_beside_table", "surender = 'late'\n[rules]\ndecks = 2\n", "`surender`"),
        ("rules_invalid", "decks = 9\n", "decks must be"),
    ] {
        let error = compute(name, text).unwrap_err();
        assert!(error.contains(wrong), "{error}");
    }

    // A sweep that leaves the rules alone has one set of them.
    let sweep = |key: &str| format!("{experiment}[rules]\n{rules}[sweep]\n{key}\n");
    assert_eq!(compute("rules_swept_bet", &sweep("'betting.max_bet' = [100, 200]")).unwrap(), expected);
    let error = compute("rules_swept", &sweep("'rules.decks' = [2, 6]")).unwrap_err();
    assert!(error.contains("rules.decks") && error.contains("[rules]"), "{error}");
    assert!(!error.contains("expand_sweep"), "{error}");
}

/// [FR-STRAT-013]
#[test]
fn strategy_compute_names_its_output_option() {
    let help = bjsim(&["strategy", "compute", "--help"]);
    let help = String::from_utf8_lossy(&help.stdout).into_owned();
    assert!(help.contains("-o, --output <FILE>"), "{help}");
    assert!(!help.contains("--o "), "{help}");
    let chart = Path::new(env!("CARGO_TARGET_TMPDIR")).join("output_option.toml");
    for option in ["-o", "--output", "--o"] {
        let _ = std::fs::remove_file(&chart);
        let out = bjsim(&["strategy", "compute", "--rules", "experiments/example.toml", option, chart.to_str().unwrap()]);
        assert!(out.status.success() && chart.exists(), "{option}: {}", stderr(&out));
    }
}

/// [FR-RUN-008]
#[test]
fn run_says_when_an_output_folder_gets_nothing() {
    let tmp = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let (config, dir) = (tmp.join("no_output.toml"), tmp.join(format!("no-output-{}", std::process::id())));
    let text = "[experiment]\nname = 'n'\nrounds = 10\nseed = 1\n[[seats]]\nstrategy = 'book_card'\n";
    let run = |text: &str, args: &[&str]| {
        std::fs::write(&config, text).unwrap();
        let out = bjsim(&[&["run", config.to_str().unwrap()], args].concat());
        assert!(out.status.success(), "{}", stderr(&out));
        stderr(&out).contains("nothing was written")
    };
    let out = ["--out", dir.to_str().unwrap()];
    assert!(run(text, &out) && !dir.exists());
    assert!(!run(text, &[]));
    assert!(!run(&format!("{text}[output]\nhands = 'csv'\n"), &out));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Not in a terminal, so standard error holds no progress, whatever the option
/// says, and standard output is the manifest alone. [FR-RUN-020]
#[test]
fn a_piped_run_shows_no_progress() {
    let config = Path::new(env!("CARGO_TARGET_TMPDIR")).join("quiet.toml");
    // Long enough to be shown.
    std::fs::write(
        &config,
        "[experiment]\nname = 'q'\nrounds = 1_000\nseed = 1\nchunk_rounds = 100\nthreads = 1\n\
         [[seats]]\nstrategy = 'perfect_counter'\n",
    )
    .unwrap();
    for option in [&[][..], &["--no-progress"]] {
        let out = bjsim(&[&["run", config.to_str().unwrap()], option].concat());
        assert!(out.status.success(), "{}", stderr(&out));
        assert!(!stderr(&out).contains('\r') && !stderr(&out).contains("rounds/s,"), "{}", stderr(&out));
        bj_sim::Manifest::from_json(&String::from_utf8_lossy(&out.stdout)).unwrap();
    }
}

/// [FR-IO-026] [FR-IO-005]
#[test]
fn replay_warns_about_missing_tables_and_names_an_unfinished_run() {
    let tmp = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let (config, dir) = (tmp.join("tables.toml"), tmp.join("tables"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::write(
        &config,
        "[experiment]\nname = 't'\nrounds = 200\nseed = 1\nchunk_rounds = 100\n\
         [[seats]]\nstrategy = 'book_card'\n[output]\nhands = 'csv'\n",
    )
    .unwrap();
    let dir = dir.to_str().unwrap();
    assert!(bjsim(&["run", config.to_str().unwrap(), "--out", dir]).status.success());
    let replay = || bjsim(&["replay", "--run", dir, "--chunk", "1", "--round", "3"]);
    let whole = replay();
    assert!(whole.status.success() && whole.stderr.is_empty(), "{}", stderr(&whole));

    std::fs::remove_file(Path::new(dir).join("hands_csv/part-000000.csv")).unwrap();
    let missing = replay();
    assert!(missing.status.success(), "a replay does not need the tables");
    assert!(stderr(&missing).starts_with("warning: ") && stderr(&missing).contains("wrote 2"), "{}", stderr(&missing));
    assert_eq!(missing.stdout, whole.stdout);

    std::fs::remove_file(Path::new(dir).join("manifest.json")).unwrap();
    assert!(stderr(&replay()).contains("the run did not finish"));
}
