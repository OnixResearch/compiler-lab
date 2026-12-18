//! Run an external proof repair tool and recheck each candidate.
//!
//! ExVerus owns counterexample generation and proof mutation. This module
//! supplies the independent acceptance check. A candidate needs a Verus
//! verdict and a Lean verdict.

pub mod corpus;

use super::{
    CommonOptions, Outcome, Session, hash_file, process_passed, repair_audit,
    repair_checker::{Checker, Sandbox},
    repair_contract::{ContractEvidence, Originals},
    repair_protocol::{
        self, Event, FrozenBindings, Subject, Trace, Verdict,
        admission::{CheckedVerdict, Evidence},
    },
    tools,
};
use crate::process::ProcessStatus;
use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

const ARTIFACT_CLAIM: &str = "verus-source-rustc-object-hol-lab-eval-v2";
const ARTIFACT_VERUS_VERSION: &str = "0.2026.10.18.7d82994";

#[derive(Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    #[command(subcommand)]
    pub action: Action,
}

#[derive(Subcommand, Debug, Clone)]
pub enum Action {
    /// Run ExVerus, then recheck every new candidate.
    Run(RunOptions),
    /// Recheck candidates from an existing ExVerus results directory.
    Recheck(RecheckOptions),
    /// Check a fixed corpus of saved repairs, references, and controls.
    Corpus(corpus::Options),
    /// Submit one caller-owned source candidate through the frozen gate.
    Submit(SubmitOptions),
}

#[derive(Args, Debug, Clone)]
pub struct RunOptions {
    /// ExVerus checkout.
    #[arg(long)]
    pub exverus_root: PathBuf,
    /// uv binary. The command searches PATH when this option is absent.
    #[arg(long)]
    pub uv: Option<PathBuf>,
    /// LLM model identifier.
    #[arg(long, default_value = "gpt-4o")]
    pub model: String,
    /// ExVerus benchmark source.
    #[arg(long, default_value = "CLEANED_VB")]
    pub source: String,
    /// ExVerus task type.
    #[arg(long, default_value = "ori")]
    pub task_type: String,
    /// ExVerus repair budget.
    #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..=100))]
    pub max_repair_attempts: u32,
    /// Counterexamples for each repair attempt.
    #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..=100))]
    pub num_cex: u32,
    /// Counterexample generation strategy.
    #[arg(long, default_value = "z3")]
    pub cex_generation_strategy: String,
    /// Counterexample generalization strategy.
    #[arg(long, default_value = "mut_val")]
    pub cex_generalization_strategy: String,
    /// Use the debug task subset.
    #[arg(long)]
    pub debug: bool,
    /// Process every task in the source.
    #[arg(long)]
    pub run_all: bool,
    /// Run the non-counterexample ablation.
    #[arg(long)]
    pub ablation: bool,
    /// Worker processes.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=64))]
    pub num_workers: u32,
    #[command(flatten)]
    pub acceptance: AcceptanceOptions,
    /// Maximum candidates to recheck.
    #[arg(long, default_value_t = 16, value_parser = clap::value_parser!(u32).range(1..=512))]
    pub limit: u32,
}

#[derive(Args, Debug, Clone)]
pub struct RecheckOptions {
    /// Existing ExVerus results directory.
    #[arg(long)]
    pub results_dir: PathBuf,
    #[command(flatten)]
    pub acceptance: AcceptanceOptions,
    /// Maximum candidates to recheck.
    #[arg(long, default_value_t = 16, value_parser = clap::value_parser!(u32).range(1..=512))]
    pub limit: u32,
}

#[derive(Args, Debug, Clone)]
pub struct SubmitOptions {
    #[command(flatten)]
    pub verifier: VerifierOptions,
    /// Caller-owned submission manifest.
    #[arg(long)]
    pub manifest: PathBuf,
    /// Caller-owned repair-semantics policy for an implementation repair.
    #[arg(long)]
    pub semantic_policy: Option<PathBuf>,
    /// Permit implementation repair for a manifest that declares it.
    #[arg(long)]
    pub allow_implementation_repair: bool,
}

#[derive(Args, Debug, Clone)]
pub struct AcceptanceOptions {
    #[command(flatten)]
    pub verifier: VerifierOptions,
    /// Caller-owned task manifest with original source and optional harness paths.
    #[arg(long)]
    pub originals: PathBuf,
    /// Let repair change executable code under the frozen contract and harness.
    #[arg(long)]
    pub allow_implementation_repair: bool,
    /// Caller-owned repair-semantics policy for implementation repair.
    #[arg(long)]
    pub semantic_policy: Option<PathBuf>,
    /// Checked semantic evidence for the current run.
    #[arg(skip)]
    pub(crate) semantic: Option<SemanticEvidence>,
}

#[derive(Args, Debug, Clone)]
pub struct VerifierOptions {
    /// Verus `rust_verify` binary.
    #[arg(long)]
    pub rust_verify: PathBuf,
    /// Verus Z3 binary. The command probes the Verus installation when this option is absent.
    #[arg(long)]
    pub verus_z3: Option<PathBuf>,
    /// Vermilion checkout with its Lean runner.
    #[arg(long)]
    pub vermilion_root: PathBuf,
    /// Proof library for the Lean runner.
    #[arg(long, default_value = "M1Pipeline")]
    pub lake_lib: String,
    /// Toolchain for the Verus runtime libraries.
    #[arg(long, default_value = "1.96.0")]
    pub rust_toolchain: String,
    /// Lynette binary for proof-only executable comparison.
    #[arg(long)]
    pub lynette: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    runner: String,
    invoking: bool,
    external_exit_code: Option<i32>,
    external_detail: Option<String>,
    /// The same cause at the top level, where a generic reader looks.
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    summary: Summary,
    candidates: Vec<Row>,
    checker_blake3: Option<String>,
    originals_manifest_blake3: Option<String>,
    refinement: Option<repair_protocol::admission::Refinement>,
    semantic: Option<SemanticEvidence>,
    artifact: Option<ArtifactEvidence>,
}

#[derive(Debug, Serialize, Default)]
struct Summary {
    status_files: usize,
    external_passed: usize,
    checked: usize,
    verus_passed: usize,
    lean_passed: usize,
    accepted: usize,
    rejected: usize,
    unknown: usize,
    unsupported: usize,
    contract_rejected: usize,
}

#[derive(Debug, Serialize)]
struct Row {
    task: String,
    external_status: String,
    verus: String,
    lean: String,
    accepted: bool,
    reason: String,
    candidate: Option<String>,
    detail: Option<String>,
    proof_status: String,
    claim: Option<ClaimEvidence>,
    semantic: Option<SemanticEvidence>,
    acceptance_trace: Option<repair_protocol::Evidence>,
}

