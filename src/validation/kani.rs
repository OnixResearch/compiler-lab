//! Optional bounded proofs for integer helpers and the reference evaluator.

mod results;

use super::{CommonOptions, Outcome, Session, hash_file, process_passed, tools};
use crate::process::ProcessStatus;
use anyhow::{Context, Result, ensure};
use results::{Parsed, ResultKind};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const PINS: &[u8] = include_bytes!("kani/pins.json");
const MANIFEST: &[u8] = include_bytes!("kani/harnesses.json");
const HARNESSES: &[u8] = include_bytes!("kani/harnesses.rs");
const INTEGER: &[u8] = include_bytes!("../integer.rs");
const EVALUATOR: &[u8] = include_bytes!("../evaluator.rs");
const REFERENCE: &[u8] = include_bytes!("kani/reference.rs");
const OPERATION_MODEL: &[u8] = include_bytes!("kani/operation_model.rs");
const STEP_MODEL: &[u8] = include_bytes!("kani/step_model.rs");
const PRIMITIVE_PROOFS: [&str; 10] = [
    "addition_modulo_u64",
    "subtraction_modulo_u64",
    "multiplication_low_word",
    "shift_left_low_word",
    "logical_shift_right",
    "arithmetic_shift_right",
    "rotate_left_concatenation",
    "xor_bit_truth_table",
    "and_bit_truth_table",
    "or_bit_truth_table",
];
/// Primitive proofs for the operations that case schema 2 adds.
const SCHEMA_2_PRIMITIVE_PROOFS: [&str; 16] = [
    "addition_modulo_u64",
    "subtraction_modulo_u64",
    "multiplication_low_word",
    "shift_left_low_word",
    "logical_shift_right",
    "arithmetic_shift_right",
    "rotate_left_concatenation",
    "xor_bit_truth_table",
    "and_bit_truth_table",
    "or_bit_truth_table",
    "unsigned_division_guards",
    "signed_division_guards",
    "minimum_maximum_order",
    "leading_trailing_zero_counts",
    "population_count_bits",
    "byte_swap_bytes",
];
const NAMES: [&str; 30] = [
    "addition_modulo_u64",
    "subtraction_modulo_u64",
    "multiplication_low_word",
    "shift_left_low_word",
    "logical_shift_right",
    "arithmetic_shift_right",
    "rotate_left_concatenation",
    "rotation_counterexample_control",
    "insufficient_unwind_control",
    "xor_bit_truth_table",
    "and_bit_truth_table",
    "or_bit_truth_table",
    "scalar_step",
    "branch_selection",
    "switch_selection",
    "bounded_loop",
    "bounded_program",
    "signed_branch_counterexample_control",
    "bounded_buffer_program",
    "loop_iteration_counterexample_control",
    "unsigned_division_guards",
    "signed_division_guards",
    "minimum_maximum_order",
    "leading_trailing_zero_counts",
    "population_count_bits",
    "byte_swap_bytes",
    "narrow_operation",
    "operand_selection",
    "masked_branch_selection",
    "observed_program",
];

#[derive(clap::Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Installed Kani executable. The release bundle must contain its compiler and backend.
    #[arg(long)]
    pub kani: Option<PathBuf>,
    /// Pinned release archive. The default uses the setup downloads directory.
    #[arg(long)]
    pub kani_bundle: Option<PathBuf>,
}

#[derive(Deserialize)]
struct Pins {
    schema: u32,
    kani_version: String,
    rust_toolchain: String,
    kani_commit: String,
    rustc_commit: String,
    cbmc_version: String,
    bundles: BTreeMap<String, BundlePin>,
}

#[derive(Deserialize)]
struct BundlePin {
    url: String,
    sha256: String,
}

#[derive(Debug)]
struct ProbeFailure(Outcome);

impl std::fmt::Display for ProbeFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "The identity command failed: {:?}", self.0)
    }
}

impl std::error::Error for ProbeFailure {}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Bounds {
    schema: u32,
    integer_bits: u32,
    edition: String,
    max_steps: u32,
    max_loop_limit: u32,
    max_switch_arms: u32,
    max_buffer_words: u32,
    harnesses: Vec<Harness>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Harness {
    name: String,
    kind: String,
    expected: String,
    claim: String,
    input_domain: String,
    unwind: u32,
}

#[derive(Serialize)]
struct Artifact {
    path: PathBuf,
    bytes: u64,
    blake3: String,
}

#[derive(Serialize)]
struct Identity {
    binary: PathBuf,
    blake3: String,
    version_stdout: String,
    version_stderr: String,
}

struct Ready {
    driver: PathBuf,
    path: std::ffi::OsString,
    library: PathBuf,
    rustc_version: String,
}

#[derive(Serialize)]
struct HarnessReport {
    name: String,
    kind: String,
    expected: String,
    claim: String,
    input_domain: String,
    unwind: u32,
    abstraction: Option<&'static str>,
    dependencies: &'static [&'static str],
    outcome: ResultKind,
    matched_expectation: bool,
    checks: usize,
    failed_checks: Vec<serde_json::Value>,
    detail: String,
    artifacts: Vec<Artifact>,
}

