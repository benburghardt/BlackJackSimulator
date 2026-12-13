use serde::{Deserialize, Serialize};

use crate::config::ExperimentConfig;
use crate::runner::ExperimentResult;

/// Experiment manifest for JSON output. [FR-RUN-007]
#[derive(Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub experiment: ManifestExperiment,
    pub timing: ManifestTiming,
    pub seats: Vec<ManifestSeat>,
    pub software_version: String,
    /// Original TOML config text, stored for replay. [FR-IO-005]
    #[serde(default)]
    pub config_toml: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ManifestExperiment {
    pub name: String,
    pub seed: u64,
    pub rounds: u64,
    pub chunk_size: u64,
    pub threads: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ManifestTiming {
    pub start: String,
    pub end: String,
    pub wall_clock_secs: f64,
    pub throughput_seat_rounds_per_sec: f64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ManifestSeat {
    pub index: usize,
    pub strategy_id: String,
    pub mean_net: f64,
    pub std_dev: f64,
    pub ci_95_lower: f64,
    pub ci_95_upper: f64,
    pub total_rounds: u64,
    pub total_hands: u64,
}

impl Manifest {
    /// Build a manifest from config, result, and timing info. [FR-RUN-007]
    pub fn build(
        config: &ExperimentConfig,
        result: &ExperimentResult,
        start: chrono::DateTime<chrono::Utc>,
        end: chrono::DateTime<chrono::Utc>,
        threads_used: usize,
        config_toml: String,
    ) -> Self {
        let wall_secs = (end - start).num_milliseconds() as f64 / 1000.0;
        let seat_rounds = result.total_rounds as f64 * config.seats.len() as f64;
        let throughput = if wall_secs > 0.0 {
            seat_rounds / wall_secs
        } else {
            0.0
        };

        let seats: Vec<ManifestSeat> = result
            .seat_accumulators
            .iter()
            .enumerate()
            .map(|(i, acc)| {
                let ci_half = acc.net.ci_95_half();
                ManifestSeat {
                    index: i,
                    strategy_id: result.strategy_ids[i].clone(),
                    mean_net: acc.net.mean,
                    std_dev: acc.net.std_dev(),
                    ci_95_lower: acc.net.mean - ci_half,
                    ci_95_upper: acc.net.mean + ci_half,
                    total_rounds: acc.total_rounds,
                    total_hands: acc.total_hands,
                }
            })
            .collect();

        Manifest {
            experiment: ManifestExperiment {
                name: config.name.clone(),
                seed: config.seed,
                rounds: config.rounds,
                chunk_size: config.chunk_rounds,
                threads: threads_used,
            },
            timing: ManifestTiming {
                start: start.to_rfc3339(),
                end: end.to_rfc3339(),
                wall_clock_secs: wall_secs,
                throughput_seat_rounds_per_sec: throughput,
            },
            seats,
            software_version: env!("CARGO_PKG_VERSION").to_string(),
            config_toml,
        }
    }

    /// Parse a manifest from JSON text. [FR-IO-005]
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    /// Serialize to pretty JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("manifest serialization cannot fail")
    }
}
