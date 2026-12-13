use std::collections::HashMap;
use std::path::Path;

use serde::Deserialize;

use bj_core::Rules;

use crate::error::SimError;

/// Top-level experiment configuration parsed from TOML. [FR-RUN-001]
#[derive(Debug, Clone)]
pub struct ExperimentConfig {
    pub name: String,
    pub rounds: u64,
    pub seed: u64,
    pub chunk_rounds: u64,
    pub threads: usize,
    pub rules: Rules,
    pub seats: Vec<SeatConfig>,
    pub output: OutputConfig,
}

/// Per-seat configuration.
#[derive(Debug, Clone)]
pub struct SeatConfig {
    pub strategy: String,
    pub params: HashMap<String, toml::Value>,
}

/// Output configuration (mostly deferred to M4).
#[derive(Debug, Clone)]
pub struct OutputConfig {
    pub dir: Option<String>,
}

// --- Raw TOML structs ---

#[derive(Deserialize)]
struct RawConfig {
    experiment: RawExperiment,
    #[serde(default)]
    rules: Option<toml::Value>,
    #[serde(default)]
    seats: Option<Vec<RawSeat>>,
    #[serde(default)]
    output: Option<RawOutput>,
    #[serde(default)]
    sweep: Option<toml::Value>,
}

#[derive(Deserialize)]
struct RawExperiment {
    name: String,
    rounds: u64,
    seed: u64,
    #[serde(default = "default_chunk_rounds")]
    chunk_rounds: u64,
    #[serde(default)]
    threads: usize,
}

fn default_chunk_rounds() -> u64 {
    10_000
}

#[derive(Deserialize)]
struct RawSeat {
    strategy: String,
    #[serde(flatten)]
    params: HashMap<String, toml::Value>,
}

#[derive(Deserialize)]
struct RawOutput {
    dir: Option<String>,
}

impl ExperimentConfig {
    /// Parse an experiment config from TOML text. [FR-RUN-001]
    pub fn from_toml(text: &str) -> Result<Self, SimError> {
        let raw: RawConfig = toml::from_str(text)?;

        if raw.sweep.is_some() {
            return Err(SimError::Config("sweep section is not yet implemented".into()));
        }

        // Parse rules: start from defaults, overlay TOML values.
        let mut rules = match raw.rules {
            Some(val) => {
                // Merge defaults with TOML overrides by deserializing into Rules
                // after merging with default TOML representation.
                let default_val = toml::Value::try_from(Rules::default())
                    .map_err(|e| SimError::Config(format!("internal default serialization: {e}")))?;
                let merged = merge_toml_tables(default_val, val);
                merged
                    .try_into::<Rules>()
                    .map_err(|e| SimError::Config(format!("rules: {e}")))?
            }
            None => Rules::default(),
        };

        // Parse seats.
        let seats_raw = raw.seats.unwrap_or_default();
        if seats_raw.is_empty() {
            return Err(SimError::Config("at least one [[seats]] entry is required".into()));
        }
        if seats_raw.len() > 7 {
            return Err(SimError::Config(format!(
                "max 7 seats, got {}",
                seats_raw.len()
            )));
        }

        // Set seat count from [[seats]] array length.
        rules.seats = seats_raw.len() as u8;
        rules.validate()?;

        let seats: Vec<SeatConfig> = seats_raw
            .into_iter()
            .map(|s| SeatConfig {
                strategy: s.strategy,
                params: s.params,
            })
            .collect();

        let output = match raw.output {
            Some(o) => OutputConfig { dir: o.dir },
            None => OutputConfig { dir: None },
        };

        let exp = raw.experiment;
        if exp.rounds == 0 {
            return Err(SimError::Config("rounds must be > 0".into()));
        }
        if exp.chunk_rounds == 0 {
            return Err(SimError::Config("chunk_rounds must be > 0".into()));
        }

        Ok(ExperimentConfig {
            name: exp.name,
            rounds: exp.rounds,
            seed: exp.seed,
            chunk_rounds: exp.chunk_rounds,
            threads: exp.threads,
            rules,
            seats,
            output,
        })
    }

    /// Parse from a TOML file path. [FR-RUN-001]
    pub fn from_file(path: &Path) -> Result<Self, SimError> {
        let text = std::fs::read_to_string(path)?;
        Self::from_toml(&text)
    }
}

/// Merge two TOML values, with `overlay` taking priority over `base`.
fn merge_toml_tables(base: toml::Value, overlay: toml::Value) -> toml::Value {
    match (base, overlay) {
        (toml::Value::Table(mut base_map), toml::Value::Table(overlay_map)) => {
            for (k, v) in overlay_map {
                let merged = match base_map.remove(&k) {
                    Some(base_v) => merge_toml_tables(base_v, v),
                    None => v,
                };
                base_map.insert(k, merged);
            }
            toml::Value::Table(base_map)
        }
        (_base, overlay) => overlay,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_minimal() {
        let toml = r#"
[experiment]
name = "test"
rounds = 1000
seed = 42

[[seats]]
strategy = "book_card"
"#;
        let cfg = ExperimentConfig::from_toml(toml).unwrap();
        assert_eq!(cfg.name, "test");
        assert_eq!(cfg.rounds, 1000);
        assert_eq!(cfg.seed, 42);
        assert_eq!(cfg.chunk_rounds, 10_000);
        assert_eq!(cfg.seats.len(), 1);
        assert_eq!(cfg.rules.seats, 1);
        assert_eq!(cfg.rules.decks, 6); // default
    }

    #[test]
    fn parse_with_rules_override() {
        let toml = r#"
[experiment]
name = "test"
rounds = 1000
seed = 42

[rules]
decks = 8
dealer_hits_soft_17 = true

[[seats]]
strategy = "book_card"
"#;
        let cfg = ExperimentConfig::from_toml(toml).unwrap();
        assert_eq!(cfg.rules.decks, 8);
        assert!(cfg.rules.dealer_hits_soft_17);
        // Defaults preserved
        assert_eq!(cfg.rules.blackjack_payout, 1.5);
    }

    #[test]
    fn reject_zero_rounds() {
        let toml = r#"
[experiment]
name = "test"
rounds = 0
seed = 42

[[seats]]
strategy = "book_card"
"#;
        assert!(ExperimentConfig::from_toml(toml).is_err());
    }

    #[test]
    fn reject_no_seats() {
        let toml = r#"
[experiment]
name = "test"
rounds = 1000
seed = 42
"#;
        assert!(ExperimentConfig::from_toml(toml).is_err());
    }

    #[test]
    fn reject_sweep() {
        let toml = r#"
[experiment]
name = "test"
rounds = 1000
seed = 42

[[seats]]
strategy = "book_card"

[sweep]
foo = "bar"
"#;
        let err = ExperimentConfig::from_toml(toml).unwrap_err();
        assert!(err.to_string().contains("not yet implemented"));
    }

    #[test]
    fn seat_params_captured() {
        let toml = r#"
[experiment]
name = "test"
rounds = 1000
seed = 42

[[seats]]
strategy = "noisy"
base = "book_card"
error_rate = 0.1
"#;
        let cfg = ExperimentConfig::from_toml(toml).unwrap();
        assert_eq!(cfg.seats[0].strategy, "noisy");
        assert!(cfg.seats[0].params.contains_key("base"));
        assert!(cfg.seats[0].params.contains_key("error_rate"));
    }
}