#[derive(Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    lane_success: bool,
    detail: String,
    scope: &'static str,
    bounds: Bounds,
    sources: Vec<Artifact>,
    identities: BTreeMap<String, Identity>,
    bundle: Option<serde_json::Value>,
    harnesses: Vec<HarnessReport>,
    command_evidence: Vec<Artifact>,
    upstream_format_sources: [&'static str; 3],
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write("request.json", &serde_json::json!({"common": options.common, "kani": options.kani, "kani_bundle": options.kani_bundle}))?;
    let bounds: Bounds = serde_json::from_slice(MANIFEST)?;
    let mut report = Report {
        schema: 3,
        outcome: Outcome::HarnessError,
        lane_success: false,
        detail: String::new(),
        scope: "Bounded checks for copied integer helpers and the reference evaluator. Loop and program proofs use deterministic operation and instruction models. Lane acceptance needs every concrete operation and instruction proof. These results do not prove compiler correctness.",
        bounds,
        sources: vec![],
        identities: BTreeMap::new(),
        bundle: None,
        harnesses: vec![],
        command_evidence: vec![],
        upstream_format_sources: [
            "https://github.com/model-checking/kani/blob/kani-0.68.0/kani-driver/src/frontend/schema_utils.rs",
            "https://github.com/model-checking/kani/blob/kani-0.68.0/kani-driver/src/args/mod.rs",
            "https://github.com/model-checking/kani/blob/kani-0.68.0/kani-driver/src/concrete_playback/test_generator.rs",
        ],
    };
    match check(&options, &mut session, &mut report) {
        Ok(outcome) => report.outcome = outcome,
        Err(error) => {
            report.outcome = Outcome::from_error(&error);
            report.detail = format!("{error:#}.");
        }
    }
    report.lane_success = report.outcome == Outcome::Pass;
    if session.root.join("commands").exists() {
        report.command_evidence = inventory(&session.root, &session.root.join("commands"))?;
    }
    session.finish(&report, report.lane_success)
}

