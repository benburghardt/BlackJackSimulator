use std::path::PathBuf;
use std::sync::Mutex;

use rayon::prelude::*;

use bj_strategy::book_card;

use crate::aggregator::SeatAccumulator;
use crate::chunk::{run_chunk, ChunkResult};
use crate::collector::RoundCollector;
use crate::config::ExperimentConfig;
use crate::error::SimError;
use crate::resolve::resolve_strategy;
use crate::rows::{HandRow, DecisionRow};

/// Final result of an experiment run. [FR-RUN-006]
#[derive(Debug, Clone)]
pub struct ExperimentResult {
    pub seat_accumulators: Vec<SeatAccumulator>,
    pub total_rounds: u64,
    pub strategy_ids: Vec<String>,
    /// Output directory, if output was written.
    pub output_dir: Option<PathBuf>,
}

/// Callback invoked after each chunk completes with collected rows.
/// Arguments: (chunk_idx, hand_rows, decision_rows)
pub type ChunkWriterFn = dyn Fn(u64, &[HandRow], &[DecisionRow]) -> Result<(), SimError> + Send + Sync;

/// Run a complete experiment with rayon parallelism. [FR-RUN-006]
///
/// When `chunk_writer` is `Some`, the collector is enabled and rows are
/// passed to the callback after each chunk completes. [FR-IO-006]
pub fn run_experiment(
    config: &ExperimentConfig,
    chunk_writer: Option<&ChunkWriterFn>,
) -> Result<ExperimentResult, SimError> {
    let num_seats = config.seats.len();
    let wants_output = config.output.wants_output() && chunk_writer.is_some();
    let sample_every = config.output.sample_every;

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

    // Resolve book_card chart once for the collector's reference column. [FR-IO-007]
    let book_chart = if wants_output { Some(book_card()) } else { None };

    // Shoe size for penetration computation.
    let shoe_size = config.rules.decks as usize * 52;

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

    // Collect write errors from the parallel closure.
    let write_error: Mutex<Option<SimError>> = Mutex::new(None);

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

                    if wants_output {
                        // Create collector for this chunk.
                        let mut collector = RoundCollector::new(
                            chunk_idx as u32,
                            book_chart.clone().unwrap(),
                            das,
                            shoe_size,
                        );

                        let result = run_chunk(
                            rules, strategies, seed, chunk_idx, rounds,
                            Some(&mut collector), sample_every,
                        );

                        // Write collected rows via callback. [FR-IO-006]
                        if let Some(writer) = chunk_writer {
                            if let Err(e) = writer(chunk_idx, &collector.hand_rows, &collector.decision_rows) {
                                let mut err = write_error.lock().unwrap();
                                if err.is_none() {
                                    *err = Some(e);
                                }
                            }
                        }

                        result
                    } else {
                        // No output — zero overhead path. [NFR-IO-001]
                        run_chunk(rules, strategies, seed, chunk_idx, rounds, None, 1)
                    }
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

    // Check for write errors.
    if let Some(err) = write_error.into_inner().unwrap() {
        return Err(err);
    }

    let total_rounds = merged
        .seat_accumulators
        .first()
        .map(|a| a.total_rounds)
        .unwrap_or(0);

    Ok(ExperimentResult {
        seat_accumulators: merged.seat_accumulators,
        total_rounds,
        strategy_ids,
        output_dir: None, // Set by caller
    })
}
