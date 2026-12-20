//! Independent Lean 4 axiom & soundness audit for Vein equivalence certificates
//! (`EquivCerts.lean`) with optional Kani harness verification.

use super::{
    CommonOptions, Outcome, Session, blake3_hex, executable, hash_file, process_passed, sentence,
    vein_mir,
};
use crate::process::{ProcessOutput, ProcessStatus};
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io::{BufRead, BufReader, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Instant;

const SCHEMA: u32 = 1;
const REPORT_KIND: &str = "compiler-lab-vein-equiv-report";

/// Approved Lean 4 kernel axioms matching `lean_recheck.rs` and `repair_checker.rs`.
pub const ALLOWED_AXIOMS: [&str; 3] = ["propext", "Classical.choice", "Quot.sound"];

/// Soundness-breaking tokens rejected up front before invoking Lean.
const FORBIDDEN_TOKENS: [&str; 8] = [
    "sorry",
    "admit",
    "axiom",
    "unsafe",
    "implemented_by",
    "extern",
    "native_decide",
    "sorryAx",
];

#[derive(Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Path(s) to Vein `EquivCerts.lean` Lean 4 certificate file(s). Repeatable for single-process batch verification.
    #[arg(
        long = "cert",
        alias = "certs",
        alias = "batch-certs",
        num_args = 1..,
        required_unless_present_any = ["emit_mir", "emit_mir_manifest", "serve"],
        conflicts_with_all = ["emit_mir", "emit_mir_manifest", "serve"]
    )]
    pub certs: Vec<PathBuf>,
    /// Export `rustc --edition 2024 --crate-type lib --emit=mir` for a `.rs` file or crate directory into Vein MIR JSON.
    #[arg(
        long = "emit-mir",
        group = "mir_source",
        conflicts_with_all = ["emit_mir_manifest", "serve"]
    )]
    pub emit_mir: Option<PathBuf>,
    /// Export whole-crate MIR via `cargo rustc --manifest-path <PATH> [-p <CRATE>] --lib -- --emit=mir` into Vein MIR JSON.
    #[arg(
        long = "emit-mir-manifest",
        alias = "manifest-path",
        group = "mir_source",
        conflicts_with_all = ["emit_mir", "serve"]
    )]
    pub emit_mir_manifest: Option<PathBuf>,
    /// Optional Cargo package name (`-p <CRATE>`) for `--emit-mir-manifest` (defaults to the manifest's lib package).
    #[arg(
        long = "emit-mir-package",
        short = 'p',
        alias = "package",
        requires = "emit_mir_manifest"
    )]
    pub emit_mir_package: Option<String>,
    /// Optional explicit output JSON file path for `--emit-mir` / `--emit-mir-manifest` (defaults to `<out>/vein-mir.json`).
    #[arg(long = "mir-out", requires = "mir_source")]
    pub mir_out: Option<PathBuf>,
    /// Repository label recorded in exported MIR JSON.
    #[arg(long = "repo", requires = "mir_source")]
    pub repo: Option<String>,
    /// Crate name recorded in exported MIR JSON.
    #[arg(long = "crate-name", requires = "mir_source")]
    pub crate_name: Option<String>,
    /// Run a persistent JSONL stdin/stdout Lean 4 proof audit server.
    #[arg(long = "serve", conflicts_with_all = ["emit_mir", "emit_mir_manifest"])]
    pub serve: bool,
    /// Explicit path to the Lean 4 executable (defaults to `lean` on PATH or `$HOME/.elan/bin/lean`).
    #[arg(long)]
    pub lean_bin: Option<PathBuf>,
    /// Optional Vein-generated `#[kani::proof]` harness file.
    #[arg(long)]
    pub kani_harness: Option<PathBuf>,
    /// Fail closed if `kani` is unavailable when checking `--kani-harness`.
    #[arg(long)]
    pub require_kani: bool,
    /// Print the structured JSON report to stdout.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ForbiddenFinding {
    pub token: String,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TheoremAudit {
    pub name: String,
    pub line: usize,
    pub axioms: Vec<String>,
    pub unapproved_axioms: Vec<String>,
    pub passed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KaniEvidence {
    pub harness_path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub harness_blake3: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub harness_sha256: Option<String>,
    pub require_kani: bool,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_bin: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CertBatchEntry {
    pub cert_path: PathBuf,
    pub outcome: Outcome,
    pub passed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cert_blake3: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cert_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cert_bytes: Option<u64>,
    pub forbidden_token_findings: Vec<ForbiddenFinding>,
    pub theorem_count: usize,
    pub theorems: Vec<TheoremAudit>,
    pub observed_axioms: Vec<String>,
    pub unapproved_axioms: Vec<String>,
    pub lean_passed: bool,
    pub axiom_audit_passed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub schema: u32,
    pub kind: &'static str,
    pub outcome: Outcome,
    pub passed: bool,
    pub cert_path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cert_blake3: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cert_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cert_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lean_bin: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lean_bin_blake3: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lean_version: Option<String>,
    pub allowed_axioms: [&'static str; 3],
    pub forbidden_token_findings: Vec<ForbiddenFinding>,
    pub theorem_count: usize,
    pub theorems: Vec<TheoremAudit>,
    pub observed_axioms: Vec<String>,
    pub unapproved_axioms: Vec<String>,
    pub lean_passed: bool,
    pub axiom_audit_passed: bool,
    pub kani_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kani: Option<KaniEvidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audited_cert_path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batch_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batch_fallback_used: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cert_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passed_cert_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed_cert_count: Option<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub certs: Vec<CertBatchEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Report {
    fn base(cert_path: PathBuf) -> Self {
        Self {
            schema: SCHEMA,
            kind: REPORT_KIND,
            outcome: Outcome::Fail,
            passed: false,
            cert_path,
            cert_blake3: None,
            cert_sha256: None,
            cert_bytes: None,
            lean_bin: None,
            lean_bin_blake3: None,
            lean_version: None,
            allowed_axioms: ALLOWED_AXIOMS,
            forbidden_token_findings: Vec::new(),
            theorem_count: 0,
            theorems: Vec::new(),
            observed_axioms: Vec::new(),
            unapproved_axioms: Vec::new(),
            lean_passed: false,
            axiom_audit_passed: false,
            kani_status: "not-requested".to_owned(),
            kani: None,
            audited_cert_path: None,
            batch_mode: None,
            batch_fallback_used: None,
            cert_count: None,
            passed_cert_count: None,
            failed_cert_count: None,
            certs: Vec::new(),
            detail: None,
        }
    }
}

pub fn run(options: Options) -> Result<bool> {
    if options.serve {
        return run_serve(&options);
    }
    let mut session = options.common.session()?;
    session.write("vein-equiv-request.json", &options)?;
    if let Some(emit_mir_path) = options.emit_mir.clone() {
        return run_emit_mir(&mut session, &options, &emit_mir_path);
    }
    if let Some(manifest_path) = options.emit_mir_manifest.clone() {
        return run_emit_mir_manifest(&mut session, &options, &manifest_path);
    }
    let report = if options.certs.len() == 1 {
        evaluate(&mut session, &options, &options.certs[0])?
    } else if options.certs.is_empty() {
        let mut report = Report::base(PathBuf::new());
        report.outcome = Outcome::Fail;
        report.detail = Some(sentence(
            "At least one --cert <PATH> is required when --emit-mir, --emit-mir-manifest, and --serve are not set".to_owned(),
        ));
        report
    } else {
        evaluate_batch(&mut session, &options)?
    };
    finalize(&session, &report, options.json)
}

fn run_emit_mir(session: &mut Session, options: &Options, input_path: &Path) -> Result<bool> {
    let Some(rustc_bin) = resolve_rustc_binary() else {
        let outcome = vein_mir::MirExportOutcome {
            outcome: Outcome::Unavailable,
            passed: false,
            source_path: input_path.to_path_buf(),
            mir_json_path: options
                .mir_out
                .clone()
                .unwrap_or_else(|| session.root.join("vein-mir.json")),
            function_count: 0,
            pure_function_count: 0,
            rustc_bin: None,
            cargo_bin: None,
            detail: Some(sentence(
                "No `rustc` executable was found on PATH, $CARGO_HOME/bin/rustc, or $HOME/.cargo/bin/rustc".to_owned(),
            )),
        };
        return emit_mir_finish(session, options, &outcome, None);
    };

    let (outcome, payload) = vein_mir::export_mir_with_rustc(
        session,
        &rustc_bin,
        input_path,
        options.repo.as_deref(),
        options.crate_name.as_deref(),
        options.mir_out.as_deref(),
    )?;
    emit_mir_finish(session, options, &outcome, payload.as_ref())
}

fn run_emit_mir_manifest(
    session: &mut Session,
    options: &Options,
    manifest_path: &Path,
) -> Result<bool> {
    let Some(cargo_bin) = resolve_cargo_binary() else {
        let outcome = vein_mir::MirExportOutcome {
            outcome: Outcome::Unavailable,
            passed: false,
            source_path: manifest_path.to_path_buf(),
            mir_json_path: options
                .mir_out
                .clone()
                .unwrap_or_else(|| session.root.join("vein-mir.json")),
            function_count: 0,
            pure_function_count: 0,
            rustc_bin: None,
            cargo_bin: None,
            detail: Some(sentence(
                "No `cargo` executable was found on PATH, $CARGO_HOME/bin/cargo, or $HOME/.cargo/bin/cargo".to_owned(),
            )),
        };
        return emit_mir_finish(session, options, &outcome, None);
    };

    let request = vein_mir::CargoMirRequest {
        cargo_bin: &cargo_bin,
        manifest_path,
        package: options.emit_mir_package.as_deref(),
        repo_override: options.repo.as_deref(),
        crate_override: options.crate_name.as_deref(),
        mir_out_override: options.mir_out.as_deref(),
    };
    let (outcome, payload) = vein_mir::export_mir_with_cargo_manifest(session, &request)?;
    emit_mir_finish(session, options, &outcome, payload.as_ref())
}

fn emit_mir_finish(
    session: &Session,
    options: &Options,
    outcome: &vein_mir::MirExportOutcome,
    payload: Option<&vein_mir::MirExportPayload>,
) -> Result<bool> {
    let (final_passed, final_value) = session.finish_quiet(outcome, outcome.passed)?;
    if options.json {
        let mut stdout = std::io::stdout().lock();
        if let Some(mir_payload) = payload {
            serde_json::to_writer_pretty(&mut stdout, mir_payload)?;
        } else {
            serde_json::to_writer_pretty(&mut stdout, &final_value)?;
        }
        writeln!(stdout)?;
        stdout.flush()?;
    } else {
        let verdict = final_value
            .get("outcome")
            .and_then(|v| v.as_str())
            .unwrap_or(if final_passed { "pass" } else { "fail" });
        let mut stdout = std::io::stdout().lock();
        let _ = writeln!(stdout, "Validation: {verdict}");
        if payload.is_some() {
            let _ = writeln!(stdout, "MIR JSON: {}", outcome.mir_json_path.display());
        }
        let _ = writeln!(
            stdout,
            "Report: {}",
            session.root.join("report.json").display()
        );
    }
    Ok(final_passed)
}

fn finalize(session: &Session, report: &Report, emit_json: bool) -> Result<bool> {
    session.write("vein-equiv-report.json", report)?;
    let (final_passed, final_value) = if emit_json {
        session.finish_quiet(report, report.passed)?
    } else {
        let (ok, val) = session.finish_quiet(report, report.passed)?;
        let verdict = val
            .get("outcome")
            .and_then(|outcome| outcome.as_str())
            .unwrap_or(if ok { "pass" } else { "fail" });
        let mut stdout = std::io::stdout().lock();
        let _ = writeln!(stdout, "Validation: {verdict}");
        let _ = writeln!(
            stdout,
            "Report: {}",
            session.root.join("report.json").display()
        );
        (ok, val)
    };
    session.write("vein-equiv-report.json", &final_value)?;
    if emit_json {
        let mut stdout = std::io::stdout().lock();
        serde_json::to_writer_pretty(&mut stdout, &final_value)?;
        writeln!(stdout)?;
        stdout.flush()?;
    }
    Ok(final_passed)
}

fn evaluate(session: &mut Session, options: &Options, cert_path: &Path) -> Result<Report> {
    let mut report = Report::base(cert_path.to_path_buf());

    let cert_bytes = match fs::read(cert_path) {
        Ok(bytes) => bytes,
        Err(error) => {
            report.outcome = Outcome::Unavailable;
            report.detail = Some(sentence(format!(
                "The Lean certificate is unreadable at {}: {error}",
                cert_path.display()
            )));
            return Ok(report);
        }
    };
    let cert_blake3 = blake3_hex(&cert_bytes);
    let cert_sha256 = sha256_hex(&cert_bytes);
    report.cert_blake3 = Some(cert_blake3.clone());
    report.cert_sha256 = Some(cert_sha256);
    report.cert_bytes = Some(cert_bytes.len() as u64);

    let cert_src = match String::from_utf8(cert_bytes) {
        Ok(text) => text,
        Err(error) => {
            report.outcome = Outcome::Fail;
            report.detail = Some(sentence(format!(
                "The Lean certificate is not valid UTF-8: {error}"
            )));
            return Ok(report);
        }
    };

    // 1. Static soundness token audit + namespace/theorem scan.
    let scan = scan_lean_certificate(&cert_src);
    report.forbidden_token_findings = scan.forbidden_findings;
    report.theorem_count = scan.theorems.len();

    if !report.forbidden_token_findings.is_empty() {
        let summary = report
            .forbidden_token_findings
            .iter()
            .take(5)
            .map(|f| format!("`{}` (line {})", f.token, f.line))
            .collect::<Vec<_>>()
            .join(", ");
        report.outcome = Outcome::Fail;
        report.detail = Some(sentence(format!(
            "Certificate rejected by soundness token pre-check: found forbidden token(s) {summary}"
        )));
        return Ok(report);
    }

    if !scan.private_theorems.is_empty() {
        let names = scan
            .private_theorems
            .iter()
            .map(|t| format!("`{}` (line {})", t.full_name, t.line))
            .collect::<Vec<_>>()
            .join(", ");
        report.outcome = Outcome::Fail;
        report.detail = Some(sentence(format!(
            "Private theorems cannot be independently audited with #print axioms: {names}"
        )));
        return Ok(report);
    }

    if !scan.invalid_names.is_empty() {
        let names = scan.invalid_names.join(", ");
        report.outcome = Outcome::Fail;
        report.detail = Some(sentence(format!(
            "Certificate declares theorem name(s) unsupported by independent axiom audit: {names}"
        )));
        return Ok(report);
    }

    if scan.theorems.is_empty() {
        report.outcome = Outcome::Fail;
        report.detail = Some(sentence(
            "The certificate declares no `theorem` items to audit".to_owned(),
        ));
        return Ok(report);
    }

    let mut seen_theorems = BTreeSet::new();
    for thm in &scan.theorems {
        if !seen_theorems.insert(thm.full_name.clone()) {
            report.outcome = Outcome::Fail;
            report.detail = Some(sentence(format!(
                "Duplicate theorem declaration `{}` at line {}",
                thm.full_name, thm.line
            )));
            return Ok(report);
        }
    }

    // 2. Locate Lean 4 binary and record its version & digest.
    let lean_bin = match resolve_lean_binary(options.lean_bin.as_deref()) {
        Ok(path) => path,
        Err(error) => {
            report.outcome = Outcome::Unavailable;
            report.detail = Some(sentence(format!("{error:#}")));
            return Ok(report);
        }
    };
    report.lean_bin = Some(lean_bin.clone());
    report.lean_bin_blake3 = hash_file(&lean_bin).ok();

    let mut ver_cmd = Command::new(&lean_bin);
    ver_cmd.arg("--version");
    match session.run("lean-version", &mut ver_cmd) {
        Ok(output) if process_passed(&output) => {
            let version = output
                .stdout
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or("")
                .to_owned();
            report.lean_version = Some(version);
        }
        Ok(output) => {
            report.outcome = Outcome::from_process(&output);
            report.detail = Some(sentence(format!(
                "Lean version probe failed: {}",
                first_diagnostic(&output)
            )));
            return Ok(report);
        }
        Err(error) => {
            report.outcome = Outcome::from_error(&error);
            report.detail = Some(sentence(format!("Lean version probe failed: {error:#}")));
            return Ok(report);
        }
    }

    // 3. Build audited Lean file appending `#print axioms` for EVERY declared theorem.
    let marker_prefix = format!(
        "COMPILER_LAB_VEIN_EQUIV_{}",
        &cert_blake3[..16.min(cert_blake3.len())]
    );
    let audited_source = build_audited_source(&cert_src, &scan.theorems, &marker_prefix);
    let audited_path = session.root.join("audited.lean");
    {
        let mut file = session.budget.create_stdout(&audited_path)?;
        file.write_all(audited_source.as_bytes())?;
        file.flush()?;
    }
    report.audited_cert_path = Some(audited_path.clone());

    let mut lean_cmd = Command::new(&lean_bin);
    lean_cmd.arg(&audited_path).env("LEAN_ABORT_ON_PANIC", "1");
    if let Some(parent) = cert_path.parent().filter(|p| !p.as_os_str().is_empty())
        && let Ok(canon) = parent.canonicalize()
    {
        lean_cmd.current_dir(canon);
    }

    let lean_output = match session.run("lean-audit", &mut lean_cmd) {
        Ok(output) => output,
        Err(error) => {
            report.outcome = Outcome::from_error(&error);
            report.detail = Some(sentence(format!("Lean execution failed: {error:#}")));
            return Ok(report);
        }
    };

    if !process_passed(&lean_output) {
        report.outcome = Outcome::from_process(&lean_output);
        report.lean_passed = false;
        report.axiom_audit_passed = false;
        report.detail = Some(sentence(format!(
            "Lean 4 verification failed: {}",
            first_diagnostic(&lean_output)
        )));
        return Ok(report);
    }
    report.lean_passed = true;

    // Defense-in-depth: fail if Lean warned about `sorry` anywhere in stdout/stderr.
    let combined_mentions_sorry = lean_output.stdout.contains("declaration uses 'sorry'")
        || lean_output.stderr.contains("declaration uses 'sorry'");

    let (theorem_audits, observed, unapproved) =
        audit_axioms_output(&lean_output.stdout, &scan.theorems, &marker_prefix);
    report.theorems = theorem_audits;
    report.observed_axioms = observed.into_iter().collect();
    report.unapproved_axioms = unapproved.into_iter().collect();

    let all_theorems_ok = !report.theorems.is_empty()
        && report.theorems.iter().all(|t| t.passed)
        && report.unapproved_axioms.is_empty()
        && !combined_mentions_sorry;
    report.axiom_audit_passed = all_theorems_ok;

    if !all_theorems_ok {
        report.outcome = Outcome::Fail;
        let reason = if !report.unapproved_axioms.is_empty() {
            format!(
                "Axiom audit rejected unapproved axiom(s): [{}]",
                report.unapproved_axioms.join(", ")
            )
        } else if combined_mentions_sorry {
            "Lean reported a declaration using 'sorry'".to_owned()
        } else if let Some(first_fail) = report.theorems.iter().find(|t| !t.passed) {
            first_fail
                .detail
                .clone()
                .unwrap_or_else(|| format!("Axiom audit failed for theorem `{}`", first_fail.name))
        } else {
            "Axiom audit did not verify all declared theorems".to_owned()
        };
        report.detail = Some(sentence(reason));
        return Ok(report);
    }

    // 4. Optional Kani harness check.
    let kani_ok = match &options.kani_harness {
        None if options.require_kani => {
            report.kani_status = "missing-harness".to_owned();
            report.outcome = Outcome::Fail;
            report.detail = Some(sentence(
                "--require-kani requires --kani-harness <PATH>".to_owned(),
            ));
            false
        }
        None => {
            report.kani_status = "not-requested".to_owned();
            true
        }
        Some(harness_path) => {
            let (ok, outcome_override, evidence) =
                check_kani_harness(session, harness_path, options.require_kani)?;
            report.kani_status = evidence.status.clone();
            if !ok {
                report.outcome = outcome_override;
                report.detail = evidence.detail.clone();
            }
            report.kani = Some(evidence);
            ok
        }
    };

    if kani_ok {
        report.outcome = Outcome::Pass;
        report.passed = true;
    }

    Ok(report)
}

struct PreparedCert {
    index: usize,
    cert_path: PathBuf,
    cert_blake3: String,
    cert_sha256: String,
    cert_bytes: u64,
    cert_src: String,
    theorems: Vec<DeclaredTheorem>,
}

fn precheck_cert(
    index: usize,
    cert_path: &Path,
) -> std::result::Result<PreparedCert, Box<CertBatchEntry>> {
    let cert_bytes_vec = match fs::read(cert_path) {
        Ok(bytes) => bytes,
        Err(error) => {
            return Err(Box::new(CertBatchEntry {
                cert_path: cert_path.to_path_buf(),
                outcome: Outcome::Unavailable,
                passed: false,
                cert_blake3: None,
                cert_sha256: None,
                cert_bytes: None,
                forbidden_token_findings: Vec::new(),
                theorem_count: 0,
                theorems: Vec::new(),
                observed_axioms: Vec::new(),
                unapproved_axioms: Vec::new(),
                lean_passed: false,
                axiom_audit_passed: false,
                detail: Some(sentence(format!(
                    "The Lean certificate is unreadable at {}: {error}",
                    cert_path.display()
                ))),
            }));
        }
    };
    precheck_cert_bytes(index, cert_path.to_path_buf(), cert_bytes_vec)
}

fn precheck_cert_bytes(
    index: usize,
    cert_path: PathBuf,
    cert_bytes_vec: Vec<u8>,
) -> std::result::Result<PreparedCert, Box<CertBatchEntry>> {
    let mut entry = CertBatchEntry {
        cert_path: cert_path.clone(),
        outcome: Outcome::Fail,
        passed: false,
        cert_blake3: None,
        cert_sha256: None,
        cert_bytes: None,
        forbidden_token_findings: Vec::new(),
        theorem_count: 0,
        theorems: Vec::new(),
        observed_axioms: Vec::new(),
        unapproved_axioms: Vec::new(),
        lean_passed: false,
        axiom_audit_passed: false,
        detail: None,
    };

    let cert_blake3 = blake3_hex(&cert_bytes_vec);
    let cert_sha256 = sha256_hex(&cert_bytes_vec);
    let cert_bytes = cert_bytes_vec.len() as u64;
    entry.cert_blake3 = Some(cert_blake3.clone());
    entry.cert_sha256 = Some(cert_sha256.clone());
    entry.cert_bytes = Some(cert_bytes);

    let cert_src = match String::from_utf8(cert_bytes_vec) {
        Ok(text) => text,
        Err(error) => {
            entry.detail = Some(sentence(format!(
                "The Lean certificate is not valid UTF-8: {error}"
            )));
            return Err(Box::new(entry));
        }
    };

    let scan = scan_lean_certificate(&cert_src);
    entry.forbidden_token_findings = scan.forbidden_findings;
    entry.theorem_count = scan.theorems.len();

    if !entry.forbidden_token_findings.is_empty() {
        let summary = entry
            .forbidden_token_findings
            .iter()
            .take(5)
            .map(|f| format!("`{}` (line {})", f.token, f.line))
            .collect::<Vec<_>>()
            .join(", ");
        entry.detail = Some(sentence(format!(
            "Certificate rejected by soundness token pre-check: found forbidden token(s) {summary}"
        )));
        return Err(Box::new(entry));
    }

    if !scan.private_theorems.is_empty() {
        let names = scan
            .private_theorems
            .iter()
            .map(|t| format!("`{}` (line {})", t.full_name, t.line))
            .collect::<Vec<_>>()
            .join(", ");
        entry.detail = Some(sentence(format!(
            "Private theorems cannot be independently audited with #print axioms: {names}"
        )));
        return Err(Box::new(entry));
    }

    if !scan.invalid_names.is_empty() {
        let names = scan.invalid_names.join(", ");
        entry.detail = Some(sentence(format!(
            "Certificate declares theorem name(s) unsupported by independent axiom audit: {names}"
        )));
        return Err(Box::new(entry));
    }

    if scan.theorems.is_empty() {
        entry.detail = Some(sentence(
            "The certificate declares no `theorem` items to audit".to_owned(),
        ));
        return Err(Box::new(entry));
    }

    let mut seen_theorems = BTreeSet::new();
    for thm in &scan.theorems {
        if !seen_theorems.insert(thm.full_name.clone()) {
            entry.detail = Some(sentence(format!(
                "Duplicate theorem declaration `{}` at line {}",
                thm.full_name, thm.line
            )));
            return Err(Box::new(entry));
        }
    }

    Ok(PreparedCert {
        index,
        cert_path: cert_path.to_path_buf(),
        cert_blake3,
        cert_sha256,
        cert_bytes,
        cert_src,
        theorems: scan.theorems,
    })
}

fn verify_prepared_cert_standalone(
    session: &mut Session,
    lean_bin: &Path,
    cert: &PreparedCert,
) -> Result<CertBatchEntry> {
    let mut entry = CertBatchEntry {
        cert_path: cert.cert_path.clone(),
        outcome: Outcome::Fail,
        passed: false,
        cert_blake3: Some(cert.cert_blake3.clone()),
        cert_sha256: Some(cert.cert_sha256.clone()),
        cert_bytes: Some(cert.cert_bytes),
        forbidden_token_findings: Vec::new(),
        theorem_count: cert.theorems.len(),
        theorems: Vec::new(),
        observed_axioms: Vec::new(),
        unapproved_axioms: Vec::new(),
        lean_passed: false,
        axiom_audit_passed: false,
        detail: None,
    };

    let marker_prefix = format!(
        "COMPILER_LAB_VEIN_EQUIV_{}_{}",
        cert.index,
        &cert.cert_blake3[..16.min(cert.cert_blake3.len())]
    );
    let audited_source = build_audited_source(&cert.cert_src, &cert.theorems, &marker_prefix);
    let audited_path = session.root.join(format!("audited-{}.lean", cert.index));
    {
        let mut file = session.budget.create_stdout(&audited_path)?;
        file.write_all(audited_source.as_bytes())?;
        file.flush()?;
    }

    let mut lean_cmd = Command::new(lean_bin);
    lean_cmd.arg(&audited_path).env("LEAN_ABORT_ON_PANIC", "1");
    if let Some(parent) = cert
        .cert_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        && let Ok(canon) = parent.canonicalize()
    {
        lean_cmd.current_dir(canon);
    }

    let step_name = format!("lean-audit-{}", cert.index);
    let lean_output = match session.run(&step_name, &mut lean_cmd) {
        Ok(output) => output,
        Err(error) => {
            entry.outcome = Outcome::from_error(&error);
            entry.detail = Some(sentence(format!("Lean execution failed: {error:#}")));
            return Ok(entry);
        }
    };

    if !process_passed(&lean_output) {
        entry.outcome = Outcome::from_process(&lean_output);
        entry.detail = Some(sentence(format!(
            "Lean 4 verification failed: {}",
            first_diagnostic(&lean_output)
        )));
        return Ok(entry);
    }
    entry.lean_passed = true;

    let combined_mentions_sorry = lean_output.stdout.contains("declaration uses 'sorry'")
        || lean_output.stderr.contains("declaration uses 'sorry'");

    let (theorem_audits, observed, unapproved) =
        audit_axioms_output(&lean_output.stdout, &cert.theorems, &marker_prefix);
    entry.theorems = theorem_audits;
    entry.observed_axioms = observed.into_iter().collect();
    entry.unapproved_axioms = unapproved.into_iter().collect();

    let all_ok = !entry.theorems.is_empty()
        && entry.theorems.iter().all(|t| t.passed)
        && entry.unapproved_axioms.is_empty()
        && !combined_mentions_sorry;
    entry.axiom_audit_passed = all_ok;

    if all_ok {
        entry.outcome = Outcome::Pass;
        entry.passed = true;
    } else {
        entry.outcome = Outcome::Fail;
        let reason = if !entry.unapproved_axioms.is_empty() {
            format!(
                "Axiom audit rejected unapproved axiom(s): [{}]",
                entry.unapproved_axioms.join(", ")
            )
        } else if combined_mentions_sorry {
            "Lean reported a declaration using 'sorry'".to_owned()
        } else if let Some(first_fail) = entry.theorems.iter().find(|t| !t.passed) {
            first_fail
                .detail
                .clone()
                .unwrap_or_else(|| format!("Axiom audit failed for theorem `{}`", first_fail.name))
        } else {
            "Axiom audit did not verify all declared theorems".to_owned()
        };
        entry.detail = Some(sentence(reason));
    }

    Ok(entry)
}

fn evaluate_batch(session: &mut Session, options: &Options) -> Result<Report> {
    let mut report = Report::base(options.certs[0].clone());
    report.cert_count = Some(options.certs.len());

    let mut slots: Vec<Option<CertBatchEntry>> = vec![None; options.certs.len()];
    let mut ready: Vec<PreparedCert> = Vec::new();

    // 1. Static soundness pre-check for every cert in deterministic input order.
    for (idx, cert_path) in options.certs.iter().enumerate() {
        match precheck_cert(idx, cert_path) {
            Ok(prepared) => ready.push(prepared),
            Err(failed_entry) => slots[idx] = Some(*failed_entry),
        }
    }

    let mut fallback_used = false;

    if !ready.is_empty() {
        // 2. Locate Lean 4 binary and probe version ONCE for the whole batch.
        let lean_bin = match resolve_lean_binary(options.lean_bin.as_deref()) {
            Ok(path) => path,
            Err(error) => {
                report.outcome = Outcome::Unavailable;
                report.detail = Some(sentence(format!("{error:#}")));
                for cert in &ready {
                    slots[cert.index] = Some(CertBatchEntry {
                        cert_path: cert.cert_path.clone(),
                        outcome: Outcome::Unavailable,
                        passed: false,
                        cert_blake3: Some(cert.cert_blake3.clone()),
                        cert_sha256: Some(cert.cert_sha256.clone()),
                        cert_bytes: Some(cert.cert_bytes),
                        forbidden_token_findings: Vec::new(),
                        theorem_count: cert.theorems.len(),
                        theorems: Vec::new(),
                        observed_axioms: Vec::new(),
                        unapproved_axioms: Vec::new(),
                        lean_passed: false,
                        axiom_audit_passed: false,
                        detail: report.detail.clone(),
                    });
                }
                return finalize_batch_report(session, options, report, slots, false);
            }
        };
        report.lean_bin = Some(lean_bin.clone());
        report.lean_bin_blake3 = hash_file(&lean_bin).ok();

        let mut ver_cmd = Command::new(&lean_bin);
        ver_cmd.arg("--version");
        match session.run("lean-version", &mut ver_cmd) {
            Ok(output) if process_passed(&output) => {
                let version = output
                    .stdout
                    .lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .unwrap_or("")
                    .to_owned();
                report.lean_version = Some(version);
            }
            Ok(output) => {
                report.outcome = Outcome::from_process(&output);
                report.detail = Some(sentence(format!(
                    "Lean version probe failed: {}",
                    first_diagnostic(&output)
                )));
                return finalize_batch_report(session, options, report, slots, false);
            }
            Err(error) => {
                report.outcome = Outcome::from_error(&error);
                report.detail = Some(sentence(format!("Lean version probe failed: {error:#}")));
                return finalize_batch_report(session, options, report, slots, false);
            }
        }

        // 3. Optimistic single-process Lean 4 batch check when >= 2 certs passed pre-check.
        if ready.len() >= 2 {
            let batch_hash = {
                let mut joined = String::new();
                for cert in &ready {
                    joined.push_str(&cert.cert_blake3);
                }
                blake3_hex(joined.as_bytes())
            };
            let batch_marker = format!(
                "COMPILER_LAB_VEIN_BATCH_{}",
                &batch_hash[..16.min(batch_hash.len())]
            );
            let combined_src = build_batch_audited_source(&ready, &batch_marker);
            let combined_path = session.root.join("batch-audited.lean");
            {
                let mut file = session.budget.create_stdout(&combined_path)?;
                file.write_all(combined_src.as_bytes())?;
                file.flush()?;
            }
            report.audited_cert_path = Some(combined_path.clone());

            let mut lean_cmd = Command::new(&lean_bin);
            lean_cmd.arg(&combined_path).env("LEAN_ABORT_ON_PANIC", "1");

            let batch_succeeded = match session.run("lean-batch-audit", &mut lean_cmd) {
                Ok(output) if process_passed(&output) => {
                    let mentions_sorry = output.stdout.contains("declaration uses 'sorry'")
                        || output.stderr.contains("declaration uses 'sorry'");
                    if mentions_sorry {
                        false
                    } else {
                        let mut batch_entries = Vec::with_capacity(ready.len());
                        let mut all_certs_clean = true;
                        for (slot_idx, cert) in ready.iter().enumerate() {
                            let cert_marker = format!("{batch_marker}_C{slot_idx}");
                            let ns_prefix = format!("CompilerLabBatch_{slot_idx}");
                            let (theorem_audits, observed, unapproved) =
                                audit_axioms_output_with_namespace(
                                    &output.stdout,
                                    &cert.theorems,
                                    &cert_marker,
                                    Some(&ns_prefix),
                                );
                            let cert_ok = !theorem_audits.is_empty()
                                && theorem_audits.iter().all(|t| t.passed)
                                && unapproved.is_empty();
                            if !cert_ok {
                                all_certs_clean = false;
                                break;
                            }
                            batch_entries.push((
                                cert.index,
                                CertBatchEntry {
                                    cert_path: cert.cert_path.clone(),
                                    outcome: Outcome::Pass,
                                    passed: true,
                                    cert_blake3: Some(cert.cert_blake3.clone()),
                                    cert_sha256: Some(cert.cert_sha256.clone()),
                                    cert_bytes: Some(cert.cert_bytes),
                                    forbidden_token_findings: Vec::new(),
                                    theorem_count: cert.theorems.len(),
                                    theorems: theorem_audits,
                                    observed_axioms: observed.into_iter().collect(),
                                    unapproved_axioms: Vec::new(),
                                    lean_passed: true,
                                    axiom_audit_passed: true,
                                    detail: None,
                                },
                            ));
                        }
                        if all_certs_clean {
                            for (idx, entry) in batch_entries {
                                slots[idx] = Some(entry);
                            }
                            true
                        } else {
                            false
                        }
                    }
                }
                _ => false,
            };

            if !batch_succeeded {
                // Fallback: verify each prepared cert individually to isolate exact failure(s).
                fallback_used = true;
                for cert in &ready {
                    let entry = verify_prepared_cert_standalone(session, &lean_bin, cert)?;
                    slots[cert.index] = Some(entry);
                }
            }
        } else if let Some(only_cert) = ready.first() {
            let entry = verify_prepared_cert_standalone(session, &lean_bin, only_cert)?;
            slots[only_cert.index] = Some(entry);
        }
    }

    finalize_batch_report(session, options, report, slots, fallback_used)
}

fn finalize_batch_report(
    session: &mut Session,
    options: &Options,
    mut report: Report,
    slots: Vec<Option<CertBatchEntry>>,
    fallback_used: bool,
) -> Result<Report> {
    let entries: Vec<CertBatchEntry> = slots.into_iter().flatten().collect();
    let passed_count = entries.iter().filter(|e| e.passed).count();
    let failed_count = entries.len().saturating_sub(passed_count);

    let mut observed_all = BTreeSet::new();
    let mut unapproved_all = BTreeSet::new();
    let mut all_theorems = Vec::new();
    let mut all_forbidden = Vec::new();
    let mut total_theorems = 0usize;

    for entry in &entries {
        total_theorems += entry.theorem_count;
        all_theorems.extend(entry.theorems.iter().cloned());
        all_forbidden.extend(entry.forbidden_token_findings.iter().cloned());
        for ax in &entry.observed_axioms {
            observed_all.insert(ax.clone());
        }
        for ax in &entry.unapproved_axioms {
            unapproved_all.insert(ax.clone());
        }
    }

    report.batch_mode = Some(if fallback_used {
        "fallback-per-cert".to_owned()
    } else {
        "single-process-batch".to_owned()
    });
    report.batch_fallback_used = Some(fallback_used);
    report.cert_count = Some(entries.len());
    report.passed_cert_count = Some(passed_count);
    report.failed_cert_count = Some(failed_count);
    report.theorem_count = total_theorems;
    report.theorems = all_theorems;
    report.forbidden_token_findings = all_forbidden;
    report.observed_axioms = observed_all.into_iter().collect();
    report.unapproved_axioms = unapproved_all.into_iter().collect();
    report.lean_passed = !entries.is_empty() && entries.iter().all(|e| e.lean_passed);
    report.axiom_audit_passed = !entries.is_empty() && entries.iter().all(|e| e.axiom_audit_passed);

    let all_certs_passed = failed_count == 0 && !entries.is_empty();
    if !all_certs_passed && report.detail.is_none() {
        let first_bad = entries.iter().find(|e| !e.passed);
        report.outcome = first_bad.map(|e| e.outcome).unwrap_or(Outcome::Fail);
        report.detail = Some(sentence(format!(
            "Batch verification failed: {failed_count} of {} certificate(s) failed ({})",
            entries.len(),
            first_bad
                .and_then(|e| e.detail.as_deref())
                .unwrap_or("see per-cert entries")
        )));
    }
    report.certs = entries;

    if !all_certs_passed {
        report.passed = false;
        return Ok(report);
    }

    // Optional Kani harness check when all certificates pass.
    let kani_ok = match &options.kani_harness {
        None if options.require_kani => {
            report.kani_status = "missing-harness".to_owned();
            report.outcome = Outcome::Fail;
            report.detail = Some(sentence(
                "--require-kani requires --kani-harness <PATH>".to_owned(),
            ));
            false
        }
        None => {
            report.kani_status = "not-requested".to_owned();
            true
        }
        Some(harness_path) => {
            let (ok, outcome_override, evidence) =
                check_kani_harness(session, harness_path, options.require_kani)?;
            report.kani_status = evidence.status.clone();
            if !ok {
                report.outcome = outcome_override;
                report.detail = evidence.detail.clone();
            }
            report.kani = Some(evidence);
            ok
        }
    };

    if kani_ok {
        report.outcome = Outcome::Pass;
        report.passed = true;
    }
    Ok(report)
}

fn check_kani_harness(
    session: &mut Session,
    harness_path: &Path,
    require_kani: bool,
) -> Result<(bool, Outcome, KaniEvidence)> {
    let mut evidence = KaniEvidence {
        harness_path: harness_path.to_path_buf(),
        harness_blake3: None,
        harness_sha256: None,
        require_kani,
        status: "unavailable".to_owned(),
        tool_bin: None,
        detail: None,
    };

    let bytes = match fs::read(harness_path) {
        Ok(bytes) => bytes,
        Err(error) => {
            evidence.status = "missing-harness".to_owned();
            evidence.detail = Some(sentence(format!(
                "The Kani harness is unreadable at {}: {error}",
                harness_path.display()
            )));
            return Ok((false, Outcome::Unavailable, evidence));
        }
    };
    evidence.harness_blake3 = Some(blake3_hex(&bytes));
    evidence.harness_sha256 = Some(sha256_hex(&bytes));

    let canonical_harness = harness_path
        .canonicalize()
        .unwrap_or_else(|_| harness_path.to_path_buf());

    if let Some(kani_bin) = find_executable_on_path("kani") {
        evidence.tool_bin = Some(kani_bin.clone());
        let kani_work = session.root.join("kani-work");
        fs::create_dir_all(&kani_work)?;
        let mut cmd = Command::new(&kani_bin);
        cmd.arg(&canonical_harness).current_dir(&kani_work);
        let output = match session.run("kani-harness", &mut cmd) {
            Ok(output) => output,
            Err(error) => {
                evidence.status = "failed".to_owned();
                evidence.detail = Some(sentence(format!("Kani execution failed: {error:#}")));
                return Ok((false, Outcome::from_error(&error), evidence));
            }
        };
        if process_passed(&output) {
            evidence.status = "passed".to_owned();
            return Ok((true, Outcome::Pass, evidence));
        }
        let outcome = Outcome::from_process(&output);
        evidence.status = match output.status {
            ProcessStatus::Timeout => "timeout".to_owned(),
            ProcessStatus::StorageLimit => "storage-limit".to_owned(),
            _ => "failed".to_owned(),
        };
        evidence.detail = Some(sentence(format!(
            "Kani verification failed: {}",
            first_diagnostic(&output)
        )));
        return Ok((false, outcome, evidence));
    }

    // `kani` is absent: fall back to `rustc --crate-type lib --cfg test` syntax/type check.
    let Some(rustc_bin) = resolve_rustc_binary() else {
        evidence.status = "unavailable".to_owned();
        evidence.detail = Some(sentence(
            "Neither `kani` nor `rustc` is available on PATH to check the Kani harness".to_owned(),
        ));
        return Ok((false, Outcome::Unavailable, evidence));
    };
    evidence.tool_bin = Some(rustc_bin.clone());
    let rmeta_path = session.root.join("kani-syntax-check.rmeta");
    let mut cmd = Command::new(&rustc_bin);
    cmd.args([
        "--crate-type",
        "lib",
        "--cfg",
        "test",
        "--edition",
        "2021",
        "--emit=metadata",
        "-A",
        "unexpected_cfgs",
        "-o",
    ])
    .arg(&rmeta_path)
    .arg(&canonical_harness);
    let output = match session.run("kani-rustc-syntax", &mut cmd) {
        Ok(output) => output,
        Err(error) => {
            evidence.status = "unavailable".to_owned();
            evidence.detail = Some(sentence(format!(
                "rustc syntax check failed to launch: {error:#}"
            )));
            return Ok((false, Outcome::from_error(&error), evidence));
        }
    };
    if !process_passed(&output) {
        let outcome = Outcome::from_process(&output);
        evidence.status = "unavailable-syntax-failed".to_owned();
        evidence.detail = Some(sentence(format!(
            "Kani is unavailable and rustc syntax/type check failed: {}",
            first_diagnostic(&output)
        )));
        return Ok((false, outcome, evidence));
    }

    evidence.status = "unavailable-checked-syntax".to_owned();
    if require_kani {
        evidence.detail = Some(sentence(
            "Kani is unavailable on PATH (rustc syntax check passed) and --require-kani was set"
                .to_owned(),
        ));
        return Ok((false, Outcome::Unavailable, evidence));
    }
    Ok((true, Outcome::Pass, evidence))
}

fn resolve_lean_binary(explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(path) = explicit {
        ensure!(
            executable(path),
            "The explicit Lean binary is absent or not executable at {}",
            path.display()
        );
        return Ok(path.to_path_buf());
    }
    if let Some(path) = find_executable_on_path("lean") {
        return Ok(path);
    }
    if let Some(elan_home) = env::var_os("ELAN_HOME").filter(|v| !v.is_empty()) {
        let candidate = PathBuf::from(elan_home).join("bin/lean");
        if executable(&candidate) {
            return Ok(candidate);
        }
    }
    if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty()) {
        let candidate = PathBuf::from(home).join(".elan/bin/lean");
        if executable(&candidate) {
            return Ok(candidate);
        }
    }
    anyhow::bail!(
        "No Lean 4 executable was found on PATH, $ELAN_HOME/bin/lean, or $HOME/.elan/bin/lean; supply --lean-bin <PATH>"
    )
}

fn resolve_rustc_binary() -> Option<PathBuf> {
    if let Some(path) = find_executable_on_path("rustc") {
        return Some(path);
    }
    if let Some(cargo_home) = env::var_os("CARGO_HOME").filter(|v| !v.is_empty()) {
        let candidate = PathBuf::from(cargo_home).join("bin/rustc");
        if executable(&candidate) {
            return Some(candidate);
        }
    }
    if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty()) {
        let candidate = PathBuf::from(home).join(".cargo/bin/rustc");
        if executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn resolve_cargo_binary() -> Option<PathBuf> {
    if let Some(path) = find_executable_on_path("cargo") {
        return Some(path);
    }
    if let Some(cargo_home) = env::var_os("CARGO_HOME").filter(|v| !v.is_empty()) {
        let candidate = PathBuf::from(cargo_home).join("bin/cargo");
        if executable(&candidate) {
            return Some(candidate);
        }
    }
    if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty()) {
        let candidate = PathBuf::from(home).join(".cargo/bin/cargo");
        if executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Persistent Lean 4 JSONL server (`validate vein-equiv --serve`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
struct ServeRequest {
    #[serde(default)]
    id: Option<serde_json::Value>,
    #[serde(default)]
    cert_path: Option<PathBuf>,
    #[serde(default)]
    cert_source: Option<String>,
    #[serde(default)]
    certs: Vec<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
struct ServeResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<serde_json::Value>,
    #[serde(flatten)]
    report: Report,
    elapsed_ms: u64,
    server_warm: bool,
}

struct OpenDoc {
    uri: String,
    version: i64,
}

struct LspDiag {
    line: u64,
    character: u64,
    severity: u64,
    message: String,
}

struct LspCheckOutput {
    had_errors: bool,
    first_error: Option<String>,
    mentions_sorry: bool,
    info_stdout: String,
    reused_warm_header: bool,
}

struct PersistentLeanServer {
    lean_bin: PathBuf,
    lean_bin_blake3: Option<String>,
    lean_version: Option<String>,
    work_dir: PathBuf,
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    stdout: Option<BufReader<ChildStdout>>,
    next_rpc_id: i64,
    next_doc_id: usize,
    docs: BTreeMap<String, OpenDoc>,
}

impl PersistentLeanServer {
    fn new(lean_bin: PathBuf, work_dir: PathBuf) -> Self {
        let lean_bin_blake3 = hash_file(&lean_bin).ok();
        let lean_version = probe_lean_version_quick(&lean_bin);
        Self {
            lean_bin,
            lean_bin_blake3,
            lean_version,
            work_dir,
            child: None,
            stdin: None,
            stdout: None,
            next_rpc_id: 1,
            next_doc_id: 0,
            docs: BTreeMap::new(),
        }
    }

    fn ensure_started(&mut self) -> Result<()> {
        if self.child.is_some() {
            return Ok(());
        }
        fs::create_dir_all(&self.work_dir)?;
        let mut child = Command::new(&self.lean_bin)
            .arg("--server")
            .env("LEAN_ABORT_ON_PANIC", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| {
                format!(
                    "Failed to spawn persistent Lean 4 server at {}",
                    self.lean_bin.display()
                )
            })?;
        let stdin = child
            .stdin
            .take()
            .context("Failed to capture stdin of persistent Lean 4 server")?;
        let stdout = child
            .stdout
            .take()
            .context("Failed to capture stdout of persistent Lean 4 server")?;
        self.child = Some(child);
        self.stdin = Some(stdin);
        self.stdout = Some(BufReader::new(stdout));
        self.docs.clear();

        let init_id = self.alloc_rpc_id();
        self.send_lsp(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": init_id,
            "method": "initialize",
            "params": {
                "processId": std::process::id(),
                "rootUri": serde_json::Value::Null,
                "capabilities": {}
            }
        }))?;
        // Wait for initialize response.
        loop {
            let msg = self.recv_lsp()?;
            if msg.get("id").and_then(serde_json::Value::as_i64) == Some(init_id) {
                break;
            }
        }
        self.send_lsp(&serde_json::json!({
            "jsonrpc": "2.0",
            "method": "initialized",
            "params": {}
        }))?;

        // Pre-warm the standard Vein `import Std.Tactic.BVDecide` header snapshot.
        let _ = self.check_document(
            "import Std.Tactic.BVDecide",
            "import Std.Tactic.BVDecide\n",
        );
        Ok(())
    }

    fn shutdown(&mut self) {
        self.stdin = None;
        self.stdout = None;
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.docs.clear();
    }

    fn alloc_rpc_id(&mut self) -> i64 {
        let id = self.next_rpc_id;
        self.next_rpc_id += 1;
        id
    }

    fn send_lsp(&mut self, value: &serde_json::Value) -> Result<()> {
        let stdin = self
            .stdin
            .as_mut()
            .context("Persistent Lean 4 server stdin is closed")?;
        let body = serde_json::to_vec(value)?;
        write!(stdin, "Content-Length: {}\r\n\r\n", body.len())?;
        stdin.write_all(&body)?;
        stdin.flush()?;
        Ok(())
    }

    fn recv_lsp(&mut self) -> Result<serde_json::Value> {
        let stdout = self
            .stdout
            .as_mut()
            .context("Persistent Lean 4 server stdout is closed")?;
        let mut content_length: Option<usize> = None;
        let mut line = String::new();
        loop {
            line.clear();
            let n = stdout.read_line(&mut line)?;
            if n == 0 {
                anyhow::bail!("Persistent Lean 4 server exited unexpectedly (EOF on stdout)");
            }
            let trimmed = line.trim_end_matches(['\r', '\n']);
            if trimmed.is_empty() {
                break;
            }
            if let Some((k, v)) = trimmed.split_once(':')
                && k.trim().eq_ignore_ascii_case("content-length")
            {
                content_length = Some(
                    v.trim()
                        .parse::<usize>()
                        .context("Invalid Content-Length header from Lean 4 server")?,
                );
            }
        }
        let len = content_length.context("Missing Content-Length header from Lean 4 server")?;
        let mut buf = vec![0u8; len];
        stdout.read_exact(&mut buf)?;
        let parsed: serde_json::Value =
            serde_json::from_slice(&buf).context("Invalid JSON-RPC payload from Lean 4 server")?;
        Ok(parsed)
    }

    fn check_document(&mut self, header_key: &str, full_source: &str) -> Result<LspCheckOutput> {
        self.ensure_started()?;
        let (uri, version, reused_warm_header) = if let Some(doc) = self.docs.get_mut(header_key) {
            doc.version += 1;
            let uri = doc.uri.clone();
            let version = doc.version;
            (uri, version, true)
        } else {
            let idx = self.next_doc_id;
            self.next_doc_id += 1;
            let file_path = self.work_dir.join(format!("serve_slot_{idx}.lean"));
            let uri = format!("file://{}", file_path.to_string_lossy());
            self.docs.insert(
                header_key.to_owned(),
                OpenDoc {
                    uri: uri.clone(),
                    version: 1,
                },
            );
            (uri, 1, false)
        };

        let send_res = if reused_warm_header {
            self.send_lsp(&serde_json::json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didChange",
                "params": {
                    "textDocument": {
                        "uri": uri,
                        "version": version
                    },
                    "contentChanges": [{ "text": full_source }]
                }
            }))
        } else {
            self.send_lsp(&serde_json::json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didOpen",
                "params": {
                    "textDocument": {
                        "uri": uri,
                        "languageId": "lean4",
                        "version": version,
                        "text": full_source
                    }
                }
            }))
        };
        if let Err(err) = send_res {
            self.shutdown();
            return Err(err);
        }

        let wait_id = self.alloc_rpc_id();
        if let Err(err) = self.send_lsp(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": wait_id,
            "method": "textDocument/waitForDiagnostics",
            "params": {
                "uri": uri,
                "version": version
            }
        })) {
            self.shutdown();
            return Err(err);
        }

        let mut latest_diags: Vec<LspDiag> = Vec::new();
        loop {
            let msg = match self.recv_lsp() {
                Ok(m) => m,
                Err(err) => {
                    self.shutdown();
                    return Err(err);
                }
            };
            if msg.get("id").and_then(serde_json::Value::as_i64) == Some(wait_id) {
                break;
            }
            if msg.get("method").and_then(serde_json::Value::as_str)
                == Some("textDocument/publishDiagnostics")
                && let Some(params) = msg.get("params")
                && params.get("uri").and_then(serde_json::Value::as_str) == Some(uri.as_str())
                && params.get("version").and_then(serde_json::Value::as_i64) == Some(version)
                && let Some(arr) = params
                    .get("diagnostics")
                    .and_then(serde_json::Value::as_array)
            {
                latest_diags.clear();
                for d in arr {
                    let line = d
                        .pointer("/range/start/line")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(0);
                    let character = d
                        .pointer("/range/start/character")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(0);
                    let severity = d
                        .get("severity")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(1);
                    let message = d
                        .get("message")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    latest_diags.push(LspDiag {
                        line,
                        character,
                        severity,
                        message,
                    });
                }
            }
        }

        latest_diags.sort_by_key(|d| (d.line, d.character));
        let mut had_errors = false;
        let mut first_error = None;
        let mut mentions_sorry = false;
        let mut info_stdout = String::new();
        for d in &latest_diags {
            if d.message.contains("declaration uses 'sorry'") {
                mentions_sorry = true;
            }
            if d.severity == 1 {
                had_errors = true;
                if first_error.is_none() {
                    first_error = Some(d.message.trim().to_owned());
                }
            } else if d.severity == 3 {
                info_stdout.push_str(&d.message);
                if !d.message.ends_with('\n') {
                    info_stdout.push('\n');
                }
            }
        }

        Ok(LspCheckOutput {
            had_errors,
            first_error,
            mentions_sorry,
            info_stdout,
            reused_warm_header,
        })
    }
}