fn check(options: &Options, session: &mut Session, report: &mut Report) -> Result<Outcome> {
    validate_bounds(&report.bounds)?;
    let pins: Pins = serde_json::from_slice(PINS)?;
    ensure!(
        pins.schema == 1
            && pins.kani_version == "0.68.0"
            && pins.rust_toolchain == "nightly-2026-08-21"
            && pins.cbmc_version == "6.11.0",
        "The verifier pins differ"
    );
    ensure!(
        pins.rustc_commit.len() == 40,
        "The compiler commit pin is invalid"
    );
    for (path, bytes) in [
        ("pins.json", PINS),
        ("harnesses.json", MANIFEST),
        ("workspace/harnesses.rs", HARNESSES),
        ("workspace/integer.rs", INTEGER),
        ("workspace/evaluator.rs", EVALUATOR),
        ("workspace/reference.rs", REFERENCE),
        ("workspace/operation_model.rs", OPERATION_MODEL),
        ("workspace/step_model.rs", STEP_MODEL),
    ] {
        write_bytes(session, path, bytes)?;
        report
            .sources
            .push(artifact(&session.root, &session.root.join(path))?);
    }
    let ready = match prepare(
        options,
        session,
        &pins,
        &mut report.identities,
        &mut report.bundle,
    ) {
        Ok(ready) => ready,
        Err(error) => {
            let outcome = error
                .downcast_ref::<ProbeFailure>()
                .map_or_else(|| Outcome::from_error(&error), |failure| failure.0);
            report.detail = format!("The pinned verifier is not ready. {error:#}.");
            let outcome = match outcome {
                Outcome::StorageLimit | Outcome::Timeout | Outcome::Unsupported => outcome,
                _ => Outcome::Unavailable,
            };
            for harness in &report.bounds.harnesses {
                report.harnesses.push(harness_report(
                    harness,
                    Parsed {
                        outcome: match outcome {
                            Outcome::StorageLimit => ResultKind::StorageLimit,
                            Outcome::Timeout => ResultKind::Timeout,
                            Outcome::Unsupported => ResultKind::Unsupported,
                            _ => ResultKind::Unavailable,
                        },
                        checks: 0,
                        failed_checks: vec![],
                        detail: report.detail.clone(),
                    },
                    vec![],
                ));
            }
            return Ok(outcome);
        }
    };
    let backends = results::BackendVersions {
        version: &pins.cbmc_version,
        cbmc: report.identities["cbmc"]
            .version_stdout
            .lines()
            .next()
            .context("The CBMC identity is empty")?,
        goto_cc: report.identities["goto_cc"]
            .version_stdout
            .lines()
            .next()
            .context("The goto-cc identity is empty")?,
        goto_instrument: report.identities["goto_instrument"]
            .version_stdout
            .lines()
            .next()
            .context("The goto-instrument identity is empty")?,
    };
    for harness in &report.bounds.harnesses {
        let result = execute_harness(session, &ready, &pins, &backends, harness);
        let (parsed, artifacts) = match result {
            Ok(result) => result,
            Err(error) => {
                let directory = session.root.join("runs").join(&harness.name);
                let artifacts = if directory.is_dir() {
                    inventory(&session.root, &directory)?
                } else {
                    vec![]
                };
                (
                    Parsed {
                        outcome: match Outcome::from_error(&error) {
                            Outcome::StorageLimit => ResultKind::StorageLimit,
                            Outcome::Timeout => ResultKind::Timeout,
                            Outcome::Unavailable => ResultKind::Unavailable,
                            _ => ResultKind::ToolError,
                        },
                        checks: 0,
                        failed_checks: vec![],
                        detail: format!("{error:#}"),
                    },
                    artifacts,
                )
            }
        };
        report
            .harnesses
            .push(harness_report(harness, parsed, artifacts));
    }
    // The verifier must not change the exact source files that the report identifies.
    for (path, bytes) in [
        ("pins.json", PINS),
        ("harnesses.json", MANIFEST),
        ("workspace/harnesses.rs", HARNESSES),
        ("workspace/integer.rs", INTEGER),
        ("workspace/evaluator.rs", EVALUATOR),
        ("workspace/reference.rs", REFERENCE),
        ("workspace/operation_model.rs", OPERATION_MODEL),
        ("workspace/step_model.rs", STEP_MODEL),
    ] {
        ensure!(
            fs::read(session.root.join(path))? == bytes,
            "The verifier changed a copied source: {path}"
        );
    }
    if report
        .harnesses
        .iter()
        .all(|result| result.matched_expectation)
    {
        return Ok(Outcome::Pass);
    }
    for (kind, outcome) in [
        (ResultKind::StorageLimit, Outcome::StorageLimit),
        (ResultKind::Timeout, Outcome::Timeout),
        (ResultKind::Unavailable, Outcome::Unavailable),
        (ResultKind::Unsupported, Outcome::Unsupported),
        (ResultKind::MalformedEvidence, Outcome::HarnessError),
        (ResultKind::ToolError, Outcome::HarnessError),
        (ResultKind::OutOfMemory, Outcome::Unverified),
        (ResultKind::Unverified, Outcome::Unverified),
    ] {
        if report
            .harnesses
            .iter()
            .any(|result| !result.matched_expectation && result.outcome == kind)
        {
            return Ok(outcome);
        }
    }
    Ok(Outcome::Fail)
}

fn validate_bounds(bounds: &Bounds) -> Result<()> {
    ensure!(
        bounds.schema == 4
            && bounds.integer_bits == 64
            && bounds.edition == "2021"
            && bounds.max_steps == 4
            && bounds.max_loop_limit == 4
            && bounds.max_switch_arms == 32
            && bounds.max_buffer_words == 16,
        "The proof bounds differ"
    );
    ensure!(
        bounds.harnesses.len() == NAMES.len(),
        "The harness set differs"
    );
    let names: BTreeSet<_> = bounds.harnesses.iter().map(|h| h.name.as_str()).collect();
    ensure!(
        names == NAMES.into_iter().collect(),
        "The harness names differ"
    );
    for harness in &bounds.harnesses {
        let pair = match harness.name.as_str() {
            "rotation_counterexample_control"
            | "signed_branch_counterexample_control"
            | "loop_iteration_counterexample_control" => {
                ("counterexample_control", "counterexample")
            }
            "insufficient_unwind_control" => ("unwind_control", "unverified"),
            _ => ("proof", "proved"),
        };
        ensure!(
            (harness.kind.as_str(), harness.expected.as_str()) == pair,
            "The harness expectation differs"
        );
        let unwind = match harness.name.as_str() {
            "bounded_loop" | "loop_iteration_counterexample_control" => 6,
            "switch_selection"
            | "bounded_program"
            | "bounded_buffer_program"
            | "observed_program" => 34,
            "population_count_bits" => 66,
            "byte_swap_bytes" => 10,
            _ => 2,
        };
        ensure!(harness.unwind == unwind, "The harness unwind bound differs");
        ensure!(
            !harness.claim.is_empty() && !harness.input_domain.is_empty(),
            "The claim or input domain is absent"
        );
    }
    Ok(())
}

