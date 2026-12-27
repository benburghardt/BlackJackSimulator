use std::collections::BTreeMap;

use bj_strategy::{BetModel, TrainedModel};
use serde::{Deserialize, Serialize};

use crate::aggregator::Estimate;
use crate::config::ExperimentConfig;
use crate::error::SimError;
use crate::runner::ExperimentResult;
use crate::seed::CHUNK_SEEDING;

/// Experiment manifest for JSON output. [FR-RUN-007]
#[derive(Debug, Serialize, Deserialize)]
pub struct Manifest {
    /// The same in every row of the run, and at every point of a sweep. Empty when
    /// the run was not started by `bj_io::run`. [FR-IO-023]
    #[serde(default)]
    pub run_id: String,
    /// The commit the simulator was built from, with `-dirty` after it if its
    /// sources had been changed since, or `unknown`. [FR-RUN-019]
    #[serde(default = "unknown_commit")]
    pub git_commit: String,
    pub experiment: ManifestExperiment,
    pub timing: ManifestTiming,
    pub seats: Vec<ManifestSeat>,
    pub software_version: String,
    /// The `CHUNK_SEEDING` of the run. Older manifests lack it. [FR-IO-005]
    #[serde(default = "first_seeding")]
    pub chunk_seeding: u32,
    /// Swept keys and their values at this point; empty without a sweep. [FR-RUN-011]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sweep_params: Vec<ManifestSweepParam>,
    /// Original TOML config text, stored for replay. [FR-IO-005]
    #[serde(default)]
    pub config_toml: String,
}

fn first_seeding() -> u32 {
    1
}

fn unknown_commit() -> String {
    "unknown".into()
}

/// One swept key at a sweep point. Value is the TOML rendering. [FR-RUN-011]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestSweepParam {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ManifestExperiment {
    pub name: String,
    /// Master seed from the config. The point's streams derive from this and
    /// `config_id`. [FR-RUN-010]
    pub seed: u64,
    /// Sweep point index; 0 without a sweep. [FR-RUN-010]
    #[serde(default)]
    pub config_id: u32,
    pub rounds: u64,
    /// What one unit is worth, for display. Amounts here stay in units.
    /// [FR-BET-010]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dollars_per_unit: Option<f64>,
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
    /// The seat's options as configured, which with `strategy_id` say how it
    /// chose its actions. [FR-IO-020]
    #[serde(default)]
    pub params: BTreeMap<String, toml::Value>,
    /// [FR-STRAT-030]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ManifestModel>,
    /// What its trained bettor bets by. [FR-BET-013]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bet_model: Option<ManifestModel>,
    pub mean_net: f64,
    pub std_dev: f64,
    pub ci_95_lower: f64,
    pub ci_95_upper: f64,
    pub total_rounds: u64,
    pub total_hands: u64,
    /// Shoes played to the cut card, and the net of one. 0 in manifests written
    /// before these were recorded. [FR-STRAT-025]
    #[serde(default)]
    pub total_shoes: u64,
    #[serde(default)]
    pub mean_net_per_shoe: f64,
    #[serde(default)]
    pub ci_95_lower_per_shoe: f64,
    #[serde(default)]
    pub ci_95_upper_per_shoe: f64,
    /// Units per round, before doubles, splits and insurance. [FR-BET-009]
    #[serde(default)]
    pub mean_initial_bet: f64,
    /// Total net over total initial bets. Absent for a seat that never played,
    /// like the results below when they do not apply. [FR-BET-009]
    #[serde(default)]
    pub return_per_initial_bet: Option<Estimate>,
    #[serde(default)]
    pub n0: Option<Estimate>,
    #[serde(default)]
    pub score: Option<Estimate>,
    /// Absent without a bankroll. [FR-BET-009]
    #[serde(default)]
    pub sessions: Option<ManifestSessions>,
}

/// A trained model that a seat played, itself or as the base of a wrapper, or bet by.
/// [FR-STRAT-030]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManifestModel {
    pub name: String,
    pub file: String,
    /// Of the file's bytes.
    pub sha256: String,
}

