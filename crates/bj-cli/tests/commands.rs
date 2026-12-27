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
    for (seat, why) in [
        ("strategy = \"nobody\"", "unknown strategy"),
        ("strategy = \"book_card\"\nbettor = \"nobody\"", "bettor: unknown type"),
    ] {
        let text = format!("[experiment]\nname = \"bad\"\nrounds = 10\nseed = 1\n[[seats]]\n{seat}\n");
        std::fs::write(&bad, text).unwrap();
        let path = bad.to_str().unwrap();
        let (validate, run) = (bjsim(&["validate", path]), bjsim(&["run", path]));
        assert!(!validate.status.success() && !run.status.success());
        assert!(stderr(&validate).contains(why), "{}", stderr(&validate));
        assert_eq!(stderr(&validate), stderr(&run));
    }
}

// [FR-RUN-016]
#[test]
fn bench_prints_rounds_per_second() {
    let out = bjsim(&["bench", "--strategy", "dealer_mimic"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(text.starts_with("dealer_mimic: ") && text.contains(" rounds/sec"), "{text}");
}
