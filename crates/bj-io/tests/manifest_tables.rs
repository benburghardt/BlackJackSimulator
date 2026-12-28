//! A manifest says what a run wrote and with which settings, so that missing and
//! damaged files are noticed. [FR-IO-025] [FR-IO-026]

use std::path::Path;

use bj_io::run::run_experiment_text;
use bj_io::tables::table_problems;
use bj_sim::{Manifest, RunOverrides};
use parquet::file::reader::{FileReader, SerializedFileReader};

fn run(dir: &Path, output: &str, rest: &str) -> Manifest {
    let text = format!(
        "[experiment]\nname = 't'\nrounds = 1000\nseed = 3\nchunk_rounds = 300\n{rest}\n\
         [[seats]]\nstrategy = 'random'\n[output]\ndir = '{}'\n{output}\n",
        dir.display().to_string().replace('\\', "/")
    );
    run_experiment_text(&text, &RunOverrides::default(), &mut |_, _, _| {}).unwrap();
    Manifest::from_json(&std::fs::read_to_string(dir.join("manifest.json")).unwrap()).unwrap()
}

fn parquet_rows(dir: &Path) -> u64 {
    let rows = |path| {
        let file = SerializedFileReader::new(std::fs::File::open(path).unwrap()).unwrap();
        file.metadata().file_metadata().num_rows() as u64
    };
    dir.read_dir().unwrap().map(|f| rows(f.unwrap().path())).sum()
}

fn csv_rows(dir: &Path) -> u64 {
    let rows = |path| csv::Reader::from_path(path).unwrap().records().count() as u64;
    dir.read_dir().unwrap().map(|f| rows(f.unwrap().path())).sum()
}

#[test]
fn the_manifest_counts_the_rows_of_each_table() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("run");
    let manifest = run(&dir, "hands = 'both'\ndecisions = 'parquet'\nbets = 'both'\nsample_every = 2", "");
    assert_eq!(manifest.tables.keys().collect::<Vec<_>>(), ["bets", "decisions", "hands"]);
    let (hands, decisions) = (&manifest.tables["hands"], &manifest.tables["decisions"]);
    assert!(hands.rows >= 500);
    assert_eq!(hands.rows, parquet_rows(&dir.join("hands")));
    assert_eq!(hands.rows, csv_rows(&dir.join("hands_csv")));
    assert_eq!(decisions.rows, parquet_rows(&dir.join("decisions")));
    assert_eq!((hands.csv.unwrap().files, decisions.parquet.unwrap().files), (4, 4));
    assert_eq!(decisions.csv, None);
    let bets = &manifest.tables["bets"]; // [FR-IO-030]
    assert_eq!(bets.rows, 500);
    assert_eq!((parquet_rows(&dir.join("bets")), csv_rows(&dir.join("bets_csv"))), (500, 500));
    assert_eq!((bets.parquet.unwrap().files, bets.csv.unwrap().files), (4, 4));
    assert_eq!(table_problems(&dir, &manifest.tables).unwrap(), Vec::<String>::new());

    let nothing = run(&tmp.path().join("none"), "excel_summary = true", "");
    assert!(nothing.tables.is_empty());
}

#[test]
fn missing_and_damaged_files_are_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("run");
    let manifest = run(&dir, "hands = 'csv'\ndecisions = 'csv'\nbets = 'parquet'", "");
    let problems = || table_problems(&dir, &manifest.tables).unwrap();

    let part = dir.join("hands_csv/part-000001.csv");
    let whole = std::fs::read(&part).unwrap();
    std::fs::write(&part, &whole[..whole.len() / 2]).unwrap();
    let cut = problems();
    assert!(cut.len() == 1 && cut[0].contains("hands_csv") && cut[0].contains("cut short"), "{cut:?}");

    std::fs::remove_file(&part).unwrap();
    let missing = problems();
    assert!(missing.len() == 1 && missing[0].contains("holds 3 files, but the run wrote 4"), "{missing:?}");

    std::fs::write(&part, &whole).unwrap();
    std::fs::write(dir.join("hands_csv/mine.csv"), "a").unwrap();
    let added = problems();
    assert!(added.len() == 1 && added[0].contains("holds 5 files, but the run wrote only 4: take out"), "{added:?}");
    std::fs::remove_file(dir.join("hands_csv/mine.csv")).unwrap();
    std::fs::remove_dir_all(dir.join("decisions_csv")).unwrap();
    let gone = problems();
    assert!(gone.len() == 1 && gone[0].contains("decisions_csv") && gone[0].contains("holds 0 files"), "{gone:?}");

    let part = dir.join("bets/part-000002.parquet");
    let whole = std::fs::read(&part).unwrap();
    std::fs::write(&part, &whole[..whole.len() - 1]).unwrap();
    assert!(problems()[0].contains("bets") && problems()[0].contains("cut short"), "{:?}", problems());
    std::fs::remove_file(&part).unwrap();
    assert!(problems()[0].contains("holds 3 files, but the run wrote 4 with 1000 rows"), "{:?}", problems());
}

/// [FR-RUN-009]
#[test]
fn an_error_while_a_sweep_plays_names_its_point() {
    let tmp = tempfile::tempdir().unwrap();
    // The second point cannot write its rows: a file is where their folder goes.
    let dir = tmp.path().join("run");
    let text = format!(
        "[experiment]\nname = 's'\nrounds = 100\nseed = 3\n[[seats]]\nstrategy = 'book_card'\n\
         [output]\ndir = '{}'\nhands = 'csv'\n[sweep]\n'rules.decks' = [1, 2]\n",
        dir.display().to_string().replace('\\', "/")
    );
    let mut block = |id: u32, _: usize, _: &str| {
        if id == 1 {
            // Made here, since a run starts only in an empty folder.
            std::fs::create_dir_all(dir.join("point-001/hands_csv/part-000000.csv")).unwrap();
        }
    };
    let error = run_experiment_text(&text, &RunOverrides::default(), &mut block).unwrap_err().to_string();
    assert!(error.starts_with("sweep point 1 (") && error.contains("rules.decks"), "{error}");
}

#[test]
fn a_run_records_its_settings_beside_the_original_text() {
    // [FR-IO-025] Also those of each sweep point.
    let tmp = tempfile::tempdir().unwrap();
    let manifest = run(&tmp.path().join("plain"), "excel_summary = true", "");
    let resolved = manifest.resolved_config.as_ref().unwrap();
    assert!(!manifest.config_toml.contains("penetration"));
    assert_eq!(resolved["rules"]["penetration"].as_float(), Some(0.75));
    assert_eq!(resolved["output"]["excel_summary"].as_bool(), Some(true));
    assert_eq!(resolved["seats"][0]["params"]["p_insurance"].as_float(), Some(0.5));

    let dir = tmp.path().join("sweep");
    let text = format!(
        "[experiment]\nname = 's'\nrounds = 100\nseed = 3\n[[seats]]\nstrategy = 'book_card'\n\
         [output]\ndir = '{}'\nexcel_summary = true\n[sweep]\n'rules.decks' = [1, 2]\n",
        dir.display().to_string().replace('\\', "/")
    );
    let out = run_experiment_text(&text, &RunOverrides::default(), &mut |_, _, _| {}).unwrap();
    for (point, decks) in out.points.iter().zip([1, 2]) {
        let resolved = point.manifest.resolved_config.as_ref().unwrap();
        assert_eq!(resolved["rules"]["decks"].as_integer(), Some(decks));
        assert_eq!(resolved["output"]["excel_summary"].as_bool(), Some(true), "as the file says");
    }
}
