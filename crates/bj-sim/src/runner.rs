use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use crate::aggregator::SeatAccumulator;
use crate::betting::Betting;
use crate::chunk::{run_chunk, ChunkResult};
use crate::collector::RoundCollector;
use crate::config::ExperimentConfig;
use crate::error::SimError;
use crate::excel_aggregator::ExcelAccumulator;
use crate::manifest::ManifestModel;
use crate::reference::{FirstPlays, ReferenceCharts};
use crate::resolve::{resolve_seats, resolve_strategy};
use crate::rows::{BetRow, DecisionRow, HandRow};

/// Final result of an experiment run. [FR-RUN-006]
#[derive(Debug, Clone)]
pub struct ExperimentResult {
    pub seat_accumulators: Vec<SeatAccumulator>,
    /// Rounds dealt. With a bankroll this can be fewer than configured, and a
    /// ruined seat plays fewer still. [FR-BET-006]
    pub total_rounds: u64,
    pub strategy_ids: Vec<String>,
    /// The trained model each seat plays, if any. [FR-STRAT-030]
    pub models: Vec<Option<ManifestModel>>,
    /// The trained model each seat bets by, if any. [FR-BET-013]
    pub bet_models: Vec<Option<ManifestModel>>,
    /// What each seat's results are compared with, present with `excel_accumulators`. [FR-IO-012]
    pub first_plays: Option<Vec<FirstPlays>>,
    /// Output directory, if output was written.
    pub output_dir: Option<PathBuf>,
    /// Per-seat Excel accumulators, present when `excel_summary` was true. [FR-IO-008]
    pub excel_accumulators: Option<Vec<ExcelAccumulator>>,
}

/// Callback invoked after each chunk completes with collected rows.
/// Arguments: (chunk_idx, hand_rows, decision_rows)
pub type ChunkWriterFn = dyn Fn(u64, &[HandRow], &[DecisionRow], &[BetRow]) -> Result<(), SimError> + Send + Sync;

/// Merges chunk results in chunk order, whatever order they finish in.
/// [NFR-RUN-002]
struct OrderedMerge {
    merged: ChunkResult,
    next: u64,
    /// Finished chunks whose predecessors are still running; about one per
    /// thread, since chunks are handed out in order.
    waiting: BTreeMap<u64, ChunkResult>,
}

impl OrderedMerge {
    fn push(&mut self, chunk_idx: u64, result: ChunkResult) {
        self.waiting.insert(chunk_idx, result);
        while let Some(result) = self.waiting.remove(&self.next) {
            self.merged.merge(&result);
            self.next += 1;
        }
    }
}

