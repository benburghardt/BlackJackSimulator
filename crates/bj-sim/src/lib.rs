pub mod error;
pub mod config;
pub mod resolve;
pub mod seed;
pub mod aggregator;
pub mod excel_aggregator;
pub mod chunk;
pub mod runner;
pub mod manifest;
pub mod rows;
pub mod collector;

pub use config::{ExperimentConfig, OutputConfig, OutputFormat};
pub use error::SimError;
pub use runner::{run_experiment, ExperimentResult, ChunkWriterFn};
pub use manifest::Manifest;
pub use rows::{HandRow, DecisionRow};
pub use collector::RoundCollector;
pub use excel_aggregator::ExcelAccumulator;