fn environment(command: &mut Command, ready: &Ready, home: &Path) {
    command
        .env_clear()
        .env("PATH", &ready.path)
        .env("HOME", home)
        .env("RUSTFLAGS", "--edition=2021")
        .env("LC_ALL", "C")
        .env("NO_COLOR", "1")
        .env("DYLD_LIBRARY_PATH", &ready.library)
        .env("LD_LIBRARY_PATH", &ready.library);
}

fn prepare(
    options: &Options,
    session: &mut Session,
    pins: &Pins,
    identities: &mut BTreeMap<String, Identity>,
    bundle: &mut Option<serde_json::Value>,
) -> Result<Ready> {
    if let Some(path) = &options.kani_bundle {
        let metadata = fs::symlink_metadata(path)
            .with_context(|| format!("The Kani release archive is absent at {}", path.display()))?;
        ensure!(
            metadata.is_file(),
            "The Kani release archive is not a regular file: {}",
            path.display()
        );
    }
    let driver = tools::locate(options.kani.as_deref(), "kani")?.canonicalize()?;
    let bin = driver
        .parent()
        .context("The verifier has no binary directory")?;
    let root = bin
        .parent()
        .context("The verifier has no installation directory")?;
    *bundle = Some(authenticate_bundle(options, root, pins)?);
    ensure!(
        driver == bin.join("kani-driver").canonicalize()?,
        "Select the authenticated bin/kani-driver executable"
    );
    let toolchain = fs::read_to_string(root.join("rust-toolchain-version"))?;
    ensure!(
        toolchain == format!("{}-{}", pins.rust_toolchain, host_target()?),
        "The installed toolchain pin differs"
    );
    let path = std::env::join_paths([
        bin.to_owned(),
        root.join("toolchain/bin"),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
    ])?;
    let mut ready = Ready {
        driver: driver.clone(),
        path,
        library: root.join("toolchain/lib"),
        rustc_version: String::new(),
    };
    fs::create_dir(session.root.join("home"))?;
    for (name, binary, args) in [
        ("kani", driver.clone(), vec!["--version", "--verbose"]),
        (
            "kani_compiler",
            bin.join("kani-compiler"),
            vec!["--version", "--verbose"],
        ),
        (
            "rustc",
            root.join("toolchain/bin/rustc"),
            vec!["--version", "--verbose"],
        ),
        ("cbmc", bin.join("cbmc"), vec!["--version"]),
        ("goto_cc", bin.join("goto-cc"), vec!["--version"]),
        (
            "goto_instrument",
            bin.join("goto-instrument"),
            vec!["--version"],
        ),
    ] {
        let binary = binary.canonicalize()?;
        let mut command = Command::new(&binary);
        environment(&mut command, &ready, &session.root.join("home"));
        command.args(args);
        let output = session.run(&format!("identity-{name}"), &mut command)?;
        identities.insert(
            name.into(),
            Identity {
                binary: binary.clone(),
                blake3: hash_file(&binary)?,
                version_stdout: output.stdout.clone(),
                version_stderr: output.stderr.clone(),
            },
        );
        if !process_passed(&output) {
            return Err(ProbeFailure(Outcome::from_process(&output)).into());
        }
    }
    let kani = &identities["kani"].version_stdout;
    let first = kani.lines().next().context("The Kani identity is empty")?;
    ensure!(
        first
            == format!(
                "Kani Rust Verifier {} (kani-{}) (standalone)",
                pins.kani_version, pins.kani_version
            )
            || first
                == format!(
                    "Kani Rust Verifier {} ({}) (standalone)",
                    pins.kani_version, pins.kani_commit
                ),
        "The Kani build revision differs"
    );
    ensure!(
        pins.kani_commit == "0d2328a93f0e0ff66132d6bfa1a7d884877cf862",
        "The Kani commit pin differs"
    );
    ensure!(
        kani.lines()
            .any(|line| line.starts_with("using rustc ") && line.contains(&pins.rustc_commit[..9])),
        "The Kani compiler build identity differs"
    );
    for name in ["kani_compiler", "rustc"] {
        let stdout = &identities[name].version_stdout;
        ensure!(
            stdout
                .lines()
                .any(|line| line == format!("commit-hash: {}", pins.rustc_commit)),
            "The {name} commit differs"
        );
        ensure!(
            stdout
                .lines()
                .any(|line| line == format!("host: {}", host_target().unwrap_or_default())),
            "The {name} target differs"
        );
    }
    ready.rustc_version = identities["kani_compiler"]
        .version_stdout
        .lines()
        .next()
        .context("The compiler identity is empty")?
        .to_owned();
    ensure!(
        ready.rustc_version
            == identities["rustc"]
                .version_stdout
                .lines()
                .next()
                .unwrap_or_default(),
        "The compiler and toolchain versions differ"
    );
    for name in ["cbmc", "goto_instrument"] {
        ensure!(
            identities[name].version_stdout.split_whitespace().next()
                == Some(pins.cbmc_version.as_str()),
            "The {name} version differs"
        );
    }
    Ok(ready)
}

