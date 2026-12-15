//! Workspace layout checks.

use std::path::Path;

fn read_toml(path: &Path) -> toml::Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    toml::from_str(&text).unwrap()
}

fn str_list<'a>(v: &'a toml::Value, key: &str) -> Vec<&'a str> {
    v[key].as_array().unwrap().iter().map(|m| m.as_str().unwrap()).collect()
}

// [NFR-VIZ-001]
#[test]
fn default_build_does_not_include_tauri() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let workspace = read_toml(&root.join("Cargo.toml"));
    let ws = &workspace["workspace"];

    assert!(str_list(ws, "members").contains(&"crates/bj-viz"));
    let defaults = str_list(ws, "default-members");
    assert!(!defaults.contains(&"crates/bj-viz"), "bj-viz must stay out of default-members");

    for member in defaults {
        let manifest = read_toml(&root.join(member).join("Cargo.toml"));
        for section in ["dependencies", "build-dependencies"] {
            if let Some(deps) = manifest.get(section).and_then(|d| d.as_table()) {
                for name in deps.keys() {
                    assert!(
                        !name.starts_with("tauri") && name != "bj-viz",
                        "{member} depends on {name}, which pulls Tauri into the default build"
                    );
                }
            }
        }
    }
}
