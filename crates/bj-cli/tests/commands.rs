//! `bjsim validate` and `bjsim bench` as a user runs them.

use std::path::Path;
use std::process::{Command, Output};

fn bjsim(args: &[&str]) -> Output {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    Command::new(env!("CARGO_BIN_EXE_bjsim")).args(args).current_dir(root).output().unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

// [FR-RUN-015]
#[test]
fn validate_accepts_a_shipped_experiment() {
    let out = bjsim(&["validate", "experiments/example.toml"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains("valid"));
}

// [FR-RUN-015]
#[test]
fn validate_fails_with_the_message_of_run() {
    let bad = Path::new(env!("CARGO_TARGET_TMPDIR")).join("bad.toml");
    std::fs::write(&bad, "[experiment]\nname = \"bad\"\nrounds = 10\nseed = 1\n[[seats]]\nstrategy = \"nobody\"\n")
        .unwrap();
    let bad = bad.to_str().unwrap();
    let (validate, run) = (bjsim(&["validate", bad]), bjsim(&["run", bad]));
    assert!(!validate.status.success() && !run.status.success());
    assert!(stderr(&validate).contains("unknown strategy"), "{}", stderr(&validate));
    assert_eq!(stderr(&validate), stderr(&run));
}

// [FR-RUN-015] [FR-RUN-001] [FR-RUN-002] [FR-RUN-009]
#[test]
fn validate_rejects_keys_that_nothing_reads() {
    let check = |name: &str, rest: &str| {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        std::fs::write(&path, format!("[experiment]\nname = 'k'\nrounds = 10\nseed = 1\n{rest}")).unwrap();
        let out = bjsim(&["validate", path.to_str().unwrap()]);
        assert!(!out.status.success(), "{rest}");
        stderr(&out)
    };
    let error = check("option.toml", "[[seats]]\nstrategy = 'oracle_shoe'\nobjectve = 'shoe'\n");
    assert!(error.contains("objectve") && error.contains("objective"), "{error}");
    let error = check("rule.toml", "[rules]\ndeck = 2\n[[seats]]\nstrategy = 'book_card'\n");
    assert!(error.contains("`deck`"), "{error}");
    let sweep = "[[seats]]\nstrategy = 'book_card'\n[sweep]\n'seats[0].params.error_rate' = [0.1, 0.2]\n";
    let error = check("sweep.toml", sweep);
    assert!(error.contains("sweep point 0") && error.contains("error_rate"), "{error}");
}

// [FR-RUN-016]
#[test]
fn bench_prints_rounds_per_second() {
    let out = bjsim(&["bench", "--strategy", "dealer_mimic"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(text.starts_with("dealer_mimic: ") && text.contains(" rounds/sec"), "{text}");
}
