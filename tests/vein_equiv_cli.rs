//! End-to-end CLI integration tests for `compiler-lab validate vein-equiv`.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_compiler-lab"))
}

fn host_lean_bin() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let candidate = dir.join("lean");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let candidate = PathBuf::from(home).join(".elan/bin/lean");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[test]
fn vein_equiv_cli_json_positive_and_negative_exit_codes() {
    let Some(lean_bin) = host_lean_bin() else {
        return;
    };
    let work = tempfile::tempdir().expect("tempdir");

    // 1. Positive multi-namespace EquivCerts.lean -> exit 0, pure JSON stdout == vein-equiv-report.json.
    let valid_cert = work.path().join("EquivCerts.lean");
    fs::write(
        &valid_cert,
        r#"import Std.Tactic.BVDecide

namespace VeinEquiv_001_in_range_a_in_range_b
theorem equiv_bv (x lo hi : UInt32) :
    (!(x < lo || x > hi)) = (x >= lo && x <= hi) := by
  bv_decide
end VeinEquiv_001_in_range_a_in_range_b

namespace VeinEquiv_002_id_and_comm
theorem equiv_rfl (x : Nat) : x = x := rfl
theorem equiv_grind (x y : UInt32) : x + y = y + x := by
  grind
end VeinEquiv_002_id_and_comm
"#,
    )
    .expect("write valid cert");

    let out_ok = work.path().join("out-ok");
    let output = cli()
        .args([
            "validate",
            "vein-equiv",
            "--cert",
            valid_cert.to_str().unwrap(),
            "--out",
            out_ok.to_str().unwrap(),
            "--min-free-mib",
            "0",
            "--timeout-ms",
            "60000",
            "--json",
        ])
        .output()
        .expect("run compiler-lab validate vein-equiv");

    assert_eq!(
        output.status.code(),
        Some(0),
        "Valid cert must exit 0.\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout_json: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("--json stdout must be valid JSON");
    let file_json: serde_json::Value =
        serde_json::from_slice(&fs::read(out_ok.join("vein-equiv-report.json")).unwrap())
            .expect("vein-equiv-report.json must exist and parse");
    assert_eq!(stdout_json, file_json);
    assert_eq!(stdout_json["passed"], true);
    assert_eq!(stdout_json["axiom_audit_passed"], true);
    assert_eq!(stdout_json["theorem_count"], 3);
    assert_eq!(
        stdout_json["allowed_axioms"],
        serde_json::json!(["propext", "Classical.choice", "Quot.sound"])
    );

    // 2. Negative `sorry` cert -> exit 1 with structured JSON.
    let sorry_cert = work.path().join("Sorry.lean");
    fs::write(&sorry_cert, "theorem bad : False := by sorry\n").expect("write sorry cert");
    let out_sorry = work.path().join("out-sorry");
    let sorry_out = cli()
        .args([
            "validate",
            "vein-equiv",
            "--cert",
            sorry_cert.to_str().unwrap(),
            "--out",
            out_sorry.to_str().unwrap(),
            "--min-free-mib",
            "0",
            "--json",
        ])
        .output()
        .expect("run sorry check");
    assert_eq!(sorry_out.status.code(), Some(1), "sorry cert must exit 1");
    let sorry_json: serde_json::Value =
        serde_json::from_slice(&sorry_out.stdout).expect("sorry --json stdout must parse");
    assert_eq!(sorry_json["passed"], false);
    assert_eq!(sorry_json["outcome"], "fail");

    // 3. Negative sneaky custom axiom caught by `#print axioms` -> exit 1.
    let sneaky_cert = work.path().join("Sneaky.lean");
    fs::write(
        &sneaky_cert,
        r#"import Lean
namespace Sneaky
open Lean Elab Command in
run_cmd liftCoreM do
  Lean.addDecl (.axiomDecl {
    name := `Sneaky.bad_ax
    levelParams := []
    type := mkConst ``False
    isUnsafe := false
  })
theorem forged : False := Sneaky.bad_ax
end Sneaky
"#,
    )
    .expect("write sneaky cert");
    let out_sneaky = work.path().join("out-sneaky");
    let sneaky_out = cli()
        .args([
            "validate",
            "vein-equiv",
            "--cert",
            sneaky_cert.to_str().unwrap(),
            "--lean-bin",
            lean_bin.to_str().unwrap(),
            "--out",
            out_sneaky.to_str().unwrap(),
            "--min-free-mib",
            "0",
            "--timeout-ms",
            "60000",
            "--json",
        ])
        .output()
        .expect("run sneaky check");
    assert_eq!(
        sneaky_out.status.code(),
        Some(1),
        "sneaky custom axiom must exit 1"
    );
    let sneaky_json: serde_json::Value =
        serde_json::from_slice(&sneaky_out.stdout).expect("sneaky --json stdout must parse");
    assert_eq!(sneaky_json["passed"], false);
    assert_eq!(sneaky_json["lean_passed"], true);
    assert_eq!(sneaky_json["axiom_audit_passed"], false);
    assert_eq!(
        sneaky_json["unapproved_axioms"],
        serde_json::json!(["Sneaky.bad_ax"])
    );

    // 4. Negative zero-theorem cert -> exit 1.
    let empty_cert = work.path().join("Empty.lean");
    fs::write(&empty_cert, "def helper (x : Nat) : Nat := x + 1\n").expect("write empty cert");
    let out_empty = work.path().join("out-empty");
    let empty_out = cli()
        .args([
            "validate",
            "vein-equiv",
            "--cert",
            empty_cert.to_str().unwrap(),
            "--out",
            out_empty.to_str().unwrap(),
            "--min-free-mib",
            "0",
            "--json",
        ])
        .output()
        .expect("run empty cert check");
    assert_eq!(
        empty_out.status.code(),
        Some(1),
        "zero-theorem cert must fail closed"
    );

    // 5. Negative broken Kani harness syntax -> exit 1 (`unavailable-syntax-failed`).
    let bad_harness = work.path().join("bad_harness.rs");
    fs::write(&bad_harness, "pub fn broken( -> u32 { }\n").expect("write bad harness");
    let out_bad_kani = work.path().join("out-bad-kani");
    let bad_kani_out = cli()
        .args([
            "validate",
            "vein-equiv",
            "--cert",
            valid_cert.to_str().unwrap(),
            "--kani-harness",
            bad_harness.to_str().unwrap(),
            "--out",
            out_bad_kani.to_str().unwrap(),
            "--min-free-mib",
            "0",
            "--timeout-ms",
            "60000",
            "--json",
        ])
        .output()
        .expect("run bad kani harness check");
    assert_eq!(
        bad_kani_out.status.code(),
        Some(1),
        "broken kani harness syntax must fail closed"
    );
    let bad_kani_json: serde_json::Value =
        serde_json::from_slice(&bad_kani_out.stdout).expect("bad kani --json stdout must parse");
    assert_eq!(bad_kani_json["passed"], false);
    assert_eq!(bad_kani_json["kani_status"], "unavailable-syntax-failed");
}

#[test]
fn vein_equiv_cli_batch_single_process_and_mixed_fallback() {
    let Some(lean_bin) = host_lean_bin() else {
        return;
    };
    let work = tempfile::tempdir().expect("tempdir");

    // Two valid certs that both import `Std.Tactic.BVDecide` and even share a theorem name.
    let cert_a = work.path().join("CertA.lean");
    fs::write(
        &cert_a,
        r#"import Std.Tactic.BVDecide

theorem equiv_shared (x lo hi : UInt32) :
    (!(x < lo || x > hi)) = (x >= lo && x <= hi) := by
  bv_decide
"#,
    )
    .expect("write cert_a");

    let cert_b = work.path().join("CertB.lean");
    fs::write(
        &cert_b,
        r#"import Std.Tactic.BVDecide

theorem equiv_shared (x y : UInt32) : x + y = y + x := by
  grind
"#,
    )
    .expect("write cert_b");

    // 1. Passing multi-cert batch -> single-process batch mode, zero fallback, exit 0.
    let out_ok = work.path().join("out-batch-ok");
    let ok_out = cli()
        .args([
            "validate",
            "vein-equiv",
            "--cert",
            cert_a.to_str().unwrap(),
            "--cert",
            cert_b.to_str().unwrap(),
            "--lean-bin",
            lean_bin.to_str().unwrap(),
            "--out",
            out_ok.to_str().unwrap(),
            "--min-free-mib",
            "0",
            "--timeout-ms",
            "60000",
            "--json",
        ])
        .output()
        .expect("run batch ok");
    assert_eq!(
        ok_out.status.code(),
        Some(0),
        "Passing batch must exit 0.\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&ok_out.stdout),
        String::from_utf8_lossy(&ok_out.stderr)
    );
    let ok_json: serde_json::Value =
        serde_json::from_slice(&ok_out.stdout).expect("batch ok json");
    assert_eq!(ok_json["passed"], true);
    assert_eq!(ok_json["batch_mode"], "single-process-batch");
    assert_eq!(ok_json["batch_fallback_used"], false);
    assert_eq!(ok_json["cert_count"], 2);
    assert_eq!(ok_json["passed_cert_count"], 2);
    assert_eq!(ok_json["failed_cert_count"], 0);
    assert_eq!(ok_json["theorem_count"], 2);
    assert_eq!(ok_json["axiom_audit_passed"], true);
    let certs = ok_json["certs"].as_array().expect("certs array");
    assert_eq!(certs.len(), 2);
    assert_eq!(certs[0]["passed"], true);
    assert_eq!(certs[1]["passed"], true);

    // 2. Mixed good/bad batch -> combined batch fails, fallback isolates only the failing cert.
    let bad_cert = work.path().join("CertBad.lean");
    fs::write(
        &bad_cert,
        r#"import Std.Tactic.BVDecide

theorem broken_proof (x : UInt32) : x = x + 1 := by
  rfl
"#,
    )
    .expect("write bad_cert");

    let out_mixed = work.path().join("out-batch-mixed");
    let mixed_out = cli()
        .args([
            "validate",
            "vein-equiv",
            "--cert",
            cert_a.to_str().unwrap(),
            "--cert",
            bad_cert.to_str().unwrap(),
            "--cert",
            cert_b.to_str().unwrap(),
            "--lean-bin",
            lean_bin.to_str().unwrap(),
            "--out",
            out_mixed.to_str().unwrap(),
            "--min-free-mib",
            "0",
            "--timeout-ms",
            "60000",
            "--json",
        ])
        .output()
        .expect("run batch mixed");
    assert_eq!(
        mixed_out.status.code(),
        Some(1),
        "Mixed good/bad batch must exit 1.\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&mixed_out.stdout),
        String::from_utf8_lossy(&mixed_out.stderr)
    );
    let mixed_json: serde_json::Value =
        serde_json::from_slice(&mixed_out.stdout).expect("batch mixed json");
    assert_eq!(mixed_json["passed"], false);
    assert_eq!(mixed_json["batch_mode"], "fallback-per-cert");
    assert_eq!(mixed_json["batch_fallback_used"], true);
    assert_eq!(mixed_json["cert_count"], 3);
    assert_eq!(mixed_json["passed_cert_count"], 2);
    assert_eq!(mixed_json["failed_cert_count"], 1);
    let mixed_certs = mixed_json["certs"].as_array().expect("mixed certs array");
    assert_eq!(mixed_certs.len(), 3);
    assert_eq!(mixed_certs[0]["passed"], true);
    assert_eq!(mixed_certs[1]["passed"], false);
    assert_eq!(mixed_certs[1]["lean_passed"], false);
    assert_eq!(mixed_certs[2]["passed"], true);
}

#[test]
fn vein_equiv_cli_emit_mir_produces_valid_deterministic_vein_mir_json() {
    let work = tempfile::tempdir().expect("tempdir");
    let src_path = work.path().join("sample_mir.rs");
    fs::write(
        &src_path,
        r#"pub fn add_u32(a: u32, b: u32) -> u32 {
    a.wrapping_add(b)
}

pub fn inc_mut(x: &mut u32) {
    *x = x.wrapping_add(1);
}

pub fn impure_log(x: u32) -> u32 {
    println!("{x}");
    x
}
"#,
    )
    .expect("write sample_mir.rs");

    let out_1 = work.path().join("out-mir-1");
    let res_1 = cli()
        .args([
            "validate",
            "vein-equiv",
            "--emit-mir",
            src_path.to_str().unwrap(),
            "--repo",
            "test-repo",
            "--crate-name",
            "sample_mir",
            "--out",
            out_1.to_str().unwrap(),
            "--min-free-mib",
            "0",
            "--timeout-ms",
            "60000",
            "--json",
        ])
        .output()
        .expect("run --emit-mir #1");
    assert_eq!(
        res_1.status.code(),
        Some(0),
        "--emit-mir must exit 0.\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&res_1.stdout),
        String::from_utf8_lossy(&res_1.stderr)
    );

    let stdout_json: serde_json::Value =
        serde_json::from_slice(&res_1.stdout).expect("--emit-mir --json stdout must parse");
    let file_bytes_1 = fs::read(out_1.join("vein-mir.json")).expect("read vein-mir.json #1");
    let file_json: serde_json::Value =
        serde_json::from_slice(&file_bytes_1).expect("vein-mir.json must parse");
    assert_eq!(stdout_json, file_json);
    assert_eq!(file_json["schema_version"], 1);

    let fns = file_json["functions"]
        .as_array()
        .expect("functions must be an array");
    assert_eq!(fns.len(), 3, "expected 3 functions in MIR JSON: {file_json}");

    let add = fns
        .iter()
        .find(|f| f["symbol"] == "add_u32")
        .expect("add_u32 present");
    assert_eq!(add["repo"], "test-repo");
    assert_eq!(add["crate_name"], "sample_mir");
    assert_eq!(add["param_types"], serde_json::json!(["u32", "u32"]));
    assert_eq!(add["return_type"], "u32");
    assert_eq!(add["is_pure"], true);
    assert_eq!(add["has_mut_ref"], false);
    assert!(!add["normalized_mir_ops"].as_array().unwrap().is_empty());

    let inc = fns
        .iter()
        .find(|f| f["symbol"] == "inc_mut")
        .expect("inc_mut present");
    assert_eq!(inc["is_pure"], true);
    assert_eq!(inc["has_mut_ref"], true);

    let impure = fns
        .iter()
        .find(|f| f["symbol"] == "impure_log")
        .expect("impure_log present");
    assert_eq!(impure["is_pure"], false);

    // Determinism check: second invocation emits identical `vein-mir.json`.
    let out_2 = work.path().join("out-mir-2");
    let res_2 = cli()
        .args([
            "validate",
            "vein-equiv",
            "--emit-mir",
            src_path.to_str().unwrap(),
            "--repo",
            "test-repo",
            "--crate-name",
            "sample_mir",
            "--out",
            out_2.to_str().unwrap(),
            "--min-free-mib",
            "0",
            "--timeout-ms",
            "60000",
        ])
        .output()
        .expect("run --emit-mir #2");
    assert_eq!(res_2.status.code(), Some(0));
    let file_bytes_2 = fs::read(out_2.join("vein-mir.json")).expect("read vein-mir.json #2");
    assert_eq!(
        file_bytes_1, file_bytes_2,
        "MIR JSON output must be byte-deterministic"
    );
}

#[test]
fn vein_equiv_cli_emit_mir_manifest_handles_multi_module_cargo_crate() {
    let work = tempfile::tempdir().expect("tempdir");
    let crate_dir = work.path().join("multi-mod-demo");
    fs::create_dir_all(crate_dir.join("src")).expect("create src dir");
    let manifest_path = crate_dir.join("Cargo.toml");
    fs::write(
        &manifest_path,
        r#"[package]
name = "multi-mod-demo"
version = "0.1.0"
edition = "2024"
"#,
    )
    .expect("write Cargo.toml");
    fs::write(
        crate_dir.join("src/lib.rs"),
        r#"pub mod math;
pub mod io_helper;

use crate::math::add_u32;

pub fn double_add(a: u32, b: u32) -> u32 {
    add_u32(a, b).wrapping_mul(2)
}
"#,
    )
    .expect("write src/lib.rs");
    fs::write(
        crate_dir.join("src/math.rs"),
        r#"pub fn add_u32(a: u32, b: u32) -> u32 {
    a.wrapping_add(b)
}

pub fn inc_mut(x: &mut u32) {
    *x = x.wrapping_add(1);
}
"#,
    )
    .expect("write src/math.rs");
    fs::write(
        crate_dir.join("src/io_helper.rs"),
        r#"pub fn log_val(x: u32) -> u32 {
    println!("{x}");
    x
}
"#,
    )
    .expect("write src/io_helper.rs");

    let out_1 = work.path().join("out-manifest-1");
    let explicit_mir_out = work.path().join("exported/multi-mod-mir.json");
    let res_1 = cli()
        .args([
            "validate",
            "vein-equiv",
            "--emit-mir-manifest",
            manifest_path.to_str().unwrap(),
            "--emit-mir-package",
            "multi-mod-demo",
            "--repo",
            "demo-workspace",
            "--mir-out",
            explicit_mir_out.to_str().unwrap(),
            "--out",
            out_1.to_str().unwrap(),
            "--min-free-mib",
            "0",
            "--timeout-ms",
            "120000",
            "--json",
        ])
        .output()
        .expect("run --emit-mir-manifest #1");
    assert_eq!(
        res_1.status.code(),
        Some(0),
        "--emit-mir-manifest must exit 0.\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&res_1.stdout),
        String::from_utf8_lossy(&res_1.stderr)
    );

    let stdout_json: serde_json::Value =
        serde_json::from_slice(&res_1.stdout).expect("--emit-mir-manifest --json must parse");
    let session_bytes = fs::read(out_1.join("vein-mir.json")).expect("read vein-mir.json");
    let explicit_bytes = fs::read(&explicit_mir_out).expect("read --mir-out JSON");
    assert_eq!(
        session_bytes, explicit_bytes,
        "session vein-mir.json and --mir-out must be identical"
    );
    let file_json: serde_json::Value =
        serde_json::from_slice(&session_bytes).expect("vein-mir.json must parse");
    assert_eq!(stdout_json, file_json);
    assert_eq!(file_json["schema_version"], 1);

    let fns = file_json["functions"]
        .as_array()
        .expect("functions must be an array");
    assert!(
        fns.len() >= 4,
        "expected >= 4 functions from multi-module crate: {file_json}"
    );

    let double_add = fns
        .iter()
        .find(|f| f["symbol"] == "double_add")
        .expect("double_add present");
    assert_eq!(double_add["repo"], "demo-workspace");
    assert_eq!(double_add["crate_name"], "multi_mod_demo");
    assert_eq!(double_add["path"], "src/lib.rs");
    assert_eq!(double_add["is_pure"], true);

    let math_add = fns
        .iter()
        .find(|f| f["symbol"].as_str().is_some_and(|s| s == "add_u32" || s.ends_with("::add_u32")))
        .expect("math::add_u32 present");
    assert_eq!(math_add["path"], "src/math.rs");
    assert_eq!(math_add["is_pure"], true);
    assert_eq!(math_add["has_mut_ref"], false);

    let math_inc = fns
        .iter()
        .find(|f| f["symbol"].as_str().is_some_and(|s| s == "inc_mut" || s.ends_with("::inc_mut")))
        .expect("math::inc_mut present");
    assert_eq!(math_inc["path"], "src/math.rs");
    assert_eq!(math_inc["is_pure"], true);
    assert_eq!(math_inc["has_mut_ref"], true);

    let io_log = fns
        .iter()
        .find(|f| f["symbol"].as_str().is_some_and(|s| s == "log_val" || s.ends_with("::log_val")))
        .expect("io_helper::log_val present");
    assert_eq!(io_log["path"], "src/io_helper.rs");
    assert_eq!(io_log["is_pure"], false);

    // Determinism check: second invocation emits identical `vein-mir.json`.
    let out_2 = work.path().join("out-manifest-2");
    let res_2 = cli()
        .args([
            "validate",
            "vein-equiv",
            "--emit-mir-manifest",
            manifest_path.to_str().unwrap(),
            "--emit-mir-package",
            "multi-mod-demo",
            "--repo",
            "demo-workspace",
            "--out",
            out_2.to_str().unwrap(),
            "--min-free-mib",
            "0",
            "--timeout-ms",
            "120000",
        ])
        .output()
        .expect("run --emit-mir-manifest #2");
    assert_eq!(res_2.status.code(), Some(0));
    let session_bytes_2 = fs::read(out_2.join("vein-mir.json")).expect("read vein-mir.json #2");
    assert_eq!(
        session_bytes, session_bytes_2,
        "whole-crate MIR JSON must be byte-deterministic"
    );
}

#[test]
fn vein_equiv_cli_serve_jsonl_handles_sequential_valid_and_invalid_requests() {
    let Some(lean_bin) = host_lean_bin() else {
        return;
    };
    let work = tempfile::tempdir().expect("tempdir");

    let valid_bv = work.path().join("ValidBv.lean");
    fs::write(
        &valid_bv,
        r#"-- Header comment before import
import Std.Tactic.BVDecide

namespace ServeOk
theorem equiv_range (x lo hi : UInt32) :
    (!(x < lo || x > hi)) = (x >= lo && x <= hi) := by
  bv_decide
end ServeOk
"#,
    )
    .expect("write valid_bv");

    let valid_rfl = work.path().join("ValidRfl.lean");
    fs::write(
        &valid_rfl,
        r#"import Std.Tactic.BVDecide

theorem equiv_id (x : UInt32) : x = x := rfl
"#,
    )
    .expect("write valid_rfl");

    let sneaky_cert = work.path().join("SneakyServe.lean");
    fs::write(
        &sneaky_cert,
        r#"import Lean
namespace SneakyServe
open Lean Elab Command in
run_cmd liftCoreM do
  Lean.addDecl (.axiomDecl {
    name := `SneakyServe.bad_ax
    levelParams := []
    type := mkConst ``False
    isUnsafe := false
  })
theorem forged : False := SneakyServe.bad_ax
end SneakyServe
"#,
    )
    .expect("write sneaky_cert");

    let out_serve = work.path().join("out-serve");
    let mut child = cli()
        .args([
            "validate",
            "vein-equiv",
            "--serve",
            "--lean-bin",
            lean_bin.to_str().unwrap(),
            "--out",
            out_serve.to_str().unwrap(),
            "--min-free-mib",
            "0",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn --serve");

    let mut stdin = child.stdin.take().expect("child stdin");
    let stdout = child.stdout.take().expect("child stdout");
    let mut reader = BufReader::new(stdout);

    let mut send_and_recv = |line: &str| -> serde_json::Value {
        writeln!(stdin, "{line}").expect("write request line");
        stdin.flush().expect("flush request line");
        let mut resp_line = String::new();
        let n = reader
            .read_line(&mut resp_line)
            .expect("read response line");
        assert!(n > 0, "server closed stdout prematurely");
        serde_json::from_str(&resp_line).unwrap_or_else(|e| {
            panic!("server emitted invalid JSONL `{resp_line}`: {e}");
        })
    };

    // 1. Valid 3-axiom cert via cert_path (hits pre-warmed Std.Tactic.BVDecide snapshot).
    let r1 = send_and_recv(
        &serde_json::json!({
            "id": "req-1-valid-path",
            "cert_path": valid_bv
        })
        .to_string(),
    );
    assert_eq!(r1["id"], "req-1-valid-path");
    assert_eq!(r1["passed"], true, "valid cert must pass: {r1}");
    assert_eq!(r1["axiom_audit_passed"], true);
    assert_eq!(r1["server_warm"], true);
    assert_eq!(r1["theorem_count"], 1);

    // 2. Valid inline cert via cert_source.
    let r2 = send_and_recv(
        &serde_json::json!({
            "id": "req-2-valid-inline",
            "cert_source": "import Std.Tactic.BVDecide\ntheorem comm_add (x y : UInt32) : x + y = y + x := by\n  bv_decide\n"
        })
        .to_string(),
    );
    assert_eq!(r2["id"], "req-2-valid-inline");
    assert_eq!(r2["passed"], true, "valid inline cert must pass: {r2}");
    assert_eq!(r2["server_warm"], true);

    // 3. Forbidden `sorry` cert -> rejected without crashing loop.
    let r3 = send_and_recv(
        &serde_json::json!({
            "id": "req-3-sorry",
            "cert_source": "theorem bad : False := by sorry\n"
        })
        .to_string(),
    );
    assert_eq!(r3["id"], "req-3-sorry");
    assert_eq!(r3["passed"], false);
    assert_eq!(r3["outcome"], "fail");
    assert!(
        r3["forbidden_token_findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["token"] == "sorry")
    );

    // 4. Sneaky custom axiom caught by `#print axioms` -> passed: false, unapproved_axioms populated.
    let r4 = send_and_recv(
        &serde_json::json!({
            "id": "req-4-sneaky-axiom",
            "cert_path": sneaky_cert
        })
        .to_string(),
    );
    assert_eq!(r4["id"], "req-4-sneaky-axiom");
    assert_eq!(r4["passed"], false, "sneaky axiom must fail: {r4}");
    assert_eq!(r4["lean_passed"], true);
    assert_eq!(r4["axiom_audit_passed"], false);
    assert_eq!(
        r4["unapproved_axioms"],
        serde_json::json!(["SneakyServe.bad_ax"])
    );

    // 5. Malformed JSON line -> fail-closed JSONL response, server stays alive.
    let r5 = send_and_recv("{not-valid-json");
    assert_eq!(r5["passed"], false);
    assert_eq!(r5["outcome"], "fail");

    // 6. Batch request after errors -> proves persistent server loop is still healthy.
    let r6 = send_and_recv(
        &serde_json::json!({
            "id": "req-6-batch-after-errors",
            "certs": [valid_bv, valid_rfl]
        })
        .to_string(),
    );
    assert_eq!(r6["id"], "req-6-batch-after-errors");
    assert_eq!(r6["passed"], true, "batch after errors must pass: {r6}");
    assert_eq!(r6["cert_count"], 2);
    assert_eq!(r6["passed_cert_count"], 2);

    drop(stdin);
    let status = child.wait().expect("wait --serve exit");
    assert_eq!(status.code(), Some(0), "--serve must exit 0 cleanly on EOF");
}