impl Drop for PersistentLeanServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn probe_lean_version_quick(lean_bin: &Path) -> Option<String> {
    let out = Command::new(lean_bin).arg("--version").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

fn build_normalized_single_audited_source(
    cert_src: &str,
    theorems: &[DeclaredTheorem],
    marker_prefix: &str,
) -> (String, String) {
    let (imports, body) = split_lean_imports_and_body(cert_src);
    let header_key = imports.join("\n");
    let mut out = String::new();
    for imp in &imports {
        let _ = writeln!(out, "{imp}");
    }
    if !imports.is_empty() {
        out.push('\n');
    }
    out.push_str(&body);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("\n-- [compiler-lab validate vein-equiv independent axiom audit]\n");
    for (idx, thm) in theorems.iter().enumerate() {
        let _ = writeln!(
            out,
            "#eval _root_.IO.println \"{marker_prefix}_{idx}\"\n#print axioms _root_.{}",
            thm.full_name
        );
    }
    let _ = writeln!(out, "#eval _root_.IO.println \"{marker_prefix}_END\"");
    (header_key, out)
}

fn run_serve(options: &Options) -> Result<bool> {
    let session = options.common.session()?;
    let work_dir = session.root.join("serve-lean-workspace");
    let mut server: Option<PersistentLeanServer> = match resolve_lean_binary(options.lean_bin.as_deref()) {
        Ok(lean_bin) => {
            let mut srv = PersistentLeanServer::new(lean_bin, work_dir);
            let _ = srv.ensure_started();
            Some(srv)
        }
        Err(_) => None,
    };

    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out_lock = stdout.lock();

    for line_res in stdin.lock().lines() {
        let raw_line = match line_res {
            Ok(line) => line,
            Err(error) => {
                let mut report = Report::base(PathBuf::new());
                report.outcome = Outcome::Fail;
                report.detail = Some(sentence(format!("Failed reading stdin: {error}")));
                let resp = ServeResponse {
                    id: None,
                    report,
                    elapsed_ms: 0,
                    server_warm: false,
                };
                serde_json::to_writer(&mut out_lock, &resp)?;
                writeln!(out_lock)?;
                out_lock.flush()?;
                break;
            }
        };

        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let started = Instant::now();
        let response = match serde_json::from_str::<ServeRequest>(trimmed) {
            Ok(req) => handle_serve_request(options, &mut server, req, started),
            Err(error) => {
                let mut report = Report::base(PathBuf::new());
                report.outcome = Outcome::Fail;
                report.detail = Some(sentence(format!("Invalid JSONL request: {error}")));
                ServeResponse {
                    id: None,
                    report,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    server_warm: false,
                }
            }
        };

        serde_json::to_writer(&mut out_lock, &response)?;
        writeln!(out_lock)?;
        out_lock.flush()?;
    }

    if let Some(mut srv) = server {
        srv.shutdown();
    }
    Ok(true)
}

fn handle_serve_request(
    options: &Options,
    server: &mut Option<PersistentLeanServer>,
    req: ServeRequest,
    started: Instant,
) -> ServeResponse {
    let id = req.id.clone();
    if !req.certs.is_empty() {
        let (report, warm) = evaluate_serve_batch(options, server, &req.certs);
        return ServeResponse {
            id,
            report,
            elapsed_ms: started.elapsed().as_millis() as u64,
            server_warm: warm,
        };
    }

    let prepared_res = if let Some(source) = req.cert_source {
        let virtual_path = req
            .cert_path
            .unwrap_or_else(|| PathBuf::from("<inline-cert>"));
        precheck_cert_bytes(0, virtual_path, source.into_bytes())
    } else if let Some(path) = req.cert_path {
        precheck_cert(0, &path)
    } else {
        let mut report = Report::base(PathBuf::new());
        report.outcome = Outcome::Fail;
        report.detail = Some(sentence(
            "Serve request must specify `cert_path`, `cert_source`, or non-empty `certs`"
                .to_owned(),
        ));
        return ServeResponse {
            id,
            report,
            elapsed_ms: started.elapsed().as_millis() as u64,
            server_warm: false,
        };
    };

    match prepared_res {
        Err(failed_entry) => {
            let report = report_from_single_entry(*failed_entry, server.as_ref());
            ServeResponse {
                id,
                report,
                elapsed_ms: started.elapsed().as_millis() as u64,
                server_warm: false,
            }
        }
        Ok(prepared) => {
            let Some(srv) = server.as_mut() else {
                let mut report = Report::base(prepared.cert_path);
                report.outcome = Outcome::Unavailable;
                report.cert_blake3 = Some(prepared.cert_blake3);
                report.cert_sha256 = Some(prepared.cert_sha256);
                report.cert_bytes = Some(prepared.cert_bytes);
                report.theorem_count = prepared.theorems.len();
                report.detail = Some(sentence(
                    resolve_lean_binary(options.lean_bin.as_deref())
                        .err()
                        .map(|e| format!("{e:#}"))
                        .unwrap_or_else(|| "Lean 4 executable is unavailable".to_owned()),
                ));
                return ServeResponse {
                    id,
                    report,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    server_warm: false,
                };
            };

            let (entry, warm) = verify_prepared_cert_with_server(srv, &prepared);
            let report = report_from_single_entry(entry, Some(srv));
            ServeResponse {
                id,
                report,
                elapsed_ms: started.elapsed().as_millis() as u64,
                server_warm: warm,
            }
        }
    }
}

fn report_from_single_entry(
    entry: CertBatchEntry,
    server: Option<&PersistentLeanServer>,
) -> Report {
    let mut report = Report::base(entry.cert_path);
    report.outcome = entry.outcome;
    report.passed = entry.passed;
    report.cert_blake3 = entry.cert_blake3;
    report.cert_sha256 = entry.cert_sha256;
    report.cert_bytes = entry.cert_bytes;
    report.forbidden_token_findings = entry.forbidden_token_findings;
    report.theorem_count = entry.theorem_count;
    report.theorems = entry.theorems;
    report.observed_axioms = entry.observed_axioms;
    report.unapproved_axioms = entry.unapproved_axioms;
    report.lean_passed = entry.lean_passed;
    report.axiom_audit_passed = entry.axiom_audit_passed;
    report.detail = entry.detail;
    if let Some(srv) = server {
        report.lean_bin = Some(srv.lean_bin.clone());
        report.lean_bin_blake3 = srv.lean_bin_blake3.clone();
        report.lean_version = srv.lean_version.clone();
    }
    report
}

fn verify_prepared_cert_with_server(
    srv: &mut PersistentLeanServer,
    cert: &PreparedCert,
) -> (CertBatchEntry, bool) {
    let mut entry = CertBatchEntry {
        cert_path: cert.cert_path.clone(),
        outcome: Outcome::Fail,
        passed: false,
        cert_blake3: Some(cert.cert_blake3.clone()),
        cert_sha256: Some(cert.cert_sha256.clone()),
        cert_bytes: Some(cert.cert_bytes),
        forbidden_token_findings: Vec::new(),
        theorem_count: cert.theorems.len(),
        theorems: Vec::new(),
        observed_axioms: Vec::new(),
        unapproved_axioms: Vec::new(),
        lean_passed: false,
        axiom_audit_passed: false,
        detail: None,
    };

    let marker_prefix = format!(
        "COMPILER_LAB_VEIN_SERVE_{}_{}",
        cert.index,
        &cert.cert_blake3[..16.min(cert.cert_blake3.len())]
    );
    let (header_key, audited_src) =
        build_normalized_single_audited_source(&cert.cert_src, &cert.theorems, &marker_prefix);

    let lsp_out = match srv.check_document(&header_key, &audited_src) {
        Ok(out) => out,
        Err(error) => {
            entry.outcome = Outcome::Fail;
            entry.detail = Some(sentence(format!("Lean 4 server execution failed: {error:#}")));
            return (entry, false);
        }
    };

    if lsp_out.had_errors {
        entry.outcome = Outcome::Fail;
        entry.detail = Some(sentence(format!(
            "Lean 4 verification failed: {}",
            lsp_out
                .first_error
                .unwrap_or_else(|| "unknown elaboration error".to_owned())
        )));
        return (entry, lsp_out.reused_warm_header);
    }
    entry.lean_passed = true;

    let (theorem_audits, observed, unapproved) =
        audit_axioms_output(&lsp_out.info_stdout, &cert.theorems, &marker_prefix);
    entry.theorems = theorem_audits;
    entry.observed_axioms = observed.into_iter().collect();
    entry.unapproved_axioms = unapproved.into_iter().collect();

    let all_ok = !entry.theorems.is_empty()
        && entry.theorems.iter().all(|t| t.passed)
        && entry.unapproved_axioms.is_empty()
        && !lsp_out.mentions_sorry;
    entry.axiom_audit_passed = all_ok;

    if all_ok {
        entry.outcome = Outcome::Pass;
        entry.passed = true;
    } else {
        entry.outcome = Outcome::Fail;
        let reason = if !entry.unapproved_axioms.is_empty() {
            format!(
                "Axiom audit rejected unapproved axiom(s): [{}]",
                entry.unapproved_axioms.join(", ")
            )
        } else if lsp_out.mentions_sorry {
            "Lean reported a declaration using 'sorry'".to_owned()
        } else if let Some(first_fail) = entry.theorems.iter().find(|t| !t.passed) {
            first_fail
                .detail
                .clone()
                .unwrap_or_else(|| format!("Axiom audit failed for theorem `{}`", first_fail.name))
        } else {
            "Axiom audit did not verify all declared theorems".to_owned()
        };
        entry.detail = Some(sentence(reason));
    }

    (entry, lsp_out.reused_warm_header)
}

fn evaluate_serve_batch(
    options: &Options,
    server: &mut Option<PersistentLeanServer>,
    cert_paths: &[PathBuf],
) -> (Report, bool) {
    let mut report = Report::base(cert_paths[0].clone());
    report.cert_count = Some(cert_paths.len());

    let mut slots: Vec<Option<CertBatchEntry>> = vec![None; cert_paths.len()];
    let mut ready: Vec<PreparedCert> = Vec::new();
    for (idx, path) in cert_paths.iter().enumerate() {
        match precheck_cert(idx, path) {
            Ok(p) => ready.push(p),
            Err(failed) => slots[idx] = Some(*failed),
        }
    }

    let mut any_warm = false;
    let mut fallback_used = false;

    if !ready.is_empty() {
        let Some(srv) = server.as_mut() else {
            report.outcome = Outcome::Unavailable;
            report.detail = Some(sentence(
                resolve_lean_binary(options.lean_bin.as_deref())
                    .err()
                    .map(|e| format!("{e:#}"))
                    .unwrap_or_else(|| "Lean 4 executable is unavailable".to_owned()),
            ));
            for cert in &ready {
                slots[cert.index] = Some(CertBatchEntry {
                    cert_path: cert.cert_path.clone(),
                    outcome: Outcome::Unavailable,
                    passed: false,
                    cert_blake3: Some(cert.cert_blake3.clone()),
                    cert_sha256: Some(cert.cert_sha256.clone()),
                    cert_bytes: Some(cert.cert_bytes),
                    forbidden_token_findings: Vec::new(),
                    theorem_count: cert.theorems.len(),
                    theorems: Vec::new(),
                    observed_axioms: Vec::new(),
                    unapproved_axioms: Vec::new(),
                    lean_passed: false,
                    axiom_audit_passed: false,
                    detail: report.detail.clone(),
                });
            }
            return (assemble_serve_batch_report(report, slots, false), false);
        };

        report.lean_bin = Some(srv.lean_bin.clone());
        report.lean_bin_blake3 = srv.lean_bin_blake3.clone();
        report.lean_version = srv.lean_version.clone();

        if ready.len() >= 2 {
            let batch_hash = {
                let mut joined = String::new();
                for cert in &ready {
                    joined.push_str(&cert.cert_blake3);
                }
                blake3_hex(joined.as_bytes())
            };
            let batch_marker = format!(
                "COMPILER_LAB_VEIN_SERVE_BATCH_{}",
                &batch_hash[..16.min(batch_hash.len())]
            );
            let combined_src = build_batch_audited_source(&ready, &batch_marker);
            let (imports, _) = split_lean_imports_and_body(&combined_src);
            let header_key = imports.join("\n");

            let batch_ok = match srv.check_document(&header_key, &combined_src) {
                Ok(out) if !out.had_errors && !out.mentions_sorry => {
                    any_warm |= out.reused_warm_header;
                    let mut batch_entries = Vec::with_capacity(ready.len());
                    let mut all_clean = true;
                    for (slot_idx, cert) in ready.iter().enumerate() {
                        let cert_marker = format!("{batch_marker}_C{slot_idx}");
                        let ns_prefix = format!("CompilerLabBatch_{slot_idx}");
                        let (theorem_audits, observed, unapproved) =
                            audit_axioms_output_with_namespace(
                                &out.info_stdout,
                                &cert.theorems,
                                &cert_marker,
                                Some(&ns_prefix),
                            );
                        if theorem_audits.is_empty()
                            || !theorem_audits.iter().all(|t| t.passed)
                            || !unapproved.is_empty()
                        {
                            all_clean = false;
                            break;
                        }
                        batch_entries.push((
                            cert.index,
                            CertBatchEntry {
                                cert_path: cert.cert_path.clone(),
                                outcome: Outcome::Pass,
                                passed: true,
                                cert_blake3: Some(cert.cert_blake3.clone()),
                                cert_sha256: Some(cert.cert_sha256.clone()),
                                cert_bytes: Some(cert.cert_bytes),
                                forbidden_token_findings: Vec::new(),
                                theorem_count: cert.theorems.len(),
                                theorems: theorem_audits,
                                observed_axioms: observed.into_iter().collect(),
                                unapproved_axioms: Vec::new(),
                                lean_passed: true,
                                axiom_audit_passed: true,
                                detail: None,
                            },
                        ));
                    }
                    if all_clean {
                        for (idx, entry) in batch_entries {
                            slots[idx] = Some(entry);
                        }
                        true
                    } else {
                        false
                    }
                }
                _ => false,
            };

            if !batch_ok {
                fallback_used = true;
                for cert in &ready {
                    let (entry, warm) = verify_prepared_cert_with_server(srv, cert);
                    any_warm |= warm;
                    slots[cert.index] = Some(entry);
                }
            }
        } else if let Some(only) = ready.first() {
            let (entry, warm) = verify_prepared_cert_with_server(srv, only);
            any_warm |= warm;
            slots[only.index] = Some(entry);
        }
    }

    (
        assemble_serve_batch_report(report, slots, fallback_used),
        any_warm,
    )
}

fn assemble_serve_batch_report(
    mut report: Report,
    slots: Vec<Option<CertBatchEntry>>,
    fallback_used: bool,
) -> Report {
    let entries: Vec<CertBatchEntry> = slots.into_iter().flatten().collect();
    let passed_count = entries.iter().filter(|e| e.passed).count();
    let failed_count = entries.len().saturating_sub(passed_count);

    let mut observed_all = BTreeSet::new();
    let mut unapproved_all = BTreeSet::new();
    let mut all_theorems = Vec::new();
    let mut all_forbidden = Vec::new();
    let mut total_theorems = 0usize;
    for entry in &entries {
        total_theorems += entry.theorem_count;
        all_theorems.extend(entry.theorems.iter().cloned());
        all_forbidden.extend(entry.forbidden_token_findings.iter().cloned());
        for ax in &entry.observed_axioms {
            observed_all.insert(ax.clone());
        }
        for ax in &entry.unapproved_axioms {
            unapproved_all.insert(ax.clone());
        }
    }

    report.batch_mode = Some(if fallback_used {
        "fallback-per-cert".to_owned()
    } else {
        "single-process-batch".to_owned()
    });
    report.batch_fallback_used = Some(fallback_used);
    report.cert_count = Some(entries.len());
    report.passed_cert_count = Some(passed_count);
    report.failed_cert_count = Some(failed_count);
    report.theorem_count = total_theorems;
    report.theorems = all_theorems;
    report.forbidden_token_findings = all_forbidden;
    report.observed_axioms = observed_all.into_iter().collect();
    report.unapproved_axioms = unapproved_all.into_iter().collect();
    report.lean_passed = !entries.is_empty() && entries.iter().all(|e| e.lean_passed);
    report.axiom_audit_passed = !entries.is_empty() && entries.iter().all(|e| e.axiom_audit_passed);

    let all_passed = failed_count == 0 && !entries.is_empty();
    if all_passed {
        report.outcome = Outcome::Pass;
        report.passed = true;
    } else {
        let first_bad = entries.iter().find(|e| !e.passed);
        report.outcome = first_bad.map(|e| e.outcome).unwrap_or(Outcome::Fail);
        report.detail = Some(sentence(format!(
            "Batch verification failed: {failed_count} of {} certificate(s) failed ({})",
            entries.len(),
            first_bad
                .and_then(|e| e.detail.as_deref())
                .unwrap_or("see per-cert entries")
        )));
    }
    report.certs = entries;
    report
}

fn find_executable_on_path(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    for directory in env::split_paths(&path) {
        let candidate = directory.join(name);
        if executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn first_diagnostic(output: &ProcessOutput) -> String {
    for stream in [&output.stderr, &output.stdout] {
        let lines: Vec<&str> = stream
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .take(4)
            .collect();
        if !lines.is_empty() {
            return lines.join(" | ");
        }
    }
    format!(
        "process exited with status {:?} (code {:?})",
        output.status, output.exit_code
    )
}

// ---------------------------------------------------------------------------
// Lean 4 lexer, soundness token scan, and namespace/theorem parser
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct DeclaredTheorem {
    full_name: String,
    line: usize,
    is_root_qualified: bool,
}

#[derive(Debug, Default)]
struct CertScan {
    forbidden_findings: Vec<ForbiddenFinding>,
    theorems: Vec<DeclaredTheorem>,
    private_theorems: Vec<DeclaredTheorem>,
    invalid_names: Vec<String>,
}

#[derive(Debug, Clone)]
enum TokenKind {
    Ident(String),
    AttrStart,
    LBracket,
    RBracket,
    Other,
}

#[derive(Debug, Clone)]
struct LexToken {
    kind: TokenKind,
    line: usize,
}

#[derive(Debug, Clone)]
enum ScopeFrame {
    Namespace(Vec<String>),
    Section(Option<String>),
}

fn lex_lean(src: &str) -> Vec<LexToken> {
    let chars: Vec<char> = src.chars().collect();
    let len = chars.len();
    let mut idx = 0usize;
    let mut line = 1usize;
    let mut tokens = Vec::new();
    let mut prev_was_ident_char = false;

    while idx < len {
        let ch = chars[idx];

        if ch == '\n' {
            line += 1;
            idx += 1;
            prev_was_ident_char = false;
            continue;
        }
        if ch.is_whitespace() {
            idx += 1;
            prev_was_ident_char = false;
            continue;
        }

        // Line comment `-- ...`
        if ch == '-' && idx + 1 < len && chars[idx + 1] == '-' {
            idx += 2;
            while idx < len && chars[idx] != '\n' {
                idx += 1;
            }
            prev_was_ident_char = false;
            continue;
        }

        // Nested block comment `/- ... -/`
        if ch == '/' && idx + 1 < len && chars[idx + 1] == '-' {
            idx += 2;
            let mut depth = 1usize;
            while idx < len && depth > 0 {
                if chars[idx] == '\n' {
                    line += 1;
                    idx += 1;
                } else if chars[idx] == '/' && idx + 1 < len && chars[idx + 1] == '-' {
                    depth += 1;
                    idx += 2;
                } else if chars[idx] == '-' && idx + 1 < len && chars[idx + 1] == '/' {
                    depth -= 1;
                    idx += 2;
                } else {
                    idx += 1;
                }
            }
            prev_was_ident_char = false;
            continue;
        }

        // String literal `"..."`
        if ch == '"' {
            idx += 1;
            while idx < len {
                let c = chars[idx];
                if c == '\\' && idx + 1 < len {
                    if chars[idx + 1] == '\n' {
                        line += 1;
                    }
                    idx += 2;
                } else if c == '"' {
                    idx += 1;
                    break;
                } else {
                    if c == '\n' {
                        line += 1;
                    }
                    idx += 1;
                }
            }
            tokens.push(LexToken {
                kind: TokenKind::Other,
                line,
            });
            prev_was_ident_char = false;
            continue;
        }

        // Char literal `'a'` or `'\''` (only when not trailing an identifier like `x'`)
        if ch == '\'' && !prev_was_ident_char {
            let mut look = idx + 1;
            if look < len && chars[look] == '\\' {
                look += 2;
                while look < len && chars[look] != '\'' && chars[look] != '\n' && look - idx <= 12 {
                    look += 1;
                }
                if look < len && chars[look] == '\'' {
                    idx = look + 1;
                    tokens.push(LexToken {
                        kind: TokenKind::Other,
                        line,
                    });
                    prev_was_ident_char = false;
                    continue;
                }
            } else if look + 1 < len && chars[look] != '\n' && chars[look + 1] == '\'' {
                idx = look + 2;
                tokens.push(LexToken {
                    kind: TokenKind::Other,
                    line,
                });
                prev_was_ident_char = false;
                continue;
            }
        }

        // Attribute start `@[`
        if ch == '@' && idx + 1 < len && chars[idx + 1] == '[' {
            tokens.push(LexToken {
                kind: TokenKind::AttrStart,
                line,
            });
            idx += 2;
            prev_was_ident_char = false;
            continue;
        }
        if ch == '[' {
            tokens.push(LexToken {
                kind: TokenKind::LBracket,
                line,
            });
            idx += 1;
            prev_was_ident_char = false;
            continue;
        }
        if ch == ']' {
            tokens.push(LexToken {
                kind: TokenKind::RBracket,
                line,
            });
            idx += 1;
            prev_was_ident_char = false;
            continue;
        }

        // French-quoted identifier `«...»` or normal (possibly dotted) identifier.
        if ch == '«' || is_ident_start(ch) {
            let start_line = line;
            let mut ident = String::new();
            loop {
                if idx < len && chars[idx] == '«' {
                    ident.push('«');
                    idx += 1;
                    while idx < len && chars[idx] != '»' {
                        if chars[idx] == '\n' {
                            line += 1;
                        }
                        ident.push(chars[idx]);
                        idx += 1;
                    }
                    if idx < len && chars[idx] == '»' {
                        ident.push('»');
                        idx += 1;
                    }
                } else {
                    while idx < len && is_ident_continue(chars[idx]) {
                        ident.push(chars[idx]);
                        idx += 1;
                    }
                }
                // Continue across `.` if immediately followed by another identifier part.
                if idx + 1 < len
                    && chars[idx] == '.'
                    && (chars[idx + 1] == '«' || is_ident_start(chars[idx + 1]))
                {
                    ident.push('.');
                    idx += 1;
                } else {
                    break;
                }
            }
            tokens.push(LexToken {
                kind: TokenKind::Ident(ident),
                line: start_line,
            });
            prev_was_ident_char = true;
            continue;
        }

        tokens.push(LexToken {
            kind: TokenKind::Other,
            line,
        });
        idx += 1;
        prev_was_ident_char = false;
    }

    tokens
}

fn is_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_'
}

fn is_ident_continue(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '\'' || ch == '?' || ch == '!'
}

fn strip_french_quotes(part: &str) -> &str {
    part.strip_prefix('«')
        .and_then(|s| s.strip_suffix('»'))
        .unwrap_or(part)
}

fn scan_lean_certificate(src: &str) -> CertScan {
    let tokens = lex_lean(src);
    let mut scan = CertScan::default();

    // Pass 1: check EVERY identifier token (and every dot-separated component) for forbidden tokens.
    for tok in &tokens {
        if let TokenKind::Ident(ref text) = tok.kind {
            for part in text.split('.') {
                let clean = strip_french_quotes(part);
                if FORBIDDEN_TOKENS.contains(&clean) {
                    scan.forbidden_findings.push(ForbiddenFinding {
                        token: clean.to_owned(),
                        line: tok.line,
                    });
                }
            }
        }
    }

    // Pass 2: track `namespace` / `section` / `end` scopes and extract every `theorem`.
    let mut scopes: Vec<ScopeFrame> = Vec::new();
    let mut i = 0usize;
    let mut prev_line = 0usize;
    let mut cmd_start = true;
    let mut is_private = false;

    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.line != prev_line {
            cmd_start = true;
            is_private = false;
            prev_line = tok.line;
        }

        if cmd_start {
            match &tok.kind {
                TokenKind::AttrStart => {
                    // Skip balanced `@[...]` attribute block while staying at command start.
                    let mut depth = 1usize;
                    i += 1;
                    while i < tokens.len() && depth > 0 {
                        match tokens[i].kind {
                            TokenKind::AttrStart | TokenKind::LBracket => depth += 1,
                            TokenKind::RBracket => depth -= 1,
                            _ => {}
                        }
                        prev_line = tokens[i].line;
                        i += 1;
                    }
                    continue;
                }
                TokenKind::Ident(kw) => match kw.as_str() {
                    "private" => {
                        is_private = true;
                        i += 1;
                        continue;
                    }
                    "protected" | "noncomputable" | "local" | "scoped" | "partial" => {
                        i += 1;
                        continue;
                    }
                    "namespace" => {
                        if let Some(next) = tokens.get(i + 1)
                            && next.line == tok.line
                            && let TokenKind::Ident(ref name) = next.kind
                        {
                            let segs: Vec<String> = name
                                .split('.')
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned)
                                .collect();
                            if !segs.is_empty() {
                                scopes.push(ScopeFrame::Namespace(segs));
                            }
                            i += 2;
                            cmd_start = false;
                            continue;
                        }
                    }
                    "section" => {
                        let name = tokens.get(i + 1).and_then(|next| {
                            if next.line == tok.line
                                && let TokenKind::Ident(ref name) = next.kind
                            {
                                Some(name.clone())
                            } else {
                                None
                            }
                        });
                        if name.is_some() {
                            i += 2;
                        } else {
                            i += 1;
                        }
                        scopes.push(ScopeFrame::Section(name));
                        cmd_start = false;
                        continue;
                    }
                    "end" => {
                        let target = tokens.get(i + 1).and_then(|next| {
                            if next.line == tok.line
                                && let TokenKind::Ident(ref name) = next.kind
                            {
                                Some(name.clone())
                            } else {
                                None
                            }
                        });
                        if let Some(ref name) = target {
                            pop_scope(&mut scopes, Some(name));
                            i += 2;
                        } else {
                            pop_scope(&mut scopes, None);
                            i += 1;
                        }
                        cmd_start = false;
                        continue;
                    }
                    "theorem" => {
                        if let Some(next) = tokens.get(i + 1)
                            && let TokenKind::Ident(ref raw_name) = next.kind
                        {
                            let is_root_qualified = raw_name.starts_with("_root_.");
                            let full_name = qualify_name(&scopes, raw_name);
                            if !valid_lean_name(&full_name) {
                                scan.invalid_names.push(full_name);
                            } else if is_private {
                                scan.private_theorems.push(DeclaredTheorem {
                                    full_name,
                                    line: tok.line,
                                    is_root_qualified,
                                });
                            } else {
                                scan.theorems.push(DeclaredTheorem {
                                    full_name,
                                    line: tok.line,
                                    is_root_qualified,
                                });
                            }
                            i += 2;
                            cmd_start = false;
                            is_private = false;
                            continue;
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }

        cmd_start = false;
        is_private = false;
        i += 1;
    }

    scan
}

fn pop_scope(scopes: &mut Vec<ScopeFrame>, target: Option<&str>) {
    let Some(name) = target else {
        scopes.pop();
        return;
    };
    if let Some(ScopeFrame::Section(Some(sec_name))) = scopes.last()
        && sec_name == name
    {
        scopes.pop();
        return;
    }
    let mut to_close: Vec<&str> = name.split('.').filter(|s| !s.is_empty()).collect();
    while !to_close.is_empty() {
        match scopes.last_mut() {
            Some(ScopeFrame::Namespace(segs)) => {
                while let (Some(want), Some(have)) = (to_close.last(), segs.last()) {
                    if want == have {
                        to_close.pop();
                        segs.pop();
                    } else {
                        break;
                    }
                }
                if segs.is_empty() {
                    scopes.pop();
                } else {
                    break;
                }
            }
            Some(ScopeFrame::Section(_)) => {
                scopes.pop();
            }
            None => break,
        }
    }
}

fn qualify_name(scopes: &[ScopeFrame], raw_name: &str) -> String {
    if let Some(stripped) = raw_name.strip_prefix("_root_.") {
        return stripped.to_owned();
    }
    let mut prefix: Vec<&str> = Vec::new();
    for frame in scopes {
        if let ScopeFrame::Namespace(segs) = frame {
            for seg in segs {
                prefix.push(seg.as_str());
            }
        }
    }
    if prefix.is_empty() {
        raw_name.to_owned()
    } else {
        format!("{}.{raw_name}", prefix.join("."))
    }
}

pub(crate) fn valid_lean_name(name: &str) -> bool {
    !name.is_empty()
        && name.split('.').all(|part| {
            !part.is_empty()
                && part.chars().next().is_some_and(is_ident_start)
                && part
                    .chars()
                    .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '\'')
        })
}

fn split_lean_imports_and_body(src: &str) -> (Vec<String>, String) {
    let mut imports = Vec::new();
    let mut body_lines = Vec::new();
    let mut in_header = true;
    let mut block_comment_depth = 0usize;

    for line in src.lines() {
        if !in_header {
            body_lines.push(line);
            continue;
        }

        let trimmed = line.trim();
        if block_comment_depth > 0 {
            let opens = trimmed.matches("/-").count();
            let closes = trimmed.matches("-/").count();
            block_comment_depth = (block_comment_depth + opens).saturating_sub(closes);
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with("--") {
            continue;
        }
        if trimmed.starts_with("/-") {
            let opens = trimmed.matches("/-").count();
            let closes = trimmed.matches("-/").count();
            block_comment_depth = opens.saturating_sub(closes);
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("import ")
            .or_else(|| trimmed.strip_prefix("import\t"))
        {
            let module = rest.split("--").next().unwrap_or("").trim();
            if !module.is_empty() {
                imports.push(format!("import {module}"));
            }
            continue;
        }

        in_header = false;
        body_lines.push(line);
    }

    (imports, body_lines.join("\n"))
}

fn build_batch_audited_source(certs: &[PreparedCert], batch_marker: &str) -> String {
    let mut unique_imports = BTreeSet::new();
    let mut bodies = Vec::with_capacity(certs.len());

    for cert in certs {
        let (imports, body) = split_lean_imports_and_body(&cert.cert_src);
        for imp in imports {
            unique_imports.insert(imp);
        }
        bodies.push(body);
    }

    let mut out = String::new();
    out.push_str("-- [compiler-lab validate vein-equiv single-process batch audit]\n");
    for imp in &unique_imports {
        let _ = writeln!(out, "{imp}");
    }
    out.push('\n');

    for (slot_idx, body) in bodies.iter().enumerate() {
        let _ = writeln!(out, "namespace CompilerLabBatch_{slot_idx}");
        out.push_str(body);
        if !body.ends_with('\n') {
            out.push('\n');
        }
        let _ = writeln!(out, "end CompilerLabBatch_{slot_idx}\n");
    }

    out.push_str("-- [compiler-lab validate vein-equiv independent batch axiom audit]\n");
    for (slot_idx, cert) in certs.iter().enumerate() {
        let cert_marker = format!("{batch_marker}_C{slot_idx}");
        for (thm_idx, thm) in cert.theorems.iter().enumerate() {
            let qualified = if thm.is_root_qualified {
                thm.full_name.clone()
            } else {
                format!("CompilerLabBatch_{slot_idx}.{}", thm.full_name)
            };
            let _ = writeln!(
                out,
                "#eval _root_.IO.println \"{cert_marker}_{thm_idx}\"\n#print axioms _root_.{qualified}"
            );
        }
        let _ = writeln!(out, "#eval _root_.IO.println \"{cert_marker}_END\"");
    }
    out
}

fn build_audited_source(
    cert_src: &str,
    theorems: &[DeclaredTheorem],
    marker_prefix: &str,
) -> String {
    let mut out = cert_src.to_owned();
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("\n-- [compiler-lab validate vein-equiv independent axiom audit]\n");
    for (idx, thm) in theorems.iter().enumerate() {
        let _ = writeln!(
            out,
            "#eval _root_.IO.println \"{marker_prefix}_{idx}\"\n#print axioms _root_.{}",
            thm.full_name
        );
    }
    let _ = writeln!(out, "#eval _root_.IO.println \"{marker_prefix}_END\"");
    out
}

fn audit_axioms_output(
    stdout: &str,
    theorems: &[DeclaredTheorem],
    marker_prefix: &str,
) -> (Vec<TheoremAudit>, BTreeSet<String>, BTreeSet<String>) {
    audit_axioms_output_with_namespace(stdout, theorems, marker_prefix, None)
}

fn audit_axioms_output_with_namespace(
    stdout: &str,
    theorems: &[DeclaredTheorem],
    marker_prefix: &str,
    namespace_prefix: Option<&str>,
) -> (Vec<TheoremAudit>, BTreeSet<String>, BTreeSet<String>) {
    let mut audits = Vec::with_capacity(theorems.len());
    let mut observed = BTreeSet::new();
    let mut unapproved_all = BTreeSet::new();

    for (idx, thm) in theorems.iter().enumerate() {
        let start_marker = format!("{marker_prefix}_{idx}\n");
        let next_marker = if idx + 1 < theorems.len() {
            format!("{marker_prefix}_{}", idx + 1)
        } else {
            format!("{marker_prefix}_END")
        };

        let section = stdout
            .split_once(&start_marker)
            .and_then(|(_, after)| after.split_once(&next_marker).map(|(body, _)| body));

        let Some(section) = section else {
            audits.push(TheoremAudit {
                name: thm.full_name.clone(),
                line: thm.line,
                axioms: Vec::new(),
                unapproved_axioms: Vec::new(),
                passed: false,
                detail: Some(format!(
                    "Lean did not emit an axiom report for theorem `{}`",
                    thm.full_name
                )),
            });
            continue;
        };

        let expected_lean_name = match namespace_prefix {
            Some(ns) if !thm.is_root_qualified => format!("{ns}.{}", thm.full_name),
            _ => thm.full_name.clone(),
        };

        match parse_print_axioms_section(section, &expected_lean_name) {
            Ok(axioms) => {
                let mut unapproved = Vec::new();
                for ax in &axioms {
                    observed.insert(ax.clone());
                    if !ALLOWED_AXIOMS.contains(&ax.as_str()) {
                        unapproved.push(ax.clone());
                        unapproved_all.insert(ax.clone());
                    }
                }
                let passed = unapproved.is_empty();
                let detail = if passed {
                    None
                } else {
                    Some(format!(
                        "Theorem `{}` depends on unapproved axiom(s): [{}]",
                        thm.full_name,
                        unapproved.join(", ")
                    ))
                };
                audits.push(TheoremAudit {
                    name: thm.full_name.clone(),
                    line: thm.line,
                    axioms: axioms.into_iter().collect(),
                    unapproved_axioms: unapproved,
                    passed,
                    detail,
                });
            }
            Err(error) => {
                audits.push(TheoremAudit {
                    name: thm.full_name.clone(),
                    line: thm.line,
                    axioms: Vec::new(),
                    unapproved_axioms: Vec::new(),
                    passed: false,
                    detail: Some(format!("{error:#}")),
                });
            }
        }
    }

    (audits, observed, unapproved_all)
}

fn parse_print_axioms_section(section: &str, expected_theorem: &str) -> Result<BTreeSet<String>> {
    let trimmed = section.trim();
    if let Some((head, _)) = trimmed.split_once(" does not depend on any axioms") {
        let head = head.trim_end();
        let reported_token = head.lines().next_back().unwrap_or(head).trim();
        let reported = strip_single_quotes(reported_token)?;
        ensure!(
            reported == expected_theorem,
            "Axiom report named `{reported}` instead of expected theorem `{expected_theorem}`"
        );
        return Ok(BTreeSet::new());
    }
    if let Some((head, tail)) = trimmed.split_once(" depends on axioms:") {
        let head = head.trim_end();
        let reported_token = head.lines().next_back().unwrap_or(head).trim();
        let reported = strip_single_quotes(reported_token)?;
        ensure!(
            reported == expected_theorem,
            "Axiom report named `{reported}` instead of expected theorem `{expected_theorem}`"
        );
        let rest = tail.trim_start();
        let list = rest
            .strip_prefix('[')
            .and_then(|v| v.split_once(']').map(|(inside, _)| inside))
            .context("Lean returned a malformed axiom list")?;
        let mut axioms = BTreeSet::new();
        for item in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            ensure!(
                valid_lean_name(item),
                "Lean returned an invalid axiom name `{item}`"
            );
            axioms.insert(item.to_owned());
        }
        return Ok(axioms);
    }
    anyhow::bail!("Lean did not emit a recognizable `#print axioms` line for `{expected_theorem}`")
}

fn strip_single_quotes(text: &str) -> Result<&str> {
    text.strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .with_context(|| {
            format!("Malformed quoted theorem name `{text}` in `#print axioms` output")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_common(out: PathBuf) -> CommonOptions {
        CommonOptions {
            out,
            toolchain: crate::PINNED_RUST.into(),
            timeout_ms: 60_000,
            max_storage_mib: 256,
            min_free_mib: 0,
            check_lifecycle: false,
        }
    }

    #[test]
    fn scanner_extracts_nested_and_top_level_theorems_ignoring_comments_and_strings() {
        let src = r#"
-- sorry axiom unsafe admit implemented_by extern native_decide
/- nested /- sorry axiom -/ block comment -/
def note : String := "sorry axiom unsafe admit implemented_by extern native_decide"
def ch1 : Char := '"'
def ch2 : Char := '\''

theorem top_rfl (x : Nat) : x = x := rfl

namespace VeinEquiv_001_a_b
  section HelperSec
    theorem inner_eq (x : UInt32) : x = x := rfl
  end HelperSec
end VeinEquiv_001_a_b

namespace Outer.Inner
  @[simp]
  protected theorem nested_eq (x : UInt32) : x = x := rfl
end Outer.Inner
"#;
        let scan = scan_lean_certificate(src);
        assert!(
            scan.forbidden_findings.is_empty(),
            "Comments and literals must not trigger forbidden tokens: {:?}",
            scan.forbidden_findings
        );
        assert!(scan.private_theorems.is_empty());
        assert!(scan.invalid_names.is_empty());
        let names: Vec<&str> = scan.theorems.iter().map(|t| t.full_name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "top_rfl",
                "VeinEquiv_001_a_b.inner_eq",
                "Outer.Inner.nested_eq",
            ]
        );
    }

    #[test]
    fn scanner_rejects_all_forbidden_soundness_tokens() {
        for (label, snippet) in [
            ("sorry", "theorem t : True := by sorry\n"),
            ("admit", "theorem t : True := by admit\n"),
            ("axiom", "axiom bad : False\ntheorem t : False := bad\n"),
            (
                "unsafe",
                "unsafe def f : Nat := 0\ntheorem t : True := trivial\n",
            ),
            (
                "implemented_by",
                "@[implemented_by foo] def f : Nat := 0\ntheorem t : True := trivial\n",
            ),
            (
                "extern",
                "@[extern \"c_foo\"] opaque f : Nat\ntheorem t : True := trivial\n",
            ),
            (
                "native_decide",
                "theorem t : 1 + 1 = 2 := by native_decide\n",
            ),
            ("sorryAx", "theorem t : False := sorryAx False false\n"),
        ] {
            let scan = scan_lean_certificate(snippet);
            assert!(
                scan.forbidden_findings.iter().any(|f| f.token == label),
                "Expected forbidden token `{label}` in snippet, got {:?}",
                scan.forbidden_findings
            );
        }
    }

    #[test]
    fn parse_axioms_accepts_empty_and_allowed_and_rejects_sorry_ax_or_custom() {
        assert!(
            parse_print_axioms_section("'Foo.bar' does not depend on any axioms\n", "Foo.bar")
                .unwrap()
                .is_empty()
        );
        let parsed = parse_print_axioms_section(
            "'Foo.bar' depends on axioms: [propext,\n Classical.choice,\n Quot.sound]\n",
            "Foo.bar",
        )
        .unwrap();
        assert_eq!(
            parsed,
            BTreeSet::from([
                "Classical.choice".to_owned(),
                "Quot.sound".to_owned(),
                "propext".to_owned(),
            ])
        );
        // Mismatched theorem name must fail closed.
        assert!(
            parse_print_axioms_section("'Other.thm' does not depend on any axioms\n", "Foo.bar")
                .is_err()
        );
        // `sorryAx` and custom axioms are preserved and caught by `audit_axioms_output`.
        let thms = vec![DeclaredTheorem {
            full_name: "Ns.bad_thm".to_owned(),
            line: 3,
            is_root_qualified: false,
        }];
        let stdout = "M_0\n'Ns.bad_thm' depends on axioms: [propext, sorryAx, Custom.bad]\nM_END\n";
        let (audits, observed, unapproved) = audit_axioms_output(stdout, &thms, "M");
        assert!(!audits[0].passed);
        assert!(observed.contains("sorryAx"));
        assert!(observed.contains("Custom.bad"));
        assert_eq!(
            unapproved,
            BTreeSet::from(["Custom.bad".to_owned(), "sorryAx".to_owned()])
        );
    }

    fn test_options(out: PathBuf, certs: Vec<PathBuf>, lean_bin: Option<PathBuf>) -> Options {
        Options {
            common: test_common(out),
            certs,
            emit_mir: None,
            emit_mir_manifest: None,
            emit_mir_package: None,
            mir_out: None,
            repo: None,
            crate_name: None,
            serve: false,
            lean_bin,
            kani_harness: None,
            require_kani: false,
            json: false,
        }
    }

    #[test]
    fn batch_builder_deduplicates_imports_and_namespaces_certs() {
        let cert_a = PreparedCert {
            index: 0,
            cert_path: PathBuf::from("a.lean"),
            cert_blake3: "aaa".to_owned(),
            cert_sha256: "aaa".to_owned(),
            cert_bytes: 10,
            cert_src: "import Std.Tactic.BVDecide\n\ntheorem eq_a (x : UInt32) : x = x := rfl\n"
                .to_owned(),
            theorems: vec![DeclaredTheorem {
                full_name: "eq_a".to_owned(),
                line: 3,
                is_root_qualified: false,
            }],
        };
        let cert_b = PreparedCert {
            index: 1,
            cert_path: PathBuf::from("b.lean"),
            cert_blake3: "bbb".to_owned(),
            cert_sha256: "bbb".to_owned(),
            cert_bytes: 10,
            cert_src: "import Std.Tactic.BVDecide\n\ntheorem eq_a (x : UInt32) : x = x := rfl\n"
                .to_owned(),
            theorems: vec![DeclaredTheorem {
                full_name: "eq_a".to_owned(),
                line: 3,
                is_root_qualified: false,
            }],
        };
        let combined = build_batch_audited_source(&[cert_a, cert_b], "BATCH");
        assert_eq!(
            combined.matches("import Std.Tactic.BVDecide").count(),
            1,
            "Batch file must deduplicate `import Std.Tactic.BVDecide` to a single cold start"
        );
        assert!(combined.contains("namespace CompilerLabBatch_0"));
        assert!(combined.contains("namespace CompilerLabBatch_1"));
        assert!(combined.contains("#print axioms _root_.CompilerLabBatch_0.eq_a"));
        assert!(combined.contains("#print axioms _root_.CompilerLabBatch_1.eq_a"));
    }

    #[test]
    fn live_lean_positive_multi_namespace_equiv_certs_passes() -> Result<()> {
        let Ok(lean_bin) = resolve_lean_binary(None) else {
            return Ok(());
        };
        let work = tempfile::tempdir()?;
        let cert_path = work.path().join("EquivCerts.lean");
        fs::write(
            &cert_path,
            r#"-- Auto-generated Lean 4 equivalence proof bundle synthesized by `vein --find-algo-equiv`.
import Std.Tactic.BVDecide

set_option linter.unusedVariables false

namespace VeinEquiv_001_in_range_a_in_range_b
def __vein_left (x : UInt32) (lo : UInt32) (hi : UInt32) : Bool :=
  !(x < lo || x > hi)

def __vein_right (x : UInt32) (lo : UInt32) (hi : UInt32) : Bool :=
  x >= lo && x <= hi

theorem vein_equiv_in_range (x lo hi : UInt32) :
    __vein_left x lo hi = __vein_right x lo hi := by
  unfold __vein_left __vein_right
  bv_decide
end VeinEquiv_001_in_range_a_in_range_b

namespace VeinEquiv_002_id_and_comm
theorem vein_equiv_rfl (x : UInt64) : x = x := rfl

theorem vein_equiv_grind (x y : UInt32) : x + y = y + x := by
  grind
end VeinEquiv_002_id_and_comm
"#,
        )?;

        let out = work.path().join("out-pos");
        let passed = run(test_options(out.clone(), vec![cert_path], Some(lean_bin)))?;
        assert!(passed, "Valid multi-namespace EquivCerts.lean must pass");

        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(out.join("vein-equiv-report.json"))?)?;
        assert_eq!(report["passed"], true);
        assert_eq!(report["outcome"], "pass");
        assert_eq!(report["lean_passed"], true);
        assert_eq!(report["axiom_audit_passed"], true);
        assert_eq!(report["theorem_count"], 3);
        assert_eq!(report["unapproved_axioms"].as_array().unwrap().len(), 0);
        assert!(
            report["lean_version"]
                .as_str()
                .unwrap()
                .starts_with("Lean (version 4."),
            "Expected Lean 4 version, got {:?}",
            report["lean_version"]
        );
        assert_eq!(report["cert_blake3"].as_str().unwrap().len(), 64);
        assert_eq!(report["cert_sha256"].as_str().unwrap().len(), 64);
        let theorems = report["theorems"].as_array().unwrap();
        assert_eq!(theorems.len(), 3);
        assert_eq!(
            theorems[0]["name"],
            "VeinEquiv_001_in_range_a_in_range_b.vein_equiv_in_range"
        );
        assert_eq!(theorems[0]["passed"], true);
        assert_eq!(
            theorems[1]["name"],
            "VeinEquiv_002_id_and_comm.vein_equiv_rfl"
        );
        assert_eq!(theorems[1]["axioms"], serde_json::json!([]));
        assert_eq!(
            theorems[2]["name"],
            "VeinEquiv_002_id_and_comm.vein_equiv_grind"
        );
        assert_eq!(theorems[2]["passed"], true);
        for ax in report["observed_axioms"].as_array().unwrap() {
            assert!(
                ALLOWED_AXIOMS.contains(&ax.as_str().unwrap()),
                "Unexpected axiom {ax}"
            );
        }
        Ok(())
    }

    #[test]
    fn live_lean_negative_sorry_fails_closed() -> Result<()> {
        let work = tempfile::tempdir()?;
        let cert_path = work.path().join("SorryCert.lean");
        fs::write(
            &cert_path,
            r#"namespace BadSorry
theorem fake_equiv (x : UInt32) : x = x + 1 := by
  sorry
end BadSorry
"#,
        )?;

        let out = work.path().join("out-sorry");
        let passed = run(test_options(out.clone(), vec![cert_path], None))?;
        assert!(!passed, "Certificate with `sorry` must fail closed");

        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(out.join("vein-equiv-report.json"))?)?;
        assert_eq!(report["passed"], false);
        assert_eq!(report["outcome"], "fail");
        assert_eq!(report["axiom_audit_passed"], false);
        assert!(
            report["forbidden_token_findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["token"] == "sorry"),
            "Report must record forbidden `sorry` finding: {report}"
        );
        Ok(())
    }

    #[test]
    fn live_lean_negative_literal_custom_axiom_fails_closed() -> Result<()> {
        let work = tempfile::tempdir()?;
        let cert_path = work.path().join("AxiomCert.lean");
        fs::write(
            &cert_path,
            r#"namespace BadAxiom
axiom bad : False
theorem fake_equiv (x : UInt32) : x = x + 1 := False.elim bad
end BadAxiom
"#,
        )?;

        let out = work.path().join("out-axiom");
        let passed = run(test_options(out.clone(), vec![cert_path], None))?;
        assert!(
            !passed,
            "Certificate with custom `axiom bad` must fail closed"
        );

        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(out.join("vein-equiv-report.json"))?)?;
        assert_eq!(report["passed"], false);
        assert_eq!(report["outcome"], "fail");
        assert!(
            report["forbidden_token_findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["token"] == "axiom"),
            "Report must record forbidden `axiom` finding: {report}"
        );
        Ok(())
    }

    #[test]
    fn live_lean_negative_sneaky_meta_axiom_caught_by_print_axioms_audit() -> Result<()> {
        let Ok(lean_bin) = resolve_lean_binary(None) else {
            return Ok(());
        };
        let work = tempfile::tempdir()?;
        let cert_path = work.path().join("SneakyAxiomCert.lean");
        // Introduces a custom axiom via Lean metaprogramming WITHOUT using the literal
        // `axiom` or `sorry` token, proving the independent `#print axioms` audit catches it!
        fs::write(
            &cert_path,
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

theorem fake_equiv (x : UInt32) : x = x + 1 := False.elim Sneaky.bad_ax
end Sneaky
"#,
        )?;

        let out = work.path().join("out-sneaky");
        let passed = run(test_options(out.clone(), vec![cert_path], Some(lean_bin)))?;
        assert!(
            !passed,
            "Sneaky custom axiom must fail closed in `#print axioms` audit"
        );

        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(out.join("vein-equiv-report.json"))?)?;
        assert_eq!(report["passed"], false);
        assert_eq!(report["outcome"], "fail");
        assert_eq!(
            report["forbidden_token_findings"].as_array().unwrap().len(),
            0,
            "Static scan should not trigger here; dynamic `#print axioms` must catch it"
        );
        assert_eq!(report["lean_passed"], true);
        assert_eq!(report["axiom_audit_passed"], false);
        assert_eq!(
            report["unapproved_axioms"],
            serde_json::json!(["Sneaky.bad_ax"]),
            "Report must list `Sneaky.bad_ax` as unapproved: {report}"
        );
        Ok(())
    }

    #[test]
    fn live_lean_with_kani_harness_fallback_and_require_kani() -> Result<()> {
        let Ok(lean_bin) = resolve_lean_binary(None) else {
            return Ok(());
        };
        // Only run the fallback assertions when `kani` is absent on PATH.
        if find_executable_on_path("kani").is_some() {
            return Ok(());
        }
        let work = tempfile::tempdir()?;
        let cert_path = work.path().join("ValidCert.lean");
        fs::write(
            &cert_path,
            "theorem equiv_ok (x : Nat) : x + 0 = x := rfl\n",
        )?;
        let harness_path = work.path().join("harness.rs");
        fs::write(
            &harness_path,
            r#"#![cfg(kani)]
pub fn left(x: u32) -> u32 { x.wrapping_add(0) }
pub fn right(x: u32) -> u32 { x }

#[kani::proof]
#[kani::unwind(8)]
fn check_equiv() {
    let x: u32 = kani::any();
    assert_eq!(left(x), right(x));
}
"#,
        )?;

        // Without `--require-kani`: syntax-checked fallback succeeds and records status.
        let out_soft = work.path().join("out-kani-soft");
        let mut opts_soft = test_options(
            out_soft.clone(),
            vec![cert_path.clone()],
            Some(lean_bin.clone()),
        );
        opts_soft.kani_harness = Some(harness_path.clone());
        let passed_soft = run(opts_soft)?;
        assert!(passed_soft);
        let report_soft: serde_json::Value =
            serde_json::from_slice(&fs::read(out_soft.join("vein-equiv-report.json"))?)?;
        assert_eq!(report_soft["kani_status"], "unavailable-checked-syntax");
        assert_eq!(report_soft["passed"], true);

        // With `--require-kani`: fails closed when `kani` is absent.
        let out_req = work.path().join("out-kani-req");
        let mut opts_req = test_options(out_req.clone(), vec![cert_path], Some(lean_bin));
        opts_req.kani_harness = Some(harness_path);
        opts_req.require_kani = true;
        let passed_req = run(opts_req)?;
        assert!(!passed_req, "--require-kani must fail when kani is absent");
        let report_req: serde_json::Value =
            serde_json::from_slice(&fs::read(out_req.join("vein-equiv-report.json"))?)?;
        assert_eq!(report_req["kani_status"], "unavailable-checked-syntax");
        assert_eq!(report_req["passed"], false);
        assert_eq!(report_req["outcome"], "unavailable");
        Ok(())
    }

    #[test]
    fn normalized_single_audited_source_canonicalizes_import_header_for_warm_reuse() {
        let cert_src = r#"-- Leading comment before import
import Std.Tactic.BVDecide

theorem t (x : UInt32) : x = x := rfl
"#;
        let thms = vec![DeclaredTheorem {
            full_name: "t".to_owned(),
            line: 4,
            is_root_qualified: false,
        }];
        let (header_key, audited) = build_normalized_single_audited_source(cert_src, &thms, "M");
        assert_eq!(header_key, "import Std.Tactic.BVDecide");
        assert!(audited.starts_with("import Std.Tactic.BVDecide\n"));
        assert!(audited.contains("#eval _root_.IO.println \"M_0\""));
        assert!(audited.contains("#print axioms _root_.t"));
        assert!(audited.contains("#eval _root_.IO.println \"M_END\""));
    }
}
