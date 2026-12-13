//! Throughput benchmark: ≥1M seat-rounds/sec per core. [NFR-RUN-001]
//! Run with: cargo test --package bj-sim -- --ignored

use bj_sim::ExperimentConfig;

#[test]
#[ignore]
fn throughput_1m_seat_rounds_per_sec_per_core() {
    let toml = r#"
[experiment]
name = "bench"
rounds = 1_000_000
seed = 42
chunk_rounds = 10_000
threads = 1

[rules]
decks = 6
dealer_hits_soft_17 = true
penetration = 0.75
surrender = "late"
double_after_split = true

[[seats]]
strategy = "book_card"
"#;
    let config = ExperimentConfig::from_toml(toml).unwrap();

    let start = std::time::Instant::now();
    let result = bj_sim::run_experiment(&config, None).unwrap();
    let elapsed = start.elapsed().as_secs_f64();

    let seat_rounds = result.total_rounds as f64 * config.seats.len() as f64;
    let throughput = seat_rounds / elapsed;

    eprintln!(
        "Throughput: {:.0} seat-rounds/sec ({:.2}s for {} rounds)",
        throughput, elapsed, result.total_rounds,
    );

    assert!(
        throughput >= 1_000_000.0,
        "throughput {:.0} < 1M seat-rounds/sec/core",
        throughput,
    );
}
