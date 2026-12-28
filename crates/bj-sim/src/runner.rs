use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use crate::aggregator::SeatAccumulator;
use crate::betting::Betting;
use bj_strategy::Strategy;

use crate::chunk::{try_run_chunk, ChunkResult};
use crate::collector::RoundCollector;
use crate::config::ExperimentConfig;
use crate::error::SimError;
use crate::excel_aggregator::ExcelAccumulator;
use crate::progress::Progress;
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
    /// What each seat's results are compared with, present with `excel_accumulators`. [FR-IO-012]
    pub first_plays: Option<Vec<FirstPlays>>,
    /// Output directory, if output was written.
    pub output_dir: Option<PathBuf>,
    /// Per-seat Excel accumulators, present when `excel_summary` was true. [FR-IO-008]
    pub excel_accumulators: Option<Vec<ExcelAccumulator>>,
}

/// Callback invoked after each chunk completes with collected rows.
/// Arguments: (chunk_idx, hand_rows, decision_rows, bet_rows)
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

/// What stopped a run: of the chunks that failed, the first in the run. Chunks are
/// started in order, and those under way are finished, so it does not depend on
/// the number of threads.
#[derive(Default)]
struct Failure(Mutex<Option<(u64, SimError)>>);

impl Failure {
    fn report(&self, chunk_idx: u64, error: SimError) {
        let mut first = self.0.lock().unwrap();
        if first.as_ref().is_none_or(|(chunk, _)| chunk_idx < *chunk) {
            *first = Some((chunk_idx, error));
        }
    }
}

/// `play`, with a panic turned into an error. An oracle's look-ahead has no other
/// way to report an illegal play. [FR-ENGINE-012]
fn or_panic<T>(chunk: u64, play: impl FnOnce() -> Result<T, SimError>) -> Result<T, SimError> {
    // Nothing the chunk was working on is used after a failure.
    catch_unwind(AssertUnwindSafe(play)).unwrap_or_else(|payload| {
        let text = payload.downcast_ref::<String>().cloned();
        let text = text.or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()));
        Err(SimError::Panicked { chunk, message: text.unwrap_or_else(|| "unknown reason".into()) })
    })
}

/// Run a complete experiment with rayon parallelism. [FR-RUN-006]
///
/// When `chunk_writer` is `Some`, the collector is enabled and rows are
/// passed to the callback after each chunk completes. [FR-IO-006]
pub fn run_experiment(
    config: &ExperimentConfig,
    chunk_writer: Option<&ChunkWriterFn>,
) -> Result<ExperimentResult, SimError> {
    run_experiment_with(config, chunk_writer, None)
}

/// [`run_experiment`], keeping `progress` up to date. [FR-RUN-020]
pub fn run_experiment_with(
    config: &ExperimentConfig,
    chunk_writer: Option<&ChunkWriterFn>,
    progress: Option<&Progress>,
) -> Result<ExperimentResult, SimError> {
    let resolve = || config.seats.iter().map(|seat| resolve_strategy(seat, &config.rules)).collect();
    run_strategies(config, resolve_seats(config)?, &resolve, chunk_writer, progress)
}

