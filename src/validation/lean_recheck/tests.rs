use super::*;

fn output(status: ProcessStatus, code: Option<i32>, stdout: &str, stderr: &str) -> ProcessOutput {
    ProcessOutput {
        status,
        exit_code: code,
        stdout: stdout.into(),
        stderr: stderr.into(),
        elapsed_ms: 1,
    }
}

#[test]
fn zero_exit_without_positive_checker_record_is_not_acceptance() {
    let result = output(ProcessStatus::Success, Some(0), "", "");
    assert_eq!(checker_verdict("official", &result), "error");
    assert_eq!(checker_verdict("nanoda", &result), "error");
}

#[test]
fn checker_reports_need_nonempty_checked_declarations() {
    let result = output(
        ProcessStatus::Success,
        Some(0),
        "Checked 0 declarations with no errors\n",
        "",
    );
    assert_eq!(checker_verdict("nanoda", &result), "error");
    let result = output(
        ProcessStatus::Success,
        Some(0),
        "Checked 17 declarations with no errors\n",
        "",
    );
    assert_eq!(checker_verdict("nanoda", &result), "accepted");
}

#[test]
fn infrastructure_failure_is_not_invalid_proof_rejection() {
    let result = output(
        ProcessStatus::Failure,
        Some(1),
        "",
        "object file does not exist",
    );
    assert_eq!(checker_verdict("official", &result), "error");
    assert_eq!(checker_verdict("nanoda", &result), "error");
}

#[test]
fn invalid_control_needs_the_expected_kernel_error() {
    let official = output(
        ProcessStatus::Failure,
        Some(1),
        "replaying ArenaInvalid with --fresh",
        "(kernel) declaration type mismatch",
    );
    assert_eq!(checker_verdict("official", &official), "rejected");
    let independent = output(
        ProcessStatus::Failure,
        Some(101),
        "",
        "assertion failed: self.def_eq(u, v)",
    );
    assert_eq!(checker_verdict("nanoda", &independent), "rejected");
}

#[test]
fn timeout_does_not_become_a_rejection() {
    let result = output(
        ProcessStatus::Timeout,
        Some(1),
        "",
        "assertion failed: self.def_eq(u, v)",
    );
    assert_eq!(checker_verdict("nanoda", &result), "timeout");
}

#[test]
fn pinned_control_contains_the_arena_wrong_literal() {
    assert_eq!(
        format!("{:x}", Sha256::digest(CONTROL.as_bytes())),
        CONTROL_SHA256
    );
    assert!(CONTROL.contains("mkNatLit 1111111111"));
    assert!(CONTROL.contains("debug.skipKernelTC"));
}

#[test]
fn export_identity_needs_the_requested_theorem() {
    let work = tempfile::tempdir().unwrap();
    let path = work.path().join("export.ndjson");
    fs::write(
        &path,
        concat!(
            "{\"meta\":{\"format\":{\"version\":\"3.1.0\"}}}\n",
            "{\"str\":{\"pre\":0,\"str\":\"actual\"},\"in\":1}\n",
            "{\"thm\":{\"name\":1}}\n",
        ),
    )
    .unwrap();
    assert!(inspect_export(&path, &["actual".into()], "3.1.0", true).is_ok());
    assert!(inspect_export(&path, &["other".into()], "3.1.0", true).is_err());
    assert!(inspect_export(&path, &["actual".into()], "4.0.0", true).is_err());
}

#[test]
fn sorry_and_native_compiler_axioms_block_the_export() {
    for axiom in ["sorryAx", "Lean.trustCompiler"] {
        let work = tempfile::tempdir().unwrap();
        let path = work.path().join("export.ndjson");
        fs::write(&path, format!(
            "{{\"meta\":{{\"format\":{{\"version\":\"3.1.0\"}}}}}}\n{{\"str\":{{\"pre\":0,\"str\":\"{axiom}\"}},\"in\":1}}\n{{\"axiom\":{{\"name\":1}}}}\n{{\"str\":{{\"pre\":0,\"str\":\"claim\"}},\"in\":2}}\n{{\"thm\":{{\"name\":2}}}}\n"
        )).unwrap();
        assert!(inspect_export(&path, &["claim".into()], "3.1.0", true).is_err());
    }
}

#[test]
fn checker_disagreement_blocks_acceptance() {
    for pair in [["accepted", "rejected"], ["rejected", "accepted"]] {
        assert_eq!(
            recheck_outcome(pair, ["rejected", "rejected"]),
            ("checker-disagreement", true)
        );
        assert_eq!(
            recheck_outcome(["accepted", "accepted"], pair),
            ("checker-disagreement", true)
        );
    }
    assert_eq!(
        recheck_outcome(["accepted", "accepted"], ["rejected", "rejected"]),
        ("accepted", false)
    );
    assert_eq!(
        recheck_outcome(["rejected", "rejected"], ["rejected", "rejected"]),
        ("proof-failure", false)
    );
    assert_eq!(
        recheck_outcome(["accepted", "error"], ["rejected", "rejected"]),
        ("unavailable", false)
    );
    assert_eq!(
        recheck_outcome(["accepted", "accepted"], ["error", "rejected"]),
        ("invalid-control-failure", false)
    );
}
