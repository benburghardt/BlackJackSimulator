//! The configuration a manifest holds leaves nothing to defaults, and replays the
//! run whatever the defaults are now. [FR-IO-025]

use std::path::{Path, PathBuf};

use bj_sim::chunk::run_chunk;
use bj_sim::resolve::{resolve_seats, BETTORS, STRATEGIES};
use bj_sim::resolved::strategy_files;
use bj_sim::{Betting, ExperimentConfig, Manifest, Player, ReferenceCharts, RoundCollector, RunReplay};
use toml::{Table, Value};

fn config(rest: &str) -> ExperimentConfig {
    let text = format!("[experiment]\nname = 'r'\nrounds = 1000\nseed = 9\nchunk_rounds = 500\n{rest}");
    ExperimentConfig::from_toml(&text).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

/// As it is read from a manifest.
fn through_json(table: &Table) -> Table {
    serde_json::from_str(&serde_json::to_string(table).unwrap()).unwrap()
}

/// Every row of the first chunk.
fn rows(config: &ExperimentConfig) -> String {
    let strategies = resolve_seats(config).unwrap();
    let betting = Betting::from_config(config).unwrap();
    let refs = ReferenceCharts::for_rules(&config.rules);
    let mut collector = RoundCollector::new(0, refs, config.rules.shoe_size());
    run_chunk(
        &config.rules, &strategies, &betting, config.seed, 0, config.chunk_rounds, Some(&mut collector), 1, None, None,
    );
    format!("{:?}{:?}", collector.hand_rows, collector.decision_rows)
}

const PLAYER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../strategies/trained_6d_s17.json");
const BETS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../strategies/trained_6d_s17_bets.json");

const EVEN_MONEY: &str = "[rules]\neven_money_offered = true\nsurrender = 'late'\nresplit_aces = true\n";

/// Tables whose seats leave out as much as they can.
fn terse() -> Vec<String> {
    let bankroll = format!("{EVEN_MONEY}[bankroll]\n");
    vec![
        "[[seats]]\nstrategy = 'book_card'\n".into(),
        format!(
            "{EVEN_MONEY}[[seats]]\nstrategy = 'random'\nbettor = 'spread'\n\
             [[seats]]\nstrategy = 'dealer_mimic'\nbettor = 'martingale'\n\
             [[seats]]\nstrategy = 'explore'\nbase = 'random'\nbettor = {{ type = 'flat' }}\n\
             [[seats]]\nstrategy = 'noisy'\nbase = 'explore'\nbase_params = {{ base = 'dealer_mimic' }}\n\
             [[seats]]\nstrategy = 'random'\ninsurance = {{ p = 0.3 }}\n"
        ),
        format!("{EVEN_MONEY}dealer_hits_soft_17 = true\n[[seats]]\nstrategy = 'dealer_mimic'\n"),
        format!("{bankroll}[[seats]]\nstrategy = 'illustrious_18'\nbettor = 'kelly'\n"),
        format!("{EVEN_MONEY}[[seats]]\nstrategy = 'oracle_shoe'\n[[seats]]\nstrategy = 'oracle_hole'\n"),
        "[[seats]]\nstrategy = 'oracle_shoe'\nobjective = 'shoe'\n".into(),
        "[betting]\nmin_bet = 2\n[[seats]]\nstrategy = 'oracle_shoe'\nobjective = 'shoe'\nchoose_bets = true\n".into(),
        format!(
            "[rules]\nsurrender = 'late'\n[bankroll]\nunits = 1000\n[[seats]]\nstrategy = '{PLAYER}'\n\
             bettor = {{ type = 'trained', model = '{BETS}' }}\n"
        ),
    ]
}

/// Would fail if a default here were not the one the strategies use.
#[test]
fn a_resolved_config_plays_the_same_rounds_as_the_original() {
    for rest in terse() {
        let given = config(&rest);
        let resolved = given.resolved().unwrap();
        let read = through_json(&resolved);
        assert_eq!(read, resolved);
        let again = ExperimentConfig::from_table(read).unwrap();
        assert_eq!(rows(&again), rows(&given), "{rest}");
        assert_eq!(again.resolved().unwrap(), resolved, "nothing is left to fill in");
    }
}

#[test]
fn every_option_with_a_default_is_filled_in() {
    // These must be given, or have no value that means "left out".
    let no_default = [("noisy", "base"), ("explore", "base")];
    for (strategy, options) in STRATEGIES {
        let needs = match *strategy {
            "noisy" | "explore" => "base = 'random'\n",
            "oracle_shoe" => "objective = 'shoe'\n", // round_cost goes with it
            _ => "",
        };
        let table = config(&format!("[[seats]]\nstrategy = '{strategy}'\n{needs}")).resolved().unwrap();
        let params = table["seats"][0]["params"].as_table().unwrap();
        for option in *options {
            assert!(
                params.contains_key(*option) || no_default.contains(&(strategy, option)),
                "{strategy} has no default for {option}: add it to `option_default` in resolved.rs, \
                 or here if there is none"
            );
        }
        assert_eq!(params["bettor"]["units"], Value::Integer(1));
    }
    let nested = config("[[seats]]\nstrategy = 'noisy'\nbase = 'random'\n").resolved().unwrap();
    assert_eq!(nested["seats"][0]["params"]["base_params"]["p_insurance"], Value::Float(0.5));
}

/// The settings and their values, as the guide and FR-BET-002 to FR-BET-005 have them.
#[test]
fn the_defaults_of_each_bettor_are_these() {
    for (bettor, want) in [
        ("'flat'", "type = 'flat'\nunits = 2"),
        ("'martingale'", "type = 'martingale'\nunits = 2"),
        (
            "'spread'",
            "type = 'spread'\nunits = 2\nsteps = [[2.0, 2], [3.0, 4], [4.0, 8], [5.0, 12]]",
        ),
        ("'kelly'", "type = 'kelly'\nfraction = 0.5\nbase_edge = -0.005\nedge_per_count = 0.005"),
        ("{ type = 'trained', model = 'BETS' }", "type = 'trained'\nmodel = 'BETS'\nfraction = 0.5"),
    ] {
        let seat = format!("[betting]\nmin_bet = 2\n[bankroll]\n[[seats]]\nstrategy = 'book_card'\nbettor = {bettor}\n");
        let resolved = config(&seat.replace("BETS", BETS)).resolved().unwrap();
        let want: Table = want.replace("BETS", BETS).parse().unwrap();
        assert_eq!(resolved["seats"][0]["params"]["bettor"], Value::Table(want), "{bettor}");
    }
    let unknown = config("[[seats]]\nstrategy = 'book_card'\nbettor = 'lucky'\n").resolved().unwrap_err().to_string();
    assert!(unknown.contains("bettor: unknown type") && unknown.contains("lucky"), "{unknown}");
}

/// Would fail for a new setting of a bettor that `resolved.rs` does not know.
#[test]
fn every_setting_of_a_bettor_is_filled_in() {
    for (kind, settings) in BETTORS {
        // The only setting without a default.
        let given = if *kind == "trained" { format!(", model = '{BETS}'") } else { String::new() };
        let text = format!("[bankroll]\n[[seats]]\nstrategy = 'book_card'\nbettor = {{ type = '{kind}'{given} }}\n");
        let table = config(&text).resolved().unwrap();
        let bettor = table["seats"][0]["params"]["bettor"].as_table().unwrap();
        for setting in *settings {
            assert!(
                bettor.contains_key(*setting),
                "{kind} has no default for {setting}: add it to `bettor` in resolved.rs"
            );
        }
        assert_eq!(bettor.len(), 1 + settings.len(), "{kind}: a default for something it does not read");
    }
}

#[test]
fn every_section_is_complete() {
    let table = config("[bankroll]\n[[seats]]\nstrategy = 'book_card'\n").resolved().unwrap();
    let keys = |section: &str| table[section].as_table().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys("experiment"), ["chunk_rounds", "name", "rounds", "seed", "threads"]);
    assert_eq!(keys("rules").len(), Table::try_from(bj_core::Rules::default()).unwrap().len());
    assert_eq!(keys("betting"), ["max_bet", "min_bet", "sit_out"]);
    assert_eq!(keys("bankroll"), ["session_rounds", "units"]);
    assert_eq!(
        keys("output"),
        ["bets", "counter_ev", "decisions", "dir", "events_jsonl_rounds", "excel_summary", "hands", "round_ev", "sample_every"]
    );
}

