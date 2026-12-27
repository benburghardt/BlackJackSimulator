//! Parquet file writers for the hands, decisions and bets tables. [FR-IO-001] [FR-IO-002] [FR-IO-006]

use std::path::Path;
use std::sync::Arc;

use arrow::record_batch::RecordBatch;
use parquet::arrow::ArrowWriter;
use parquet::basic::Compression;
use parquet::file::properties::WriterProperties;

use bj_sim::rows::{BetRow, DecisionRow, HandRow};

use crate::error::IoError;
use crate::schema::{schema_of, Column, BETS, DECISIONS, HANDS};

/// Write a batch of hand rows to a Parquet file with zstd compression. [FR-IO-001]
pub fn write_hands_parquet(path: &Path, run_id: &str, rows: &[HandRow]) -> Result<(), IoError> {
    write(path, run_id, HANDS, rows)
}

/// Write a batch of decision rows to a Parquet file with zstd compression. [FR-IO-002]
pub fn write_decisions_parquet(path: &Path, run_id: &str, rows: &[DecisionRow]) -> Result<(), IoError> {
    write(path, run_id, DECISIONS, rows)
}

/// Write a batch of bet rows to a Parquet file with zstd compression. [FR-IO-030]
pub fn write_bets_parquet(path: &Path, run_id: &str, rows: &[BetRow]) -> Result<(), IoError> {
    write(path, run_id, BETS, rows)
}

fn write<R>(path: &Path, run_id: &str, columns: &[Column<R>], rows: &[R]) -> Result<(), IoError> {
    let schema = Arc::new(schema_of(columns));
    let arrays = columns.iter().map(|c| c.array(run_id, rows)).collect();
    let batch = RecordBatch::try_new(schema.clone(), arrays)?;

    let props = WriterProperties::builder()
        .set_compression(Compression::ZSTD(Default::default()))
        .build();
    let file = std::fs::File::create(path)?;
    let mut writer = ArrowWriter::try_new(file, schema, Some(props))?;
    writer.write(&batch)?;
    writer.close()?;
    Ok(())
}