impl ChunkResult {
    fn merge(&mut self, other: &ChunkResult) {
        self.rounds += other.rounds;
        for (a, b) in self.seat_accumulators.iter_mut().zip(&other.seat_accumulators) {
            a.merge(b);
        }
        if let (Some(a), Some(b)) = (&mut self.excel_accumulators, &other.excel_accumulators) {
            for (a, b) in a.iter_mut().zip(b) {
                a.merge(b);
            }
        }
    }
}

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

    // Resolved here to validate and get IDs, and again in each thread, since
    // Box<dyn Strategy> is Send+Clone but not Sync.
    let strategies = resolve_seats(config)?;
    let strategy_ids = strategies.iter().map(|s| s.id().to_string()).collect();
    let models = strategies.iter().map(|s| s.model().map(ManifestModel::from)).collect();
    let bet_models = Betting::from_config(config)?.models().map(|m| m.map(ManifestModel::from)).collect();

    // Determine which seats are explore strategies (for action_ev accumulation). [FR-IO-012]
    let is_explore: Vec<bool> = config
        .seats
        .iter()
        .map(|seat| seat.strategy == "explore")
        .collect();

    // Reference charts for the collector's columns and the agreement rates. A run
    // that writes neither does not compute them. [FR-IO-007] [FR-IO-017] [FR-IO-018]
    let refs = (wants_row_output || wants_excel).then(|| ReferenceCharts::for_rules(&config.rules));

    let first_plays = refs
        .as_ref()
        .filter(|_| wants_excel)
        .map(|refs| {
            let seats = config.seats.iter().zip(&strategies);
            seats.map(|(seat, s)| FirstPlays::new(seat, s.as_ref(), &config.rules, refs)).collect()
        })
        .transpose()?;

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
    // Threads take the chunks in order and results are merged in chunk order:
    // float sums depend on the order of merging, so letting the schedule decide
    // it would change the last digits from run to run. [NFR-RUN-002]
    let next_chunk = AtomicU64::new(0);
    let empty = ChunkResult {
        rounds: 0,
        seat_accumulators: (0..num_seats).map(|_| SeatAccumulator::new()).collect(),
        excel_accumulators: wants_excel
            .then(|| is_explore.iter().map(|&is_exp| ExcelAccumulator::new(is_exp)).collect()),
    };
    let merger = Mutex::new(OrderedMerge { merged: empty, next: 0, waiting: BTreeMap::new() });

    pool.broadcast(|_| {
        // Each thread resolves its own strategies to avoid a Sync requirement.
        let strategies: Vec<_> =
            seats.iter().map(|seat| resolve_strategy(seat, rules).unwrap()).collect();
        let betting = Betting::from_config(config).unwrap();

        loop {
            let chunk_idx = next_chunk.fetch_add(1, Ordering::Relaxed);
            if chunk_idx >= num_chunks {
                break;
            }
            let rounds = if chunk_idx == num_full_chunks && remainder > 0 {
                remainder
            } else {
                chunk_rounds
            };

            let result = {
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
                        refs.clone().unwrap(),
                        shoe_size,
                    )
                    .with_config_id(config_id);
                    if config.output.hands.is_none() {
                        collector = collector.without_hands();
                    }
                    if config.output.counter_ev {
                        collector = collector.with_counter_ev(rules);
                    }
                    // [FR-IO-030]
                    if !config.output.bets.is_none() {
                        collector = collector.with_bets(config.output.round_ev.then_some(rules));
                        if config.output.hands.is_none() && config.output.decisions.is_none() {
                            collector = collector.without_decisions();
                        }
                    }

                    let result = run_chunk(
                        rules, &strategies, &betting, seed, chunk_idx, rounds,
                        Some(&mut collector), sample_every,
                        excel_accs.as_mut(),
                        refs.as_ref(),
                    );

                    // Write collected rows via callback. [FR-IO-006]
                    if let Some(writer) = chunk_writer {
                        if let Err(e) = writer(chunk_idx, &collector.hand_rows, &collector.decision_rows, &collector.bet_rows) {
                            let mut err = write_error.lock().unwrap();
                            if err.is_none() {
                                *err = Some(e);
                            }
                        }
                    }

                    ChunkResult {
                        rounds: result.rounds,
                        seat_accumulators: result.seat_accumulators,
                        excel_accumulators: excel_accs,
                    }
                } else {
                    // No row output — but may still need excel accumulators. [NFR-IO-001]
                    let result = run_chunk(
                        rules, &strategies, &betting, seed, chunk_idx, rounds, None, 1,
                        excel_accs.as_mut(),
                        refs.as_ref(),
                    );
                    ChunkResult {
                        rounds: result.rounds,
                        seat_accumulators: result.seat_accumulators,
                        excel_accumulators: excel_accs,
                    }
                }
            };
            merger.lock().unwrap().push(chunk_idx, result);
        }
    });
    let merged = merger.into_inner().unwrap().merged;

    // Check for write errors.
    if let Some(err) = write_error.into_inner().unwrap() {
        return Err(err);
    }

    Ok(ExperimentResult {
        seat_accumulators: merged.seat_accumulators,
        total_rounds: merged.rounds,
        strategy_ids,
        models,
        bet_models,
        first_plays,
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
            bets: OutputFormat::None,
            sample_every: 1,
            excel_summary: false,
            events_jsonl_rounds: 0,
            counter_ev: false,
            round_ev: false,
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
            betting: Default::default(),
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
            betting: Default::default(),
            output: test_output_config(),
        };
        let result = run_experiment(&config, None).unwrap();
        assert_eq!(result.total_rounds, 10);
    }
}
