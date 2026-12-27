//! The commit the build script finds, with and without git. [FR-RUN-019]

use std::path::Path;
use std::process::Command;

#[path = "../build.rs"]
#[allow(dead_code)]
mod build_script;

use build_script::commit;

fn git(dir: &Path, args: &[&str]) -> bool {
    let identity = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "core.autocrlf=false"];
    let out = Command::new("git").arg("-C").arg(dir).args(identity).args(args).output();
    out.is_ok_and(|o| o.status.success())
}

#[test]
fn unknown_without_git_or_a_repository() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(commit("no-such-git", dir.path()), "unknown");
    assert_eq!(commit("git", dir.path()), "unknown");
}

#[test]
fn names_the_commit_and_whether_the_sources_differ_from_it() {
    let dir = tempfile::tempdir().unwrap();
    if !git(dir.path(), &["init", "-q"]) {
        return; // no git here, which the other test covers
    }
    // Sources copied into someone else's repository are not of its commits.
    std::fs::write(dir.path().join("other"), "x").unwrap();
    assert!(git(dir.path(), &["add", "."]) && git(dir.path(), &["commit", "-qm", "other"]));
    assert_eq!(commit("git", dir.path()), "unknown");

    let source = dir.path().join("crates/bj-io");
    std::fs::create_dir_all(source.join("src")).unwrap();
    std::fs::write(source.join("build.rs"), "x").unwrap();
    std::fs::write(source.join("src/lib.rs"), "x").unwrap();
    assert!(git(dir.path(), &["add", "."]) && git(dir.path(), &["commit", "-qm", "sources"]));
    let head = commit("git", dir.path());
    assert!(head.len() >= 40 && head.bytes().all(|b| b.is_ascii_hexdigit()), "{head}");

    std::fs::write(dir.path().join("other"), "y").unwrap();
    assert_eq!(commit("git", dir.path()), head, "not a source");
    std::fs::write(source.join("src/lib.rs"), "y").unwrap();
    assert_eq!(commit("git", dir.path()), format!("{head}-dirty"));
}

#[test]
fn the_build_recorded_what_the_script_finds() {
    let recorded = bj_io::run::GIT_COMMIT;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let bare = |c: &str| c.trim_end_matches("-dirty").to_string();
    assert_eq!(bare(recorded), bare(&commit("git", &root)));
}