#[derive(Debug, Deserialize)]
struct ExternalStatus {
    verification_status: String,
    last_repaired_code_path: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
struct ClaimEvidence {
    contract: ContractEvidence,
    checked_source_blake3: String,
    checker_blake3: String,
    runtime_policy: &'static str,
    lean_audit: Option<repair_audit::Audit>,
    admission: Evidence,
    admission_theorem: &'static str,
    admission_core_blake3: String,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct SemanticEvidence {
    policy: PathBuf,
    policy_blake3: Option<String>,
    retained_policy: Option<PathBuf>,
    report: Option<PathBuf>,
    report_blake3: Option<String>,
    task_blake3: Option<String>,
    original_blake3: Option<String>,
    candidate_blake3: Option<String>,
    domain_inputs: Option<u64>,
    defect_region_inputs: Option<u64>,
    outcome: Option<String>,
    valid: bool,
    passed: bool,
    detail: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct ArtifactEvidence {
    claim: &'static str,
    report: PathBuf,
    report_copy: PathBuf,
    report_blake3: String,
    bundle: PathBuf,
    bundle_copy: PathBuf,
    bundle_sha256: String,
    bundle_file_sha256: String,
    object: PathBuf,
    object_copy: PathBuf,
    object_sha256: String,
    source_sha256: String,
    function_bytes_sha256: String,
    hol_identity: String,
    verus_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    recheck: Option<ArtifactRecheck>,
}

#[derive(Debug, Clone, Serialize)]
struct ArtifactRecheck {
    run: PathBuf,
    proofs_root: PathBuf,
    report: PathBuf,
    report_copy: PathBuf,
    report_blake3: String,
    bundle_sha256: String,
    verus_reexecuted: bool,
    rustc_reexecuted: bool,
}

struct CheckContext {
    originals: Originals,
    checker: Checker,
    lynette: PathBuf,
    sysroot: PathBuf,
    semantic: Option<SemanticEvidence>,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write(
        "request.json",
        &serde_json::json!({
            "out": options.common.out,
            "action": format!("{:?}", options.action),
        }),
    )?;
    match options.action {
        Action::Run(run) => invoke(&mut session, run),
        Action::Recheck(recheck) => {
            if let Err(error) = recheck.acceptance.verifier.validate() {
                return unavailable(&session, &error, None, None);
            }
            let context = prepare_context(&mut session, &recheck.acceptance, None)?;
            let (rows, files) = collect_rows(
                &mut session,
                &recheck.results_dir,
                None,
                &recheck.acceptance,
                recheck.limit,
                &context,
            )?;
            finish(&session, false, None, None, rows, files, &context)
        }
        Action::Corpus(options) => corpus::run(&mut session, options),
        Action::Submit(options) => submit(&mut session, options),
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Submission {
    schema: u32,
    task: String,
    original: SubmissionOriginal,
    edit_mode: String,
    candidate: SubmissionCandidate,
    #[serde(default)]
    semantic: Option<SubmissionSemantic>,
    #[serde(default)]
    artifact: Option<SubmissionArtifact>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SubmissionArtifact {
    report: PathBuf,
    bundle: PathBuf,
    object: PathBuf,
    source_sha256: String,
    object_sha256: String,
    function_bytes_sha256: String,
    bundle_sha256: String,
    bundle_file_sha256: String,
    #[serde(default)]
    recheck: Option<SubmissionRecheck>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SubmissionRecheck {
    run: PathBuf,
    proofs_root: PathBuf,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SubmissionSemantic {
    policy_blake3: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SubmissionOriginal {
    source: PathBuf,
    #[serde(default)]
    harness: Option<PathBuf>,
    #[serde(default)]
    postcondition_style: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SubmissionCandidate {
    source: PathBuf,
    #[serde(default)]
    provenance: Option<serde_json::Value>,
}

fn run_semantic_gate(session: &mut Session, policy: Option<&Path>) -> SemanticEvidence {
    let mut evidence = SemanticEvidence {
        policy: policy.map(Path::to_owned).unwrap_or_default(),
        policy_blake3: None,
        retained_policy: None,
        report: None,
        report_blake3: None,
        task_blake3: None,
        original_blake3: None,
        candidate_blake3: None,
        domain_inputs: None,
        defect_region_inputs: None,
        outcome: None,
        valid: false,
        passed: false,
        detail: None,
    };
    let Some(policy) = policy else {
        evidence.detail =
            Some("Implementation repair requires a repair-semantics policy".to_owned());
        return evidence;
    };
    if !policy.is_file() {
        evidence.detail = Some(format!(
            "The repair-semantics policy is absent at {}",
            policy.display()
        ));
        return evidence;
    }
    let bytes = match fs::read(policy) {
        Ok(bytes) => bytes,
        Err(error) => {
            evidence.detail = Some(format!(
                "Read the repair-semantics policy at {}: {error:#}",
                policy.display()
            ));
            return evidence;
        }
    };
    evidence.policy_blake3 = Some(blake3::hash(&bytes).to_hex().to_string());
    let retained = session.root.join("semantic-policy.json");
    let copy = (|| -> Result<()> {
        use std::io::Write;
        let mut file = session.budget.create_stdout(&retained)?;
        file.write_all(&bytes)?;
        Ok(())
    })();
    if let Err(error) = copy {
        evidence.detail = Some(format!("Retain the repair-semantics policy: {error:#}"));
        return evidence;
    }
    evidence.retained_policy = Some(retained);
    let out = session.root.join("repair-semantics");
    let common = CommonOptions {
        out,
        toolchain: crate::PINNED_RUST.to_owned(),
        timeout_ms: 120_000,
        max_storage_mib: 2048,
        min_free_mib: 64,
        check_lifecycle: false,
    };
    let options = super::repair_semantics::Options {
        common,
        manifest: policy.to_owned(),
    };
    if let Err(error) = super::repair_semantics::run(options) {
        evidence.detail = Some(format!("{error:#}"));
        return evidence;
    }
    let report_path = session.root.join("repair-semantics/report.json");
    evidence.report = Some(report_path.clone());
    evidence.report_blake3 = hash_file(&report_path).ok();
    let report: serde_json::Value = match fs::read(&report_path) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(report) => report,
            Err(error) => {
                evidence.detail = Some(format!("Decode the repair-semantics report: {error:#}"));
                return evidence;
            }
        },
        Err(error) => {
            evidence.detail = Some(format!("Read the repair-semantics report: {error:#}"));
            return evidence;
        }
    };
    evidence.valid = true;
    evidence.outcome = report["outcome"].as_str().map(str::to_owned);
    evidence.task_blake3 = report["task_blake3"].as_str().map(str::to_owned);
    evidence.original_blake3 = report["original_blake3"].as_str().map(str::to_owned);
    evidence.candidate_blake3 = report["candidate_blake3"].as_str().map(str::to_owned);
    evidence.domain_inputs = report["domain_inputs"].as_u64();
    evidence.defect_region_inputs = report["defect_region_inputs"].as_u64();
    let mut failures = Vec::new();
    if evidence.outcome.as_deref() != Some("pass") {
        failures.push(format!(
            "The repair-semantics outcome is {}",
            evidence.outcome.as_deref().unwrap_or("missing")
        ));
        if let Some(detail) = report["detail"].as_str() {
            failures.push(detail.to_owned());
        }
    }
    for (name, actual) in [
        ("passed", report["passed"].as_bool()),
        ("useful_behavior", report["useful_behavior"].as_bool()),
        ("preservation", report["preservation"].as_bool()),
        ("correction", report["correction"].as_bool()),
        (
            "termination_checked",
            report["termination_checked"].as_bool(),
        ),
    ] {
        if actual != Some(true) {
            failures.push(format!("The repair-semantics {name} status is not true"));
        }
    }
    for (name, expected) in [
        ("termination", "bounded"),
        ("safety", "no-panic-in-enumerated-domain"),
    ] {
        if report[name].as_str() != Some(expected) {
            failures.push(format!(
                "The repair-semantics {name} status is not {expected}"
            ));
        }
    }
    if evidence.domain_inputs.unwrap_or(0) == 0 {
        failures.push("The repair-semantics domain is empty".to_owned());
    }
    if evidence.defect_region_inputs.unwrap_or(0) == 0 {
        failures.push("The repair-semantics defect region is empty".to_owned());
    }
    let matches = report["artifact"]["matches"].as_u64();
    let total = report["artifact"]["total"].as_u64();
    if total.unwrap_or(0) == 0 || matches != total {
        failures.push(format!(
            "The repair-semantics artifact matched {} of {} inputs",
            matches
                .map(|value| value.to_string())
                .unwrap_or_else(|| "missing".to_owned()),
            total
                .map(|value| value.to_string())
                .unwrap_or_else(|| "missing".to_owned()),
        ));
    }
    let cases = report["cases"].as_array();
    if cases.is_none_or(|cases| {
        cases.is_empty()
            || cases
                .iter()
                .any(|case| case["passed"].as_bool() != Some(true))
    }) {
        failures.push("A repair-semantics case did not pass".to_owned());
    }
    if report["manifest"]["blake3"].as_str() != evidence.policy_blake3.as_deref() {
        failures.push("The repair-semantics policy digest changed".to_owned());
    }
    for name in ["original_blake3", "candidate_blake3"] {
        if !is_digest(report[name].as_str()) {
            failures.push(format!(
                "The repair-semantics {name} is not a BLAKE3 digest"
            ));
        }
    }
    evidence.passed = failures.is_empty();
    evidence.detail = (!failures.is_empty()).then(|| failures.join(". "));
    evidence
}

fn is_digest(value: Option<&str>) -> bool {
    value.is_some_and(|text| {
        text.len() == 64
            && text
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

impl SemanticEvidence {
    /// Bind the fresh report to the caller-declared policy identity.
    fn bind_policy(&mut self, expected: &str) {
        if self.policy_blake3.as_deref() == Some(expected) {
            return;
        }
        self.passed = false;
        let detail = "The repair-semantics policy digest does not match the submission";
        self.detail = Some(match self.detail.take() {
            Some(existing) => format!("{existing}. {detail}"),
            None => detail.to_owned(),
        });
    }
}

fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut text = String::with_capacity(64);
    use std::fmt::Write;
    for byte in digest {
        write!(&mut text, "{byte:02x}").expect("a string write");
    }
    text
}

fn sha256_file(path: &Path) -> Result<String> {
    Ok(sha256_bytes(
        &fs::read(path).with_context(|| format!("Read {}", path.display()))?,
    ))
}

fn artifact_function_bytes(bundle: &serde_json::Value) -> Result<Vec<u8>> {
    let values = bundle["artifact"]["bytes"]
        .as_array()
        .context("The artifact bundle has no byte array")?;
    values
        .iter()
        .map(|value| {
            value
                .as_u64()
                .and_then(|number| u8::try_from(number).ok())
                .context("The artifact bundle holds a non-byte value")
        })
        .collect()
}

fn run_recheck(
    session: &mut Session,
    base: &Path,
    recheck: &SubmissionRecheck,
) -> Result<ArtifactRecheck> {
    let run = base.join(&recheck.run);
    let proofs_root = base.join(&recheck.proofs_root);
    ensure!(
        run.is_dir(),
        "The artifact recheck run is absent at {}",
        run.display()
    );
    ensure!(
        proofs_root.is_dir(),
        "The artifact recheck proofs root is absent at {}",
        proofs_root.display()
    );
    let bundle_path = run.join("bundle.json");
    ensure!(
        bundle_path.is_file(),
        "The artifact recheck bundle is absent at {}",
        bundle_path.display()
    );
    let bundle_sha256 = sha256_file(&bundle_path)?;
    let out = session.root.join("artifact/recheck");
    ensure!(
        !out.exists(),
        "The artifact recheck output already exists at {}",
        out.display()
    );
    let mut command = Command::new(std::env::current_exe()?);
    command
        .args(["validate", "verus-artifact", "--proofs-root"])
        .arg(&proofs_root)
        .arg("--recheck")
        .arg(&run)
        .arg("--out")
        .arg(&out)
        .args([
            "--timeout-ms",
            "600000",
            "--max-storage-mib",
            "2048",
            "--min-free-mib",
            "128",
        ]);
    let archive = session.command_archive("artifact-recheck", &command)?;
    let output = crate::process::run_command_with_budget(
        &mut command,
        std::time::Duration::from_secs(3600),
        &session.budget,
    )?;
    let _ = archive;
    ensure!(
        output.status == ProcessStatus::Success,
        "The artifact recheck failed: {}",
        diagnostic_line(&output.stderr)
    );
    let report_path = out.join("report.json");
    ensure!(
        report_path.is_file(),
        "The artifact recheck report is absent at {}",
        report_path.display()
    );
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(&report_path).with_context(|| {
            format!(
                "Read the artifact recheck report at {}",
                report_path.display()
            )
        })?)
        .context("Decode the artifact recheck report")?;
    ensure!(
        report["outcome"].as_str() == Some("pass"),
        "The artifact recheck outcome is not pass"
    );
    ensure!(
        report["claim"].as_str() == Some(ARTIFACT_CLAIM),
        "The artifact recheck claim differs"
    );
    let evidence = report["evidence"]
        .as_object()
        .context("The artifact recheck has no evidence object")?;
    ensure!(
        evidence["original_bundle_sha256"].as_str() == Some(bundle_sha256.as_str()),
        "The artifact recheck bundle differs"
    );
    let verus_reexecuted = evidence["verus_reexecuted"].as_bool().unwrap_or(false);
    let rustc_reexecuted = evidence["rustc_reexecuted"].as_bool().unwrap_or(false);
    ensure!(
        !verus_reexecuted && !rustc_reexecuted,
        "The artifact recheck reused Verus or rustc"
    );
    session.write("artifact/recheck-report.json", &report)?;
    let report_copy = session.root.join("artifact/recheck-report.json");
    let report_blake3 = hash_file(&report_copy)?;
    Ok(ArtifactRecheck {
        run,
        proofs_root,
        report: report_path,
        report_copy,
        report_blake3,
        bundle_sha256,
        verus_reexecuted,
        rustc_reexecuted,
    })
}

fn verify_artifact(
    session: &mut Session,
    base: &Path,
    artifact: &SubmissionArtifact,
    candidate: &Path,
) -> Result<ArtifactEvidence> {
    for (name, digest) in [
        ("source", &artifact.source_sha256),
        ("object", &artifact.object_sha256),
        ("function bytes", &artifact.function_bytes_sha256),
        ("bundle", &artifact.bundle_sha256),
        ("bundle file", &artifact.bundle_file_sha256),
    ] {
        ensure!(
            is_digest(Some(digest)),
            "The artifact {name} digest is not a SHA-256 digest"
        );
    }
    let report_path = base.join(&artifact.report);
    let bundle_path = base.join(&artifact.bundle);
    let object_path = base.join(&artifact.object);
    ensure!(
        report_path.is_file(),
        "The artifact proof report is absent at {}",
        report_path.display()
    );
    ensure!(
        bundle_path.is_file(),
        "The artifact bundle is absent at {}",
        bundle_path.display()
    );
    ensure!(
        object_path.is_file(),
        "The artifact object is absent at {}",
        object_path.display()
    );
    let report: serde_json::Value = serde_json::from_slice(
        &fs::read(&report_path).with_context(|| format!("Read {}", report_path.display()))?,
    )
    .with_context(|| format!("Decode {}", report_path.display()))?;
    ensure!(
        report["outcome"].as_str() == Some("pass"),
        "The artifact proof outcome is not pass"
    );
    ensure!(
        report["claim"].as_str() == Some(ARTIFACT_CLAIM),
        "The artifact proof claim differs"
    );
    let evidence = report["evidence"]
        .as_object()
        .context("The artifact proof has no evidence object")?;
    let evidence = serde_json::Value::Object(evidence.clone());
    ensure!(
        sha256_file(candidate)? == artifact.source_sha256,
        "The artifact proof source differs from the candidate"
    );
    ensure!(
        evidence["source_sha256"].as_str() == Some(artifact.source_sha256.as_str()),
        "The artifact proof source digest differs"
    );
    ensure!(
        sha256_file(&object_path)? == artifact.object_sha256,
        "The artifact object digest differs"
    );
    ensure!(
        evidence["object_sha256"].as_str() == Some(artifact.object_sha256.as_str()),
        "The artifact proof object digest differs"
    );
    let bundle_file_sha256 = sha256_file(&bundle_path)?;
    ensure!(
        bundle_file_sha256 == artifact.bundle_file_sha256,
        "The artifact bundle file digest differs"
    );
    ensure!(
        evidence["bundle_sha256"].as_str() == Some(artifact.bundle_sha256.as_str()),
        "The artifact proof bundle identity differs"
    );
    let bundle_bytes =
        fs::read(&bundle_path).with_context(|| format!("Read {}", bundle_path.display()))?;
    let bundle: serde_json::Value = serde_json::from_slice(&bundle_bytes)
        .with_context(|| format!("Decode {}", bundle_path.display()))?;
    ensure!(
        bundle["claim"]
            .as_str()
            .is_some_and(|text| !text.is_empty()),
        "The artifact bundle has no claim"
    );
    ensure!(
        bundle["checker_identity"].is_object(),
        "The artifact bundle has no checker identity"
    );
    let function_bytes = artifact_function_bytes(&bundle)?;
    ensure!(
        sha256_bytes(&function_bytes) == artifact.function_bytes_sha256,
        "The artifact function byte digest differs"
    );
    ensure!(
        evidence["function_bytes_sha256"].as_str() == Some(artifact.function_bytes_sha256.as_str()),
        "The artifact proof function byte digest differs"
    );
    let hol_identity = evidence["hol_identity"]
        .as_str()
        .context("The artifact proof has no HOL identity")?
        .to_owned();
    let verus_version = evidence["tools"]["verus"]["version"]
        .as_str()
        .context("The artifact proof has no Verus version")?
        .to_owned();
    ensure!(
        verus_version == ARTIFACT_VERUS_VERSION,
        "The artifact proof Verus version differs"
    );
    session.write("artifact/report.json", &report)?;
    session.write("artifact/bundle.json", &bundle)?;
    let report_copy = session.root.join("artifact/report.json");
    let bundle_copy = session.root.join("artifact/bundle.json");
    let object_copy = session.root.join("artifact/object.bin");
    let mut file = session.budget.create_stdout(&object_copy)?;
    {
        use std::io::Write;
        file.write_all(
            &fs::read(&object_path).with_context(|| format!("Read {}", object_path.display()))?,
        )?;
    }
    let recheck = match &artifact.recheck {
        Some(recheck) => Some(run_recheck(session, base, recheck)?),
        None => None,
    };
    Ok(ArtifactEvidence {
        claim: ARTIFACT_CLAIM,
        report: report_path,
        report_copy: report_copy.clone(),
        report_blake3: hash_file(&report_copy)?,
        bundle: bundle_path,
        bundle_copy,
        bundle_sha256: artifact.bundle_sha256.clone(),
        bundle_file_sha256,
        object: object_path,
        object_copy,
        object_sha256: artifact.object_sha256.clone(),
        source_sha256: artifact.source_sha256.clone(),
        function_bytes_sha256: artifact.function_bytes_sha256.clone(),
        hol_identity,
        verus_version,
        recheck,
    })
}

fn submit(session: &mut Session, options: SubmitOptions) -> Result<bool> {
    let bytes = match fs::read(&options.manifest) {
        Ok(bytes) => bytes,
        Err(error) => {
            return session.finish(
                &serde_json::json!({
                    "schema": 1,
                    "runner": "repair-submit",
                    "outcome": Outcome::Unavailable,
                    "detail": format!(
                        "The submission manifest is absent at {}: {error}",
                        options.manifest.display()
                    ),
                }),
                false,
            );
        }
    };
    let submission: Submission = match serde_json::from_slice(&bytes) {
        Ok(submission) => submission,
        Err(error) => {
            return session.finish(
                &serde_json::json!({
                    "schema": 1,
                    "runner": "repair-submit",
                    "outcome": Outcome::HarnessError,
                    "detail": format!("The submission manifest is invalid: {error}"),
                }),
                false,
            );
        }
    };
    session.write("submission.json", &submission)?;
    let implementation = match submission.edit_mode.as_str() {
        "proof-only" => false,
        "implementation" => true,
        other => {
            return session.finish(
                &serde_json::json!({
                    "schema": 1,
                    "runner": "repair-submit",
                    "outcome": Outcome::HarnessError,
                    "detail": format!("The edit mode {other} is unsupported"),
                }),
                false,
            );
        }
    };
    if submission.schema != 1 {
        return session.finish(
            &serde_json::json!({
                "schema": 1,
                "runner": "repair-submit",
                "outcome": Outcome::HarnessError,
                "detail": "The submission schema is not 1",
            }),
            false,
        );
    }
    if implementation != options.allow_implementation_repair {
        return session.finish(
            &serde_json::json!({
                "schema": 1,
                "runner": "repair-submit",
                "outcome": Outcome::HarnessError,
                "detail": "The edit mode and the command flag disagree",
            }),
            false,
        );
    }
    let semantic_binding = if implementation {
        let Some(semantic) = submission.semantic.as_ref() else {
            return session.finish(
                &serde_json::json!({
                    "schema": 1,
                    "runner": "repair-submit",
                    "outcome": Outcome::HarnessError,
                    "detail": "Implementation repair requires a semantic policy digest.",
                }),
                false,
            );
        };
        if !is_digest(Some(&semantic.policy_blake3)) {
            return session.finish(
                &serde_json::json!({
                    "schema": 1,
                    "runner": "repair-submit",
                    "outcome": Outcome::HarnessError,
                    "detail": "The semantic policy digest is not a BLAKE3 digest.",
                }),
                false,
            );
        }
        Some(semantic.policy_blake3.clone())
    } else {
        if submission.semantic.is_some() {
            return session.finish(
                &serde_json::json!({
                    "schema": 1,
                    "runner": "repair-submit",
                    "outcome": Outcome::HarnessError,
                    "detail": "The semantic policy digest applies only to implementation repair.",
                }),
                false,
            );
        }
        None
    };
    let refinement = repair_protocol::admission::check();
    session.write("admission-refinement.json", &refinement)?;
    if !refinement.passed {
        let detail = refinement
            .detail
            .clone()
            .unwrap_or_else(|| "The production admission refinement check failed".to_owned());
        return session.finish(
            &serde_json::json!({
                "schema": 1,
                "runner": "repair-submit",
                "outcome": Outcome::HarnessError,
                "detail": super::sentence(detail),
                "refinement": refinement,
            }),
            false,
        );
    }
    let base = options.manifest.parent().unwrap_or_else(|| Path::new("."));
    let semantic = if implementation {
        let Some(policy) = options.semantic_policy.as_ref() else {
            return session.finish(
                &serde_json::json!({
                    "schema": 1,
                    "runner": "repair-submit",
                    "outcome": Outcome::HarnessError,
                    "detail": "Implementation repair requires a repair-semantics policy.",
                }),
                false,
            );
        };
        let policy = base.join(policy);
        let mut evidence = run_semantic_gate(session, Some(&policy));
        if let Some(expected) = &semantic_binding {
            evidence.bind_policy(expected);
        }
        if !evidence.passed {
            let outcome = if evidence.valid && evidence.outcome.as_deref() == Some("fail") {
                Outcome::Fail
            } else {
                Outcome::HarnessError
            };
            let bindings = FrozenBindings {
                original_source_blake3: evidence
                    .original_blake3
                    .clone()
                    .unwrap_or_else(|| super::repair_contract::digest(b"semantic original")),
                contract_blake3: evidence
                    .policy_blake3
                    .clone()
                    .unwrap_or_else(|| super::repair_contract::digest(b"semantic policy")),
                harness_blake3: None,
            };
            let mut trace = Trace::new(&submission.task);
            trace.frozen = Some(bindings.clone());
            trace.events.push(Event::FrozenClaims {
                matched: true,
                bindings,
            });
            trace.events.push(Event::Executable { matched: false });
            trace.events.push(Event::Rejected {});
            let relative = format!(
                "lean-cases/0000-{}/acceptance-trace.json",
                sanitize(&submission.task)
            );
            let trace_evidence = repair_protocol::record(session, &relative, &trace, false)?;
            let detail = evidence
                .detail
                .clone()
                .unwrap_or_else(|| "The repair-semantics gate rejected the submission".to_owned());
            return session.finish(
                &serde_json::json!({
                    "schema": 1,
                    "runner": "repair-submit",
                    "outcome": outcome,
                    "detail": super::sentence(detail),
                    "semantic": evidence,
                    "acceptance_trace": trace_evidence,
                }),
                false,
            );
        }
        Some(evidence)
    } else {
        if options.semantic_policy.is_some() {
            return session.finish(
                &serde_json::json!({
                    "schema": 1,
                    "runner": "repair-submit",
                    "outcome": Outcome::HarnessError,
                    "detail": "The semantic policy applies only to implementation repair.",
                }),
                false,
            );
        }
        None
    };
    let original = base.join(&submission.original.source);
    let candidate = base.join(&submission.candidate.source);
    let harness = submission
        .original
        .harness
        .as_ref()
        .map(|path| base.join(path));
    let style = submission
        .original
        .postcondition_style
        .clone()
        .unwrap_or_else(|| "native".to_owned());
    let originals_manifest = session.root.join("originals-input.json");
    let mut task = serde_json::Map::new();
    task.insert("source".to_owned(), original.display().to_string().into());
    if let Some(harness) = &harness {
        task.insert("harness".to_owned(), harness.display().to_string().into());
    }
    task.insert("postcondition_style".to_owned(), style.clone().into());
    let manifest = serde_json::json!({
        "schema": 1,
        "tasks": { submission.task.clone(): task },
    });
    fs::write(&originals_manifest, serde_json::to_vec_pretty(&manifest)?)?;
    let artifact = match &submission.artifact {
        Some(claim) => match verify_artifact(session, base, claim, &candidate) {
            Ok(evidence) => Some(evidence),
            Err(error) => {
                return session.finish(
                    &serde_json::json!({
                        "schema": 1,
                        "runner": "repair-submit",
                        "outcome": Outcome::HarnessError,
                        "detail": super::sentence(format!("{error:#}")),
                        "artifact": null,
                    }),
                    false,
                );
            }
        },
        None => None,
    };
    let acceptance = AcceptanceOptions {
        verifier: options.verifier.clone(),
        originals: originals_manifest,
        allow_implementation_repair: implementation,
        semantic_policy: None,
        semantic: semantic.clone(),
    };
    if let Err(error) = acceptance.verifier.validate() {
        return unavailable(
            session,
            &format!("{error:#}"),
            semantic.as_ref(),
            artifact.as_ref(),
        );
    }
    let context = match prepare_context(session, &acceptance, None) {
        Ok(context) => context,
        Err(error) => {
            return unavailable(
                session,
                &format!("{error:#}"),
                semantic.as_ref(),
                artifact.as_ref(),
            );
        }
    };
    let row = Row::new(submission.task.clone(), "submitted".to_owned());
    let mut row = match check_candidate(session, &acceptance, &context, row, &candidate, 0) {
        Ok(row) => row,
        Err(error) => {
            let mut row = Row::new(submission.task.clone(), "submitted".to_owned());
            row.proof_status = "checker-error".to_owned();
            row.reason = format!("{error:#}");
            row
        }
    };
    row.semantic = semantic.clone();
    context.checker.verify_identity()?;
    let passed = row.accepted;
    session.finish(
        &serde_json::json!({
            "schema": 1,
            "runner": "repair-submit",
            "scope": "Source-level contract evidence for one submitted candidate. An artifact claim still needs the separate artifact proof path.",
            "outcome": if passed { Outcome::Pass } else { Outcome::Fail },
            "task": submission.task,
            "edit_mode": submission.edit_mode,
            "original": original.display().to_string(),
            "candidate": candidate.display().to_string(),
            "generator": submission.candidate.provenance,
            "check": {
                "verus": row.verus,
                "lean": row.lean,
                "accepted": row.accepted,
                "proof_status": row.proof_status,
                "reason": row.reason,
                "detail": row.detail,
                "candidate_copy": row.candidate,
            },
            "acceptance_trace": row.acceptance_trace,
            "refinement": refinement,
            "semantic": semantic,
            "artifact": artifact,
        }),
        passed,
    )
}

fn invoke(session: &mut Session, options: RunOptions) -> Result<bool> {
    let mut missing = Vec::new();
    if !options.exverus_root.join("vinv/cli.py").is_file() {
        missing.push(format!(
            "The ExVerus checkout has no vinv/cli.py at {}",
            options.exverus_root.display()
        ));
    }
    if !options
        .exverus_root
        .join("verus-proof-synthesis/code")
        .is_dir()
    {
        missing.push("The ExVerus AutoVerus submodule is absent".to_owned());
    }
    let uv = match tools::locate(options.uv.as_deref(), "uv") {
        Ok(uv) => uv,
        Err(error) => {
            missing.push(format!("{error:#}"));
            PathBuf::new()
        }
    };
    if let Err(error) = options.acceptance.verifier.validate() {
        missing.push(error);
    }
    if !missing.is_empty() {
        return unavailable(session, &missing.join(". "), None, None);
    }
    let context = prepare_context(session, &options.acceptance, Some(&options.exverus_root))?;
    if context.semantic.as_ref().is_some_and(|value| !value.passed) {
        return finish(session, true, None, None, Vec::new(), 0, &context);
    }
    let started = SystemTime::now();
    let mut command = Command::new(uv);
    command
        .current_dir(&options.exverus_root)
        .args(["run", "--no-sync", "vinv", "pipeline", "repair"])
        .args(["--model", &options.model])
        .args(["--source", &options.source])
        .args(["--task-type", &options.task_type])
        .args([
            "--max-repair-attempts",
            &options.max_repair_attempts.to_string(),
        ])
        .args(["--num-cex", &options.num_cex.to_string()])
        .args([
            "--cex-generation-strategy",
            &options.cex_generation_strategy,
        ])
        .args([
            "--cex-generalization-strategy",
            &options.cex_generalization_strategy,
        ])
        .args(["--num-workers", &options.num_workers.to_string()]);
    for (enabled, flag) in [
        (options.debug, "--debug"),
        (options.run_all, "--run-all"),
        (options.ablation, "--ablation"),
    ] {
        if enabled {
            command.arg(flag);
        }
    }
    let mut command = context.checker.generator(&command, &options.exverus_root)?;
    let output = session.run("exverus-repair", &mut command)?;
    context.checker.verify_identity()?;
    let results = options
        .exverus_root
        .join("results")
        .join(if options.debug {
            "pipeline_debug"
        } else {
            "pipeline"
        })
        .join(
            options
                .model
                .split('/')
                .next_back()
                .unwrap_or(&options.model),
        )
        .join(&options.source);
    let (rows, files) = collect_rows(
        session,
        &results,
        Some(started),
        &options.acceptance,
        options.limit,
        &context,
    )?;
    finish(
        session,
        true,
        output.exit_code,
        (!process_passed(&output) || rows.is_empty()).then(|| external_detail(&output)),
        rows,
        files,
        &context,
    )
}

impl VerifierOptions {
    fn validate(&self) -> std::result::Result<(), String> {
        if !self.rust_verify.is_file() {
            return Err(format!(
                "The Verus rust_verify binary is not a file at {}",
                self.rust_verify.display()
            ));
        }
        if !self
            .vermilion_root
            .join(".verus-checkout/source/target-verus/release/rust_verify")
            .is_file()
        {
            return Err(format!(
                "The Vermilion checkout at {} has no pinned Verus binary",
                self.vermilion_root.display()
            ));
        }
        if !self.vermilion_root.join("scripts/run_example.sh").is_file() {
            return Err(format!(
                "The Vermilion checkout at {} has no Lean runner",
                self.vermilion_root.display()
            ));
        }
        if let Err(error) = tools::locate(None, "lake") {
            return Err(format!("The Lean runner needs lake. {error:#}"));
        }
        if let Err(error) = tools::locate(None, "rustup") {
            return Err(format!("The Verus runtime needs rustup. {error:#}"));
        }
        if let Err(error) = Sandbox::locate() {
            return Err(format!("{error:#}"));
        }
        Ok(())
    }
}

fn unavailable(
    session: &Session,
    detail: &str,
    semantic: Option<&SemanticEvidence>,
    artifact: Option<&ArtifactEvidence>,
) -> Result<bool> {
    let detail = super::sentence(detail.to_owned());
    session.finish(
        &Report {
            schema: 1,
            outcome: Outcome::Unavailable,
            runner: "exverus-repair".to_owned(),
            invoking: true,
            external_exit_code: None,
            external_detail: Some(detail.clone()),
            detail: Some(detail),
            summary: Summary::default(),
            candidates: Vec::new(),
            checker_blake3: None,
            originals_manifest_blake3: None,
            refinement: None,
            semantic: semantic.cloned(),
            artifact: artifact.cloned(),
        },
        false,
    )
}

fn rust_sysroot(session: &mut Session, toolchain: &str) -> Result<PathBuf> {
    let rustup = tools::locate(None, "rustup")?;
    let mut command = Command::new(rustup);
    command.args(["run", toolchain, "rustc", "--print", "sysroot"]);
    let output = session.run("rust-sysroot", &mut command)?;
    ensure!(
        process_passed(&output),
        "rustup did not report a sysroot: {}",
        diagnostic_line(&output.stderr)
    );
    Ok(PathBuf::from(output.stdout.trim()))
}
fn prepare_context(
    session: &mut Session,
    acceptance: &AcceptanceOptions,
    exverus: Option<&Path>,
) -> Result<CheckContext> {
    let semantic = if acceptance.allow_implementation_repair {
        match acceptance.semantic.clone() {
            Some(evidence) => Some(evidence),
            None => Some(run_semantic_gate(
                session,
                acceptance.semantic_policy.as_deref(),
            )),
        }
    } else {
        None
    };
    let originals = Originals::load(&acceptance.originals, &session.root.join("originals"))?;
    session.write("originals.json", &originals)?;
    let lynette = match (&acceptance.verifier.lynette, exverus) {
        (Some(path), _) => tools::locate(Some(path), "lynette")?,
        (None, Some(root)) => tools::locate(
            Some(&root.join("verus-proof-synthesis/utils/lynette/source/target/debug/lynette")),
            "lynette",
        )?,
        (None, None) => tools::locate(None, "lynette")?,
    };
    let sysroot = rust_sysroot(session, &acceptance.verifier.rust_toolchain)?;
    let verifier_root = acceptance
        .verifier
        .rust_verify
        .parent()
        .context("The Verus binary needs a parent")?;
    let checker = Checker::prepare(
        session,
        &acceptance.verifier.vermilion_root,
        &sysroot,
        verifier_root,
        &lynette,
    )?;
    Ok(CheckContext {
        originals,
        checker,
        lynette,
        sysroot,
        semantic,
    })
}

fn collect_rows(
    session: &mut Session,
    results: &Path,
    since: Option<SystemTime>,
    acceptance: &AcceptanceOptions,
    limit: u32,
    context: &CheckContext,
) -> Result<(Vec<Row>, usize)> {
    if context.semantic.as_ref().is_some_and(|value| !value.passed) {
        return Ok((Vec::new(), 0));
    }
    let files = status_files(results, since)?;
    let file_count = files.len();
    let mut rows = Vec::new();
    for path in files {
        for (task, status) in decode_statuses(&path)? {
            if rows.len() >= limit as usize {
                break;
            }
            let mut row = Row::new(task, status.verification_status);
            if row.external_status != "verification_pass" {
                row.reason = format!("ExVerus status is {}", row.external_status);
                rows.push(row);
                continue;
            }
            let Some(candidate) = status.last_repaired_code_path else {
                row.reason = "ExVerus reported success without a candidate file".to_owned();
                rows.push(row);
                continue;
            };
            let candidate = if candidate.is_relative() {
                results.join(candidate)
            } else {
                candidate
            };
            let row = check_candidate(session, acceptance, context, row, &candidate, rows.len())?;
            rows.push(row);
        }
        if rows.len() >= limit as usize {
            break;
        }
    }
    context.checker.verify_identity()?;
    Ok((rows, file_count))
}

impl Row {
    fn new(task: String, external_status: String) -> Self {
        Self {
            task,
            external_status,
            verus: "not-run".to_owned(),
            lean: "not-run".to_owned(),
            accepted: false,
            reason: String::new(),
            candidate: None,
            detail: None,
            proof_status: "unverified".to_owned(),
            claim: None,
            semantic: None,
            acceptance_trace: None,
        }
    }
}

fn check_candidate(
    session: &mut Session,
    acceptance: &AcceptanceOptions,
    context: &CheckContext,
    row: Row,
    candidate: &Path,
    index: usize,
) -> Result<Row> {
    let mut trace = Trace::new(&row.task);
    let relative = format!(
        "lean-cases/{index:04}-{}/acceptance-trace.json",
        sanitize(&row.task)
    );
    let result = check_candidate_inner(
        session, acceptance, context, row, candidate, index, &mut trace,
    );
    match result {
        Ok(mut row) => {
            trace.events.push(if row.accepted {
                Event::Accepted {}
            } else {
                Event::Rejected {}
            });
            row.acceptance_trace = Some(repair_protocol::record(
                session,
                &relative,
                &trace,
                row.accepted,
            )?);
            row.semantic = context.semantic.clone();
            Ok(row)
        }
        Err(error) => {
            let verdict = match Outcome::from_error(&error) {
                Outcome::Timeout => Verdict::Timeout,
                Outcome::StorageLimit => Verdict::StorageLimit,
                _ => Verdict::CheckerError,
            };
            trace.events.push(Event::Abort { verdict });
            trace.events.push(Event::Rejected {});
            repair_protocol::record(session, &relative, &trace, false)?;
            Err(error)
        }
    }
}

fn check_candidate_inner(
    session: &mut Session,
    acceptance: &AcceptanceOptions,
    context: &CheckContext,
    mut row: Row,
    candidate: &Path,
    index: usize,
    trace: &mut Trace,
) -> Result<Row> {
    let task = &row.task;
    let Some(original) = context.originals.tasks.get(task) else {
        row.reason = "The task has no caller-owned original obligation".to_owned();
        row.proof_status = "contract-rejected".to_owned();
        return Ok(row);
    };
    let bindings = FrozenBindings {
        original_source_blake3: original.source_blake3.clone(),
        contract_blake3: original.contract_blake3.clone(),
        harness_blake3: original.harness_blake3.clone(),
    };
    trace.frozen = Some(bindings.clone());
    let bytes = match fs::read(candidate) {
        Ok(bytes) => bytes,
        Err(error) => {
            row.reason = format!("Read the external candidate: {error}");
            row.proof_status = "checker-error".to_owned();
            return Ok(row);
        }
    };
    let case = session
        .root
        .join("lean-cases")
        .join(format!("{index:04}-{}", sanitize(task)));
    fs::create_dir_all(&case)?;
    let copy = case.join("candidate-input.rs");
    fs::write(&copy, &bytes)?;
    row.candidate = Some(copy.display().to_string());
    let contract = match original.compare(&bytes, acceptance.allow_implementation_repair) {
        Ok(evidence) => evidence,
        Err(error) => {
            trace.events.push(Event::FrozenClaims {
                matched: false,
                bindings,
            });
            row.reason = format!("{error:#}");
            row.proof_status = "contract-rejected".to_owned();
            return Ok(row);
        }
    };
    trace.events.push(Event::FrozenClaims {
        matched: true,
        bindings: bindings.clone(),
    });
    if acceptance.allow_implementation_repair {
        if original.harness.is_none() {
            trace.events.push(Event::Executable { matched: false });
            row.reason = "Implementation repair requires a caller-owned frozen harness".to_owned();
            row.proof_status = "contract-rejected".to_owned();
            return Ok(row);
        }
    } else {
        let mut compare = context.checker.command(&context.lynette);
        compare.arg("compare").arg(&original.source).arg(&copy);
        let output = context.checker.run(
            session,
            &format!("repair-executable-{}", sanitize(task)),
            &compare,
            &case,
        )?;
        if !process_passed(&output) {
            trace.events.push(Event::Executable { matched: false });
            row.reason = "Proof-only repair did not preserve the original executable".to_owned();
            row.detail = Some(diagnostic_line(&output.stderr));
            row.proof_status = "contract-rejected".to_owned();
            return Ok(row);
        }
    }
    trace.events.push(Event::Executable { matched: true });
    let checked = original.checked_source(&bytes)?;
    let checked_path = case.join("candidate.rs");
    fs::write(&checked_path, &checked)?;
    let subject = Subject {
        candidate_blake3: contract.candidate_source_blake3.clone(),
        checked_source_blake3: super::repair_contract::digest(&checked),
        checker_blake3: context.checker.evidence.closure_blake3.clone(),
    };
    trace.subject = Some(subject.clone());
    trace.events.push(Event::SourceBound {
        subject: subject.clone(),
    });
    let verus_subject = candidate_subject(&copy, &checked_path, context)?;
    let verus_identity = verus_subject == subject;
    let (verus, verus_detail, verus_status) =
        verus_verdict(session, acceptance, context, &checked_path, task)?;
    let verus_checked = CheckedVerdict {
        verdict: protocol_verdict(&verus, verus_status),
        identity_matches: verus_identity,
    };
    let lean_subject = candidate_subject(&copy, &checked_path, context)?;
    let lean_identity = lean_subject == subject;
    let (lean, lean_detail, lean_status) = lean_verdict(session, acceptance, context, &case, task)?;
    let lean_checked = CheckedVerdict {
        verdict: protocol_verdict(&lean, lean_status),
        identity_matches: lean_identity,
    };
    let audit = if lean == "pass" {
        let audit_subject = candidate_subject(&copy, &checked_path, context)?;
        let audit_identity = audit_subject == subject;
        let audit = repair_audit::run(session, &context.checker, &case)?;
        let checked = CheckedVerdict {
            verdict: if audit.passed {
                Verdict::Pass
            } else {
                Verdict::CheckerError
            },
            identity_matches: audit_identity,
        };
        Some((audit, checked, audit_subject))
    } else {
        None
    };
    let audit_passed = audit.as_ref().is_some_and(|(audit, _, _)| audit.passed);
    original.check_frozen()?;
    let final_subject = candidate_subject(&copy, &checked_path, context)?;
    let evidence = Evidence {
        frozen_claims: true,
        executable_policy: true,
        source_bound: true,
        verus: verus_checked,
        lean: lean_checked,
        audit: audit.as_ref().map(|(_, checked, _)| *checked),
        final_identity: final_subject == subject,
    };
    let trace_subjects = repair_protocol::admission::TraceSubjects {
        verus: Some(verus_subject),
        lean: Some(lean_subject),
        audit: audit.as_ref().map(|(_, _, subject)| subject.clone()),
        final_identity: Some(final_subject),
    };
    *trace = evidence.trace(task, bindings, subject.clone(), Some(&trace_subjects));
    row.accepted = evidence.accepted();
    row.reason = if !evidence.identities_match() {
        "The candidate identity changed during verification".to_owned()
    } else if verus == "pass" && lean == "pass" && !audit_passed {
        audit
            .as_ref()
            .and_then(|(audit, _, _)| audit.detail.clone())
            .unwrap_or_else(|| "The native Lean assumption audit did not pass".to_owned())
    } else {
        reason(&verus, &lean)
    };
    row.proof_status = if row.accepted {
        "proved"
    } else if !evidence.identities_match()
        || verus == "toolchain-error"
        || lean == "error"
        || (lean == "pass" && !audit_passed)
    {
        "checker-error"
    } else if verus == "unsupported" || lean == "unsupported" {
        "unsupported"
    } else {
        "unknown"
    }
    .to_owned();
    row.verus = verus;
    row.lean = lean;
    row.detail = verus_detail.or(lean_detail).or_else(|| {
        audit
            .as_ref()
            .and_then(|(audit, _, _)| audit.detail.clone())
    });
    row.claim = Some(ClaimEvidence {
        contract,
        checked_source_blake3: subject.checked_source_blake3,
        checker_blake3: subject.checker_blake3,
        runtime_policy: if acceptance.allow_implementation_repair {
            "implementation-repair-with-frozen-harness"
        } else {
            "proof-only-lynette-comparison"
        },
        lean_audit: audit.map(|(audit, _, _)| audit),
        admission: evidence,
        admission_theorem: repair_protocol::admission::THEOREM,
        admission_core_blake3: repair_protocol::admission::core_blake3(),
    });
    Ok(row)
}

fn candidate_subject(candidate: &Path, checked: &Path, context: &CheckContext) -> Result<Subject> {
    Ok(Subject {
        candidate_blake3: super::hash_file(candidate)?,
        checked_source_blake3: super::hash_file(checked)?,
        checker_blake3: context.checker.evidence.closure_blake3.clone(),
    })
}

fn protocol_verdict(verdict: &str, status: ProcessStatus) -> Verdict {
    match status {
        ProcessStatus::Timeout => Verdict::Timeout,
        ProcessStatus::StorageLimit => Verdict::StorageLimit,
        ProcessStatus::Success | ProcessStatus::Failure => match verdict {
            "pass" => Verdict::Pass,
            "fail" => Verdict::Fail,
            "unknown" => Verdict::Unknown,
            "unsupported" => Verdict::Unsupported,
            _ => Verdict::CheckerError,
        },
    }
}

fn status_files(root: &Path, since: Option<SystemTime>) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    walk(root, since, &mut files)?;
    files.sort();
    Ok(files)
}

fn walk(root: &Path, since: Option<SystemTime>, files: &mut Vec<PathBuf>) -> Result<()> {
    if !root.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(root).with_context(|| format!("Read {}", root.display()))? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            walk(&path, since, files)?;
            continue;
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if !name.starts_with("repair_status_") || !name.ends_with(".json") {
            continue;
        }
        if let Some(since) = since {
            let modified = entry
                .metadata()?
                .modified()
                .context("Read a status modification time")?;
            if modified < since {
                continue;
            }
        }
        files.push(path);
    }
    Ok(())
}

fn decode_statuses(path: &Path) -> Result<BTreeMap<String, ExternalStatus>> {
    let text = fs::read_to_string(path).with_context(|| format!("Read {}", path.display()))?;
    let statuses: BTreeMap<String, ExternalStatus> =
        serde_json::from_str(&text).with_context(|| format!("Decode {}", path.display()))?;
    Ok(statuses)
}

fn reason(verus: &str, lean: &str) -> String {
    if verus != "pass" {
        return "The pinned Verus run rejected the candidate".to_owned();
    }
    match lean {
        "pass" => "Both independent provers accept the candidate".to_owned(),
        "unknown" => "Lean automation left a goal open. The proof is unverified.".to_owned(),
        "unsupported" => "The Vermilion adapter refused the candidate".to_owned(),
        "translation" => "The Vermilion translation stopped".to_owned(),
        other => format!("The Lean run reports {other}"),
    }
}

fn verus_verdict(
    session: &mut Session,
    acceptance: &AcceptanceOptions,
    context: &CheckContext,
    source: &Path,
    task: &str,
) -> Result<(String, Option<String>, ProcessStatus)> {
    let root = acceptance
        .verifier
        .rust_verify
        .parent()
        .context("The Verus binary needs a parent directory")?;
    let mut command = context.checker.command(&acceptance.verifier.rust_verify);
    command
        .arg(source)
        .args(["--crate-type=lib", "--no-cheating"])
        .env("VERUS_ROOT", root)
        .env("DYLD_LIBRARY_PATH", context.sysroot.join("lib"))
        .env("LD_LIBRARY_PATH", context.sysroot.join("lib"));
    if let Some(z3) = verus_z3(acceptance) {
        command.env("VERUS_Z3_PATH", z3);
    }
    let output = context.checker.run(
        session,
        &format!("repair-verus-{}", sanitize(task)),
        &command,
        source.parent().context("The candidate has no parent")?,
    )?;
    if process_passed(&output) {
        return Ok(("pass".to_owned(), None, output.status));
    }
    let verdict = if matches!(
        output.status,
        crate::process::ProcessStatus::Timeout | crate::process::ProcessStatus::StorageLimit
    ) || output.stderr.contains("incompatible version of rustc")
        || output.stderr.contains("could not find the Z3")
    {
        "toolchain-error"
    } else if output.stdout.contains("verification results::") {
        "unknown"
    } else {
        "unsupported"
    };
    Ok((
        verdict.to_owned(),
        Some(diagnostic_line(&output.stderr)),
        output.status,
    ))
}

fn verus_z3(acceptance: &AcceptanceOptions) -> Option<PathBuf> {
    if acceptance
        .verifier
        .verus_z3
        .as_ref()
        .is_some_and(|path| path.is_file())
    {
        return acceptance.verifier.verus_z3.clone();
    }
    let root = acceptance.verifier.rust_verify.parent()?;
    [root.join("z3"), root.join("libexec/verus/z3")]
        .into_iter()
        .find(|path| path.is_file())
}

fn lean_verdict(
    session: &mut Session,
    acceptance: &AcceptanceOptions,
    context: &CheckContext,
    case: &Path,
    task: &str,
) -> Result<(String, Option<String>, ProcessStatus)> {
    let mut command = context
        .checker
        .command(context.checker.root.join("scripts/run_example.sh"));
    command
        .arg(case)
        .arg("candidate.rs")
        .args(["--lib", &acceptance.verifier.lake_lib]);
    let output = context.checker.run(
        session,
        &format!("repair-lean-{}", sanitize(task)),
        &command,
        case,
    )?;
    let verdict = match (&output.status, output.exit_code) {
        (ProcessStatus::Success, Some(0)) => "pass",
        (ProcessStatus::Failure, Some(1)) => "unknown",
        (ProcessStatus::Failure, Some(3 | 4)) => "unsupported",
        _ => "error",
    };
    Ok((
        verdict.to_owned(),
        (verdict != "pass").then(|| diagnostic_line(&output.stderr)),
        output.status,
    ))
}

fn finish(
    session: &Session,
    invoking: bool,
    external_exit_code: Option<i32>,
    external_detail: Option<String>,
    rows: Vec<Row>,
    status_files: usize,
    context: &CheckContext,
) -> Result<bool> {
    let refinement = repair_protocol::admission::check();
    session.write("admission-refinement.json", &refinement)?;
    let mut summary = Summary {
        status_files,
        checked: rows.len(),
        ..Summary::default()
    };
    for row in &rows {
        summary.external_passed += usize::from(row.external_status == "verification_pass");
        summary.verus_passed += usize::from(row.verus == "pass");
        summary.lean_passed += usize::from(row.lean == "pass");
        summary.accepted += usize::from(row.accepted);
        summary.rejected += usize::from(!row.accepted);
        summary.unknown += usize::from(row.proof_status == "unknown");
        summary.unsupported += usize::from(row.proof_status == "unsupported");
        summary.contract_rejected += usize::from(row.proof_status == "contract-rejected");
    }
    let external_failed = invoking && external_exit_code.is_some_and(|code| code != 0);
    let semantic_detail = context
        .semantic
        .as_ref()
        .filter(|value| !value.passed)
        .and_then(|value| value.detail.clone());
    let detail = semantic_detail.clone().or(external_detail.clone());
    let outcome = if !refinement.passed {
        Outcome::HarnessError
    } else if context.semantic.as_ref().is_some_and(|value| !value.passed)
        || rows.is_empty()
        || external_failed
        || summary.contract_rejected > 0
    {
        Outcome::Fail
    } else if rows.iter().any(|row| row.proof_status == "checker-error") {
        Outcome::HarnessError
    } else if summary.accepted == summary.checked {
        Outcome::Pass
    } else if summary.unsupported > 0 {
        Outcome::Unsupported
    } else {
        Outcome::Unverified
    };
    let report = Report {
        schema: 2,
        outcome,
        runner: if invoking {
            "exverus-repair"
        } else {
            "exverus-recheck"
        }
        .to_owned(),
        invoking,
        external_exit_code,
        detail,
        external_detail,
        summary,
        candidates: rows,
        checker_blake3: Some(context.checker.evidence.closure_blake3.clone()),
        originals_manifest_blake3: Some(context.originals.manifest_blake3.clone()),
        refinement: Some(refinement),
        semantic: context.semantic.clone(),
        artifact: None,
    };
    session.finish(&report, outcome == Outcome::Pass)
}

fn sanitize(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .take(80)
        .collect()
}

fn external_detail(output: &super::ProcessOutput) -> String {
    let lines = output
        .stderr
        .lines()
        .chain(output.stdout.lines())
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    for needle in ["Processing error", "was not set", "Traceback"] {
        if let Some(line) = lines.iter().find(|line| line.contains(needle)) {
            return (*line).to_owned();
        }
    }
    diagnostic_line(&output.stderr)
}

fn diagnostic_line(text: &str) -> String {
    let lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    lines
        .iter()
        .find(|line| {
            line.starts_with("error") || line.contains("error[") || line.starts_with("note:")
        })
        .or_else(|| lines.first())
        .copied()
        .unwrap_or("no output")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admission_needs_every_gate() {
        let base = Evidence {
            frozen_claims: true,
            executable_policy: true,
            source_bound: true,
            verus: CheckedVerdict {
                verdict: Verdict::Pass,
                identity_matches: true,
            },
            lean: CheckedVerdict {
                verdict: Verdict::Pass,
                identity_matches: true,
            },
            audit: Some(CheckedVerdict {
                verdict: Verdict::Pass,
                identity_matches: true,
            }),
            final_identity: true,
        };
        assert!(base.accepted());
        for evidence in [
            Evidence {
                verus: CheckedVerdict {
                    verdict: Verdict::Fail,
                    identity_matches: true,
                },
                ..base
            },
            Evidence {
                lean: CheckedVerdict {
                    verdict: Verdict::Unknown,
                    identity_matches: true,
                },
                ..base
            },
            Evidence {
                audit: Some(CheckedVerdict {
                    verdict: Verdict::CheckerError,
                    identity_matches: true,
                }),
                ..base
            },
            Evidence {
                final_identity: false,
                ..base
            },
        ] {
            assert!(!evidence.accepted(), "{evidence:?}");
        }
        assert!(reason("fail", "pass").contains("Verus"));
        assert!(reason("pass", "unknown").contains("goal"));
    }

    #[test]
    fn a_missing_semantic_policy_is_a_failure() {
        let directory = tempfile::tempdir().unwrap();
        let common = CommonOptions {
            out: directory.path().join("out"),
            toolchain: crate::PINNED_RUST.to_owned(),
            timeout_ms: 1000,
            max_storage_mib: 64,
            min_free_mib: 0,
            check_lifecycle: false,
        };
        let mut session = common.session().unwrap();
        let evidence = run_semantic_gate(&mut session, None);
        assert!(!evidence.valid);
        assert!(!evidence.passed);
        assert!(evidence.detail.unwrap().contains("repair-semantics"));
    }

    /// The cause reaches the top level beside external_detail.
    #[test]
    fn a_report_mirrors_its_cause_at_the_top_level() {
        let process = crate::process::ProcessOutput {
            peak_group_rss_bytes: None,
            termination: crate::process::ProcessTermination::unknown(
                crate::process::UnknownTermination::Unavailable,
            ),
            status: crate::process::ProcessStatus::Failure,
            exit_code: Some(2),
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
            stdout: String::new(),
            stderr: "error: the checkout is absent\n".to_owned(),
            elapsed_ms: 0,
        };
        let report = Report {
            schema: 2,
            outcome: Outcome::Unavailable,
            runner: "exverus-repair".to_owned(),
            invoking: true,
            external_exit_code: Some(2),
            external_detail: external_detail(&process).into(),
            detail: external_detail(&process).into(),
            summary: Summary::default(),
            candidates: Vec::new(),
            checker_blake3: None,
            originals_manifest_blake3: None,
            refinement: None,
            semantic: None,
            artifact: None,
        };
        let value = serde_json::to_value(&report).unwrap();
        assert_eq!(value["detail"], value["external_detail"]);
        assert_eq!(value["detail"], "error: the checkout is absent");
    }

    #[test]
    fn external_detail_prefers_the_task_error() {
        let output = crate::process::ProcessOutput {
            peak_group_rss_bytes: None,
            termination: crate::process::ProcessTermination::unknown(
                crate::process::UnknownTermination::Unavailable,
            ),
            status: crate::process::ProcessStatus::Success,
            exit_code: Some(0),
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
            stdout: String::new(),
            stderr:
                "Traceback (most recent call last):\nProcessing error: OPENAI_API_KEY was not set\n"
                    .to_owned(),
            elapsed_ms: 0,
        };
        assert_eq!(
            external_detail(&output),
            "Processing error: OPENAI_API_KEY was not set"
        );
    }

    #[test]
    fn task_names_become_safe_labels() {
        assert_eq!(
            sanitize("verusbench/mbpp task 133"),
            "verusbench_mbpp_task_133"
        );
    }
}
