//! Run an experiment file end to end: expand sweeps, simulate every point,
//! and write rows, manifests and the summary workbook. Shared by the `bjsim`
//! CLI and the Python bindings. [FR-RUN-008] [FR-RUN-011]

use std::io::Write;
use std::path::{Path, PathBuf};

use bj_sim::aggregator::SeatAccumulator;
use bj_sim::config::OutputConfig;
use bj_sim::manifest::ManifestSweepParam;
use bj_sim::{
    expand_sweep, BetRow, ChunkWriterFn, DecisionRow, Expansion, HandRow, Manifest, RunOverrides, SimError, SweepPoint,
};

use crate::error::IoError;
use crate::excel_writer::{self, SweepSheetPoint};
use crate::{csv_writer, parquet_writer};

/// The commit this was built from: see `build.rs`. [FR-RUN-019]
pub const GIT_COMMIT: &str = env!("BJSIM_GIT_COMMIT");

/// Outcome of one sweep point (or the only point of a plain run).
#[derive(Debug)]
pub struct PointOutcome {
    pub point: SweepPoint,
    pub manifest: Manifest,
    pub seat_accumulators: Vec<SeatAccumulator>,
    /// Directory holding this point's manifest and rows, if output was written.
    pub output_dir: Option<PathBuf>,
}

/// Outcome of a whole run.
#[derive(Debug)]
pub struct RunOutcome {
    /// Shared by the manifests and rows of every point. [FR-IO-023]
    pub run_id: String,
    pub name: String,
    pub is_sweep: bool,
    /// Swept keys in enumeration order; empty without a sweep.
    pub keys: Vec<String>,
    pub points: Vec<PointOutcome>,
    /// Top-level run directory, if any output was written.
    pub output_dir: Option<PathBuf>,
    /// `summary.xlsx`, if one was written.
    pub summary_path: Option<PathBuf>,
    /// What the user should know about the run's chart files, each message
    /// once. [FR-STRAT-022] [FR-STRAT-023]
    pub warnings: Vec<String>,
}

impl RunOutcome {
    /// JSON for stdout: the manifest of a plain run, or the sweep index.
    pub fn to_json(&self) -> String {
        if self.is_sweep {
            serde_json::to_string_pretty(&self.sweep_index()).expect("sweep index serializes")
        } else {
            self.points[0].manifest.to_json()
        }
    }

    /// Index of a sweep: one entry per point with its params, directory and
    /// per-seat results. Written as `sweep.json`. [FR-RUN-011]
    pub fn sweep_index(&self) -> serde_json::Value {
        let points: Vec<serde_json::Value> = self
            .points
            .iter()
            .map(|p| {
                serde_json::json!({
                    "config_id": p.point.config_id,
                    "params": p.manifest.sweep_params,
                    "dir": p.output_dir.as_ref().map(|d| d.display().to_string()),
                    "wall_clock_secs": p.manifest.timing.wall_clock_secs,
                    "seats": p.manifest.seats,
                })
            })
            .collect();
        serde_json::json!({
            "run_id": self.run_id,
            "name": self.name,
            "keys": self.keys,
            "points": points,
        })
    }
}

/// An experiment that can be run, and what its user should know first.
pub struct CheckedExperiment {
    pub expansion: Expansion,
    /// Each message once. [FR-STRAT-022] [FR-STRAT-023] [FR-ENGINE-007]
    pub warnings: Vec<String>,
}

