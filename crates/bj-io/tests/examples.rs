//! Every shipped experiment file runs end to end. [FR-RUN-014]
//!
//! Round counts are overridden down so the suite stays fast; the point is
//! that each file parses, expands, resolves its strategies and writes output.

use std::path::{Path, PathBuf};

use bj_sim::RunOverrides;

fn experiment_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            experiment_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "toml") {
            out.push(path);
        }
    }
}

/// One session of the bankroll experiments. [FR-BET-006]
const ROUNDS: u64 = 500;

#[test]
fn every_example_experiment_runs_end_to_end() {
    // Paths in the files, such as a model's, start from the repository's folder.
    // This is the only test here, so no other one sees the change.
    std::env::set_current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")).unwrap();
    let mut files = Vec::new();
    experiment_files(Path::new("experiments"), &mut files);
    files.sort();
    assert!(files.len() >= 10, "expected the SPEC §14 experiments, found {files:?}");

    for file in files {
        let tmp = tempfile::tempdir().unwrap();
        let overrides = RunOverrides {
            rounds: Some(ROUNDS),
            seed: None,
            threads: Some(2),
            out_dir: Some(tmp.path().display().to_string().replace('\\', "/")),
            ..Default::default()
        };
        let outcome = bj_io::run::run_experiment_file(&file, &overrides, &mut |_, _, _| {})
            .unwrap_or_else(|e| panic!("{}: {e}", file.display()));

        for p in &outcome.points {
            assert_eq!(p.manifest.experiment.rounds, ROUNDS, "{}", file.display());
            for seat in &p.manifest.seats {
                // A seat that goes broke stops early. [FR-BET-006]
                let ruined = seat.sessions.as_ref().is_some_and(|s| s.risk_of_ruin.value > 0.0);
                assert!(seat.total_rounds == ROUNDS || ruined, "{}", file.display());
            }
        }
        if outcome.is_sweep {
            assert!(tmp.path().join("sweep.json").exists(), "{}", file.display());
        } else {
            assert!(tmp.path().join("manifest.json").exists(), "{}", file.display());
        }
    }
}
