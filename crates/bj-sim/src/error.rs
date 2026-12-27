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

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