/// Everything that can be wrong with an experiment itself, found without
/// playing or writing anything. A run starts here too, so it rejects the same
/// experiments with the same messages. [FR-RUN-015]
pub fn check_experiment_text(text: &str, overrides: &RunOverrides) -> Result<CheckedExperiment, IoError> {
    let expansion = expand_sweep(text, overrides)?;
    let mut warnings = Vec::new();
    for point in &expansion.points {
        // Say which point failed, as `expand_sweep` does. [FR-RUN-009]
        let resolved = bj_sim::resolve::resolve_seats(&point.config)
            .and_then(|_| bj_sim::Betting::from_config(&point.config));
        resolved.map_err(|e| match expansion.is_sweep {
            true => bj_sim::SimError::Config(format!(
                "sweep point {} ({}): {e}",
                point.config_id,
                bj_sim::sweep::describe(&point.params)
            )),
            false => e,
        })?;
        for w in bj_sim::resolve::chart_warnings(&point.config.seats, &point.config.rules)? {
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
    }
    Ok(CheckedExperiment { expansion, warnings })
}

/// Check an experiment file. See [`check_experiment_text`].
pub fn check_experiment_file(path: &Path) -> Result<CheckedExperiment, IoError> {
    let text = std::fs::read_to_string(path)?;
    check_experiment_text(&text, &RunOverrides::default())
}

/// Run an experiment file. `on_point` is called before each point starts
/// with (config_id, point count, description), for progress reporting.
pub fn run_experiment_file(
    path: &Path,
    overrides: &RunOverrides,
    on_point: &mut dyn FnMut(u32, usize, &str),
) -> Result<RunOutcome, IoError> {
    let text = std::fs::read_to_string(path)?;
    run_experiment_text(&text, overrides, on_point)
}

/// Run an experiment given its TOML text. See [`run_experiment_file`].
pub fn run_experiment_text(
    text: &str,
    overrides: &RunOverrides,
    on_point: &mut dyn FnMut(u32, usize, &str),
) -> Result<RunOutcome, IoError> {
    let CheckedExperiment { expansion, warnings } = check_experiment_text(text, overrides)?;
    let first = &expansion.points[0].config;
    let name = first.name.clone();
    let run_id = new_run_id();
    let output = first.output.clone();
    let wants_excel = output.excel_summary;

    let base_dir = if output.wants_output() {
        let template = output.dir.as_deref().unwrap_or("runs/{name}/{timestamp}");
        let dir = resolve_output_dir(template, &name);
        if holds_a_run(&dir)? {
            return Err(IoError::DirectoryInUse(dir));
        }
        std::fs::create_dir_all(&dir)?;
        Some(dir)
    } else {
        None
    };

    let total = expansion.points.len();
    let mut outcomes = Vec::with_capacity(total);
    for point in expansion.points {
        on_point(point.config_id, total, &bj_sim::sweep::describe(&point.params));

        let point_dir = base_dir.as_ref().map(|b| {
            if expansion.is_sweep {
                b.join(format!("point-{:03}", point.config_id))
            } else {
                b.clone()
            }
        });
        if let Some(d) = &point_dir {
            std::fs::create_dir_all(d)?;
        }

        // A sweep writes one workbook for all points, built from the seat
        // accumulators alone, so points skip the per-situation accumulators.
        let mut config = point.config.clone();
        if expansion.is_sweep {
            config.output.excel_summary = false;
        }

        let writer = match &point_dir {
            Some(d) if config.output.wants_row_output() => Some(make_chunk_writer(d, &config.output, &run_id)?),
            _ => None,
        };

        let threads_used = if config.threads == 0 { rayon::current_num_threads() } else { config.threads };
        let start = chrono::Utc::now();
        let mut result = bj_sim::run_experiment(&config, writer.as_deref())?;
        let end = chrono::Utc::now();
        result.output_dir = point_dir.clone();

        let mut manifest =
            Manifest::build(&config, &result, start, end, threads_used, point.config_toml.clone());
        manifest.run_id = run_id.clone();
        manifest.git_commit = GIT_COMMIT.into();
        manifest.sweep_params = point
            .params
            .iter()
            .map(|(k, v)| ManifestSweepParam { key: k.clone(), value: v.to_string() })
            .collect();

        if let Some(d) = &point_dir {
            std::fs::write(d.join("manifest.json"), manifest.to_json())?;
            if config.output.events_jsonl_rounds > 0 {
                // [FR-IO-016]
                let mut file = std::io::BufWriter::new(std::fs::File::create(d.join("events.jsonl"))?);
                bj_sim::write_event_log(&config, config.output.events_jsonl_rounds, &mut file)?;
                file.flush()?;
            }
            if !expansion.is_sweep && wants_excel {
                if let (Some(ea), Some(first_plays)) = (&result.excel_accumulators, &result.first_plays) {
                    excel_writer::write_summary(
                        &d.join("summary.xlsx"),
                        &manifest,
                        &result.seat_accumulators,
                        ea,
                        first_plays,
                        &point.config_toml,
                    )?;
                }
            }
        }

        outcomes.push(PointOutcome {
            point,
            manifest,
            seat_accumulators: result.seat_accumulators,
            output_dir: point_dir,
        });
    }

    let mut outcome = RunOutcome {
        run_id,
        name,
        is_sweep: expansion.is_sweep,
        keys: expansion.keys,
        points: outcomes,
        output_dir: base_dir.clone(),
        summary_path: None,
        warnings,
    };

    if let Some(b) = &base_dir {
        if outcome.is_sweep {
            std::fs::write(b.join("sweep.json"), outcome.to_json())?;
            if wants_excel {
                let path = b.join("summary.xlsx");
                let params: Vec<Vec<(String, String)>> =
                    outcome.points.iter().map(|p| sweep_param_strings(&p.point)).collect();
                let ids: Vec<Vec<String>> = outcome
                    .points
                    .iter()
                    .map(|p| p.manifest.seats.iter().map(|s| s.strategy_id.clone()).collect())
                    .collect();
                let sheet_points: Vec<SweepSheetPoint> = outcome
                    .points
                    .iter()
                    .enumerate()
                    .map(|(i, p)| SweepSheetPoint {
                        config_id: p.point.config_id,
                        params: &params[i],
                        strategy_ids: &ids[i],
                        seats: &p.seat_accumulators,
                    })
                    .collect();
                excel_writer::write_sweep_summary(&path, &outcome.keys, &sheet_points, text)?;
                outcome.summary_path = Some(path);
            }
        } else if wants_excel {
            outcome.summary_path = Some(b.join("summary.xlsx"));
        }
    }

    Ok(outcome)
}

/// Sweep values for display: strings unquoted, everything else as TOML.
fn sweep_param_strings(point: &SweepPoint) -> Vec<(String, String)> {
    point
        .params
        .iter()
        .map(|(k, v)| {
            let s = match v {
                toml::Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            (k.clone(), s)
        })
        .collect()
}

/// Resolve the output directory template, substituting `{name}` and `{timestamp}`.
fn resolve_output_dir(template: &str, name: &str) -> PathBuf {
    let timestamp = chrono::Utc::now().format("%Y%m%d_%H%M%S").to_string();
    PathBuf::from(template.replace("{name}", name).replace("{timestamp}", &timestamp))
}

/// Whether a run has written to this directory, finished or not. A second one
/// would leave its rows beside the first one's. [FR-IO-024]
fn holds_a_run(dir: &Path) -> std::io::Result<bool> {
    if !dir.is_dir() {
        return Ok(false);
    }
    for entry in dir.read_dir()? {
        let path = entry?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let found = match &*name {
            "manifest.json" | "sweep.json" | "events.jsonl" | "summary.xlsx" => true,
            "hands" | "hands_csv" | "decisions" | "decisions_csv" | "bets" | "bets_csv" if path.is_dir() => {
                let mut files = path.read_dir()?;
                files.any(|f| f.is_ok_and(|f| f.file_name().to_string_lossy().starts_with("part-")))
            }
            _ if name.starts_with("point-") => holds_a_run(&path)?,
            _ => false,
        };
        if found {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A new id for a run: when it started, and a random part for runs that start
/// together. [FR-IO-023]
fn new_run_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    // The standard library seeds each `RandomState` at random.
    let random = std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{}-{:08x}", chrono::Utc::now().format("%Y%m%dT%H%M%S"), random as u32)
}

/// Build the per-chunk row writer for one point directory. Each format has a
/// directory of its own, so that either can be read as one dataset. [FR-IO-006]
fn make_chunk_writer(dir: &Path, output: &OutputConfig, run_id: &str) -> Result<Box<ChunkWriterFn>, IoError> {
    let table_dir = |name: &str, wanted: bool| -> Result<Option<PathBuf>, IoError> {
        let path = dir.join(name);
        if wanted {
            std::fs::create_dir_all(&path)?;
        }
        Ok(wanted.then_some(path))
    };
    let hands = table_dir("hands", output.hands.wants_parquet())?;
    let hands_csv = table_dir("hands_csv", output.hands.wants_csv())?;
    let decisions = table_dir("decisions", output.decisions.wants_parquet())?;
    let decisions_csv = table_dir("decisions_csv", output.decisions.wants_csv())?;
    let bets = table_dir("bets", output.bets.wants_parquet())?;
    let bets_csv = table_dir("bets_csv", output.bets.wants_csv())?;
    let run_id = run_id.to_string();

    Ok(Box::new(move |chunk_idx: u64, hand_rows: &[HandRow], decision_rows: &[DecisionRow], bet_rows: &[BetRow]| {
        let part = |dir: &Path, extension: &str| dir.join(format!("part-{chunk_idx:06}.{extension}"));
        let write = || -> Result<(), IoError> {
            // [FR-IO-001]
            if !hand_rows.is_empty() {
                if let Some(d) = &hands {
                    parquet_writer::write_hands_parquet(&part(d, "parquet"), &run_id, hand_rows)?;
                }
                if let Some(d) = &hands_csv {
                    csv_writer::write_hands_csv(&part(d, "csv"), &run_id, hand_rows)?;
                }
            }
            // [FR-IO-002]
            if !decision_rows.is_empty() {
                if let Some(d) = &decisions {
                    parquet_writer::write_decisions_parquet(&part(d, "parquet"), &run_id, decision_rows)?;
                }
                if let Some(d) = &decisions_csv {
                    csv_writer::write_decisions_csv(&part(d, "csv"), &run_id, decision_rows)?;
                }
            }
            // [FR-IO-030]
            if !bet_rows.is_empty() {
                if let Some(d) = &bets {
                    parquet_writer::write_bets_parquet(&part(d, "parquet"), &run_id, bet_rows)?;
                }
                if let Some(d) = &bets_csv {
                    csv_writer::write_bets_csv(&part(d, "csv"), &run_id, bet_rows)?;
                }
            }
            Ok(())
        };
        write().map_err(|e| SimError::Io(std::io::Error::other(e.to_string())))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sweep_text(dir: &Path) -> String {
        format!(
            r#"
[experiment]
name = "io_sweep"
rounds = 2000
seed = 3
chunk_rounds = 500
threads = 2

[[seats]]
strategy = "book_card"

[[seats]]
strategy = "noisy"
params = {{ base = "book_card", error_rate = 0.0 }}

[output]
dir = "{}"
hands = "parquet"
excel_summary = true

[sweep]
"rules.decks" = [1, 6]
"seats[1].params.error_rate" = [0.0, 0.5]
"#,
            dir.display().to_string().replace('\\', "/")
        )
    }

    // [FR-RUN-011]
    #[test]
    fn sweep_writes_point_dirs_index_and_workbook() {
        let tmp = tempfile::tempdir().unwrap();
        let out = run_experiment_text(&sweep_text(tmp.path()), &RunOverrides::default(), &mut |_, _, _| {})
            .unwrap();
        assert!(out.is_sweep);
        assert_eq!(out.points.len(), 4);
        for p in &out.points {
            let d = p.output_dir.as_ref().unwrap();
            assert!(d.ends_with(format!("point-{:03}", p.point.config_id)));
            assert!(d.join("manifest.json").exists());
            assert!(d.join("hands").read_dir().unwrap().next().is_some());
            assert_eq!(p.manifest.experiment.config_id, p.point.config_id);
            assert_eq!(p.manifest.sweep_params.len(), 2);
        }
        assert!(tmp.path().join("sweep.json").exists());
        assert!(tmp.path().join("summary.xlsx").exists());

        let idx: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(tmp.path().join("sweep.json")).unwrap()).unwrap();
        assert_eq!(idx["points"].as_array().unwrap().len(), 4);
    }

    // [FR-RUN-011] [FR-IO-023] [FR-IO-006] Merged points and runs stay
    // distinguishable in every table, and each format has its own directory.
    #[test]
    fn rows_carry_their_run_and_config_id() {
        use arrow::array::{Array, StringArray, UInt32Array};
        let tmp = tempfile::tempdir().unwrap();
        let text = sweep_text(tmp.path())
            .replace("hands = \"parquet\"", "hands = \"both\"\ndecisions = \"both\"\nbets = \"both\"")
            .replace("excel_summary = true", "");
        let out = run_experiment_text(&text, &RunOverrides::default(), &mut |_, _, _| {}).unwrap();
        assert!(out.run_id.len() > 20);
        assert_eq!(out.sweep_index()["run_id"], out.run_id);
        for p in &out.points {
            assert_eq!(p.manifest.run_id, out.run_id);
            for table in ["hands", "decisions", "bets"] {
                let dir = p.output_dir.as_ref().unwrap();
                for (dir, extension) in [(dir.join(table), "parquet"), (dir.join(format!("{table}_csv")), "csv")] {
                    let names: Vec<_> = dir.read_dir().unwrap().map(|f| f.unwrap().path()).collect();
                    assert_eq!(names.len(), 4);
                    assert!(names.iter().all(|n| n.extension().unwrap() == extension), "{names:?}");
                }
                let file = std::fs::File::open(dir.join(table).join("part-000001.parquet")).unwrap();
                let reader = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(file)
                    .unwrap()
                    .build()
                    .unwrap();
                for batch in reader {
                    let batch = batch.unwrap();
                    let ids = batch.column_by_name("config_id").expect(table);
                    let ids = ids.as_any().downcast_ref::<UInt32Array>().unwrap();
                    assert!(!ids.is_empty() && ids.values().iter().all(|&id| id == p.point.config_id));
                    let runs = batch.column_by_name("run_id").expect(table);
                    let runs = runs.as_any().downcast_ref::<StringArray>().unwrap();
                    assert!(runs.iter().all(|r| r == Some(out.run_id.as_str())));
                }
                let csv = dir.join(format!("{table}_csv")).join("part-000001.csv");
                let mut csv = csv::Reader::from_path(csv).unwrap();
                assert_eq!(csv.headers().unwrap().iter().take(2).collect::<Vec<_>>(), ["run_id", "config_id"]);
                let id = p.point.config_id.to_string();
                assert!(csv.records().all(|r| {
                    let r = r.unwrap();
                    r[0] == out.run_id && r[1] == id
                }));
            }
        }
        let elsewhere = RunOverrides {
            out_dir: Some(tmp.path().join("again").display().to_string()),
            ..Default::default()
        };
        let again = run_experiment_text(&text, &elsewhere, &mut |_, _, _| {}).unwrap();
        assert_ne!(again.run_id, out.run_id);
    }

    /// Every file under `dir` with what it holds.
    fn contents(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
        let mut files = std::collections::BTreeMap::new();
        for entry in dir.read_dir().unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files.extend(contents(&path));
            } else {
                files.insert(path.clone(), std::fs::read(&path).unwrap());
            }
        }
        files
    }

    /// Rows of two runs must not end up side by side. [FR-IO-024]
    #[test]
    fn a_used_directory_is_refused_and_left_alone() {
        let sweep = |dir: &Path| sweep_text(dir);
        let plain = |dir: &Path| sweep_text(dir).split("[sweep]").next().unwrap().to_string();
        let run = |text: &str| {
            let mut played = 0;
            let result = run_experiment_text(text, &RunOverrides::default(), &mut |_, _, _| played += 1);
            (result.map(|_| ()).map_err(|e| e.to_string()), played)
        };
        // Any run after any other, also one that keeps no rows.
        let no_rows = |dir: &Path| plain(dir).replace("hands = \"parquet\"", "");
        let texts: [&dyn Fn(&Path) -> String; 3] = [&sweep, &plain, &no_rows];
        for first in texts {
            for second in texts {
                let tmp = tempfile::tempdir().unwrap();
                assert!(run(&first(tmp.path())).0.is_ok());
                let before = contents(tmp.path());
                let (result, played) = run(&second(tmp.path()));
                let message = result.unwrap_err();
                let dir = tmp.path().file_name().unwrap().to_str().unwrap();
                assert!(message.contains(dir) && message.contains("empty"), "{message}");
                assert_eq!(played, 0);
                assert_eq!(contents(tmp.path()), before);
            }
        }

        // What an interrupted run leaves counts too: rows without a manifest.
        for part in ["hands/part-000000.parquet", "decisions_csv/part-000003.csv", "point-002/decisions/part-000001.parquet", "bets/part-000000.parquet", "bets_csv/part-000000.csv"] {
            let tmp = tempfile::tempdir().unwrap();
            let file = tmp.path().join(part);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, "old").unwrap();
            assert!(run(&plain(tmp.path())).0.is_err(), "{part}");
        }

        // Files of the user's own and empty directories are no run.
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("notes.txt"), "mine").unwrap();
        std::fs::create_dir(tmp.path().join("hands")).unwrap();
        assert_eq!(run(&plain(tmp.path())).0, Ok(()));
        assert_eq!(std::fs::read(tmp.path().join("notes.txt")).unwrap(), b"mine");
    }

    /// Both files say the same, missing values and lists included. [FR-IO-001] [FR-IO-002] [FR-IO-030]
    #[test]
    fn parquet_and_csv_hold_the_same_rows() {
        use arrow::array::{Array, ArrayRef, AsArray};
        use arrow::datatypes::*;
        fn text(column: &ArrayRef, i: usize) -> String {
            if column.is_null(i) {
                return String::new();
            }
            let list = |values: ArrayRef| (0..values.len()).map(|j| text(&values, j)).collect::<Vec<_>>().join(",");
            match column.data_type() {
                DataType::Utf8 => column.as_string::<i32>().value(i).to_string(),
                DataType::Boolean => column.as_boolean().value(i).to_string(),
                DataType::UInt8 => column.as_primitive::<UInt8Type>().value(i).to_string(),
                DataType::UInt16 => column.as_primitive::<UInt16Type>().value(i).to_string(),
                DataType::UInt32 => column.as_primitive::<UInt32Type>().value(i).to_string(),
                DataType::Int16 => column.as_primitive::<Int16Type>().value(i).to_string(),
                DataType::Float32 => column.as_primitive::<Float32Type>().value(i).to_string(),
                DataType::Float64 => column.as_primitive::<Float64Type>().value(i).to_string(),
                DataType::List(_) => list(column.as_list::<i32>().value(i)),
                DataType::FixedSizeList(..) => list(column.as_fixed_size_list().value(i)),
                other => panic!("unexpected type {other}"),
            }
        }
        for money in ["", "[bankroll]\nunits = 50\nsession_rounds = 100\n"] {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path().display().to_string().replace('\\', "/");
            let text_of = format!(
                "[experiment]\nname = \"same\"\nrounds = 400\nseed = 2\n[rules]\nsurrender = \"early_all\"\n{money}\
                 [[seats]]\nstrategy = \"random\"\nbettor = \"spread\"\n\
                 [output]\ndir = \"{dir}\"\nhands = \"both\"\ndecisions = \"both\"\nbets = \"both\"\ncounter_ev = true\n"
            );
            run_experiment_text(&text_of, &RunOverrides::default(), &mut |_, _, _| {}).unwrap();
            for table in ["hands", "decisions", "bets"] {
                let file = std::fs::File::open(tmp.path().join(table).join("part-000000.parquet")).unwrap();
                let reader = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(file)
                    .unwrap()
                    .build()
                    .unwrap();
                let mut csv =
                    csv::Reader::from_path(tmp.path().join(format!("{table}_csv/part-000000.csv"))).unwrap();
                let names: Vec<String> = csv.headers().unwrap().iter().map(String::from).collect();
                let mut records = csv.records();
                let mut rows = 0;
                for batch in reader {
                    let batch = batch.unwrap();
                    let fields: Vec<_> = batch.schema().fields().iter().map(|f| f.name().clone()).collect();
                    assert_eq!(fields, names);
                    for i in 0..batch.num_rows() {
                        let record = records.next().unwrap().unwrap();
                        for (column, cell) in batch.columns().iter().zip(&record) {
                            assert_eq!(text(column, i), cell);
                        }
                        rows += 1;
                    }
                }
                assert!(rows >= 300 && records.next().is_none());
            }
        }
    }

    // [FR-IO-016] Each sweep point logs its own table, and asking for events alone writes output.
    #[test]
    fn events_override_writes_a_playable_log_per_point() {
        let tmp = tempfile::tempdir().unwrap();
        let text = sweep_text(tmp.path()).replace("hands = \"parquet\"", "").replace("excel_summary = true", "");
        let overrides = RunOverrides { events_jsonl_rounds: Some(600), ..Default::default() };
        let out = run_experiment_text(&text, &overrides, &mut |_, _, _| {}).unwrap();
        let mut logs = Vec::new();
        for p in &out.points {
            let dir = p.output_dir.as_ref().unwrap();
            let log = std::fs::read_to_string(dir.join("events.jsonl")).unwrap();
            let manifest = std::fs::read_to_string(dir.join("manifest.json")).unwrap();
            let mut from_log = bj_sim::Player::open("events.jsonl", &log).unwrap();
            let mut from_run = bj_sim::Player::open("manifest.json", &manifest).unwrap();
            from_log.goto(1, 99).unwrap();
            from_run.goto(1, 99).unwrap();
            assert!(from_log.goto(1, 100).is_err());
            let view = |p: &bj_sim::Player| serde_json::to_string(&p.frame().view).unwrap();
            assert_eq!(view(&from_log), view(&from_run));
            logs.push(log);
        }
        assert_eq!(logs.len(), 4);
        assert_ne!(logs[0], logs[1]);
    }

    // [FR-STRAT-022] [FR-STRAT-023]
    #[test]
    fn chart_warnings_reach_the_outcome_and_the_run_goes_on() {
        let tmp = tempfile::tempdir().unwrap();
        let chart = tmp.path().join("s17.toml");
        std::fs::write(&chart, "[meta]\nid = \"s17\"\napplies_to = { dealer_hits_soft_17 = false }\n").unwrap();
        let chart = chart.display().to_string().replace('\\', "/");
        let text = format!(
            r#"
[experiment]
name = "warn"
rounds = 200
seed = 3
[[seats]]
strategy = "{chart}"
[[seats]]
strategy = "noisy"
base = "explore"
base_params = {{ base = "{chart}" }}
[sweep]
"rules.dealer_hits_soft_17" = [false, true]
"rules.decks" = [1, 2]
"#
        );
        let out = run_experiment_text(&text, &RunOverrides::default(), &mut |_, _, _| {}).unwrap();
        assert_eq!(out.points.len(), 4);
        assert_eq!(out.warnings.len(), 2, "{:?}", out.warnings);
        assert!(out.warnings.iter().all(|w| w.contains(&chart)));
        assert!(out.warnings[0].contains("hard 4, "));
        assert!(out.warnings[1].contains("dealer_hits_soft_17 = true"));
        let text = text.replace(&format!("strategy = \"{chart}\""), "strategy = \"book_card\"").replace(&chart, "book_card");
        let out = run_experiment_text(&text, &RunOverrides::default(), &mut |_, _, _| {}).unwrap();
        assert!(out.warnings.is_empty());
    }

    fn experiment(rest: &str) -> String {
        format!("[experiment]\nname = \"check\"\nrounds = 100\nseed = 3\n{rest}")
    }

    /// Checking and running reject the same experiments, word for word, and
    /// neither leaves anything behind. [FR-RUN-015]
    #[test]
    fn a_check_rejects_what_a_run_rejects() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("out");
        let output = format!("\n[output]\ndir = \"{}\"\nhands = \"csv\"\n", out.display().to_string().replace('\\', "/"));
        let book = "[[seats]]\nstrategy = \"book_card\"\n";
        let oracle = "[[seats]]\nstrategy = \"oracle_shoe\"\n";
        for (rest, message) in [
            (String::new(), "at least one [[seats]]"),
            (format!("[rules]\ndecks = 9\n{book}"), "decks"),
            (format!("[rules]\nsurrender = \"sometimes\"\n{book}"), "sometimes"),
            (format!("{book}[output]\nhands = \"json\"\n"), "json"),
            ("[[seats]]\nstrategy = \"nobody\"\n".into(), "unknown strategy"),
            ("[[seats]]\nstrategy = \"missing.toml\"\n".into(), ""),
            ("[[seats]]\nstrategy = \"noisy\"\n".into(), "requires 'base'"),
            (format!("{oracle}{oracle}"), "at most one oracle_shoe"),
            (format!("{oracle}objective = \"shoe\"\n[[seats]]\nstrategy = \"random\"\n"), "cannot be predicted"),
            (format!("{book}[sweep]\n\"rules.decks\" = [6, 9]\n"), "sweep point 1"),
            // Only the last point is bad: the first must not be played.
            (
                "[[seats]]\nstrategy = \"noisy\"\nbase = \"book_card\"\nerror_rate = 0.1\n\
                 [sweep]\n\"seats[0].params.error_rate\" = [0.1, 1.5]\n".into(),
                "error_rate",
            ),
        ] {
            let text = experiment(&if rest.contains("[output]") { rest } else { format!("{rest}{output}") });
            let overrides = RunOverrides::default();
            let check = check_experiment_text(&text, &overrides).err().expect(&text).to_string();
            let mut played = 0;
            let run = run_experiment_text(&text, &overrides, &mut |_, _, _| played += 1).unwrap_err().to_string();
            assert_eq!(check, run, "{text}");
            assert!(check.contains(message), "{check}");
            assert_eq!(played, 0, "{text}");
            assert!(!out.exists(), "{text}");
        }
    }

    /// [FR-RUN-015]
    #[test]
    fn a_check_gives_the_warnings_of_a_run_and_plays_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let chart = tmp.path().join("chart.toml");
        std::fs::write(
            &chart,
            "[meta]\nid = \"c\"\napplies_to = { decks = 1 }\n\
             [hard]\n\"16\" = [\"S\",\"S\",\"S\",\"S\",\"S\",\"H\",\"H\",\"Rh\",\"Rh\",\"Rh\"]\n",
        )
        .unwrap();
        let out = tmp.path().join("out");
        let slashes = |p: &Path| p.display().to_string().replace('\\', "/");
        let text = experiment(&format!(
            "[[seats]]\nstrategy = \"{}\"\n[[seats]]\nstrategy = \"illustrious_18\"\n\
             [rules]\ndealer_hits_soft_17 = true\n[output]\ndir = \"{}\"\nhands = \"csv\"\n",
            slashes(&chart),
            slashes(&out),
        ));
        let checked = check_experiment_text(&text, &RunOverrides::default()).unwrap();
        assert!(!out.exists());
        let has = |parts: [&str; 2]| checked.warnings.iter().any(|w| parts.iter().all(|p| w.contains(p)));
        assert!(has(["chart", "made for decks = 1"]), "{:?}", checked.warnings); // [FR-STRAT-022]
        assert!(has(["chart", "rows filled in by default"])); // [FR-STRAT-023]
        assert!(has(["surrender", "hard 16 vs 9,T,A"])); // [FR-ENGINE-007]
        assert!(has(["illustrious_18", "dealer_hits_soft_17 = true"])); // [FR-STRAT-024]
        let run = run_experiment_text(&text, &RunOverrides::default(), &mut |_, _, _| {}).unwrap();
        assert_eq!(checked.warnings, run.warnings);
        assert!(out.exists());
    }

    // [FR-RUN-010]
    #[test]
    fn sweep_points_have_distinct_streams() {
        let tmp = tempfile::tempdir().unwrap();
        let text = sweep_text(tmp.path()).replace("[1, 6]", "[6, 6]").replace("[0.0, 0.5]", "[0.0]");
        let out = run_experiment_text(&text, &RunOverrides::default(), &mut |_, _, _| {}).unwrap();
        // Identical configs at points 0 and 1, so any difference comes from the seed.
        let m0 = out.points[0].seat_accumulators[0].net.mean;
        let m1 = out.points[1].seat_accumulators[0].net.mean;
        assert_ne!(m0, m1);
    }

    // [FR-RUN-010]
    #[test]
    fn plain_run_matches_point_zero_seed() {
        let base = r#"
[experiment]
name = "p"
rounds = 3000
seed = 77
chunk_rounds = 1000

[[seats]]
strategy = "book_card"
"#;
        let plain = run_experiment_text(base, &RunOverrides::default(), &mut |_, _, _| {}).unwrap();
        let swept = run_experiment_text(
            &format!("{base}\n[sweep]\n\"rules.decks\" = [6, 2]\n"),
            &RunOverrides::default(),
            &mut |_, _, _| {},
        )
        .unwrap();
        assert!(plain.output_dir.is_none());
        assert_eq!(
            plain.points[0].seat_accumulators[0].net.mean,
            swept.points[0].seat_accumulators[0].net.mean
        );
    }
}
