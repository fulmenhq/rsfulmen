//! Differential corpus test: parse every embedded and test YAML file in the
//! repository through both `serde_yaml_ng` and `yamlprims =0.5.0` and assert
//! identical JSON values (or mutual rejection for intentionally malformed files).
#![cfg(feature = "foundry-core")]

use std::fs;
use std::path::{Path, PathBuf};

fn collect_yaml_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_yaml_files(&path, out);
        } else if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("yaml" | "yml")
        ) {
            out.push(path);
        }
    }
}

#[test]
fn differential_corpus_serde_yaml_vs_yamlprims() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for rel in ["config", "schemas", "src", "tests", ".crucible"] {
        collect_yaml_files(&root.join(rel), &mut files);
    }
    files.sort();
    assert!(
        files.len() >= 80,
        "expected >= 80 YAML files in corpus, found {}",
        files.len()
    );

    let mut parsed_ok = 0usize;
    let mut mutual_err = 0usize;
    let mut deltas = Vec::new();

    for path in &files {
        let rel = path.strip_prefix(&root).unwrap_or(path);
        let text =
            fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", rel.display()));

        let serde_res: Result<serde_json::Value, _> = serde_yaml::from_str(&text);
        let prims_res: Result<serde_json::Value, _> = yamlprims::from_str(&text);

        match (serde_res, prims_res) {
            (Ok(expected), Ok(actual)) => {
                if actual != expected {
                    deltas.push(format!(
                        "{}: JSON value differs between serde_yaml_ng and yamlprims",
                        rel.display()
                    ));
                } else {
                    parsed_ok += 1;
                }
            }
            (Err(_), Err(_)) => {
                mutual_err += 1;
            }
            (Ok(_), Err(err)) => {
                deltas.push(format!(
                    "{}: serde_yaml_ng succeeded, yamlprims failed: {err}",
                    rel.display()
                ));
            }
            (Err(err), Ok(_)) => {
                deltas.push(format!(
                    "{}: yamlprims succeeded, serde_yaml_ng failed: {err}",
                    rel.display()
                ));
            }
        }
    }

    assert!(
        deltas.is_empty(),
        "differential corpus deltas ({} of {} files):\n{}",
        deltas.len(),
        files.len(),
        deltas.join("\n")
    );
    assert!(parsed_ok >= 80, "parsed_ok={parsed_ok}");
    eprintln!(
        "differential corpus clean: {parsed_ok} matched, {mutual_err} mutually rejected ({} total)",
        files.len()
    );
}