#[test]
fn the_bets_table_and_its_options_survive_a_manifest() {
    let given = config("[[seats]]\nstrategy = 'book_card'\n[output]\nbets = 'both'\nround_ev = true\nsample_every = 50\n");
    let again = ExperimentConfig::from_table(through_json(&given.resolved().unwrap())).unwrap();
    assert_eq!(again.output.bets, given.output.bets);
    assert!(again.output.round_ev && again.output.sample_every == 50);
}

/// A manifest as `bj-io` writes it.
fn manifest(config: &ExperimentConfig, text: &str) -> Manifest {
    let result = bj_sim::run_experiment(config, None).unwrap();
    let now = chrono::Utc::now();
    let mut manifest = Manifest::build(config, &result, now, now, 1, text.into());
    manifest.resolved_config = Some(config.resolved().unwrap());
    manifest.strategy_files = strategy_files(&config.seats).unwrap();
    manifest
}

/// The first rounds as the viewer shows them.
fn shown(text: &str, folders: &[PathBuf]) -> Result<String, String> {
    let mut player = Player::open_with_charts_in("manifest.json", text, folders).map_err(|e| e.to_string())?;
    player.step(500).unwrap();
    Ok(serde_json::to_string(&player.frame().view).unwrap())
}

#[test]
fn replay_uses_the_defaults_of_the_run() {
    let text = "[experiment]\nname = 'd'\nrounds = 100\nseed = 9\n[[seats]]\nstrategy = 'random'\n";
    let played = ExperimentConfig::from_toml(&text.replace("[[seats]]", "[rules]\ndecks = 2\n[[seats]]")).unwrap();
    // As if the default had been 2 decks then.
    let mut manifest = manifest(&played, text);
    let here = [PathBuf::from(".")];
    let replayed = RunReplay::from_manifest(&manifest.to_json()).unwrap();
    assert_eq!(replayed.config().rules.decks, 2);
    let with = shown(&manifest.to_json(), &here).unwrap();

    // A manifest from before this was recorded replays with today's defaults.
    manifest.resolved_config = None;
    let old = manifest.to_json();
    assert!(!old.contains("resolved_config"));
    assert_eq!(RunReplay::from_manifest(&old).unwrap().config().rules.decks, 6);
    assert_ne!(shown(&old, &here).unwrap(), with);
}

