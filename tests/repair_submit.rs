//! Exercise the generator-neutral repair submission action through the binary.

#![cfg(all(unix, feature = "validation-verus"))]

use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn manifest() -> PathBuf {
    root().join("src/validation/repair/submissions/example.json")
}

fn implementation_manifest(directory: &Path) -> PathBuf {
    let mut value: Value = serde_json::from_slice(&fs::read(manifest()).unwrap()).unwrap();
    value["edit_mode"] = Value::from("implementation");
    let policy = root().join("src/validation/repair_semantics/policy.json");
    let digest = blake3::hash(&fs::read(policy).unwrap())
        .to_hex()
        .to_string();
    value["semantic"] = serde_json::json!({ "policy_blake3": digest });
    for name in ["original.rs", "candidate.rs"] {
        fs::copy(
            root().join("src/validation/repair/submissions").join(name),
            directory.join(name),
        )
        .unwrap();
    }
    let path = directory.join("submission.json");
    fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    path
}

fn run_submission(
    out: &Path,
    submission: &Path,
    semantic: Option<&Path>,
    implementation: bool,
) -> (bool, Value) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_compiler-lab"));
    command
        .args(["validate", "repair", "--out"])
        .arg(out)
        .args(["submit", "--rust-verify"])
        .arg(root().join("target/absent-verus"))
        .arg("--vermilion-root")
        .arg(root().join("target/absent-verus"))
        .arg("--manifest")
        .arg(submission);
    if implementation {
        command.arg("--allow-implementation-repair");
    }
    if let Some(path) = semantic {
        command.arg("--semantic-policy").arg(path);
    }
    let output = command.output().expect("run the submission");
    let report: Value =
        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
    (output.status.success(), report)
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
    let mut manifest_value: Value = serde_json::from_slice(&fs::read(manifest()).unwrap()).unwrap();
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
        .args([
            "submit",
            "--rust-verify",
            "absent",
            "--vermilion-root",
            "absent",
            "--manifest",
        ])
        .arg(&path)
        .output()
        .expect("run the mismatched submission");
    assert!(!output.status.success());
    let report: Value =
        serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
    assert_eq!(report["outcome"], "harness_error");
    assert!(report["detail"].as_str().unwrap().contains("disagree"));
}

fn artifact_fixture() -> PathBuf {
    root().join("src/validation/repair/submissions/artifact")
}

fn copy_artifact_fixture(directory: &Path) {
    for name in [
        "report.json",
        "bundle.json",
        "probe.o",
        "probe.verus.rs",
        "original.rs",
        "submission.json",
    ] {
        fs::copy(artifact_fixture().join(name), directory.join(name)).unwrap();
    }
}

#[test]
fn submit_rejects_a_malformed_artifact_section() {
    let directory = root().join("target/repair-submit-artifact");
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).unwrap();
    let mut value: Value = serde_json::from_slice(&fs::read(manifest()).unwrap()).unwrap();
    value["artifact"] = serde_json::json!({"report": "artifact-proof.json"});
    for name in ["original.rs", "candidate.rs"] {
        fs::copy(
            root().join("src/validation/repair/submissions").join(name),
            directory.join(name),
        )
        .unwrap();
    }
    let submission = directory.join("submission.json");
    fs::write(&submission, serde_json::to_vec(&value).unwrap()).unwrap();
    let (success, report) = run_submission(&directory.join("out"), &submission, None, false);
    assert!(!success);
    assert_eq!(report["outcome"], "harness_error");
    assert!(report["detail"].as_str().unwrap().contains("invalid"));
}

#[test]
fn submit_accepts_a_matching_artifact_proof() {
    let out = root().join("target/repair-submit-artifact-pass");
    let _ = fs::remove_dir_all(&out);
    let (success, report) = run_submission(
        &out,
        &artifact_fixture().join("submission.json"),
        None,
        false,
    );
    assert!(!success);
    assert_eq!(report["outcome"], "unavailable");
    assert_eq!(
        report["artifact"]["claim"],
        "verus-source-rustc-object-hol-lab-eval-v2"
    );
    assert_eq!(
        report["artifact"]["source_sha256"],
        "2178f1680aa17729526691b4e89fa7ce9bebbd38119dd8b1481280c193ddc708"
    );
    assert!(out.join("artifact/report.json").is_file());
    assert!(out.join("artifact/bundle.json").is_file());
    assert!(out.join("artifact/object.bin").is_file());
}

#[test]
#[ignore = "needs the retained verus-artifact run and HOL checker"]
fn submit_rechecks_an_artifact_proof() {
    let out = root().join("target/repair-submit-artifact-recheck");
    let _ = fs::remove_dir_all(&out);
    let (success, report) = run_submission(
        &out,
        &artifact_fixture().join("submission-recheck.json"),
        None,
        false,
    );
    assert!(!success);
    assert_eq!(report["outcome"], "unavailable");
    assert_eq!(
        report["artifact"]["recheck"]["bundle_sha256"],
        "55364a143f9ff69cf37abebf1ddfee1bc37d52a0ef9a2b499805fa56b8e361fb"
    );
    assert_eq!(report["artifact"]["recheck"]["verus_reexecuted"], false);
    assert_eq!(report["artifact"]["recheck"]["rustc_reexecuted"], false);
    assert!(out.join("artifact/recheck-report.json").is_file());
    assert!(out.join("artifact/recheck/report.json").is_file());
}

