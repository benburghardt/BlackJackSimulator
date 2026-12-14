use std::path::PathBuf;
use std::sync::Mutex;

use rayon::prelude::*;

use bj_strategy::book_card;

use crate::aggregator::SeatAccumulator;
use crate::chunk::{run_chunk, ChunkResult};
use crate::collector::RoundCollector;
use crate::config::ExperimentConfig;
use crate::error::SimError;
use crate::excel_aggregator::ExcelAccumulator;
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
    /// Per-seat Excel accumulators, present when `excel_summary` was true. [FR-IO-008]
    pub excel_accumulators: Option<Vec<ExcelAccumulator>>,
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
    let wants_row_output = config.output.wants_row_output() && chunk_writer.is_some();
    let wants_excel = config.output.excel_summary;
    let sample_every = config.output.sample_every;

    // Resolve strategies once to validate and get IDs, then resolve per-chunk
    // since Box<dyn Strategy> is Send+Clone but not Sync.
    let strategy_ids: Vec<String> = config
        .seats
        .iter()
        .map(|seat| {
            let s = resolve_strategy(seat, &config.rules)?;
            Ok(s.id().to_string())
        })
        .collect::<Result<Vec<_>, SimError>>()?;

    // Validate: at most one oracle_shoe per table. [FR-STRAT-016]
    let oracle_shoe_count = strategy_ids.iter().filter(|id| *id == "oracle_shoe").count();
    if oracle_shoe_count > 1 {
        return Err(SimError::Config(
            "at most one oracle_shoe seat per table (nested oracles recurse without end)".into(),
        ));
    }

    // Determine which seats are explore strategies (for action_ev accumulation). [FR-IO-012]
    let is_explore: Vec<bool> = config
        .seats
        .iter()
        .map(|seat| seat.strategy == "explore")
        .collect();

    // Resolve book_card chart once for the collector's reference column [FR-IO-007]
    // and for book agreement tracking when excel is enabled.
    let book_chart = if wants_row_output || wants_excel { Some(book_card()) } else { None };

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
    let config_id = config.config_id;
    // Each sweep point has its own random stream; point 0 uses the master seed. [FR-RUN-010]
    let seed = crate::seed::derive_point_seed(config.seed, config.config_id);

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
                        .map(|seat| resolve_strategy(seat, rules).unwrap())
                        .collect::<Vec<_>>()
                },
                |strategies, chunk_idx| {
                    let rounds = if chunk_idx == num_full_chunks && remainder > 0 {
                        remainder
                    } else {
                        chunk_rounds
                    };

                    // Create per-chunk excel accumulators when needed. [FR-IO-008]
                    let mut excel_accs: Option<Vec<ExcelAccumulator>> = if wants_excel {
                        Some(
                            is_explore
                                .iter()
                                .map(|&is_exp| ExcelAccumulator::new(is_exp))
                                .collect(),
                        )
                    } else {
                        None
                    };

                    if wants_row_output {
                        // Create collector for this chunk.
                        let mut collector = RoundCollector::new(
                            chunk_idx as u32,
                            book_chart.clone().unwrap(),
                            rules.double_after_split,
                            shoe_size,
                        )
                        .with_config_id(config_id);

                        let result = run_chunk(
                            rules, strategies, seed, chunk_idx, rounds,
                            Some(&mut collector), sample_every,
                            excel_accs.as_mut(),
                            book_chart.as_ref(),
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

                        ChunkResult {
                            seat_accumulators: result.seat_accumulators,
                            excel_accumulators: excel_accs,
                        }
                    } else {
                        // No row output — but may still need excel accumulators. [NFR-IO-001]
                        let result = run_chunk(
                            rules, strategies, seed, chunk_idx, rounds, None, 1,
                            excel_accs.as_mut(),
                            book_chart.as_ref(),
                        );
                        ChunkResult {
                            seat_accumulators: result.seat_accumulators,
                            excel_accumulators: excel_accs,
                        }
                    }
                },
            )
            .reduce(
                || ChunkResult {
                    seat_accumulators: (0..num_seats)
                        .map(|_| SeatAccumulator::new())
                        .collect(),
                    excel_accumulators: if wants_excel {
                        Some(
                            is_explore
                                .iter()
                                .map(|&is_exp| ExcelAccumulator::new(is_exp))
                                .collect(),
                        )
                    } else {
                        None
                    },
                },
                |mut a, b| {
                    for (acc_a, acc_b) in
                        a.seat_accumulators.iter_mut().zip(b.seat_accumulators.iter())
                    {
                        acc_a.merge(acc_b);
                    }
                    if let (Some(ref mut ea), Some(ref eb)) =
                        (&mut a.excel_accumulators, &b.excel_accumulators)
                    {
                        for (ea_seat, eb_seat) in ea.iter_mut().zip(eb.iter()) {
                            ea_seat.merge(eb_seat);
                        }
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
        excel_accumulators: merged.excel_accumulators,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{OutputConfig, OutputFormat, SeatConfig};
    use std::collections::HashMap;

    fn test_output_config() -> OutputConfig {
        OutputConfig {
            dir: None,
            hands: OutputFormat::None,
            decisions: OutputFormat::None,
            sample_every: 1,
            excel_summary: false,
            events_jsonl_rounds: 0,
        }
    }

    #[test]
    fn reject_multiple_oracle_shoe() {
        let config = ExperimentConfig {
            name: "test".into(),
            rules: bj_core::Rules { seats: 2, ..Default::default() },
            seats: vec![
                SeatConfig { strategy: "oracle_shoe".into(), params: HashMap::new() },
                SeatConfig { strategy: "oracle_shoe".into(), params: HashMap::new() },
            ],
            rounds: 100,
            seed: 42,
            config_id: 0,
            threads: 1,
            chunk_rounds: 100,
            output: test_output_config(),
        };
        let err = run_experiment(&config, None).unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("oracle_shoe"), "error should mention oracle_shoe: {msg}");
    }

    #[test]
    fn allow_single_oracle_shoe() {
        let config = ExperimentConfig {
            name: "test".into(),
            rules: bj_core::Rules { seats: 1, ..Default::default() },
            seats: vec![
                SeatConfig { strategy: "oracle_shoe".into(), params: HashMap::new() },
            ],
            rounds: 10,
            seed: 42,
            config_id: 0,
            threads: 1,
            chunk_rounds: 10,
            output: test_output_config(),
        };
        let result = run_experiment(&config, None).unwrap();
        assert_eq!(result.total_rounds, 10);
    }
}
