//! The bettor that follows a trained model: loading, betting, recording.
//! [FR-BET-012] [FR-BET-013]

use std::path::PathBuf;

use bj_core::Rules;
use bj_sim::model_file::load_bet_model;
use bj_sim::resolved::strategy_files;
use bj_sim::resolve::resolve_bettor;
use bj_sim::{run_experiment, AgentEnv, ExperimentConfig, Manifest, Player, RunReplay};
use bj_strategy::{BetLimits, BetView, Bettor};
use serde_json::{json, Value};

const SHIPPED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../strategies/trained_6d_s17_bets.json");

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("bjsim-bettor-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }

    fn write(&self, name: &str, model: &Value) -> String {
        let path = self.0.join(name);
        std::fs::write(&path, model.to_string()).unwrap();
        path.to_str().unwrap().replace('\\', "/")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An edge of 10 points for every tenth that the share of aces is above a fresh
/// shoe's, and a variance of 1.25.
fn model() -> Value {
    let weights = |constant: f64, per_ace: f64| {
        let mut w = vec![0.0; 66];
        (w[0], w[1]) = (constant, per_ace);
        w
    };
    json!({
        "format": "bjsim-bettor", "format_version": 1, "feature_version": 1, "name": "toy", "rules": Rules::default(),
        "min_unseen": 60, "edge": weights(0.0, 0.1), "variance": weights(1.25, 0.0), "training": {},
    })
}

fn experiment(bettor: &str, extra: &str) -> String {
    format!(
        "[experiment]\nname = 't'\nrounds = 2000\nseed = 5\nchunk_rounds = 500\n{extra}\n\
         [bankroll]\nunits = 1000\nsession_rounds = 100\n[[seats]]\nstrategy = 'basic_computed'\nbettor = {bettor}\n"
    )
}

fn trained(file: &str, options: &str) -> String {
    format!("{{ type = 'trained', model = '{file}'{options} }}")
}

fn load(bettor: &str, extra: &str) -> Result<Box<dyn Bettor>, String> {
    let config = ExperimentConfig::from_toml(&experiment(bettor, extra)).unwrap();
    resolve_bettor(&config.seats[0], &config.betting, &config.rules).map_err(|e| e.to_string())
}

/// 130 unseen cards with this many aces.
fn view(bankroll: f64, aces: u16) -> BetView {
    let mut remaining_by_value = [10; 11];
    remaining_by_value[0] = 0;
    remaining_by_value[1] = aces;
    remaining_by_value[10] = 50 - aces;
    BetView {
        bankroll,
        limits: BetLimits::default(),
        running_count: 0,
        true_count: 0.0,
        cards_remaining: 129,
        remaining_by_value,
    }
}

#[test]
fn bets_half_the_kelly_bet_for_the_predicted_edge() {
    let dir = Folder::new("bets");
    let file = dir.write("toy.json", &model());
    let mut half = load(&trained(&file, ""), "").unwrap();
    // 13 aces are 1/10 of the cards, 3/130 above a fresh shoe: an edge of 2.3%.
    // 1000 × 3/130 ÷ 1.25 ÷ 2 = 9.23
    assert_eq!(half.bet(&view(1000.0, 13)), 9);
    assert_eq!(half.bet(&view(500.0, 13)), 4);
    assert_eq!(half.bet(&view(1000.0, 10)), 0); // no edge
    assert_eq!(half.bet(&view(1000.0, 5)), 0);
    let mut whole = load(&trained(&file, ", fraction = 1"), "").unwrap();
    assert_eq!(whole.bet(&view(1000.0, 13)), 18); // the driver moves it into the limits
    // Fewer unseen cards than in training say nothing.
    let mut few = view(1000.0, 13);
    few.remaining_by_value = [0, 13, 5, 5, 5, 5, 5, 5, 5, 5, 6];
    assert_eq!(half.bet(&few), 0);
    // The variance scales the bet too.
    let mut wild = model();
    wild["variance"][0] = json!(2.5);
    assert_eq!(load(&trained(&dir.write("wild.json", &wild), ""), "").unwrap().bet(&view(1000.0, 13)), 4);
}

#[test]
fn a_bad_model_or_table_is_refused_with_what_is_wrong() {
    let dir = Folder::new("bad");
    let file = dir.write("good.json", &model());
    let files = std::cell::Cell::new(0);
    let changed = |key: &str, value: Value| {
        let mut bad = model();
        bad[key] = value;
        // Each in a file of its own.
        files.set(files.get() + 1);
        trained(&dir.write(&format!("bad_{}.json", files.get()), &bad), "")
    };
    let without = |key: &str| {
        let mut bad = model();
        bad.as_object_mut().unwrap().remove(key).unwrap();
        trained(&dir.write(&format!("no_{key}.json"), &bad), "")
    };
    for (bettor, extra, why) in [
        (trained(&file, ""), "[rules]\ndecks = 8", "decks = 6, not 8"),
        (trained(&file, ", fraction = 0"), "", "fraction must be above 0"),
        (trained(&file, ", units = 3"), "", "trained has no param 'units'"),
        ("'trained'".into(), "", "needs a 'model'"),
        (trained("gone.json", ""), "", "model file gone.json"),
        (trained(&dir.write("edge.model", &model()), ""), "", "must end in .json"),
        (changed("format", json!("bjsim-player")), "", "expected \"bjsim-bettor\""),
        (changed("format_version", json!(2)), "", "format_version is 2"),
        (changed("surprise", json!(2)), "", "unknown field `surprise`"),
        (changed("edge", json!([1, 2])), "", "edge: expected 66 weights, got 2"),
        (changed("variance", json!(vec![1e9; 66])), "", "variance: 1000000000 is not a usable weight"),
        (changed("name", json!("A b")), "", "name must be"),
        (changed("min_unseen", json!(313)), "", "a full shoe has 312 cards"),
        (changed("variance", json!(vec![0.0; 66])), "", "variance: 0.000000 for a full shoe, but it must be above 0"),
        (changed("variance", json!(vec![-1.0; 66])), "", "must be above 0"),
        (changed("min_unseen", json!(0)), "", "min_unseen"),
        (without("variance"), "", "missing field `variance`"),
        (without("training"), "", "missing field `training`"),
    ] {
        let error = load(&bettor, extra).err().unwrap_or_else(|| panic!("accepted: {why}"));
        assert!(error.contains(why), "{why}: {error}");
    }
    // A player's model is no bettor's, nor the other way round.
    let player = concat!(env!("CARGO_MANIFEST_DIR"), "/../../strategies/trained_6d_s17.json");
    assert!(load(&trained(player, ""), "").err().unwrap().contains("format is \"bjsim-player\""));
    let seat = experiment("'flat'", "").replace("basic_computed", &file);
    let config = ExperimentConfig::from_toml(&seat).unwrap();
    assert!(bj_sim::resolve::resolve_seats(&config).err().unwrap().to_string().contains("expected \"bjsim-player\""));
    // Without a bankroll there is nothing to bet a share of.
    let text = experiment(&trained(&file, ""), "").replace("[bankroll]\nunits = 1000\nsession_rounds = 100\n", "");
    let config = ExperimentConfig::from_toml(&text).unwrap();
    let error = resolve_bettor(&config.seats[0], &config.betting, &config.rules).err().unwrap();
    assert!(error.to_string().contains("trained bets a share of the bankroll"), "{error}");
    assert!(load_bet_model(&file).is_ok());
}

/// [NFR-BET-001]
#[test]
fn a_run_is_deterministic_names_its_model_and_replays_only_with_it() {
    let dir = Folder::new("replay");
    let file = dir.write("toy.json", &model());
    let text = |file: &str, threads: u32| {
        experiment(&trained(file, ""), "") .replace("chunk_rounds", &format!("threads = {threads}\nchunk_rounds"))
    };
    let run = |threads| {
        let config = ExperimentConfig::from_toml(&text(&file, threads)).unwrap();
        let result = run_experiment(&config, None).unwrap();
        let now = chrono::Utc::now();
        let mut manifest = Manifest::build(&config, &result, now, now, 1, text(&file, threads));
        manifest.resolved_config = Some(config.resolved().unwrap());
        manifest.strategy_files = strategy_files(&config.seats).unwrap();
        manifest
    };
    let (one, four) = (run(1), run(4));
    assert_eq!(serde_json::to_string(&one.seats).unwrap(), serde_json::to_string(&four.seats).unwrap());
    assert!(one.seats[0].mean_initial_bet > 1.0);
    let [recorded] = &one.strategy_files[..] else { panic!("{:?}", one.strategy_files) };
    assert_eq!(recorded.path, file);

    // The viewer finds a relative path from the folders it is given.
    let folders = [dir.0.clone()];
    let mut shown = Player::open_with_charts_in("live.toml", &text("toy.json", 1), &folders).unwrap();
    shown.step(300).unwrap();
    assert!(Player::open_with_charts_in("live.toml", &text("gone.json", 1), &folders).is_err());

    let relative = one.to_json().replace(&file, "toy.json");
    Player::open_with_charts_in("manifest.json", &relative, &folders).unwrap().step(300).unwrap();
    assert!(RunReplay::from_manifest(&one.to_json()).unwrap().next_event().unwrap().is_some());

    // The first version of M16 recorded models with the seats. Its manifests open like
    // all from before `strategy_files`: without a check. [FR-IO-025]
    let mut old: Value = serde_json::from_str(&one.to_json()).unwrap();
    for key in ["resolved_config", "strategy_files"] {
        old.as_object_mut().unwrap().remove(key).unwrap();
    }
    old["seats"][0]["bet_model"] = json!({ "name": "toy", "file": file, "sha256": recorded.sha256 });
    let old = old.to_string();
    assert!(RunReplay::from_manifest(&old).unwrap().next_event().unwrap().is_some());

    let mut other = model();
    other["min_unseen"] = json!(61);
    dir.write("toy.json", &other);
    let refused = [
        RunReplay::from_manifest(&one.to_json()).err().unwrap(),
        Player::open_with_charts_in("manifest.json", &relative, &folders).err().unwrap(),
    ];
    for error in refused.map(|e| e.to_string()) {
        assert!(error.contains("toy.json has changed") && error.contains(&recorded.sha256), "{error}");
    }
    assert!(RunReplay::from_manifest(&old).is_ok());
}

#[test]
fn the_agent_environment_bets_by_it_too() {
    let dir = Folder::new("env");
    let file = dir.write("toy.json", &model());
    let config = ExperimentConfig::from_toml(&experiment(&trained(&file, ""), "")).unwrap();
    let mut seats = config.seats.clone();
    seats[0].strategy = "agent".into();
    let mut env = AgentEnv::with_betting(config.rules.clone(), seats.clone(), config.betting, 3).unwrap();
    let mut bets = std::collections::BTreeSet::new();
    for _ in 0..400 {
        bets.insert(env.reset().unwrap().features.initial_bet as u32);
        while let bj_sim::EnvStep::Decision(_) = env.step(bj_core::Action::Stand).unwrap() {}
    }
    assert!(bets.len() > 3 && bets.contains(&1) && bets.iter().all(|b| (1..=12).contains(b)), "{bets:?}");
    let other = Rules { decks: 2, ..config.rules };
    assert!(AgentEnv::with_betting(other, seats, config.betting, 3).is_err());
}

/// With the shipped models, a seat never risks money it does not have. [FR-BET-007]
#[test]
fn the_shipped_models_never_stake_more_than_the_bankroll() {
    let player = SHIPPED.replace("_bets", "");
    let mut short = 0;
    for units in [6, 40, 200] {
        let text = experiment(&trained(SHIPPED, ", fraction = 8"), "[rules]\nsurrender = 'late'")
            .replace("basic_computed", &player)
            .replace("units = 1000", &format!("units = {units}"))
            .replace("rounds = 2000\n", "rounds = 20000\n");
        let config = ExperimentConfig::from_toml(&text).unwrap();
        let rows = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = rows.clone();
        let on_chunk = move |_: u64, hands: &[bj_sim::HandRow], _: &[bj_sim::DecisionRow], _: &[bj_sim::BetRow]| {
            sink.lock().unwrap().extend_from_slice(hands);
            Ok(())
        };
        let config = ExperimentConfig {
            output: bj_sim::OutputConfig { hands: bj_sim::OutputFormat::Csv, ..config.output.clone() },
            ..config
        };
        run_experiment(&config, Some(&on_chunk)).unwrap();
        let rows = std::mem::take(&mut *rows.lock().unwrap());
        let mut staked = std::collections::BTreeMap::new();
        for h in &rows {
            let s = staked.entry((h.chunk_id, h.round_in_chunk)).or_insert((0.0, h.bankroll_start.unwrap()));
            s.0 += h.bet as f64 + if h.insured { h.initial_bet as f64 / 2.0 } else { 0.0 };
        }
        assert!(staked.values().all(|(bet, money)| bet <= money), "{units}");
        short += staked.values().filter(|(bet, money)| 2.0 * bet > *money).count();
    }
    assert!(short > 50, "money was short in only {short} rounds");
}
