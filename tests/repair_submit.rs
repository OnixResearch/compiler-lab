//! Exercise the generator-neutral repair submission action through the binary.

#![cfg(unix)]

use serde_json::Value;
use std::{fs, path::PathBuf, process::Command};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn manifest() -> PathBuf {
    root().join("src/validation/repair/submissions/example.json")
}

#[test]
fn submit_reports_unavailable_without_the_pinned_verifier() {
    let out = root().join("target/repair-submit-unavailable");
    let _ = fs::remove_dir_all(&out);
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "repair", "--out"])
        .arg(&out)
        .args(["submit", "--rust-verify"])
        .arg(root().join("target/absent-verus"))
        .arg("--vermilion-root")
        .arg(root().join("target/absent-verus"))
        .arg("--manifest")
        .arg(manifest())
        .output()
        .expect("run the submission");
    assert!(!output.status.success());
    let report: Value =
        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
    assert_eq!(report["outcome"], "unavailable");
}

#[test]
fn submit_rejects_a_mode_flag_mismatch() {
    let mut manifest_value: Value =
        serde_json::from_slice(&fs::read(manifest()).unwrap()).unwrap();
    manifest_value["edit_mode"] = Value::from("implementation");
    let directory = root().join("target/repair-submit-mode");
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).unwrap();
    for name in ["original.rs", "candidate.rs"] {
        fs::copy(
            root().join("src/validation/repair/submissions").join(name),
            directory.join(name),
        )
        .unwrap();
    }
    let path = directory.join("submission.json");
    fs::write(&path, serde_json::to_vec(&manifest_value).unwrap()).unwrap();
    let out = directory.join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "repair", "--out"])
        .arg(&out)
        .args(["submit", "--rust-verify", "absent", "--vermilion-root", "absent", "--manifest"])
        .arg(&path)
        .output()
        .expect("run the mismatched submission");
    assert!(!output.status.success());
    let report: Value =
        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
    assert_eq!(report["outcome"], "harness_error");
    assert!(report["detail"].as_str().unwrap().contains("disagree"));
}
