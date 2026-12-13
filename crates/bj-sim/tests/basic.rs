//! Basic sanity tests for the simulation runner.

use bj_sim::ExperimentConfig;

#[test]
fn basic_run_1000_rounds() {
    let toml = r#"
[experiment]
name = "basic_sanity"
rounds = 1000
seed = 42
chunk_rounds = 500
threads = 1

[[seats]]
strategy = "book_card"
"#;
    let config = ExperimentConfig::from_toml(toml).unwrap();
    let result = bj_sim::run_experiment(&config, None).unwrap();

    assert_eq!(result.seat_accumulators.len(), 1);
    assert_eq!(result.total_rounds, 1000);
    assert_eq!(result.seat_accumulators[0].net.count, 1000);
    assert_eq!(result.seat_accumulators[0].total_rounds, 1000);
    // Hands should be >= rounds (splits produce extra hands).
    assert!(result.seat_accumulators[0].total_hands >= 1000);
    // Strategy ID should be captured.
    assert_eq!(result.strategy_ids[0], "book_card");
}

#[test]
fn multi_seat_run() {
    let toml = r#"
[experiment]
name = "multi_seat"
rounds = 500
seed = 99
chunk_rounds = 250
threads = 1

[rules]
decks = 6
dealer_hits_soft_17 = true

[[seats]]
strategy = "book_card"

[[seats]]
strategy = "dealer_mimic"

[[seats]]
strategy = "random"
"#;
    let config = ExperimentConfig::from_toml(toml).unwrap();
    let result = bj_sim::run_experiment(&config, None).unwrap();

    assert_eq!(result.seat_accumulators.len(), 3);
    assert_eq!(result.total_rounds, 500);
    for acc in &result.seat_accumulators {
        assert_eq!(acc.total_rounds, 500);
        assert!(acc.total_hands >= 500);
    }
    assert_eq!(result.strategy_ids, vec!["book_card", "dealer_mimic", "random"]);
}

#[test]
fn manifest_round_trip() {
    let toml = r#"
[experiment]
name = "manifest_test"
rounds = 100
seed = 7
threads = 1

[[seats]]
strategy = "book_card"
"#;
    let config = ExperimentConfig::from_toml(toml).unwrap();
    let start = chrono::Utc::now();
    let result = bj_sim::run_experiment(&config, None).unwrap();
    let end = chrono::Utc::now();

    let manifest = bj_sim::Manifest::build(&config, &result, start, end, 1, toml.to_string());
    let json = manifest.to_json();

    // Should be valid JSON.
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed["experiment"]["name"], "manifest_test");
    assert_eq!(parsed["experiment"]["seed"], 7);
    assert_eq!(parsed["experiment"]["rounds"], 100);
    assert_eq!(parsed["seats"].as_array().unwrap().len(), 1);
    assert_eq!(parsed["seats"][0]["strategy_id"], "book_card");
}

#[test]
fn remainder_chunk_handled() {
    // 1000 rounds with chunk_rounds=300 → 3 full chunks + 1 remainder of 100.
    let toml = r#"
[experiment]
name = "remainder"
rounds = 1000
seed = 42
chunk_rounds = 300
threads = 1

[[seats]]
strategy = "book_card"
"#;
    let config = ExperimentConfig::from_toml(toml).unwrap();
    let result = bj_sim::run_experiment(&config, None).unwrap();
    assert_eq!(result.total_rounds, 1000);
    assert_eq!(result.seat_accumulators[0].net.count, 1000);
}
