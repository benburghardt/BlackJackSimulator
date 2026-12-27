//! Throughput benchmark: ≥1M seat-rounds/sec per core. [NFR-RUN-001]
//! Run with: cargo test --release --package bj-sim -- --ignored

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

#[test]
#[ignore]
fn oracle_hole_throughput() {
    let toml = r#"
[experiment]
name = "oracle_hole_bench"
rounds = 1_000
seed = 42
chunk_rounds = 100
threads = 1

[rules]
decks = 6
dealer_hits_soft_17 = true
penetration = 0.75

[[seats]]
strategy = "oracle_hole"

[seats.params]
mode = "approx"
"#;
    let config = ExperimentConfig::from_toml(toml).unwrap();

    let start = std::time::Instant::now();
    let result = bj_sim::run_experiment(&config, None).unwrap();
    let elapsed = start.elapsed().as_secs_f64();

    let seat_rounds = result.total_rounds as f64;
    let throughput = seat_rounds / elapsed;

    eprintln!(
        "oracle_hole: {:.0} seat-rounds/sec ({:.4}s for {} rounds)",
        throughput, elapsed, result.total_rounds,
    );
}

#[test]
#[ignore]
fn oracle_shoe_throughput() {
    for objective in ["round", "shoe"] {
        oracle_shoe_throughput_for(objective, None, 20_000);
        // Every line the look-ahead tries asks a neighbor again. [FR-STRAT-026]
        oracle_shoe_throughput_for(objective, Some("book_card"), 20_000);
        oracle_shoe_throughput_for(objective, Some("perfect_counter"), 400);
    }
}

fn oracle_shoe_throughput_for(objective: &str, neighbor: Option<&str>, rounds: u64) {
    let neighbor_seat = neighbor.map_or(String::new(), |n| format!("[[seats]]\nstrategy = \"{n}\""));
    let toml = format!(
        r#"
[experiment]
name = "oracle_shoe_bench"
rounds = {rounds}
seed = 42
chunk_rounds = 10_000
threads = 1

[rules]
decks = 6
dealer_hits_soft_17 = true
penetration = 0.75

[[seats]]
strategy = "oracle_shoe"
params = {{ objective = "{objective}" }}

{neighbor_seat}
"#
    );
    let config = ExperimentConfig::from_toml(&toml).unwrap();

    let start = std::time::Instant::now();
    let result = bj_sim::run_experiment(&config, None).unwrap();
    let elapsed = start.elapsed().as_secs_f64();

    let seat_rounds = result.total_rounds as f64;
    let throughput = seat_rounds / elapsed;

    eprintln!(
        "oracle_shoe ({objective}) beside {neighbor:?}: {:.0} seat-rounds/sec ({:.4}s for {} rounds)",
        throughput, elapsed, result.total_rounds,
    );
}