/// `strategies` are the seats' strategies, and `resolve` makes them again for each
/// thread, since `Box<dyn Strategy>` is Send+Clone but not Sync.
fn run_strategies(
    config: &ExperimentConfig,
    strategies: Vec<Box<dyn Strategy>>,
    resolve: &(dyn Fn() -> Result<Vec<Box<dyn Strategy>>, SimError> + Sync),
    chunk_writer: Option<&ChunkWriterFn>,
    progress: Option<&Progress>,
) -> Result<ExperimentResult, SimError> {
    let num_seats = config.seats.len();
    let wants_row_output = config.output.wants_row_output() && chunk_writer.is_some();
    let wants_excel = config.output.excel_summary;
    let sample_every = config.output.sample_every;

    let strategy_ids = strategies.iter().map(|s| s.id().to_string()).collect();
    Betting::from_config(config)?;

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
    let config_id = config.config_id;
    // Each sweep point has its own random stream; point 0 uses the master seed. [FR-RUN-010]
    let seed = crate::seed::derive_point_seed(config.seed, config.config_id);

    // An illegal play or a write error, from the parallel closure.
    let failure = Failure::default();
    if let Some(progress) = progress {
        progress.start(threads);
    }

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

    pool.broadcast(|worker| {
        let strategies = resolve().unwrap();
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

            let progress = progress.map(|p| p.chunk(worker.index()));

            let result = or_panic(chunk_idx, || {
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

                    let result = try_run_chunk(
                        rules, &strategies, &betting, seed, chunk_idx, rounds,
                        Some(&mut collector), sample_every,
                        excel_accs.as_mut(),
                        refs.as_ref(),
                        progress,
                    )?;

                    // Write collected rows via callback. [FR-IO-006]
                    if let Some(writer) = chunk_writer {
                        writer(chunk_idx, &collector.hand_rows, &collector.decision_rows, &collector.bet_rows)?;
                    }

                    Ok(ChunkResult {
                        rounds: result.rounds,
                        seat_accumulators: result.seat_accumulators,
                        excel_accumulators: excel_accs,
                    })
                } else {
                    // No row output — but may still need excel accumulators. [NFR-IO-001]
                    let result = try_run_chunk(
                        rules, &strategies, &betting, seed, chunk_idx, rounds, None, 1,
                        excel_accs.as_mut(),
                        refs.as_ref(),
                        progress,
                    )?;
                    Ok(ChunkResult {
                        rounds: result.rounds,
                        seat_accumulators: result.seat_accumulators,
                        excel_accumulators: excel_accs,
                    })
                }
            });
            match result {
                Ok(result) => merger.lock().unwrap().push(chunk_idx, result),
                Err(e) => {
                    failure.report(chunk_idx, e);
                    // Nobody starts another chunk.
                    next_chunk.store(num_chunks, Ordering::Relaxed);
                }
            }
        }
    });
    let merged = merger.into_inner().unwrap().merged;

    if let Some((_, error)) = failure.0.into_inner().unwrap() {
        return Err(error);
    }

    Ok(ExperimentResult {
        seat_accumulators: merged.seat_accumulators,
        total_rounds: merged.rounds,
        strategy_ids,
        first_plays,
        output_dir: None, // Set by caller
        excel_accumulators: merged.excel_accumulators,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{OutputConfig, OutputFormat, SeatConfig};
    use bj_core::{Action, DecisionView};
    use bj_strategy::SeatRng;
    use std::collections::HashMap;
    use std::sync::Arc;

    /// Doubles every hand, allowed or not, once it has three cards.
    #[derive(Clone)]
    struct Faulty;

    impl Strategy for Faulty {
        fn id(&self) -> &str {
            "faulty"
        }

        fn decide(&mut self, view: &DecisionView, _: &mut SeatRng) -> Action {
            if view.num_cards > 2 { Action::Double } else { Action::Hit }
        }
    }

    /// A run in which `Faulty` sits beside `neighbor`.
    fn faulty_run(neighbor: &str, threads: usize) -> (Result<ExperimentResult, SimError>, u64) {
        let text = format!(
            "[experiment]\nname = 'f'\nrounds = 100_000\nseed = 5\nchunk_rounds = 100\nthreads = {threads}\n\
             [[seats]]\nstrategy = '{neighbor}'\n[[seats]]\nstrategy = 'book_card'\n[output]\nhands = 'csv'\n"
        );
        let config = ExperimentConfig::from_toml(&text).unwrap();
        let resolve = || {
            let neighbor = resolve_strategy(&config.seats[0], &config.rules)?;
            Ok(vec![neighbor, Box::new(Faulty) as Box<dyn Strategy>])
        };
        let written = Arc::new(AtomicU64::new(0));
        let count = written.clone();
        let writer = move |_: u64, _: &[HandRow], _: &[DecisionRow], _: &[BetRow]| {
            count.fetch_add(1, Ordering::Relaxed);
            Ok(())
        };
        let result = run_strategies(&config, resolve().unwrap(), &resolve, Some(&writer), None);
        (result, written.load(Ordering::Relaxed))
    }

    /// The error names the strategy, the hand and the play, whatever the number of
    /// threads, and the rest of the run is not played. [FR-ENGINE-012]
    #[test]
    fn an_illegal_play_stops_the_run() {
        let messages: Vec<String> = [1, 4]
            .into_iter()
            .map(|threads| {
                let (result, written) = faulty_run("book_card", threads);
                assert!(written < 10, "{written} chunks were finished");
                result.unwrap_err().to_string()
            })
            .collect();
        assert_eq!(messages[0], messages[1]);
        for part in ["strategy faulty at seat 1", "chose Double", "allowed: Hit, Stand", "chunk 0, round "] {
            assert!(messages[0].contains(part), "{}", messages[0]);
        }
    }

    /// Also when only an oracle's look-ahead asks for it. [FR-ENGINE-012]
    #[test]
    fn an_illegal_play_in_a_look_ahead_stops_the_run() {
        for seat in ["oracle_shoe'\nobjective = 'round", "oracle_shoe'\nobjective = 'shoe"] {
            let message = faulty_run(seat, 2).0.unwrap_err().to_string();
            for part in ["strategy faulty at seat 1", "chose Double", "look-ahead", "chunk 0, round "] {
                assert!(message.contains(part), "{message}");
            }
        }
    }

    /// Counted while the run goes on, and complete at its end. [FR-RUN-020]
    #[test]
    fn progress_reaches_the_rounds_of_the_run() {
        for bankroll in ["", "[bankroll]\nunits = 5\nsession_rounds = 50\n"] {
            let text = format!(
                "[experiment]\nname = 'p'\nrounds = 2350\nseed = 5\nchunk_rounds = 100\nthreads = 3\n\
                 {bankroll}[[seats]]\nstrategy = 'book_card'\n"
            );
            let config = ExperimentConfig::from_toml(&text).unwrap();
            let progress = Progress::default();
            assert_eq!(progress.rounds(), 0);
            let result = run_experiment_with(&config, None, Some(&progress)).unwrap();
            assert_eq!(progress.rounds(), 2350);
            assert_eq!(result.total_rounds < 2350, !bankroll.is_empty());
        }
    }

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
