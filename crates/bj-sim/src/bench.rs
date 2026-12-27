//! How fast a strategy plays. [FR-RUN-016]

use std::time::{Duration, Instant};

use crate::config::ExperimentConfig;
use crate::error::SimError;
use crate::model_file::{is_model_path, load_model};
use crate::runner::run_experiment;

/// The conditions of `NFR-RUN-001`.
const CONFIG: &str = r#"
[experiment]
name = "bench"
rounds = 1_000
seed = 42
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

const RULES_SUMMARY: &str = "6 decks, H17, late surrender";

#[derive(Debug, Clone, Copy)]
pub struct BenchResult {
    pub rounds: u64,
    pub elapsed: Duration,
    /// The rules played, in words.
    pub rules: &'static str,
}

impl BenchResult {
    pub fn rounds_per_sec(&self) -> f64 {
        self.rounds as f64 / self.elapsed.as_secs_f64()
    }
}

/// Time one seat playing `strategy` on one thread, for at least `at_least`.
///
/// Strategies differ in speed by a factor of a thousand, so the run grows until
/// it is long enough. Only that last run counts: the earlier ones also pay for
/// charts and tables that are built once per process.
pub fn measure(strategy: &str, at_least: Duration) -> Result<BenchResult, SimError> {
    let mut config = ExperimentConfig::from_toml(CONFIG)?;
    config.seats[0].strategy = strategy.to_string();
    let mut rules = RULES_SUMMARY;
    // A model plays no rules but its own. [FR-STRAT-029]
    if is_model_path(strategy) {
        config.rules = bj_core::Rules { seats: 1, ..load_model(strategy)?.rules.clone() };
        rules = "the model's own rules";
    }
    loop {
        let start = Instant::now();
        let rounds = run_experiment(&config, None)?.total_rounds;
        let elapsed = start.elapsed();
        if elapsed >= at_least {
            return Ok(BenchResult { rounds, elapsed, rules });
        }
        let short_by = at_least.as_secs_f64() / elapsed.as_secs_f64().max(1e-6);
        config.rounds = (rounds as f64 * (1.2 * short_by).clamp(2.0, 100.0)) as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [FR-RUN-016]
    #[test]
    fn measures_any_strategy_for_long_enough() {
        let at_least = Duration::from_millis(30);
        for strategy in ["book_card", "illustrious_18", "oracle_hole"] {
            let result = measure(strategy, at_least).unwrap();
            assert!(result.elapsed >= at_least && result.rounds >= 1_000, "{strategy}: {result:?}");
            let rate = result.rounds as f64 / result.elapsed.as_secs_f64();
            assert_eq!(result.rounds_per_sec(), rate);
        }
    }

    /// [FR-RUN-016]
    #[test]
    fn rejects_an_unknown_strategy() {
        let error = measure("nobody", Duration::ZERO).unwrap_err().to_string();
        assert!(error.contains("unknown strategy"), "{error}");
    }
}
