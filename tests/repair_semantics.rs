//! Exercise the finite repair-semantics profile through the real binary.

#![cfg(unix)]

use serde_json::Value;
use std::{fs, path::PathBuf, process::Command};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn policy() -> PathBuf {
    root().join("src/validation/repair_semantics/policy.json")
}

#[test]
fn positive_policy_passes_and_names_every_status() {
    let out = root().join("target/repair-semantics-positive");
    let _ = fs::remove_dir_all(&out);
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "repair-semantics", "--manifest"])
        .arg(policy())
        .arg("--out")
        .arg(&out)
        .output()
        .expect("run the repair-semantics check");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value =
        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
    assert_eq!(report["outcome"], "pass");
    assert_eq!(report["useful_behavior"], true);
    assert_eq!(report["preservation"], true);
    assert_eq!(report["correction"], true);
    assert_eq!(report["termination"], "bounded");
    assert_eq!(report["artifact"]["matches"], report["artifact"]["total"]);
    let cases = report["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 9);
    assert!(cases.iter().all(|case| case["passed"] == true));
}

#[test]
fn changed_domain_is_a_task_change() {
    let mut manifest: Value = serde_json::from_slice(&fs::read(policy()).unwrap()).unwrap();
    manifest["domain"]["lengths"]
        .as_array_mut()
        .unwrap()
        .push(Value::from(3));
    let directory = root().join("target/repair-semantics-changed");
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join("policy.json");
    fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let out = directory.join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
        .args(["validate", "repair-semantics", "--manifest"])
        .arg(&path)
        .arg("--out")
        .arg(&out)
        .output()
        .expect("run the changed policy");
    assert!(!output.status.success());
    let report: Value =
        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
    assert_eq!(report["outcome"], "harness_error");
    assert!(report["detail"].as_str().unwrap().contains("task digest"));
}
