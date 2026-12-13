use rayon::prelude::*;

use crate::aggregator::SeatAccumulator;
use crate::chunk::{run_chunk, ChunkResult};
use crate::config::ExperimentConfig;
use crate::error::SimError;
use crate::resolve::resolve_strategy;

/// Final result of an experiment run. [FR-RUN-006]
#[derive(Debug, Clone)]
pub struct ExperimentResult {
    pub seat_accumulators: Vec<SeatAccumulator>,
    pub total_rounds: u64,
    pub strategy_ids: Vec<String>,
}

/// Run a complete experiment with rayon parallelism. [FR-RUN-006]
pub fn run_experiment(config: &ExperimentConfig) -> Result<ExperimentResult, SimError> {
    let num_seats = config.seats.len();

    // Resolve strategies once to validate and get IDs, then resolve per-chunk
    // since Box<dyn Strategy> is Send+Clone but not Sync.
    let strategy_ids: Vec<String> = config
        .seats
        .iter()
        .map(|seat| {
            let s = resolve_strategy(seat, config.rules.double_after_split)?;
            Ok(s.id().to_string())
        })
        .collect::<Result<Vec<_>, SimError>>()?;

    // Calculate chunk layout.
    let chunk_rounds = config.chunk_rounds;
    let num_full_chunks = config.rounds / chunk_rounds;
    let remainder = config.rounds % chunk_rounds;
    let num_chunks = if remainder > 0 {
        num_full_chunks + 1
    } else {
        num_full_chunks
    };

    // Configure rayon thread pool.
    let threads = if config.threads == 0 {
        rayon::current_num_threads()
    } else {
        config.threads
    };

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .map_err(|e| SimError::Config(format!("failed to create thread pool: {e}")))?;

    let rules = &config.rules;
    let seats = &config.seats;
    let das = config.rules.double_after_split;
    let seed = config.seed;

    // Dispatch chunks in parallel. [FR-RUN-006]
    // Each chunk resolves its own strategies to avoid Sync requirement.
    let merged = pool.install(|| {
        (0..num_chunks)
            .into_par_iter()
            .map_init(
                || {
                    // Per-thread: resolve strategies once per thread.
                    seats
                        .iter()
                        .map(|seat| resolve_strategy(seat, das).unwrap())
                        .collect::<Vec<_>>()
                },
                |strategies, chunk_idx| {
                    let rounds = if chunk_idx == num_full_chunks && remainder > 0 {
                        remainder
                    } else {
                        chunk_rounds
                    };
                    run_chunk(rules, strategies, seed, chunk_idx, rounds)
                },
            )
            .reduce(
                || ChunkResult {
                    seat_accumulators: (0..num_seats)
                        .map(|_| SeatAccumulator::new())
                        .collect(),
                },
                |mut a, b| {
                    for (acc_a, acc_b) in
                        a.seat_accumulators.iter_mut().zip(b.seat_accumulators.iter())
                    {
                        acc_a.merge(acc_b);
                    }
                    a
                },
            )
    });

    let total_rounds = merged
        .seat_accumulators
        .first()
        .map(|a| a.total_rounds)
        .unwrap_or(0);

    Ok(ExperimentResult {
        seat_accumulators: merged.seat_accumulators,
        total_rounds,
        strategy_ids,
    })
}