fn host_target() -> Result<&'static str> {
    match (std::env::consts::ARCH, std::env::consts::OS) {
        ("aarch64", "macos") => Ok("aarch64-apple-darwin"),
        ("x86_64", "macos") => Ok("x86_64-apple-darwin"),
        ("aarch64", "linux") => Ok("aarch64-unknown-linux-gnu"),
        ("x86_64", "linux") => Ok("x86_64-unknown-linux-gnu"),
        _ => Err(ProbeFailure(Outcome::Unsupported).into()),
    }
}

fn execute_harness(
    session: &mut Session,
    ready: &Ready,
    pins: &Pins,
    backends: &results::BackendVersions<'_>,
    harness: &Harness,
) -> Result<(Parsed, Vec<Artifact>)> {
    let relative = format!("runs/{}", harness.name);
    let directory = session.root.join(&relative);
    fs::create_dir_all(directory.join("target"))?;
    let export = directory.join("verification.json");
    let stdout = directory.join("stdout.txt");
    let mut command = Command::new(&ready.driver);
    environment(&mut command, ready, &session.root.join("home"));
    command
        .current_dir(session.root.join("workspace"))
        .arg("harnesses.rs")
        .args(["--harness", &harness.name, "--exact", "--unwind"])
        .arg(harness.unwind.to_string())
        .args([
            "-Z",
            "unstable-options",
            "-Z",
            "concrete-playback",
            "-Z",
            "stubbing",
            "--export-json",
        ])
        .arg(&export)
        .args([
            "--concrete-playback",
            "print",
            "--keep-temps",
            "--verbose",
            "--solver",
            "cadical",
            "--target-dir",
        ])
        .arg(directory.join("target"));
    let process = session.run_to_file(&format!("kani-{}", harness.name), &mut command, &stdout)?;
    let parsed = match process.status {
        ProcessStatus::Timeout => Parsed {
            outcome: ResultKind::Timeout,
            checks: 0,
            failed_checks: vec![],
            detail: "The bounded command timed out.".into(),
        },
        ProcessStatus::StorageLimit => Parsed {
            outcome: ResultKind::StorageLimit,
            checks: 0,
            failed_checks: vec![],
            detail: "The command reached the storage limit.".into(),
        },
        _ if !matches!(process.exit_code, Some(0 | 1)) => Parsed {
            outcome: ResultKind::ToolError,
            checks: 0,
            failed_checks: vec![],
            detail: match process.exit_code {
                Some(code) => format!("The verifier exited with {code}: {}", process.stderr.trim()),
                None => format!(
                    "The verifier ended without an exit code: {}",
                    process.stderr.trim()
                ),
            },
        },
        _ => {
            let evidence = (|| -> Result<Parsed> {
                let text = read_bounded(&stdout, 32 * 1024 * 1024)?;
                let text =
                    std::str::from_utf8(&text).context("The verifier output is not UTF-8")?;
                let playback = results::playback(text, &harness.name);
                if let Some(code) = playback {
                    write_bytes(
                        session,
                        &format!("{relative}/counterexample.rs"),
                        code.as_bytes(),
                    )?;
                }
                results::parse(
                    &read_bounded(&export, 16 * 1024 * 1024)?,
                    &harness.name,
                    &pins.kani_version,
                    &ready.rustc_version,
                    backends,
                    process.exit_code,
                    playback.is_some(),
                )
            })();
            match evidence {
                Ok(parsed) => parsed,
                Err(error) => Parsed {
                    outcome: ResultKind::MalformedEvidence,
                    checks: 0,
                    failed_checks: vec![],
                    detail: format!("{error:#}"),
                },
            }
        }
    };
    session.check_storage()?;
    Ok((parsed, inventory(&session.root, &directory)?))
}