#[test]
fn submit_rejects_a_stale_artifact_source() {
    let directory = root().join("target/repair-submit-artifact-stale");
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).unwrap();
    copy_artifact_fixture(&directory);
    let submission = directory.join("submission.json");
    let mut value: Value = serde_json::from_slice(&fs::read(&submission).unwrap()).unwrap();
    value["artifact"]["source_sha256"] = Value::from("0".repeat(64));
    fs::write(&submission, serde_json::to_vec(&value).unwrap()).unwrap();
    let (success, report) = run_submission(&directory.join("out"), &submission, None, false);
    assert!(!success);
    assert_eq!(report["outcome"], "harness_error");
    assert!(report["detail"].as_str().unwrap().contains("source"));
}

#[test]
fn submit_rejects_a_missing_artifact_bundle() {
    let directory = root().join("target/repair-submit-artifact-missing");
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).unwrap();
    copy_artifact_fixture(&directory);
    let submission = directory.join("submission.json");
    let mut value: Value = serde_json::from_slice(&fs::read(&submission).unwrap()).unwrap();
    value["artifact"]["bundle"] = Value::from("absent.json");
    fs::write(&submission, serde_json::to_vec(&value).unwrap()).unwrap();
    let (success, report) = run_submission(&directory.join("out"), &submission, None, false);
    assert!(!success);
    assert_eq!(report["outcome"], "harness_error");
    assert!(
        report["detail"]
            .as_str()
            .unwrap()
            .contains("bundle is absent")
    );
}

#[test]
fn implementation_submission_requires_a_semantic_policy() {
    let directory = root().join("target/repair-submit-semantic-missing");
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).unwrap();
    let submission = implementation_manifest(&directory);
    let (success, report) = run_submission(&directory.join("out"), &submission, None, true);
    assert!(!success);
    assert_eq!(report["outcome"], "harness_error");
    assert!(
        report["detail"]
            .as_str()
            .unwrap()
            .contains("repair-semantics")
    );
}

#[test]
fn stale_semantic_policy_is_rejected() {
    let directory = root().join("target/repair-submit-semantic-stale");
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).unwrap();
    let submission = implementation_manifest(&directory);
    let policy = directory.join("policy.json");
    let mut value: Value = serde_json::from_slice(
        &fs::read(root().join("src/validation/repair_semantics/policy.json")).unwrap(),
    )
    .unwrap();
    value["domain"]["lengths"]
        .as_array_mut()
        .unwrap()
        .push(Value::from(3));
    fs::write(&policy, serde_json::to_vec(&value).unwrap()).unwrap();
    let (success, report) =
        run_submission(&directory.join("out"), &submission, Some(&policy), true);
    assert!(!success);
    assert_eq!(report["outcome"], "harness_error");
    assert_eq!(report["semantic"]["passed"], false);
    assert!(report["detail"].as_str().unwrap().contains("task digest"));
}

#[test]
fn implementation_submission_rejects_a_changed_policy_identity() {
    let directory = root().join("target/repair-submit-semantic-identity");
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).unwrap();
    let submission = implementation_manifest(&directory);
    let mut value: Value = serde_json::from_slice(&fs::read(&submission).unwrap()).unwrap();
    value["semantic"]["policy_blake3"] =
        Value::from(blake3::hash(b"other policy").to_hex().to_string());
    fs::write(&submission, serde_json::to_vec(&value).unwrap()).unwrap();
    let policy = root().join("src/validation/repair_semantics/policy.json");
    let (success, report) =
        run_submission(&directory.join("out"), &submission, Some(&policy), true);
    assert!(!success);
    assert_eq!(report["outcome"], "harness_error");
    assert!(report["detail"].as_str().unwrap().contains("policy digest"));
}

#[test]
fn a_passing_semantic_policy_precedes_the_verifier_gate() {
    let directory = root().join("target/repair-submit-semantic-pass");
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).unwrap();
    let submission = implementation_manifest(&directory);
    let policy = root().join("src/validation/repair_semantics/policy.json");
    let out = directory.join("out");
    let (success, report) = run_submission(&out, &submission, Some(&policy), true);
    assert!(!success);
    assert_eq!(report["outcome"], "unavailable");
    assert_eq!(report["semantic"]["passed"], true);
    assert_eq!(report["semantic"]["outcome"], "pass");
    assert!(report["semantic"]["report_blake3"].is_string());
    let retained = out.join("semantic-policy.json");
    assert!(retained.is_file());
    assert_eq!(
        blake3::hash(&fs::read(&retained).unwrap())
            .to_hex()
            .to_string(),
        report["semantic"]["policy_blake3"].as_str().unwrap()
    );
}
