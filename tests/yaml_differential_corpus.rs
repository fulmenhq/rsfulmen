//! Corpus smoke test: every valid embedded and test YAML file in the repository
//! parses cleanly through `yamlprims =0.5.0` and projects to JSON.
#![cfg(all(feature = "yaml", feature = "json"))]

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
fn yamlprims_loads_entire_repository_corpus() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for rel in ["config", "schemas", "src", "tests", ".crucible"] {
        collect_yaml_files(&root.join(rel), &mut files);
    }
    files.sort();
    assert!(files.len() >= 80, "expected >= 80 YAML files");

    let mut parsed_ok = 0usize;
    let mut expected_malformed = 0usize;
    let mut multi_doc_ok = 0usize;

    for path in &files {
        let rel = path.strip_prefix(&root).unwrap_or(path);
        let rel_str = rel.to_string_lossy();
        let text =
            fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", rel.display()));

        let res = rsfulmen::yaml::load_value(&text);
        if rel_str.contains("malformed") {
            assert!(
                res.is_err(),
                "{} should be rejected as malformed",
                rel.display()
            );
            expected_malformed += 1;
        } else if matches!(
            &res,
            Err(err) if err.kind == rsfulmen::yaml::ErrorKind::MultipleDocuments
        ) {
            let docs = yamlprims::load_all(&text)
                .unwrap_or_else(|e| panic!("load_all {}: {e}", rel.display()));
            assert!(docs.len() > 1, "{}: expected multiple docs", rel.display());
            for doc in docs {
                rsfulmen::yaml::value_to_json(doc.root().value())
                    .unwrap_or_else(|e| panic!("json project {}: {e}", rel.display()));
            }
            multi_doc_ok += 1;
        } else {
            let val = res.unwrap_or_else(|e| panic!("load {}: {e}", rel.display()));
            rsfulmen::yaml::value_to_json(&val)
                .unwrap_or_else(|e| panic!("json project {}: {e}", rel.display()));
            parsed_ok += 1;
        }
    }

    assert!(parsed_ok >= 80, "parsed_ok={parsed_ok}");
    assert!(
        expected_malformed >= 2,
        "expected_malformed={expected_malformed}"
    );
    assert_eq!(multi_doc_ok, 1, "expected 1 multi-document crucible asset");
}
