use thiserror::Error;

/// Errors that can occur during simulation setup or execution.
#[derive(Debug, Error)]
pub enum SimError {
    // [FR-RUN-001]
    #[error("config error: {0}")]
    Config(String),

    // [FR-RUN-001]
    #[error("TOML parse error: {0}")]
    Toml(#[from] toml::de::Error),

    // [FR-RUN-002]
    #[error("strategy resolution error: {0}")]
    Strategy(String),

    #[error("rules validation error: {0}")]
    Rules(#[from] bj_core::BjError),

    #[error("chart load error: {0}")]
    ChartLoad(#[from] bj_strategy::loader::ChartLoadError),

    // [FR-VIZ-012]
    #[error("{} file {chart} was not found in {}", if chart.ends_with(".json") { "model" } else { "chart" }, folders.join(", "))]
    ChartNotFound { chart: String, folders: Vec<String> },

    // [FR-STRAT-028]
    #[error("model file {file}: {why}")]
    Model { file: String, why: String },

    /// [FR-IO-025]
    #[error("{path} has changed since this run, so its rounds cannot be dealt again; put back the file it \
             played from (SHA-256 {sha256})")]
    FileChanged { path: String, sha256: String },

    /// `place` says where in the run, if it was one. [FR-ENGINE-012]
    #[error("{play}{place}")]
    IllegalPlay { play: Box<bj_strategy::IllegalPlay>, place: String },

    /// A bug, or an illegal play in an oracle's look-ahead. [FR-ENGINE-012]
    #[error("the simulation failed in chunk {chunk}: {message}")]
    Panicked { chunk: u64, message: String },

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl SimError {
    /// In a round of a run, so that it can be replayed up to there.
    pub(crate) fn illegal_play(play: Box<bj_strategy::IllegalPlay>, chunk: u64, round: u64) -> Self {
        SimError::IllegalPlay { play, place: format!(" (chunk {chunk}, round {round})") }
    }
}
