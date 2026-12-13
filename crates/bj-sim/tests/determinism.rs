//! Determinism test: same seed produces identical results regardless of thread count.
//! [NFR-RUN-002]

use bj_sim::ExperimentConfig;

fn make_config(threads: usize) -> ExperimentConfig {
    let toml = format!(
        r#"
[experiment]
name = "determinism_test"
rounds = 10000
seed = 12345
chunk_rounds = 1000
threads = {threads}

[rules]
decks = 6
dealer_hits_soft_17 = true
penetration = 0.75
surrender = "late"
double_after_split = true

[[seats]]
strategy = "book_card"

[[seats]]
strategy = "dealer_mimic"
"#
    );
    ExperimentConfig::from_toml(&toml).unwrap()
}

#[test]
fn same_seed_same_results_1_vs_4_threads() {
    let config_1 = make_config(1);
    let config_4 = make_config(4);

    let result_1 = bj_sim::run_experiment(&config_1, None).unwrap();
    let result_4 = bj_sim::run_experiment(&config_4, None).unwrap();

    assert_eq!(result_1.total_rounds, result_4.total_rounds);
    assert_eq!(result_1.seat_accumulators.len(), result_4.seat_accumulators.len());

    for (a1, a4) in result_1
        .seat_accumulators
        .iter()
        .zip(result_4.seat_accumulators.iter())
    {
        assert_eq!(a1.net.count, a4.net.count);
        assert!(
            (a1.net.mean - a4.net.mean).abs() < 1e-10,
            "mean diverged: {} vs {}",
            a1.net.mean,
            a4.net.mean,
        );
        assert!(
            (a1.net.m2 - a4.net.m2).abs() < 1e-6,
            "m2 diverged: {} vs {}",
            a1.net.m2,
            a4.net.m2,
        );
        assert_eq!(a1.total_rounds, a4.total_rounds);
        assert_eq!(a1.total_hands, a4.total_hands);
    }
}

#[test]
fn different_seeds_different_results() {
    let toml_a = r#"
[experiment]
name = "seed_a"
rounds = 5000
seed = 1
chunk_rounds = 1000
threads = 1

[[seats]]
strategy = "book_card"
"#;
    let toml_b = r#"
[experiment]
name = "seed_b"
rounds = 5000
seed = 2
chunk_rounds = 1000
threads = 1

[[seats]]
strategy = "book_card"
"#;
    let result_a = bj_sim::run_experiment(&ExperimentConfig::from_toml(toml_a).unwrap(), None).unwrap();
    let result_b = bj_sim::run_experiment(&ExperimentConfig::from_toml(toml_b).unwrap(), None).unwrap();

    // Different seeds should produce different means (statistically near-certain).
    assert!(
        (result_a.seat_accumulators[0].net.mean - result_b.seat_accumulators[0].net.mean).abs()
            > 1e-10,
        "different seeds produced identical means"
    );
}