fn harness_report(harness: &Harness, parsed: Parsed, artifacts: Vec<Artifact>) -> HarnessReport {
    let matched = match harness.kind.as_str() {
        "proof" => parsed.outcome == ResultKind::Proved,
        "counterexample_control" => parsed.outcome == ResultKind::Counterexample,
        "unwind_control" => {
            parsed.outcome == ResultKind::Unverified
                && !parsed.failed_checks.is_empty()
                && parsed.failed_checks.iter().all(|check| {
                    check["description"]
                        .as_str()
                        .is_some_and(|text| text.contains("unwinding assertion loop"))
                        && check["category"] == "unwind"
                })
        }
        _ => false,
    };
    HarnessReport {
        name: harness.name.clone(),
        kind: harness.kind.clone(),
        expected: harness.expected.clone(),
        claim: harness.claim.clone(),
        input_domain: harness.input_domain.clone(),
        unwind: harness.unwind,
        abstraction: match harness.name.as_str() {
            "unsigned_division_guards" | "signed_division_guards" | "narrow_operation" => Some(
                "Rust division and remainder are trusted primitives. The model checks their guards and operands with shared unrestricted results.",
            ),
            "bounded_loop" => Some(
                "Any deterministic function of (Op, u64, u64), with at most eight distinct argument tuples.",
            ),
            "switch_selection" | "operand_selection" | "masked_branch_selection" => Some(
                "Exact operation arguments for two calls, with one unrestricted result shared by the runtime and reference.",
            ),
            "bounded_program" | "bounded_buffer_program" => Some(
                "Any deterministic function of (immutable instruction address, u64, u64), with at most eight distinct argument tuples.",
            ),
            "observed_program" => Some(
                "Any deterministic function of (immutable instruction address, u64, u64, live words), with at most eight distinct argument tuples.",
            ),
            _ => None,
        },
        dependencies: match harness.name.as_str() {
            "bounded_loop" | "switch_selection" => &PRIMITIVE_PROOFS,
            "operand_selection" | "masked_branch_selection" => &SCHEMA_2_PRIMITIVE_PROOFS,
            "bounded_program" | "bounded_buffer_program" => &[
                "scalar_step",
                "branch_selection",
                "bounded_loop",
                "switch_selection",
            ],
            "observed_program" => &[
                "scalar_step",
                "branch_selection",
                "bounded_loop",
                "switch_selection",
                "narrow_operation",
                "operand_selection",
                "masked_branch_selection",
            ],
            _ => &[],
        },
        outcome: parsed.outcome,
        matched_expectation: matched,
        checks: parsed.checks,
        failed_checks: parsed.failed_checks,
        detail: parsed.detail,
        artifacts,
    }
}

fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let file = fs::File::open(path)
        .with_context(|| format!("The Kani evidence is absent at {}", path.display()))?;
    ensure!(
        file.metadata()?.is_file() && file.metadata()?.len() <= limit,
        "The evidence file exceeds its bound: {}",
        path.display()
    );
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        "The evidence file exceeds its bound: {}",
        path.display()
    );
    Ok(bytes)
}

fn write_bytes(session: &Session, relative: &str, bytes: &[u8]) -> Result<()> {
    let path = session.root.join(relative);
    fs::create_dir_all(path.parent().context("The source has no directory")?)?;
    let mut file = session.budget.create_stdout(&path)?;
    file.write_all(bytes)?;
    file.flush()?;
    session.check_storage()
}

fn artifact(root: &Path, path: &Path) -> Result<Artifact> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_file(),
        "An evidence artifact is not a regular file: {}",
        path.display()
    );
    Ok(Artifact {
        path: path.strip_prefix(root)?.to_owned(),
        bytes: metadata.len(),
        blake3: hash_file(path)?,
    })
}

fn inventory(root: &Path, directory: &Path) -> Result<Vec<Artifact>> {
    let mut artifacts = vec![];
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            artifacts.extend(inventory(root, &entry.path())?);
        } else {
            artifacts.push(artifact(root, &entry.path())?);
        }
    }
    artifacts.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(artifacts)
}

