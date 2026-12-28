//! Determinism test: same seed produces identical results regardless of thread count.
//! [NFR-RUN-002]

use bj_sim::ExperimentConfig;

fn make_config(threads: usize) -> ExperimentConfig {
    let toml = format!(
        r#"
[experiment]
name = "determinism_test"
rounds = 100_500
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
strategy = "explore"
base = "dealer_mimic"

[output]
excel_summary = true
"#
    );
    ExperimentConfig::from_toml(&toml).unwrap()
}

/// Every accumulated number, floats as bits: "identical" means exactly that.
fn fingerprint(result: &bj_sim::ExperimentResult) -> Vec<u64> {
    let mut out = vec![result.total_rounds];
    let welford = |out: &mut Vec<u64>, w: &bj_sim::aggregator::WelfordAccumulator| {
        out.extend([w.count, w.mean.to_bits(), w.m2.to_bits()]);
    };
    for a in &result.seat_accumulators {
        welford(&mut out, &a.net);
        out.extend([
            a.total_rounds,
            a.rounds_sat_out,
            a.total_hands,
            a.total_wagered.to_bits(),
            a.wins,
            a.losses,
            a.pushes,
            a.blackjacks,
            a.busts,
            a.surrenders,
            a.dealer_bj_losses,
            a.doubles,
            a.splits,
            a.insurance_taken,
            a.insurance_won,
            a.book_agreements,
            a.book_comparisons,
        ]);
    }
    for e in result.excel_accumulators.iter().flatten() {
        for w in e.situation_net.iter().flatten() {
            welford(&mut out, w);
        }
        for (&bucket, w) in &e.count_buckets {
            out.push(bucket as u64);
            welford(&mut out, w);
        }
        for w in e.count_bets.values() {
            welford(&mut out, w);
        }
        out.extend(e.pairs.iter().flat_map(|p| p.sums()).map(f64::to_bits));
        for w in e.action_ev.iter().flat_map(|t| t.iter().flatten().flatten()) {
            welford(&mut out, w);
        }
    }
    out
}

/// Bit-identical at 1, 4 and 16 threads, repeatedly: work stealing makes the
/// schedule vary between runs of the same thread count too. [NFR-RUN-002]
#[test]
fn same_seed_bit_identical_results_at_1_4_and_16_threads() {
    let expected = fingerprint(&bj_sim::run_experiment(&make_config(1), None).unwrap());
    assert!(expected.len() > 1000, "the summary accumulators are compared too");
    for threads in [4, 16] {
        for repeat in 0..5 {
            let result = bj_sim::run_experiment(&make_config(threads), None).unwrap();
            let differing = fingerprint(&result)
                .iter()
                .zip(&expected)
                .filter(|(a, b)| a != b)
                .count();
            assert_eq!(differing, 0, "{threads} threads, repeat {repeat}: values differ");
        }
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
