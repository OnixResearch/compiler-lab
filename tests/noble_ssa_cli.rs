//! End-to-end CLI integration tests for `compiler-lab noble-ssa-score` and
//! `compiler-lab noble-ssa-diff`.

use compiler_lab::noble_ssa::{DIFF_RECEIPT_SCHEMA, SCORE_RECEIPT_SCHEMA, verify_sealed_json};
use serde_json::Value;
use std::fs;
use std::process::Command;
use tempfile::tempdir;

fn compiler_lab_bin() -> &'static str {
    env!("CARGO_BIN_EXE_compiler-lab")
}

#[test]
fn noble_ssa_score_cli_baseline_comparison_and_seal() {
    let dir = tempdir().expect("tempdir");
    let baseline = dir.path().join("baseline.nssa");
    let candidate = dir.path().join("candidate.nssa");
    let out_dir = dir.path().join("out-pass");

    fs::write(
        &baseline,
        "fn slow(%a: i64, %b: i64) -> i64 {\n  %t0 = i64.mul %a, 2\n  %t1 = i64.add %t0, 0\n  %t2 = i64.xor %t1, 0\n  %t3 = i64.add %t2, %b\n  ret %t3\n}\n",
    )
    .expect("write baseline");
    fs::write(
        &candidate,
        "fn fast(%a: i64, %b: i64) -> i64 {\n  %t0 = i64.shl %a, 1\n  %out = i64.add %t0, %b\n  ret %out\n}\n",
    )
    .expect("write candidate");

    let output = Command::new(compiler_lab_bin())
        .args([
            "noble-ssa-score",
            "--candidate",
            candidate.to_str().expect("utf8"),
            "--baseline",
            baseline.to_str().expect("utf8"),
            "--candidate-id",
            "cli-fast",
            "--regalloc-checker",
            "--out",
            out_dir.to_str().expect("utf8"),
        ])
        .output()
        .expect("run noble-ssa-score");

    assert!(
        output.status.success(),
        "expected exit 0, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(out_dir.join("COMPLETE").is_file());

    let raw = fs::read_to_string(out_dir.join("noble_ssa_receipt.json")).expect("read receipt");
    assert!(verify_sealed_json(&raw), "receipt seal must verify");
    for forbidden in ["/home/", "/Users/", "/root/", "/nix/store/"] {
        assert!(!raw.contains(forbidden), "host path leaked: {forbidden}");
    }

    let parsed: Value = serde_json::from_str(&raw).expect("parse receipt");
    assert_eq!(parsed["schema"], SCORE_RECEIPT_SCHEMA);
    assert_eq!(parsed["verdict"], "PASS");
    assert_eq!(parsed["err_code"], "E_NONE");
    assert_eq!(parsed["discrepancy_count"], 0);
    assert_eq!(parsed["baseline_comparison"]["semantic_equivalent"], true);
    assert_eq!(parsed["baseline_comparison"]["strictly_better_cost"], true);
}

#[test]
fn noble_ssa_score_cli_fault_control_fails_closed_without_complete() {
    let dir = tempdir().expect("tempdir");
    let candidate = dir.path().join("candidate.nssa");
    let out_dir = dir.path().join("out-fault");

    fs::write(
        &candidate,
        "fn add1(%a: i64) -> i64 {\n  %out = i64.add %a, 1\n  ret %out\n}\n",
    )
    .expect("write candidate");

    let output = Command::new(compiler_lab_bin())
        .args([
            "noble-ssa-score",
            "--candidate",
            candidate.to_str().expect("utf8"),
            "--candidate-id",
            "cli-fault",
            "--inject-fault-control",
            "--out",
            out_dir.to_str().expect("utf8"),
        ])
        .output()
        .expect("run noble-ssa-score fault control");

    assert_eq!(output.status.code(), Some(1));
    assert!(!out_dir.join("COMPLETE").exists());

    let raw = fs::read_to_string(out_dir.join("noble_ssa_receipt.json")).expect("read receipt");
    assert!(verify_sealed_json(&raw));
    let parsed: Value = serde_json::from_str(&raw).expect("parse receipt");
    assert_eq!(parsed["verdict"], "NEURAL_FUZZ_DISCREPANCY");
    assert_eq!(parsed["err_code"], "E_SSA_FUZZ_DISCREPANCY");
    assert!(parsed["discrepancy_count"].as_u64().unwrap_or(0) >= 1);
}

#[test]
fn noble_ssa_diff_cli_batch_sweep_and_fault_detection() {
    let dir = tempdir().expect("tempdir");
    let batch = dir.path().join("batch.jsonl");
    let out_ok = dir.path().join("diff-ok");
    let out_fault = dir.path().join("diff-fault");

    let baseline = "fn b(%a: i64, %b: i64) -> i64 {\n  %t0 = i64.add %a, 0\n  %t1 = i64.add %t0, %b\n  ret %t1\n}\n";
    let fast = "fn f(%a: i64, %b: i64) -> i64 {\n  %out = i64.add %a, %b\n  ret %out\n}\n";
    let bad = "fn bad(%a: i64) -> i64 {\n  %out = i64.unknown %a\n  ret %out\n}\n";

    let lines = format!(
        "{}\n{}\n",
        serde_json::json!({"id": "c1", "candidate_ssa": fast, "baseline_ssa": baseline}),
        serde_json::json!({"id": "c2", "candidate_ssa": bad})
    );
    fs::write(&batch, lines).expect("write batch");

    let ok_out = Command::new(compiler_lab_bin())
        .args([
            "noble-ssa-diff",
            "--batch-jsonl",
            batch.to_str().expect("utf8"),
            "--out",
            out_ok.to_str().expect("utf8"),
        ])
        .output()
        .expect("run noble-ssa-diff");

    assert!(ok_out.status.success());
    assert!(out_ok.join("COMPLETE").is_file());
    let raw_ok = fs::read_to_string(out_ok.join("noble_ssa_diff_receipt.json")).expect("read diff");
    assert!(verify_sealed_json(&raw_ok));
    let parsed_ok: Value = serde_json::from_str(&raw_ok).expect("parse diff");
    assert_eq!(parsed_ok["schema"], DIFF_RECEIPT_SCHEMA);
    assert_eq!(parsed_ok["verdict"], "PASS");
    assert_eq!(parsed_ok["total_candidates"], 2);
    assert_eq!(parsed_ok["valid_ssa_count"], 1);
    assert_eq!(parsed_ok["parse_error_count"], 1);
    assert_eq!(parsed_ok["improved_cost_count"], 1);
    assert_eq!(parsed_ok["discrepancy_count"], 0);

    let fault_out = Command::new(compiler_lab_bin())
        .args([
            "noble-ssa-diff",
            "--batch-jsonl",
            batch.to_str().expect("utf8"),
            "--inject-fault-control",
            "--out",
            out_fault.to_str().expect("utf8"),
        ])
        .output()
        .expect("run noble-ssa-diff fault");

    assert_eq!(fault_out.status.code(), Some(1));
    assert!(!out_fault.join("COMPLETE").exists());
    let raw_fault =
        fs::read_to_string(out_fault.join("noble_ssa_diff_receipt.json")).expect("read fault diff");
    assert!(verify_sealed_json(&raw_fault));
    let parsed_fault: Value = serde_json::from_str(&raw_fault).expect("parse fault diff");
    assert_eq!(parsed_fault["verdict"], "NEURAL_FUZZ_DISCREPANCY");
    assert!(parsed_fault["discrepancy_count"].as_u64().unwrap_or(0) >= 1);
}

#[test]
fn noble_ssa_cli_const_unsigned_cmp_and_jit_bench_samples() {
    let dir = tempdir().expect("tempdir");
    let baseline = dir.path().join("u_base.nssa");
    let candidate = dir.path().join("u_cand.nssa");
    let batch = dir.path().join("u_batch.jsonl");
    let score_out = dir.path().join("score-out");
    let diff_out = dir.path().join("diff-out");

    let base_src = "\
fn u_cmp_base(%a: i64, %b: i64) -> i64 {
  %zero = const 0
  %one = i64.const 1
  %lt = i64.ult %a, %b
  %le = i64.ule %a, %b
  %gt = i64.ugt %a, %b
  %ge = i64.uge %a, %b
  %ne = i64.ne %a, %b
  %s0 = i64.add %lt, %le
  %s1 = i64.add %gt, %ge
  %s2 = i64.add %s0, %s1
  %s3 = i64.add %s2, %ne
  %s4 = i64.add %s3, %zero
  %out = i64.xor %s4, %one
  ret %out
}
";
    let cand_src = "\
fn u_cmp_cand(%a: i64, %b: i64) -> i64 {
  %c1 = const 1
  %ne = i64.ne %a, %b
  %two = const 2
  %sum = i64.add %two, %ne
  %out = i64.xor %sum, %c1
  ret %out
}
";
    fs::write(&baseline, base_src).expect("write baseline");
    fs::write(&candidate, cand_src).expect("write candidate");

    let score = Command::new(compiler_lab_bin())
        .args([
            "noble-ssa-score",
            "--candidate",
            candidate.to_str().expect("utf8"),
            "--baseline",
            baseline.to_str().expect("utf8"),
            "--candidate-id",
            "unsigned-const-bench",
            "--regalloc-checker",
            "--jit-bench-samples",
            "5",
            "--out",
            score_out.to_str().expect("utf8"),
        ])
        .output()
        .expect("run noble-ssa-score with jit bench");

    assert!(
        score.status.success(),
        "expected exit 0, stderr: {}",
        String::from_utf8_lossy(&score.stderr)
    );
    assert!(score_out.join("COMPLETE").is_file());
    let raw_score =
        fs::read_to_string(score_out.join("noble_ssa_receipt.json")).expect("read score receipt");
    assert!(verify_sealed_json(&raw_score));
    let parsed: Value = serde_json::from_str(&raw_score).expect("parse score receipt");
    assert_eq!(parsed["verdict"], "PASS");
    assert_eq!(parsed["baseline_comparison"]["semantic_equivalent"], true);

    let timing = &parsed["cranelift_cost"]["jit_timing"];
    assert_eq!(timing["samples"], 5);
    assert_eq!(timing["raw_samples_ns"].as_array().map(Vec::len), Some(5));
    assert!(timing["iters_per_sample"].as_u64().unwrap_or(0) >= 10_000);
    assert!(timing["median_ns"].as_f64().is_some());
    assert!(timing["p95_ns"].as_f64().is_some());

    let base_timing = &parsed["baseline_comparison"]["baseline_cranelift_cost"]["jit_timing"];
    assert_eq!(base_timing["samples"], 5);
    assert_eq!(
        base_timing["raw_samples_ns"].as_array().map(Vec::len),
        Some(5)
    );

    let line = serde_json::json!({
        "id": "u-cmp-1",
        "candidate_ssa": cand_src,
        "baseline_ssa": base_src,
    });
    fs::write(&batch, format!("{line}\n")).expect("write batch");

    let diff = Command::new(compiler_lab_bin())
        .args([
            "noble-ssa-diff",
            "--batch-jsonl",
            batch.to_str().expect("utf8"),
            "--strict-all-pass",
            "--jit-bench-samples",
            "4",
            "--out",
            diff_out.to_str().expect("utf8"),
        ])
        .output()
        .expect("run noble-ssa-diff with jit bench");
    assert!(
        diff.status.success(),
        "expected exit 0, stderr: {}",
        String::from_utf8_lossy(&diff.stderr)
    );
    let raw_diff =
        fs::read_to_string(diff_out.join("noble_ssa_diff_receipt.json")).expect("read diff");
    assert!(verify_sealed_json(&raw_diff));
    let parsed_diff: Value = serde_json::from_str(&raw_diff).expect("parse diff");
    assert_eq!(parsed_diff["verdict"], "PASS");
    let cand_entry = &parsed_diff["per_candidate"][0];
    assert_eq!(cand_entry["jit_timing"]["samples"], 4);
    assert_eq!(cand_entry["baseline_jit_timing"]["samples"], 4);
}