fn authenticate_bundle(options: &Options, root: &Path, pins: &Pins) -> Result<serde_json::Value> {
    let target = host_target()?;
    let pin = pins
        .bundles
        .get(target)
        .context("The host bundle pin is absent")?;
    let name = format!("kani-{}-{target}.tar.gz", pins.kani_version);
    let requested = options
        .kani_bundle
        .clone()
        .unwrap_or_else(|| root.parent().unwrap_or(root).join("downloads").join(&name));
    let archive = requested.canonicalize().with_context(|| {
        format!(
            "The pinned release archive is absent at {}. Use --kani-bundle",
            requested.display()
        )
    })?;
    let metadata = fs::metadata(&archive)?;
    ensure!(
        metadata.is_file() && metadata.len() <= 512 * 1024 * 1024,
        "The release archive is not a bounded regular file at {}",
        archive.display()
    );
    let mut source = fs::File::open(&archive)?;
    let mut sha256 = Sha256::new();
    let mut buffer = [0_u8; 65536];
    loop {
        let count = source.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        sha256.update(&buffer[..count]);
    }
    let actual = format!("{:x}", sha256.finalize());
    ensure!(actual == pin.sha256, "The release archive SHA-256 differs");
    let decoder = flate2::read::GzDecoder::new(fs::File::open(&archive)?);
    let mut bundle = tar::Archive::new(decoder);
    let prefix = format!("kani-{}", pins.kani_version);
    let mut members = BTreeMap::new();
    let mut total = 0_u64;
    for entry in bundle.entries()? {
        let mut entry = entry?;
        let full = entry.path()?.into_owned();
        let relative = full
            .strip_prefix(&prefix)
            .context("The archive root differs")?;
        ensure!(
            relative
                .components()
                .all(|component| matches!(component, std::path::Component::Normal(_))),
            "The archive path is invalid"
        );
        let installed = root.join(relative);
        ensure!(
            installed.canonicalize()?.starts_with(root),
            "An installed bundle path leaves its root"
        );
        let metadata = fs::symlink_metadata(&installed)?;
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            ensure!(metadata.is_dir(), "An installed bundle directory differs");
        } else if kind.is_symlink() {
            let target = entry
                .link_name()?
                .context("The archive link target is absent")?;
            ensure!(
                metadata.file_type().is_symlink() && fs::read_link(&installed)? == target,
                "An installed bundle link differs"
            );
        } else if kind.is_hard_link() {
            let target = entry
                .link_name()?
                .context("The archive link target is absent")?;
            let target = root.join(target.strip_prefix(&prefix)?);
            ensure!(
                metadata.is_file() && hash_file(&installed)? == hash_file(&target)?,
                "An installed bundle hard link differs"
            );
        } else {
            ensure!(
                kind.is_file() && metadata.is_file(),
                "An installed bundle file type differs"
            );
            ensure!(
                metadata.len() == entry.size(),
                "An installed bundle file size differs"
            );
            total = total
                .checked_add(entry.size())
                .context("The expanded archive is too large")?;
            ensure!(
                total <= 2 * 1024 * 1024 * 1024,
                "The expanded archive exceeds its bound"
            );
            let mut digest = blake3::Hasher::new();
            loop {
                let count = entry.read(&mut buffer)?;
                if count == 0 {
                    break;
                }
                digest.update(&buffer[..count]);
            }
            let digest = digest.finalize().to_hex().to_string();
            ensure!(
                hash_file(&installed)? == digest,
                "An installed bundle file differs: {}",
                relative.display()
            );
            members.insert(relative.to_string_lossy().into_owned(), digest);
        }
    }
    ensure!(
        members.contains_key("bin/kani-driver")
            && members.contains_key("bin/kani-compiler")
            && members.contains_key("bin/cbmc"),
        "The authenticated archive lacks verifier binaries"
    );
    Ok(serde_json::json!({
        "archive": archive, "url": pin.url, "sha256": actual, "host": target,
        "kani_commit": pins.kani_commit, "installed_files_blake3": members,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds() -> Bounds {
        serde_json::from_slice(MANIFEST).unwrap()
    }

    fn parsed(outcome: ResultKind, failed_checks: Vec<serde_json::Value>) -> Parsed {
        Parsed {
            outcome,
            checks: 1,
            failed_checks,
            detail: String::new(),
        }
    }

    #[test]
    fn only_the_specific_unwind_failure_matches_the_unwind_control() {
        let bounds = bounds();
        let harness = bounds
            .harnesses
            .iter()
            .find(|h| h.kind == "unwind_control")
            .unwrap();
        let unwind = serde_json::json!({"category": "unwind", "description": "unwinding assertion loop 0", "status": "Failure"});
        assert!(
            harness_report(
                harness,
                parsed(ResultKind::Unverified, vec![unwind.clone()]),
                vec![]
            )
            .matched_expectation
        );
        for failure in [
            vec![],
            vec![
                serde_json::json!({"category": "assertion", "description": harness.name, "status": "Failure"}),
            ],
            vec![
                unwind,
                serde_json::json!({"category": "overflow", "description": "overflow", "status": "Failure"}),
            ],
        ] {
            assert!(
                !harness_report(harness, parsed(ResultKind::Unverified, failure), vec![])
                    .matched_expectation
            );
        }
    }

    #[test]
    fn resources_and_missing_evidence_never_satisfy_controls() {
        let bounds = bounds();
        for harness in &bounds.harnesses {
            for outcome in [
                ResultKind::Timeout,
                ResultKind::StorageLimit,
                ResultKind::OutOfMemory,
                ResultKind::Unavailable,
                ResultKind::Unsupported,
                ResultKind::ToolError,
                ResultKind::MalformedEvidence,
            ] {
                assert!(
                    !harness_report(harness, parsed(outcome, vec![]), vec![]).matched_expectation
                );
            }
        }
    }

    #[test]
    fn lane_success_does_not_relabel_controls_as_proofs() {
        let bounds = bounds();
        for control in bounds
            .harnesses
            .iter()
            .filter(|h| h.kind == "counterexample_control")
        {
            let report =
                harness_report(control, parsed(ResultKind::Counterexample, vec![]), vec![]);
            assert!(report.matched_expectation);
            assert_eq!(report.outcome, ResultKind::Counterexample);
            for outcome in [ResultKind::Proved, ResultKind::Unverified] {
                assert!(
                    !harness_report(control, parsed(outcome, vec![]), vec![]).matched_expectation
                );
            }
        }
        for proof in bounds.harnesses.iter().filter(|h| h.kind == "proof") {
            assert!(
                !harness_report(proof, parsed(ResultKind::Counterexample, vec![]), vec![])
                    .matched_expectation
            );
        }
    }

    #[test]
    fn changed_harness_identity_or_expectation_cannot_pass_policy() {
        let mut changed = bounds();
        changed.harnesses[0].name = changed.harnesses[1].name.clone();
        assert!(validate_bounds(&changed).is_err());
        for index in 0..bounds().harnesses.len() {
            let mut changed = bounds();
            if changed.harnesses[index].kind != "proof" {
                changed.harnesses[index].kind = "proof".into();
                changed.harnesses[index].expected = "proved".into();
                assert!(validate_bounds(&changed).is_err());
            }
        }
    }

    #[test]
    fn structural_and_harness_bounds_reject_changes() {
        for limit in [0, 3, 5, u32::MAX] {
            let mut changed = bounds();
            changed.max_steps = limit;
            assert!(validate_bounds(&changed).is_err());
            let mut changed = bounds();
            changed.max_loop_limit = limit;
            assert!(validate_bounds(&changed).is_err());
        }
        for limit in [0, 4, 15, 17, u32::MAX] {
            let mut changed = bounds();
            changed.max_buffer_words = limit;
            assert!(validate_bounds(&changed).is_err());
        }
        for limit in [0, 16, 31, 33, u32::MAX] {
            let mut changed = bounds();
            changed.max_switch_arms = limit;
            assert!(validate_bounds(&changed).is_err());
        }
        for index in 0..bounds().harnesses.len() {
            for unwind in [0, 1, 3, 5, 7, u32::MAX] {
                let mut changed = bounds();
                changed.harnesses[index].unwind = unwind;
                assert!(validate_bounds(&changed).is_err());
            }
            let mut changed = bounds();
            changed.harnesses[index].unwind = if changed.harnesses[index].unwind == 2 {
                6
            } else {
                2
            };
            assert!(validate_bounds(&changed).is_err());
        }
    }

    #[test]
    fn missing_or_changed_proof_bounds_cannot_pass() {
        let manifest: serde_json::Value = serde_json::from_slice(MANIFEST).unwrap();
        for field in [
            "schema",
            "integer_bits",
            "edition",
            "max_steps",
            "max_loop_limit",
            "max_switch_arms",
            "max_buffer_words",
        ] {
            let mut changed = manifest.clone();
            changed.as_object_mut().unwrap().remove(field);
            assert!(serde_json::from_value::<Bounds>(changed).is_err());
        }
        let mut changed = manifest.clone();
        changed["unwind"] = 2.into();
        assert!(serde_json::from_value::<Bounds>(changed).is_err());
        let mut changed = manifest.clone();
        changed["schema"] = 1.into();
        assert!(validate_bounds(&serde_json::from_value::<Bounds>(changed).unwrap()).is_err());
        for index in 0..bounds().harnesses.len() {
            let mut changed = manifest.clone();
            changed["harnesses"][index]
                .as_object_mut()
                .unwrap()
                .remove("unwind");
            assert!(serde_json::from_value::<Bounds>(changed).is_err());
        }
        let mut changed = bounds();
        changed.harnesses.pop();
        assert!(validate_bounds(&changed).is_err());
    }
}
