//! `oracle_shoe` through the experiment runner. [FR-STRAT-025]

use bj_sim::{run_experiment, ExperimentConfig, ExperimentResult};

fn run(objective: &str, seats: &str, threads: usize, chunk_rounds: u64) -> ExperimentResult {
    let toml = format!(
        r#"
[experiment]
name = "oracle_shoe"
rounds = 2_000
seed = 77
chunk_rounds = {chunk_rounds}
threads = {threads}

[rules]
decks = 2
surrender = "late"

[[seats]]
strategy = "oracle_shoe"
params = {{ objective = "{objective}" }}
{seats}
"#
    );
    run_experiment(&ExperimentConfig::from_toml(&toml).unwrap(), None).unwrap()
}

/// [FR-STRAT-025] [NFR-RUN-002]
#[test]
fn results_are_identical_for_any_thread_count() {
    let neighbors = "[[seats]]\nstrategy = \"book_card\"\n[[seats]]\nstrategy = \"dealer_mimic\"";
    for seats in ["", neighbors] {
        let runs = [1, 3, 8].map(|threads| run("shoe", seats, threads, 100));
        for other in &runs[1..] {
            for (a, b) in runs[0].seat_accumulators.iter().zip(&other.seat_accumulators) {
                assert_eq!(a.total_rounds, b.total_rounds);
                assert_eq!(a.total_hands, b.total_hands);
                assert_eq!(a.total_wagered, b.total_wagered);
                assert_eq!(a.shoe_net.count, b.shoe_net.count);
                // Merge order differs between thread counts (NFR-RUN-002).
                assert!((a.net.mean - b.net.mean).abs() < 1e-10);
                assert!((a.net.m2 - b.net.m2).abs() < 1e-6);
                assert!((a.shoe_net.mean - b.shoe_net.mean).abs() < 1e-9);
            }
        }
    }
}

/// Per-shoe totals add up to the rounds played, less the unfinished last shoe.
/// [FR-STRAT-025]
#[test]
fn net_per_shoe_covers_every_finished_shoe() {
    for objective in ["round", "shoe"] {
        let result = run(objective, "", 1, 2_000);
        let acc = &result.seat_accumulators[0];
        assert!(acc.shoe_net.count > 100, "{}", acc.shoe_net.count);
        let in_shoes = acc.shoe_net.mean * acc.shoe_net.count as f64;
        let in_rounds = acc.net.mean * acc.net.count as f64;
        // Two decks last a couple of dozen rounds at most, each netting under 8.
        assert!((in_shoes - in_rounds).abs() < 100.0, "{in_shoes} {in_rounds}");
        assert!(in_shoes > 0.9 * in_rounds, "{in_shoes} {in_rounds}");
    }
}