#[test]
fn a_changed_chart_file_is_refused() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("changed_chart");
    std::fs::create_dir_all(&dir).unwrap();
    let chart = dir.join("chart.toml");
    let original = "[meta]\nid = \"mine\"\n[hard]\n";
    std::fs::write(&chart, original).unwrap();
    let path = chart.display().to_string().replace('\\', "/");
    let text = format!(
        "[experiment]\nname = 'c'\nrounds = 100\nseed = 9\n\
         [[seats]]\nstrategy = 'noisy'\nbase = '{path}'\n[[seats]]\nstrategy = '{path}'\n"
    );
    let mut manifest = manifest(&ExperimentConfig::from_toml(&text).unwrap(), &text);
    assert_eq!(manifest.strategy_files.len(), 1, "one file, though two seats use it");
    let file = &manifest.strategy_files[0];
    assert_eq!((file.path.as_str(), file.bytes, file.sha256.len()), (path.as_str(), original.len() as u64, 64));
    let json = manifest.to_json();
    let before = shown(&json, &[]).unwrap();

    std::fs::write(&chart, format!("{original}\"16\" = [\"S\",\"S\",\"S\",\"S\",\"S\",\"S\",\"S\",\"S\",\"S\",\"S\"]\n")).unwrap();
    for error in [shown(&json, &[]).unwrap_err(), RunReplay::from_manifest(&json).err().unwrap().to_string()] {
        assert!(error.contains("chart.toml has changed since this run") && error.contains(&file.sha256), "{error}");
    }
    // The viewer may ask for another folder only if the path depends on it. [FR-VIZ-012]
    let opened = |json: &str, folders: &[PathBuf]| Player::open_with_charts_in("manifest.json", json, folders);
    assert!(!opened(&json, &[]).err().unwrap().depends_on_folder());
    let by_name = json.replace(&path, "chart.toml");
    assert!(opened(&by_name, std::slice::from_ref(&dir)).err().unwrap().depends_on_folder());
    assert!(opened(&by_name, &[dir.join("none")]).err().unwrap().depends_on_folder());
    // An older manifest does not know, as before.
    let recorded = std::mem::take(&mut manifest.strategy_files);
    assert!(shown(&manifest.to_json(), &[]).is_ok());

    // A relative path is checked where the viewer finds the file.
    let relative = |s: &str| s.replace(&path, "chart.toml");
    assert!(shown(&relative(&json), std::slice::from_ref(&dir)).unwrap_err().contains("has changed"));
    std::fs::write(&chart, original).unwrap();
    assert_eq!(shown(&relative(&json), &[dir]).unwrap(), before);
    assert_eq!(recorded.len(), 1);
}

/// Written by the last version that recorded neither the settings nor the files.
/// It opens in the viewer and plays to the results it holds. [FR-IO-005] [FR-VIZ-007]
#[test]
fn a_manifest_from_before_still_replays() {
    let text = include_str!("fixtures/manifest_before_resolved.json");
    let manifest = Manifest::from_json(text).unwrap();
    assert!(manifest.resolved_config.is_none() && manifest.tables.is_empty());

    let mut player = Player::open("manifest.json", text).unwrap();
    let mut won = [[0.0; 2]; 2]; // by chunk, which is one session, and seat
    while !player.frame().at_end {
        let chunk = player.step(1).unwrap()[0].chunk as usize;
        for (seat, s) in player.frame().view.seats.iter().enumerate() {
            won[chunk][seat] = s.balance - 100.0;
        }
    }
    for (i, seat) in manifest.seats.iter().enumerate() {
        let recorded = seat.mean_net * seat.total_rounds as f64;
        assert!((won[0][i] + won[1][i] - recorded).abs() < 1e-6, "seat {i}: {won:?}, {recorded}");
    }
}
