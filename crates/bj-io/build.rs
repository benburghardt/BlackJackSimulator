//! Tells the crate which git commit it is built from, as `BJSIM_GIT_COMMIT`.
//! Never fails the build: without git or a repository the commit is `unknown`.
//! [FR-RUN-019]

use std::path::Path;
use std::process::Command;

const UNKNOWN: &str = "unknown";

/// Everything that decides how a run turns out, relative to the workspace root.
const SOURCES: [&str; 7] = [
    "crates/bj-core/src",
    "crates/bj-strategy/src",
    "crates/bj-sim/src",
    "crates/bj-io/src",
    "crates/bj-cli/src",
    "strategies",
    "Cargo.lock",
];

fn git(program: &str, dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new(program).arg("-C").arg(dir).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The commit checked out in the workspace `root`, with `-dirty` if a tracked
/// source file differs from it.
pub fn commit(program: &str, root: &Path) -> String {
    // A copy of the sources inside some other repository is not that commit's.
    let ours = git(program, root, &["ls-files", "--error-unmatch", "crates/bj-io/build.rs"]);
    let Some(head) = ours.and_then(|_| git(program, root, &["rev-parse", "HEAD"])) else {
        return UNKNOWN.into();
    };
    let mut status = vec!["status", "--porcelain", "--untracked-files=no", "--"];
    status.extend(SOURCES);
    match git(program, root, &status) {
        Some(changes) if changes.is_empty() => head,
        _ => format!("{head}-dirty"),
    }
}

#[allow(dead_code)] // the crate's tests include this file for `commit`
fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    println!("cargo:rustc-env=BJSIM_GIT_COMMIT={}", commit("git", &root));

    println!("cargo:rerun-if-changed=build.rs");
    for source in SOURCES {
        println!("cargo:rerun-if-changed={}", root.join(source).display());
    }
    // The log changes with every commit and checkout; HEAD covers repositories
    // that keep no log. A path that does not exist would rebuild every time.
    for name in ["HEAD", "logs/HEAD"] {
        if let Some(path) = git("git", &root, &["rev-parse", "--git-path", name]) {
            let path = root.join(path);
            if path.exists() {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }
}
