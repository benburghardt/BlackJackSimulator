//! Error types for bj-io.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum IoError {
    #[error("Arrow error: {0}")]
    Arrow(#[from] arrow::error::ArrowError),

    #[error("Parquet error: {0}")]
    Parquet(#[from] parquet::errors::ParquetError),

    #[error("CSV error: {0}")]
    Csv(#[from] csv::Error),

    #[error("Xlsx error: {0}")]
    Xlsx(#[from] rust_xlsxwriter::XlsxError),

    #[error(transparent)]
    Sim(#[from] bj_sim::SimError),

    /// [FR-IO-024]
    #[error("output directory {0} already holds a run: choose another, or empty it first")]
    DirectoryInUse(std::path::PathBuf),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