#[test]
fn benchmark_cli_supports_multi_lane_and_c_o3_native_with_baseline() {
    let dir = tempdir().expect("tempdir");
    let run1 = dir.path().join("run1");
    let run2 = dir.path().join("run2");

    let out1 = Command::new(compiler_lab_bin())
        .args([
            "benchmark",
            "--group",
            "compilers",
            "--lane",
            "clif,c",
            "--c-native",
            "--sizes",
            "3",
            "--seeds",
            "1",
            "--warmup",
            "1",
            "--samples",
            "2",
            "--cache",
            "warm",
            "--out",
            run1.to_str().expect("utf8"),
        ])
        .output()
        .expect("run benchmark multi-lane + c-native");

    assert!(
        out1.status.success(),
        "benchmark run1 failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out1.stdout),
        String::from_utf8_lossy(&out1.stderr)
    );
    let report1: Value =
        serde_json::from_str(&fs::read_to_string(run1.join("report.json")).expect("read report1"))
            .expect("parse report1");
    assert_eq!(report1["outcome"], "pass");
    assert_eq!(
        report1["configuration"]["lane"],
        serde_json::json!(["clif", "c"])
    );
    assert_eq!(
        report1["configuration"]["c_native"],
        serde_json::json!(true)
    );

    let backends: Vec<&str> = report1["rows"]
        .as_array()
        .expect("rows array")
        .iter()
        .filter_map(|row| row["backend"].as_str())
        .collect();
    for expected in [
        "c-O0",
        "c-O2",
        "c-O3-native",
        "clif-none",
        "clif-speed",
        "clif-speed_and_size",
    ] {
        assert!(
            backends.contains(&expected),
            "missing backend {expected} in {backends:?}"
        );
    }

    let out2 = Command::new(compiler_lab_bin())
        .args([
            "benchmark",
            "--group",
            "compilers",
            "--lane",
            "clif,c",
            "--c-native",
            "--sizes",
            "3",
            "--seeds",
            "1",
            "--warmup",
            "1",
            "--samples",
            "2",
            "--cache",
            "warm",
            "--baseline",
            run1.join("report.json").to_str().expect("utf8"),
            "--out",
            run2.to_str().expect("utf8"),
        ])
        .output()
        .expect("run benchmark baseline comparison");

    assert!(
        out2.status.success(),
        "benchmark run2 failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out2.stdout),
        String::from_utf8_lossy(&out2.stderr)
    );
    let report2: Value =
        serde_json::from_str(&fs::read_to_string(run2.join("report.json")).expect("read report2"))
            .expect("parse report2");
    assert_eq!(report2["outcome"], "pass");
    assert_eq!(report2["comparison"]["compatible"], serde_json::json!(true));
    let compared_native = report2["comparison"]["rows"]
        .as_array()
        .expect("comparison rows")
        .iter()
        .find(|row| {
            row["key"]
                .as_str()
                .is_some_and(|k| k.contains("/c-O3-native/"))
        })
        .expect("c-O3-native compared row");
    assert_eq!(compared_native["outcome"], "compared");

    // Negative control: --c-native without a C/C++ lane must fail closed.
    let bad = Command::new(compiler_lab_bin())
        .args([
            "benchmark",
            "--group",
            "compilers",
            "--lane",
            "clif",
            "--c-native",
            "--out",
            dir.path().join("bad-native").to_str().expect("utf8"),
        ])
        .output()
        .expect("run invalid --c-native");
    assert!(!bad.status.success());
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("--c-native needs a C or C++ lane"),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&bad.stderr)
    );
}
