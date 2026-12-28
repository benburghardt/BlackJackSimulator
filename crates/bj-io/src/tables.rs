//! The hands, decisions and bets tables on disk: writing their files, and telling
//! whether they are all still there. [FR-IO-006] [FR-IO-026]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use bj_sim::config::{OutputConfig, OutputFormat};
use bj_sim::manifest::{ManifestFiles, ManifestTable};
use bj_sim::{BetRow, DecisionRow, HandRow, SimError};

use crate::error::IoError;
use crate::{csv_writer, parquet_writer};

type Tables = BTreeMap<String, ManifestTable>;

/// Writes the rows of one point, and counts what it wrote.
pub(crate) struct TableWriter {
    run_id: String,
    hands: Table,
    decisions: Table,
    bets: Table,
}

struct Table {
    name: &'static str,
    rows: AtomicU64,
    parquet: Option<Format>,
    csv: Option<Format>,
}

/// The files of one table in one format. Each format has a directory of its own, so
/// that either can be read as one dataset. [FR-IO-006]
struct Format {
    dir: PathBuf,
    files: AtomicU64,
    bytes: AtomicU64,
}

impl Format {
    fn write(&self, part: String, write: impl FnOnce(&Path) -> Result<(), IoError>) -> Result<(), IoError> {
        let path = self.dir.join(part);
        write(&path)?;
        self.files.fetch_add(1, Ordering::Relaxed);
        self.bytes.fetch_add(path.metadata()?.len(), Ordering::Relaxed);
        Ok(())
    }

    fn written(&self) -> ManifestFiles {
        ManifestFiles { files: self.files.load(Ordering::Relaxed), bytes: self.bytes.load(Ordering::Relaxed) }
    }
}

impl Table {
    fn new(dir: &Path, name: &'static str, format: OutputFormat) -> Result<Self, IoError> {
        let make = |wanted: bool, name: String| -> Result<Option<Format>, IoError> {
            let dir = dir.join(name);
            if wanted {
                std::fs::create_dir_all(&dir)?;
            }
            Ok(wanted.then(|| Format { dir, files: AtomicU64::new(0), bytes: AtomicU64::new(0) }))
        };
        Ok(Table {
            name,
            rows: AtomicU64::new(0),
            parquet: make(format.wants_parquet(), name.to_string())?,
            csv: make(format.wants_csv(), format!("{name}_csv"))?,
        })
    }

    fn write<R>(
        &self,
        chunk_idx: u64,
        rows: &[R],
        parquet: impl FnOnce(&Path, &[R]) -> Result<(), IoError>,
        csv: impl FnOnce(&Path, &[R]) -> Result<(), IoError>,
    ) -> Result<(), IoError> {
        if rows.is_empty() {
            return Ok(());
        }
        if let Some(format) = &self.parquet {
            format.write(format!("part-{chunk_idx:06}.parquet"), |path| parquet(path, rows))?;
        }
        if let Some(format) = &self.csv {
            format.write(format!("part-{chunk_idx:06}.csv"), |path| csv(path, rows))?;
        }
        self.rows.fetch_add(rows.len() as u64, Ordering::Relaxed);
        Ok(())
    }

    fn written(&self) -> Option<(String, ManifestTable)> {
        let [parquet, csv] = [&self.parquet, &self.csv].map(|f| f.as_ref().map(Format::written));
        let rows = self.rows.load(Ordering::Relaxed);
        (parquet.is_some() || csv.is_some())
            .then(|| (self.name.to_string(), ManifestTable { rows, parquet, csv }))
    }
}

impl TableWriter {
    pub fn new(dir: &Path, output: &OutputConfig, run_id: &str) -> Result<Self, IoError> {
        Ok(TableWriter {
            run_id: run_id.to_string(),
            hands: Table::new(dir, "hands", output.hands)?,
            decisions: Table::new(dir, "decisions", output.decisions)?,
            bets: Table::new(dir, "bets", output.bets)?,
        })
    }

    /// Write the rows of one chunk. [FR-IO-001] [FR-IO-002] [FR-IO-030]
    pub fn write(
        &self,
        chunk_idx: u64,
        hands: &[HandRow],
        decisions: &[DecisionRow],
        bets: &[BetRow],
    ) -> Result<(), SimError> {
        let id = &self.run_id;
        let write = || -> Result<(), IoError> {
            self.hands.write(
                chunk_idx,
                hands,
                |path, rows| parquet_writer::write_hands_parquet(path, id, rows),
                |path, rows| csv_writer::write_hands_csv(path, id, rows),
            )?;
            self.decisions.write(
                chunk_idx,
                decisions,
                |path, rows| parquet_writer::write_decisions_parquet(path, id, rows),
                |path, rows| csv_writer::write_decisions_csv(path, id, rows),
            )?;
            self.bets.write(
                chunk_idx,
                bets,
                |path, rows| parquet_writer::write_bets_parquet(path, id, rows),
                |path, rows| csv_writer::write_bets_csv(path, id, rows),
            )
        };
        write().map_err(|e| SimError::Io(std::io::Error::other(e.to_string())))
    }

    /// The tables written so far, for the manifest. [FR-IO-026]
    pub fn written(&self) -> Tables {
        [&self.hands, &self.decisions, &self.bets].into_iter().filter_map(Table::written).collect()
    }
}

/// What is wrong with the files that a run wrote to `dir`, going by its manifest's
/// `tables`: one message per directory with files missing or added, or of another size
/// than they had. Files are not read. [FR-IO-026]
pub fn table_problems(dir: &Path, tables: &Tables) -> std::io::Result<Vec<String>> {
    let mut problems = Vec::new();
    for (name, table) in tables {
        let formats = [(&table.parquet, name.clone(), "parquet"), (&table.csv, format!("{name}_csv"), "csv")];
        for (wanted, folder, extension) in formats {
            let Some(wanted) = wanted else { continue };
            let folder = dir.join(folder);
            let mut found = ManifestFiles::default();
            if folder.is_dir() {
                for entry in folder.read_dir()? {
                    let path = entry?.path();
                    if path.extension().is_some_and(|e| e == extension) {
                        found.files += 1;
                        found.bytes += path.metadata()?.len();
                    }
                }
            }
            let shown = folder.display();
            if found.files > wanted.files {
                problems.push(format!(
                    "{shown} holds {} files, but the run wrote only {}: take out those it did not write",
                    found.files, wanted.files
                ));
            } else if found.files < wanted.files {
                problems.push(format!(
                    "{shown} holds {} files, but the run wrote {} with {} rows in all",
                    found.files, wanted.files, table.rows
                ));
            } else if found.bytes != wanted.bytes {
                problems.push(format!(
                    "the files in {shown} hold {} bytes, but the run wrote {}: one is cut short or was changed",
                    found.bytes, wanted.bytes
                ));
            }
        }
    }
    Ok(problems)
}
