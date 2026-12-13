//! Parquet and CSV writers for simulation output tables. [FR-IO-001] [FR-IO-002]

pub mod error;
pub mod schema;
pub mod parquet_writer;
pub mod csv_writer;

pub use error::IoError;
