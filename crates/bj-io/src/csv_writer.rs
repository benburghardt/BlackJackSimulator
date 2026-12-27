//! CSV file writers for hands and decisions tables. [FR-IO-001] [FR-IO-002]

use std::path::Path;

use bj_sim::rows::{DecisionRow, HandRow};

use crate::error::IoError;
use crate::schema::{Column, DECISIONS, HANDS};

/// Write hand rows to a CSV file. [FR-IO-001]
pub fn write_hands_csv(path: &Path, run_id: &str, rows: &[HandRow]) -> Result<(), IoError> {
    write(path, run_id, HANDS, rows)
}

/// Write decision rows to a CSV file. [FR-IO-002]
pub fn write_decisions_csv(path: &Path, run_id: &str, rows: &[DecisionRow]) -> Result<(), IoError> {
    write(path, run_id, DECISIONS, rows)
}

fn write<R>(path: &Path, run_id: &str, columns: &[Column<R>], rows: &[R]) -> Result<(), IoError> {
    let mut wtr = csv::Writer::from_path(path)?;
    wtr.write_record(columns.iter().map(|c| c.name))?;
    for row in rows {
        wtr.write_record(columns.iter().map(|c| c.text(run_id, row)))?;
    }
    wtr.flush()?;
    Ok(())
}