impl From<&BetModel> for ManifestModel {
    fn from(model: &BetModel) -> Self {
        Self { name: model.name.clone(), file: model.file.clone(), sha256: model.sha256.clone() }
    }
}

impl From<&TrainedModel> for ManifestModel {
    fn from(model: &TrainedModel) -> Self {
        Self { name: model.name.clone(), file: model.file.clone(), sha256: model.sha256.clone() }
    }
}

/// A seat's bankroll sessions, amounts in units. [FR-BET-009]
#[derive(Debug, Serialize, Deserialize)]
pub struct ManifestSessions {
    pub count: u64,
    /// Less than the session length when seats go broke.
    pub mean_rounds: f64,
    pub risk_of_ruin: Estimate,
    pub mean_drawdown: Estimate,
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
        let seat_rounds = result.seat_accumulators.iter().map(|a| a.total_rounds).sum::<u64>() as f64;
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
                let ci_half = acc.mean_net_ci_half();
                let shoe_ci_half = acc.shoe_net.ci_95_half();
                ManifestSeat {
                    index: i,
                    strategy_id: result.strategy_ids[i].clone(),
                    params: config.seats[i].params.clone().into_iter().collect(),
                    model: result.models[i].clone(),
                    bet_model: result.bet_models[i].clone(),
                    mean_net: acc.net.mean,
                    std_dev: acc.net.std_dev(),
                    ci_95_lower: acc.net.mean - ci_half,
                    ci_95_upper: acc.net.mean + ci_half,
                    total_rounds: acc.total_rounds,
                    total_hands: acc.total_hands,
                    total_shoes: acc.shoe_net.count,
                    mean_net_per_shoe: acc.shoe_net.mean,
                    ci_95_lower_per_shoe: acc.shoe_net.mean - shoe_ci_half,
                    ci_95_upper_per_shoe: acc.shoe_net.mean + shoe_ci_half,
                    mean_initial_bet: acc.mean_initial_bet(),
                    return_per_initial_bet: acc.return_per_initial_bet(),
                    n0: acc.n0(),
                    score: acc.score(),
                    sessions: acc.sessions.risk_of_ruin().zip(acc.sessions.mean_drawdown()).map(
                        |(risk_of_ruin, mean_drawdown)| ManifestSessions {
                            count: acc.sessions.count(),
                            mean_rounds: acc.sessions.per_round.x / acc.sessions.count() as f64,
                            risk_of_ruin,
                            mean_drawdown,
                        },
                    ),
                }
            })
            .collect();

        Manifest {
            run_id: String::new(),
            git_commit: unknown_commit(),
            experiment: ManifestExperiment {
                name: config.name.clone(),
                seed: config.seed,
                config_id: config.config_id,
                rounds: config.rounds,
                dollars_per_unit: config.betting.dollars_per_unit,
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
            chunk_seeding: CHUNK_SEEDING,
            sweep_params: Vec::new(),
            config_toml,
        }
    }

    /// Parse a manifest from JSON text. [FR-IO-005]
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    /// The config that regenerates this run's rounds. The stored TOML already
    /// carries any overrides; `config_id` selects the sweep point's random
    /// stream. [FR-IO-005] [FR-RUN-010]
    pub fn config(&self) -> Result<ExperimentConfig, SimError> {
        if self.config_toml.is_empty() {
            return Err(SimError::Config(
                "the manifest stores no config, so its rounds cannot be replayed".into(),
            ));
        }
        if self.chunk_seeding != CHUNK_SEEDING {
            return Err(SimError::Config(
                "this run was written by a version of bjsim that turned its seed into other cards, so its \
                 rounds cannot be dealt again; its result tables and its events.jsonl are still good"
                    .into(),
            ));
        }
        let mut config = ExperimentConfig::from_toml(&self.config_toml)?;
        config.config_id = self.experiment.config_id;
        Ok(config)
    }

    /// Serialize to pretty JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("manifest serialization cannot fail")
    }
}
