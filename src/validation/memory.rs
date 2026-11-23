use super::regression::{
    FailureKind, SourceFailure, assertion_diagnostic, preserves_assertion, preserves_ice,
    save_source_failure,
};
use super::{
    CommonOptions, Compiler, CompilerOptions, Outcome, Session, Toolchain, hash_file,
    process_passed, safe_relative,
};
use crate::process::{OUTPUT_LIMIT, ProcessOutput, ProcessStatus};
use crate::rust_backend::UnavailableTool;
use anyhow::{Context, Result, ensure};
use clap::{Args, ValueEnum};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};

const DETECTOR_ERROR_EXIT_CODE: i32 = 1;
const ASAN_OPTIONS: &str = "halt_on_error=1:abort_on_error=0:detect_leaks=0:exitcode=1";
const PROGRAM_FLAGS: [&str; 2] = ["-Cdebug-assertions=yes", "-Coverflow-checks=yes"];
const INPUT_LIMIT: u64 = 1024 * 1024;
const MAX_MIRI_TARGETS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DetectorMode {
    Miri,
    Address,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MiriBorrowModel {
    #[default]
    Default,
    TreeBorrows,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MiriProvenance {
    #[default]
    Permissive,
    Strict,
}

#[derive(Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    #[command(flatten)]
    pub compiler: CompilerOptions,
    #[arg(long, value_enum, default_value = "miri")]
    pub detector: DetectorMode,
    /// Select an installed, date-pinned nightly toolchain.
    #[arg(long, default_value = crate::PINNED_NIGHTLY)]
    pub detector_toolchain: String,
    /// Use a prepared Miri sysroot without changes to its contents.
    #[arg(long)]
    pub miri_sysroot: Option<PathBuf>,
    /// Select the Miri scheduling seeds. The list must include 0.
    #[arg(long, value_delimiter = ',', default_value = "0")]
    pub miri_seeds: Vec<u64>,
    /// Select the Miri borrow models.
    #[arg(long, value_delimiter = ',', default_value = "default")]
    pub miri_borrow_models: Vec<MiriBorrowModel>,
    /// Select the Miri provenance policies.
    #[arg(long, value_delimiter = ',', default_value = "permissive")]
    pub miri_provenances: Vec<MiriProvenance>,
    /// Select the Miri target triples. The default is the detector host target.
    #[arg(long, value_delimiter = ',')]
    pub miri_targets: Vec<String>,
    #[arg(long)]
    pub candidate_toolchain: Option<String>,
    /// Import a schema-1 JSON manifest with explicit validity contracts.
    #[arg(long)]
    pub case_manifest: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportManifest {
    schema: u32,
    cases: Vec<ImportedCase>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportedCase {
    name: String,
    source: PathBuf,
    expected_stdout: String,
    #[serde(default)]
    target_expected_stdout: BTreeMap<String, String>,
    validity_contract: Option<String>,
}
struct Case {
    name: String,
    source: String,
    origin: String,
    contract: String,
    expected: String,
    target_expected: BTreeMap<String, String>,
    invalid_control: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Validity {
    Unknown,
    DetectorAccepted,
    DetectorRejected,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Verdict {
    Unverified,
    Pass,
    InvalidControlRejected,
    DetectorControlFailed,
    ValidCaseRejected,
    ModelDifference,
    SeedDifference,
    ReferenceInvalid,
    CandidateDefect,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum CellState {
    Completed,
    Unsupported,
    Unattempted,
}

#[derive(Serialize)]
struct SeedCell {
    target: String,
    target_host: bool,
    state: CellState,
    seed: u64,
    borrow_model: MiriBorrowModel,
    provenance: MiriProvenance,
    flags: String,
    validity: Validity,
    outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    replay: Option<PathBuf>,
    detector_execution: Option<ProcessOutput>,
}

#[derive(Serialize)]
struct CaseReport {
    name: String,
    origin: String,
    source: PathBuf,
    source_blake3: String,
    miri_manifest: Option<ArtifactIdentity>,
    validity_contract: String,
    expected_stdout: String,
    expected_stderr: String,
    expected_by_target: BTreeMap<String, String>,
    invalid_control: bool,
    validity: Validity,
    detector_compile: Option<ProcessOutput>,
    detector_execution: Option<ProcessOutput>,
    seed_cells: Vec<SeedCell>,
    reference_compile: Option<ProcessOutput>,
    reference_execution: Option<ProcessOutput>,
    candidate_compile: Option<ProcessOutput>,
    candidate_execution: Option<ProcessOutput>,
    detector_artifact: Option<ArtifactIdentity>,
    reference_artifact: Option<ArtifactIdentity>,
    candidate_artifact: Option<ArtifactIdentity>,
    outcome: Outcome,
    verdict: Verdict,
    compiler_defect: bool,
}
#[derive(Serialize)]
struct ArtifactIdentity {
    path: PathBuf,
    blake3: String,
    bytes: u64,
}

#[derive(Clone, Serialize)]
struct TargetLayout {
    #[serde(skip_serializing_if = "Option::is_none")]
    pointer_width: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    endian: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    data_layout: Option<String>,
}

#[derive(Clone, Serialize)]
struct DetectorTarget {
    triple: String,
    host: bool,
    sysroot: PathBuf,
    libraries: bool,
    layout: TargetLayout,
    #[serde(skip_serializing_if = "Option::is_none")]
    setup: Option<ProcessOutput>,
}

#[derive(Clone, Serialize)]
struct DetectorIdentity {
    mode: DetectorMode,
    toolchain: Toolchain,
    miri: Option<PathBuf>,
    miri_blake3: Option<String>,
    cargo_miri: Option<PathBuf>,
    cargo_miri_blake3: Option<String>,
    targets: Vec<DetectorTarget>,
    flags: Vec<String>,
    runtime_options: Option<String>,
}
#[derive(Serialize)]
struct Report {
    schema: u32,
    area: &'static str,
    request: serde_json::Value,
    limitations: &'static str,
    detector: Option<DetectorIdentity>,
    reference: Option<Toolchain>,
    candidate: Option<Toolchain>,
    cases: Vec<CaseReport>,
    outcome: Outcome,
    error: Option<String>,
    /// The same cause at the top level, where a generic reader looks.
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    passed: bool,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    let mut report = Report {
        schema: 1,
        area: "memory",
        request: serde_json::json!({
            "toolchain": options.common.toolchain,
            "candidate_toolchain": options.candidate_toolchain,
            "backend": options.compiler.backend,
            "detector": options.detector,
            "detector_toolchain": options.detector_toolchain,
            "detector_error_exit_code": DETECTOR_ERROR_EXIT_CODE,
            "miri_sysroot": options.miri_sysroot,
            "miri_seeds": options.miri_seeds,
            "miri_borrow_models": options.miri_borrow_models,
            "miri_provenances": options.miri_provenances,
            "miri_targets": options.miri_targets,
            "case_manifest": options.case_manifest,
            "timeout_ms": options.common.timeout_ms,
            "max_storage_mib": options.common.max_storage_mib,
            "min_free_mib": options.common.min_free_mib,
            "program_flags": PROGRAM_FLAGS,
            "reference_optimization": 0, "candidate_optimization": 2, "edition": "2021"
        }),
        limitations: "Miri screens particular executions under its memory model. It is not an independent oracle for all rustc semantics. AddressSanitizer does not check all alias or type rules. Contracts and exact reference results remain required. Child process bounds are not a security sandbox.",
        detector: None,
        reference: None,
        candidate: None,
        cases: Vec::new(),
        outcome: Outcome::Unverified,
        error: None,
        detail: None,
        passed: false,
    };
    if let Err(error) = execute(&options, &mut session, &mut report) {
        if report.outcome == Outcome::Unverified {
            report.outcome = Outcome::from_error(&error);
        }
        report.error = Some(format!("{error:#}"));
        report.detail = report.error.clone().map(super::sentence);
        report.passed = false;
    }
    session.finish(&report, report.passed)
}

/// A pass names its case count and the identity checks that held, so it is not bare.
fn pass_detail(cases: usize) -> Option<String> {
    if cases == 0 {
        return None;
    }
    let noun = if cases == 1 {
        "memory case"
    } else {
        "memory cases"
    };
    Some(format!(
        "Every one of the {cases} {noun} matched its expected result, and every retained identity held."
    ))
}

fn execute(options: &Options, session: &mut Session, report: &mut Report) -> Result<()> {
    ensure!(
        !options.miri_seeds.is_empty(),
        "The Miri seed list is empty"
    );
    ensure!(
        options.miri_seeds.contains(&0),
        "The Miri seed list must include 0"
    );
    ensure!(
        !options.miri_borrow_models.is_empty(),
        "The Miri borrow-model list is empty"
    );
    ensure!(
        options
            .miri_borrow_models
            .contains(&MiriBorrowModel::Default),
        "The Miri borrow-model list must include default"
    );
    ensure!(
        !options.miri_provenances.is_empty(),
        "The Miri provenance list is empty"
    );
    ensure!(
        options
            .miri_provenances
            .contains(&MiriProvenance::Permissive),
        "The Miri provenance list must include permissive"
    );
    validate_targets(&options.miri_targets)?;
    if options.detector == DetectorMode::Address {
        ensure!(
            options.miri_seeds.len() == 1
                && options.miri_seeds[0] == 0
                && options.miri_borrow_models.len() == 1
                && options.miri_borrow_models[0] == MiriBorrowModel::Default
                && options.miri_provenances.len() == 1
                && options.miri_provenances[0] == MiriProvenance::Permissive
                && options.miri_targets.is_empty(),
            "Miri matrix options apply only to the Miri detector"
        );
    }
    fs::create_dir(session.root.join("tmp"))?;
    let mut cases = builtin_cases();
    if let Some(manifest) = &options.case_manifest {
        ensure!(
            !fs::symlink_metadata(manifest)?.file_type().is_symlink(),
            "A source manifest cannot be a symbolic link"
        );
        let manifest = manifest.canonicalize()?;
        let manifest_root = manifest
            .parent()
            .context("Manifest has no parent directory")?;
        let original = bounded_read(&manifest)?;
        fs::write(session.root.join("import-manifest.json"), &original)?;
        cases.extend(import_cases(manifest_root, &original)?);
    }
    // Imported valid cases must precede the deliberate invalid control.
    cases.sort_by_key(|case| case.invalid_control);
    for (index, case) in cases.iter().enumerate() {
        session.check_storage()?;
        let directory = session.root.join(format!("case-{index:04}"));
        fs::create_dir_all(directory.join("src"))?;
        let source = directory.join("src/main.rs");
        fs::write(&source, &case.source)?;
        let miri_manifest = {
            let path = directory.join("Cargo.toml");
            let contents = format!(
                "[package]\nname = \"memory-case-{index:04}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n"
            );
            fs::write(&path, &contents)?;
            (options.detector == DetectorMode::Miri).then(|| ArtifactIdentity {
                path,
                blake3: blake3::hash(contents.as_bytes()).to_hex().to_string(),
                bytes: contents.len() as u64,
            })
        };
        report.cases.push(CaseReport {
            name: case.name.clone(),
            origin: case.origin.clone(),
            source_blake3: hash_file(&source)?,
            source,
            miri_manifest,
            validity_contract: case.contract.clone(),
            expected_stdout: case.expected.clone(),
            expected_stderr: String::new(),
            expected_by_target: case.target_expected.clone(),
            invalid_control: case.invalid_control,
            seed_cells: Vec::new(),
            validity: Validity::Unknown,
            detector_compile: None,
            detector_execution: None,
            reference_compile: None,
            reference_execution: None,
            candidate_compile: None,
            candidate_execution: None,
            detector_artifact: None,
            reference_artifact: None,
            candidate_artifact: None,
            outcome: Outcome::Unverified,
            verdict: Verdict::Unverified,
            compiler_defect: false,
        });
    }
    let detector = prepare_detector(options, session, report)?;
    report.detector = Some(detector.clone());
    let mut stopped: Option<(String, Outcome)> = None;
    for (index, case) in report.cases.iter_mut().enumerate() {
        screen_case(
            session,
            &detector,
            index,
            case,
            &options.miri_seeds,
            &options.miri_borrow_models,
            &options.miri_provenances,
        )?;
        if matches!(case.outcome, Outcome::Timeout | Outcome::StorageLimit) {
            stopped = Some((case.name.clone(), case.outcome));
            break;
        }
        if case
            .detector_execution
            .as_ref()
            .is_some_and(|output| !detector_output_complete(output))
        {
            case.outcome = Outcome::Unverified;
            case.verdict = Verdict::Unverified;
            report.outcome = Outcome::Unverified;
            report.detail = Some(format!(
                "The memory detector output for {} exceeds the capture limit.",
                case.name
            ));
            return Ok(());
        }
    }
    if let Some((name, outcome)) = stopped {
        for case in &mut report.cases {
            if case.seed_cells.is_empty() {
                fill_unattempted(
                    case,
                    &detector,
                    &options.miri_seeds,
                    &options.miri_borrow_models,
                    &options.miri_provenances,
                    &name,
                );
            }
        }
        report.outcome = outcome;
        report.detail = Some(format!(
            "The memory matrix stopped at {name}. The remaining cells are unattempted."
        ));
        return Ok(());
    }
    let control_passed = report
        .cases
        .iter()
        .filter(|case| case.invalid_control)
        .all(|case| case.verdict == Verdict::InvalidControlRejected);
    if !control_passed {
        let control = report.cases.iter().find(|case| case.invalid_control);
        report.outcome = control.map_or(Outcome::Unverified, |case| case.outcome);
        if let Some(control) = control
            && let Some(output) = &control.detector_execution
            && output.status == ProcessStatus::Failure
            && output.exit_code != Some(DETECTOR_ERROR_EXIT_CODE)
        {
            report.detail = Some(match output.exit_code {
                Some(code) => format!(
                    "The memory detector control {} exited with code {code}. Detector rejection needs exit code {DETECTOR_ERROR_EXIT_CODE}.",
                    control.name
                ),
                None => format!(
                    "The memory detector control {} ended without an exit code. Detector rejection needs exit code {DETECTOR_ERROR_EXIT_CODE}.",
                    control.name
                ),
            });
        }
        return Ok(());
    }
    if !options.miri_targets.is_empty()
        && let Some((case, cell)) = report.cases.iter().find_map(|case| {
            options.miri_targets.iter().find_map(|triple| {
                case.seed_cells
                    .iter()
                    .find(|cell| {
                        &cell.target == triple
                            && cell.seed == 0
                            && cell.borrow_model == MiriBorrowModel::Default
                            && cell.provenance == MiriProvenance::Permissive
                    })
                    .filter(|cell| {
                        if case.invalid_control {
                            cell.validity != Validity::DetectorRejected
                        } else {
                            cell.validity != Validity::DetectorAccepted
                        }
                    })
                    .map(|cell| (case, cell))
            })
        })
    {
        report.outcome = match cell.outcome {
            Outcome::Timeout | Outcome::StorageLimit | Outcome::Unsupported => cell.outcome,
            _ => Outcome::Unverified,
        };
        let cause = cell.note.clone().unwrap_or_else(|| match cell.validity {
            Validity::Unknown => "The target cell has unknown validity.".to_owned(),
            Validity::DetectorAccepted => {
                "The target cell accepted a case that must fail.".to_owned()
            }
            Validity::DetectorRejected => "The target cell rejected a valid case.".to_owned(),
        });
        report.detail = Some(format!(
            "The requested Miri target {} did not pass for {}. {cause}",
            cell.target, case.name
        ));
        return Ok(());
    }
    let reference = Toolchain::resolve(session, &options.common.toolchain)?;
    report.reference = Some(reference.clone());
    let candidate = Compiler::resolve(
        session,
        options
            .candidate_toolchain
            .as_deref()
            .unwrap_or(&options.common.toolchain),
        &options.compiler,
    )?;
    report.candidate = Some(candidate.toolchain.clone());
    if reference.host != candidate.toolchain.host || reference.host != detector.toolchain.host {
        report.outcome = Outcome::Unsupported;
        report.error =
            Some("Detector, reference, and candidate host targets must match".to_owned());
        report.detail = report.error.clone().map(super::sentence);
        return Ok(());
    }
    let detector_evidence = serde_json::json!({
        "identity": detector,
        "program_flags": PROGRAM_FLAGS,
        "setup": detector.targets,
        "control": report.cases.iter().find(|case| case.invalid_control)
    });
    for (index, case) in report.cases.iter_mut().enumerate() {
        if !case.invalid_control && case.validity == Validity::DetectorAccepted {
            verify_detector_identity(&detector, case.outcome)
                .inspect_err(|_| invalidate_identity(case))?;
            compare_native(session, &reference, &candidate, index, case)?;
            if matches!(case.outcome, Outcome::Timeout | Outcome::StorageLimit) {
                break;
            }
            verify_detector_identity(&detector, case.outcome)
                .inspect_err(|_| invalidate_identity(case))?;
            export_failure(
                session,
                &reference,
                &candidate,
                &detector_evidence,
                index,
                case,
            )?;
        }
    }
    for case in &mut report.cases {
        verify_inputs(case)?;
        let result = [
            case.detector_artifact.as_ref(),
            case.reference_artifact.as_ref(),
            case.candidate_artifact.as_ref(),
        ]
        .into_iter()
        .try_for_each(|artifact| verify_artifact(artifact, case.outcome, "memory executable"));
        result.inspect_err(|_| invalidate_identity(case))?;
    }
    report.passed = report
        .cases
        .iter()
        .all(|case| case.outcome == Outcome::Pass);
    if report.passed {
        let result = verify_detector_identity(&detector, Outcome::Pass)
            .and_then(|()| verify_native_compilers(&reference, &candidate, Outcome::Pass));
        result.inspect_err(|_| {
            for case in &mut report.cases {
                invalidate_identity(case);
            }
        })?;
    }
    report.outcome = if report.passed {
        Outcome::Pass
    } else {
        report
            .cases
            .iter()
            .find(|case| case.outcome != Outcome::Pass)
            .map_or(Outcome::Unverified, |case| case.outcome)
    };
    if report.outcome == Outcome::Pass {
        report.detail = pass_detail(report.cases.len());
    }
    if report.outcome == Outcome::Unverified {
        if let Some((case, cell)) = report
            .cases
            .iter()
            .find(|case| case.verdict == Verdict::SeedDifference)
            .and_then(|case| {
                case.seed_cells
                    .iter()
                    .find(|cell| {
                        cell.seed != 0
                            && cell.validity == Validity::DetectorRejected
                            && cell.borrow_model == MiriBorrowModel::Default
                            && cell.provenance == MiriProvenance::Permissive
                    })
                    .map(|cell| (case, cell))
            })
        {
            report.detail = Some(format!(
                "The memory detector recorded a seed difference for {} at seed {}. Replay that seed. The finite matrix is execution screening.",
                case.name, cell.seed
            ));
        } else if let Some(case) = report
            .cases
            .iter()
            .find(|case| case.verdict == Verdict::ModelDifference)
        {
            report.detail = Some(format!(
                "The memory detector recorded a model difference for {}. The finite matrix is execution screening.",
                case.name
            ));
        }
    }
    if report.outcome == Outcome::Unverified
        && let Some(case) = report
            .cases
            .iter()
            .find(|case| case.outcome != Outcome::Pass)
        && let Some(output) = &case.detector_execution
        && (output.stdout_utf8 != Some(true) || output.stderr_utf8 != Some(true))
    {
        report.detail = Some(format!(
            "The memory detector output for {} does not establish the expected UTF-8 text output.",
            case.name
        ));
    }
    Ok(())
}

fn pinned_nightly(name: &str) -> bool {
    let Some(date) = name.strip_prefix("nightly-") else {
        return false;
    };
    date.len() == 10
        && date.bytes().enumerate().all(|(index, byte)| {
            if index == 4 || index == 7 {
                byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        })
}
/// The first error line of a failed process, for a refusal.
fn first_error_line(stderr: &str) -> Option<&str> {
    stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && line.contains("error"))
}

fn missing(detail: impl Into<String>) -> anyhow::Error {
    UnavailableTool {
        tool: "memory detector".to_owned(),
        detail: detail.into(),
    }
    .into()
}
fn prepare_detector(
    options: &Options,
    session: &mut Session,
    report: &mut Report,
) -> Result<DetectorIdentity> {
    if !pinned_nightly(&options.detector_toolchain) {
        report.outcome = Outcome::Unsupported;
        anyhow::bail!(
            "Select a date-pinned nightly detector toolchain, such as {}",
            crate::PINNED_NIGHTLY
        );
    }
    let toolchain = Toolchain::resolve(session, &options.detector_toolchain)?;
    let mut identity = DetectorIdentity {
        mode: options.detector,
        toolchain,
        miri: None,
        miri_blake3: None,
        cargo_miri: None,
        cargo_miri_blake3: None,
        targets: Vec::new(),
        flags: Vec::new(),
        runtime_options: None,
    };
    if options.detector == DetectorMode::Address {
        let host = identity.toolchain.host.clone();
        if !address_target_supported(&host) {
            report.detector = Some(identity);
            report.outcome = Outcome::Unsupported;
            return Err(missing(format!(
                "The address sanitizer does not support the host target {host}"
            )));
        }
        identity.flags = vec![
            "-Zsanitizer=address".to_owned(),
            "-Copt-level=0".to_owned(),
            "-Cdebuginfo=1".to_owned(),
        ];
        identity.flags.extend(PROGRAM_FLAGS.map(str::to_owned));
        identity.runtime_options = Some(ASAN_OPTIONS.to_owned());
        return Ok(identity);
    }
    let miri = identity.toolchain.sysroot.join("bin/miri");
    let cargo_miri = identity.toolchain.sysroot.join("bin/cargo-miri");
    for executable in [&miri, &cargo_miri] {
        if !executable.is_file() {
            report.detector = Some(identity);
            return Err(missing(format!(
                "Missing pinned component {}",
                executable.display()
            )));
        }
    }
    identity.miri_blake3 = Some(hash_file(&miri)?);
    identity.cargo_miri_blake3 = Some(hash_file(&cargo_miri)?);
    identity.miri = Some(miri);
    identity.cargo_miri = Some(cargo_miri);
    identity.flags = vec![miri_flags(
        0,
        MiriBorrowModel::Default,
        MiriProvenance::Permissive,
    )];
    let supplied_sysroot = options
        .miri_sysroot
        .clone()
        .or_else(|| std::env::var_os("MIRI_SYSROOT").map(PathBuf::from));
    let prepared = supplied_sysroot
        .as_ref()
        .map(|path| {
            path.canonicalize().map_err(|error| {
                missing(format!("Cannot resolve the prepared Miri sysroot: {error}"))
            })
        })
        .transpose()?;
    let base_sysroot = prepared
        .clone()
        .unwrap_or_else(|| session.root.join("miri-sysroot"));
    let requested = requested_targets(&options.miri_targets, &identity.toolchain.host);
    let mut targets = Vec::new();
    for triple in requested {
        let host = triple == identity.toolchain.host;
        let libraries = base_sysroot
            .join("lib/rustlib")
            .join(&triple)
            .join("lib")
            .is_dir();
        let layout = target_layout(session, &identity.toolchain, &triple)?;
        targets.push(DetectorTarget {
            triple,
            host,
            sysroot: base_sysroot.clone(),
            libraries,
            layout,
            setup: None,
        });
    }
    identity.targets = targets;
    report.detector = Some(identity.clone());
    if prepared.is_some() {
        if !identity
            .targets
            .iter()
            .any(|target| target.host && target.libraries)
        {
            return Err(missing("The prepared Miri sysroot has no host libraries"));
        }
    } else {
        let library = identity
            .toolchain
            .sysroot
            .join("lib/rustlib/src/rust/library");
        if !library.is_dir() {
            return Err(missing("The pinned Miri toolchain needs rust-src"));
        }
        for index in 0..identity.targets.len() {
            verify_detector_identity(&identity, Outcome::Pass)?;
            let target = identity.targets[index].clone();
            let mut setup = miri_command(
                session,
                &identity,
                &target.sysroot,
                0,
                MiriBorrowModel::Default,
                MiriProvenance::Permissive,
            )?;
            setup.args(["miri", "setup", "--target", &target.triple]);
            setup.env("MIRI_LIB_SRC", &library);
            let output =
                session.run(&format!("memory-miri-setup-{}", target.triple), &mut setup)?;
            let succeeded = process_passed(&output);
            let outcome = Outcome::from_process(&output);
            let failure = first_error_line(&output.stderr).map(str::to_owned);
            identity.targets[index].libraries = succeeded;
            identity.targets[index].setup = Some(output);
            if !succeeded && target.host {
                report.detector = Some(identity.clone());
                report.outcome = if outcome == Outcome::Fail {
                    Outcome::Unavailable
                } else {
                    outcome
                };
                return Err(missing(match failure {
                    Some(line) => format!(
                        "Miri sysroot setup failed for {}: {line}. Inspect detector.targets.",
                        target.triple
                    ),
                    None => format!(
                        "Miri sysroot setup failed for {}. Inspect detector.targets.",
                        target.triple
                    ),
                }));
            }
        }
        verify_detector_identity(&identity, Outcome::Pass)?;
    }
    Ok(identity)
}

fn requested_targets(configured: &[String], host: &str) -> Vec<String> {
    let mut targets = vec![host.to_owned()];
    for target in configured {
        if !targets.contains(target) {
            targets.push(target.clone());
        }
    }
    targets
}

fn validate_targets(configured: &[String]) -> Result<()> {
    ensure!(
        configured.iter().all(|target| !target.trim().is_empty()),
        "The Miri target list contains an empty triple"
    );
    ensure!(
        configured.len() <= MAX_MIRI_TARGETS,
        "The Miri target list holds at most {MAX_MIRI_TARGETS} triples"
    );
    let mut distinct = BTreeSet::new();
    ensure!(
        configured.iter().all(|target| distinct.insert(target)),
        "The Miri target list repeats a target triple"
    );
    Ok(())
}

fn target_layout(
    session: &mut Session,
    toolchain: &Toolchain,
    target: &str,
) -> Result<TargetLayout> {
    let mut cfg = toolchain.rustc_command();
    clean_environment(&mut cfg);
    cfg.args(["--print", "cfg", "--target", target]);
    let cfg_output = session.run(&format!("memory-target-cfg-{target}"), &mut cfg)?;
    let mut spec = toolchain.rustc_command();
    clean_environment(&mut spec);
    spec.args([
        "-Z",
        "unstable-options",
        "--print",
        "target-spec-json",
        "--target",
        target,
    ]);
    let spec_output = session.run(&format!("memory-target-spec-{target}"), &mut spec)?;
    Ok(parse_target_layout(&cfg_output.stdout, &spec_output.stdout))
}

fn parse_target_layout(cfg: &str, spec: &str) -> TargetLayout {
    let mut layout = TargetLayout {
        pointer_width: None,
        endian: None,
        data_layout: None,
    };
    for line in cfg.lines() {
        if let Some(value) = line.strip_prefix("target_pointer_width=\"") {
            layout.pointer_width = value.strip_suffix('"').map(str::to_owned);
        } else if let Some(value) = line.strip_prefix("target_endian=\"") {
            layout.endian = value.strip_suffix('"').map(str::to_owned);
        }
    }
    if let Ok(spec) = serde_json::from_str::<serde_json::Value>(spec) {
        layout.data_layout = spec
            .get("data-layout")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
    }
    layout
}

fn address_target_supported(target: &str) -> bool {
    matches!(
        target,
        "aarch64-apple-darwin"
            | "aarch64-unknown-fuchsia"
            | "aarch64-unknown-linux-gnu"
            | "x86_64-apple-darwin"
            | "x86_64-unknown-fuchsia"
            | "x86_64-unknown-freebsd"
            | "x86_64-unknown-linux-gnu"
    )
}
fn clean_environment(command: &mut Command) {
    for (name, _) in std::env::vars_os() {
        let name = name.to_string_lossy();
        if name.starts_with("CARGO_TARGET_") || name.starts_with("CARGO_PROFILE_") {
            command.env_remove(name.as_ref());
        }
    }
    for variable in [
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "MIRI_BE_RUSTC",
        "MIRI_CALLED_FROM_SETUP",
        "MIRI_CALLED_FROM_RUSTDOC",
        "MIRI_NO_STD",
        "MIRI_LIB_SRC",
    ] {
        command.env_remove(variable);
    }
}
fn detector_tool_path(rustc: &Path) -> Result<std::ffi::OsString> {
    let mut directories = vec![
        rustc
            .parent()
            .context("The detector compiler has no parent directory")?
            .to_path_buf(),
    ];
    for directory in ["/usr/bin", "/bin", "/usr/sbin", "/sbin"] {
        let directory = Path::new(directory);
        if directory.is_dir() {
            directories.push(directory.to_path_buf());
        }
    }
    std::env::join_paths(directories).context("Construct the detector tool PATH")
}

fn miri_flags(seed: u64, model: MiriBorrowModel, provenance: MiriProvenance) -> String {
    let mut flags = format!("-Zmiri-seed={seed} -Zmiri-env-set=COMPILER_LAB_MIRI_SEED={seed}");
    if model == MiriBorrowModel::TreeBorrows {
        flags.push_str(" -Zmiri-tree-borrows");
    }
    if provenance == MiriProvenance::Strict {
        flags.push_str(" -Zmiri-strict-provenance");
    } else {
        flags.push_str(" -Zmiri-permissive-provenance");
    }
    flags
}

fn miri_command(
    session: &Session,
    identity: &DetectorIdentity,
    sysroot: &Path,
    seed: u64,
    model: MiriBorrowModel,
    provenance: MiriProvenance,
) -> Result<Command> {
    let mut command = identity.toolchain.cargo_command();
    clean_environment(&mut command);
    command.env("PATH", detector_tool_path(&identity.toolchain.rustc)?);
    command
        .env("CARGO_HOME", session.root.join("cargo-home"))
        .env("CARGO", &identity.toolchain.cargo)
        .env("RUSTC", &identity.toolchain.rustc);
    command.env(
        "MIRI",
        identity.miri.as_ref().context("Missing Miri identity")?,
    );
    command.env("MIRI_SYSROOT", sysroot);
    command
        .env("MIRIFLAGS", miri_flags(seed, model, provenance))
        .env("CARGO_PROFILE_DEV_DEBUG_ASSERTIONS", "true")
        .env("CARGO_PROFILE_DEV_OVERFLOW_CHECKS", "true")
        .env("CARGO_NET_OFFLINE", "true")
        .env("CARGO_INCREMENTAL", "0");
    command.env("CARGO_TARGET_DIR", session.root.join("miri-target"));
    command.env_remove("RUSTC_BOOTSTRAP");
    command.current_dir(&session.root);
    command_temporary_directory(session, &mut command);
    Ok(command)
}

fn command_temporary_directory(session: &Session, command: &mut Command) {
    let directory = session.root.join("tmp");
    command
        .env("TMPDIR", &directory)
        .env("TMP", &directory)
        .env("TEMP", directory);
}

fn verify_tool_identity(path: &Path, expected: &str, label: &str) -> Result<()> {
    // Preserve tool aliases, as the debugger lane does.
    let metadata = fs::metadata(path).map_err(|error| {
        anyhow::anyhow!("Inspect the frozen {label} at {}: {error}", path.display())
    })?;
    ensure!(
        metadata.is_file(),
        "The frozen {label} must resolve to a regular file: {}",
        path.display()
    );
    let observed = hash_file(path).map_err(|error| {
        anyhow::anyhow!("Read the frozen {label} at {}: {error:#}", path.display())
    })?;
    ensure!(
        observed == expected,
        "The frozen {label} digest differs at {}: expected {expected}, observed {observed}",
        path.display()
    );
    Ok(())
}

fn verify_detector_identity(detector: &DetectorIdentity, outcome: Outcome) -> Result<()> {
    if matches!(outcome, Outcome::Timeout | Outcome::StorageLimit) {
        return Ok(());
    }
    verify_tool_identity(
        &detector.toolchain.rustc,
        &detector.toolchain.rustc_blake3,
        "detector compiler",
    )?;
    if detector.mode == DetectorMode::Miri {
        verify_tool_identity(
            &detector.toolchain.cargo,
            &detector.toolchain.cargo_blake3,
            "detector Cargo",
        )?;
        verify_tool_identity(
            detector
                .miri
                .as_deref()
                .context("The frozen Miri path is absent")?,
            detector
                .miri_blake3
                .as_deref()
                .context("The frozen Miri digest is absent")?,
            "Miri tool",
        )?;
        verify_tool_identity(
            detector
                .cargo_miri
                .as_deref()
                .context("The frozen Cargo Miri path is absent")?,
            detector
                .cargo_miri_blake3
                .as_deref()
                .context("The frozen Cargo Miri digest is absent")?,
            "Cargo Miri tool",
        )?;
    }
    Ok(())
}

fn verify_native_compilers(
    reference: &Toolchain,
    candidate: &Compiler,
    outcome: Outcome,
) -> Result<()> {
    if matches!(outcome, Outcome::Timeout | Outcome::StorageLimit) {
        return Ok(());
    }
    verify_tool_identity(
        &reference.rustc,
        &reference.rustc_blake3,
        "reference compiler",
    )?;
    let toolchain = &candidate.toolchain;
    if toolchain.rustc != reference.rustc || toolchain.rustc_blake3 != reference.rustc_blake3 {
        verify_tool_identity(
            &toolchain.rustc,
            &toolchain.rustc_blake3,
            "candidate compiler",
        )?;
    }
    if let Some(selection) = &candidate.selection {
        verify_tool_identity(
            &selection.backend.path,
            &selection.backend.blake3,
            "candidate codegen backend",
        )?;
        if let Some(library) = &selection.library {
            verify_tool_identity(&library.path, &library.blake3, "candidate codegen library")?;
        }
        for file in &selection.sysroot_files {
            verify_tool_identity(&file.path, &file.blake3, "candidate sysroot library")?;
        }
        verify_sysroot_entries(&selection.sysroot_files)?;
    }
    Ok(())
}

fn verify_sysroot_entries(files: &[crate::codegen::FileIdentity]) -> Result<()> {
    let directory = files
        .first()
        .and_then(|file| file.path.parent())
        .context("The frozen candidate sysroot library directory is absent")?;
    let entries = fs::read_dir(directory).map_err(|error| {
        anyhow::anyhow!(
            "Inspect the frozen candidate sysroot library directory at {}: {error}",
            directory.display()
        )
    })?;
    for entry in entries {
        let entry = entry.map_err(|error| {
            anyhow::anyhow!(
                "Read the frozen candidate sysroot library entry at {}: {error}",
                directory.display()
            )
        })?;
        let name = entry.file_name();
        if matches!(
            Path::new(&name)
                .extension()
                .and_then(|extension| extension.to_str()),
            Some("a" | "dll" | "dylib" | "lib" | "o" | "rlib" | "rmeta" | "so")
        ) {
            // Selection capture sorts all entries from this directory.
            ensure!(
                files
                    .binary_search_by(|file| file.path.file_name().cmp(&Some(name.as_os_str())))
                    .is_ok(),
                "The frozen candidate sysroot has an unrecorded library entry: {}",
                entry.path().display()
            );
        }
    }
    Ok(())
}

fn invalidate_identity(case: &mut CaseReport) {
    case.outcome = Outcome::HarnessError;
    case.validity = Validity::Unknown;
    case.verdict = Verdict::Unverified;
    case.compiler_defect = false;
}

// A lost owned output is a harness failure, not an unavailable tool.
fn record_artifact(path: PathBuf) -> Result<ArtifactIdentity> {
    let metadata = fs::symlink_metadata(&path).map_err(|error| {
        anyhow::anyhow!(
            "Inspect the frozen memory executable at {}: {error}",
            path.display()
        )
    })?;
    ensure!(
        metadata.is_file(),
        "The frozen memory executable must be a regular file: {}",
        path.display()
    );
    let blake3 = hash_file(&path).map_err(|error| {
        anyhow::anyhow!(
            "Read the frozen memory executable at {}: {error:#}",
            path.display()
        )
    })?;
    Ok(ArtifactIdentity {
        path,
        blake3,
        bytes: metadata.len(),
    })
}

fn verify_artifact(
    artifact: Option<&ArtifactIdentity>,
    outcome: Outcome,
    label: &str,
) -> Result<()> {
    if matches!(outcome, Outcome::Timeout | Outcome::StorageLimit) {
        return Ok(());
    }
    let Some(artifact) = artifact else {
        return Ok(());
    };
    let metadata = fs::symlink_metadata(&artifact.path).map_err(|error| {
        anyhow::anyhow!(
            "Inspect the frozen {label} at {}: {error}",
            artifact.path.display()
        )
    })?;
    ensure!(
        metadata.is_file(),
        "The frozen {label} must be a regular file: {}",
        artifact.path.display()
    );
    ensure!(
        metadata.len() == artifact.bytes,
        "The {label} size differs at {}: expected {}, observed {}",
        artifact.path.display(),
        artifact.bytes,
        metadata.len()
    );
    let observed = hash_file(&artifact.path).map_err(|error| {
        anyhow::anyhow!(
            "Read the frozen {label} at {}: {error:#}",
            artifact.path.display()
        )
    })?;
    ensure!(
        observed == artifact.blake3,
        "The {label} digest differs at {}: expected {}, observed {}",
        artifact.path.display(),
        artifact.blake3,
        observed
    );
    Ok(())
}

fn verify_inputs(case: &mut CaseReport) -> Result<()> {
    if matches!(case.outcome, Outcome::Timeout | Outcome::StorageLimit) {
        return Ok(());
    }
    let result: Result<()> = (|| {
        let metadata = fs::symlink_metadata(&case.source).with_context(|| {
            format!(
                "Inspect the frozen memory source at {}",
                case.source.display()
            )
        })?;
        ensure!(
            metadata.is_file() && metadata.len() <= INPUT_LIMIT,
            "The frozen memory source must be a regular file of at most one MiB: {}",
            case.source.display()
        );
        let observed = hash_file(&case.source).with_context(|| {
            format!("Read the frozen memory source at {}", case.source.display())
        })?;
        ensure!(
            observed == case.source_blake3,
            "The memory source digest differs at {}: expected {}, observed {}",
            case.source.display(),
            case.source_blake3,
            observed
        );
        verify_artifact(case.miri_manifest.as_ref(), Outcome::Pass, "Miri manifest")?;
        Ok(())
    })()
    .map_err(|error| {
        anyhow::anyhow!("The frozen memory inputs failed their identity check: {error:#}")
    });
    if result.is_err() {
        invalidate_identity(case);
    }
    result
}

fn screen_case(
    session: &mut Session,
    detector: &DetectorIdentity,
    index: usize,
    case: &mut CaseReport,
    seeds: &[u64],
    models: &[MiriBorrowModel],
    provenances: &[MiriProvenance],
) -> Result<()> {
    verify_inputs(case)?;
    verify_detector_identity(detector, case.outcome).inspect_err(|_| invalidate_identity(case))?;
    let label = format!("memory-{index:04}-detector");
    let directory = case.source.parent().unwrap().parent().unwrap();
    let execution = match detector.mode {
        DetectorMode::Miri => {
            let mut cells = Vec::new();
            let mut compatibility: Option<(String, ProcessOutput)> = None;
            let mut stop: Option<(Outcome, ProcessOutput)> = None;
            'matrix: for target in &detector.targets {
                for seed in seeds {
                    for model in models {
                        for provenance in provenances {
                            let flags = miri_flags(*seed, *model, *provenance);
                            if !target.libraries {
                                let note = match target.setup.as_ref().map(Outcome::from_process) {
                                    Some(outcome) if outcome != Outcome::Pass => format!(
                                        "The Miri sysroot setup for {} ended with {outcome:?}.",
                                        target.triple
                                    ),
                                    _ => format!(
                                        "The prepared Miri sysroot has no {} libraries.",
                                        target.triple
                                    ),
                                };
                                cells.push(unexecuted_cell(
                                    target,
                                    *seed,
                                    *model,
                                    *provenance,
                                    flags,
                                    note,
                                ));
                                continue;
                            }
                            let Some(expected) = target_expectation(case, &target.triple) else {
                                cells.push(unexecuted_cell(
                                    target,
                                    *seed,
                                    *model,
                                    *provenance,
                                    flags,
                                    format!(
                                        "No expected output is recorded for the target {}.",
                                        target.triple
                                    ),
                                ));
                                continue;
                            };
                            let mut command = miri_command(
                                session,
                                detector,
                                &target.sysroot,
                                *seed,
                                *model,
                                *provenance,
                            )?;
                            command.args([
                                "miri",
                                "run",
                                "--offline",
                                "--quiet",
                                "--target",
                                &target.triple,
                            ]);
                            command
                                .arg("--manifest-path")
                                .arg(directory.join("Cargo.toml"));
                            let execution = session.run(
                                &format!(
                                    "{label}-{}-seed-{seed}-{model:?}-{provenance:?}",
                                    target.triple
                                ),
                                &mut command,
                            )?;
                            let validity = detector_validity_with_provenance(
                                detector.mode,
                                *provenance == MiriProvenance::Strict,
                                &execution,
                                expected,
                                case.invalid_control,
                            );
                            let outcome =
                                detector_outcome(&execution, *provenance == MiriProvenance::Strict);
                            let replay = if validity == Validity::DetectorRejected
                                || matches!(
                                    outcome,
                                    Outcome::Fail | Outcome::Timeout | Outcome::StorageLimit
                                ) {
                                let path =
                                    replay_path(index, &target.triple, *seed, *model, *provenance);
                                session.write(
                                    &path,
                                    &serde_json::json!({
                                        "schema": 1,
                                        "area": "memory",
                                        "case": &case.name,
                                        "origin": &case.origin,
                                        "source": &case.source,
                                        "source_blake3": &case.source_blake3,
                                        "miri_manifest": &case.miri_manifest,
                                        "validity_contract": &case.validity_contract,
                                        "expected_stdout": &case.expected_stdout,
                                        "expected_by_target": &case.expected_by_target,
                                        "invalid_control": case.invalid_control,
                                        "target": &target.triple,
                                        "target_host": target.host,
                                        "seed": *seed,
                                        "borrow_model": *model,
                                        "provenance": *provenance,
                                        "flags": &flags,
                                        "validity": validity,
                                        "outcome": outcome,
                                        "detector": detector,
                                        "command": {
                                            "program": &detector.toolchain.cargo,
                                            "toolchain": &detector.toolchain.name,
                                            "arguments": [
                                                "miri", "run", "--offline", "--quiet",
                                                "--target", &target.triple,
                                                "--manifest-path",
                                                directory.join("Cargo.toml").display().to_string(),
                                            ],
                                            "directory": &session.root,
                                            "env": {
                                                "MIRI_SYSROOT": &target.sysroot,
                                                "MIRI": &detector.miri,
                                                "MIRIFLAGS": &flags,
                                                "CARGO_HOME": session.root.join("cargo-home"),
                                                "COMPILER_LAB_MIRI_SEED": *seed,
                                            },
                                        },
                                        "execution": &execution,
                                    }),
                                )?;
                                Some(PathBuf::from(path))
                            } else {
                                None
                            };
                            cells.push(SeedCell {
                                target: target.triple.clone(),
                                target_host: target.host,
                                state: CellState::Completed,
                                seed: *seed,
                                borrow_model: *model,
                                provenance: *provenance,
                                flags,
                                validity,
                                outcome,
                                note: None,
                                replay,
                                detector_execution: Some(execution.clone()),
                            });
                            if target.host
                                && *seed == 0
                                && *model == MiriBorrowModel::Default
                                && *provenance == MiriProvenance::Permissive
                            {
                                compatibility = Some((target.triple.clone(), execution.clone()));
                            }
                            if matches!(outcome, Outcome::Timeout | Outcome::StorageLimit) {
                                stop = Some((outcome, execution));
                                break 'matrix;
                            }
                        }
                    }
                }
            }
            if let Some((outcome, execution)) = stop {
                for target in &detector.targets {
                    for seed in seeds {
                        for model in models {
                            for provenance in provenances {
                                let recorded = cells.iter().any(|cell| {
                                    cell.target == target.triple
                                        && cell.seed == *seed
                                        && cell.borrow_model == *model
                                        && cell.provenance == *provenance
                                });
                                if !recorded {
                                    cells.push(unattempted_cell(
                                        target,
                                        *seed,
                                        *model,
                                        *provenance,
                                        miri_flags(*seed, *model, *provenance),
                                        format!(
                                            "The matrix stopped at {}. This cell is unattempted.",
                                            case.name
                                        ),
                                    ));
                                }
                            }
                        }
                    }
                }
                case.seed_cells = cells;
                case.outcome = outcome;
                case.validity = Validity::Unknown;
                case.verdict = Verdict::Unverified;
                case.detector_execution = Some(execution);
                return Ok(());
            }
            case.seed_cells = cells;
            compatibility.context("The Miri compatibility cell is absent")?
        }
        DetectorMode::Address => {
            let binary = directory.join("address-screen");
            let mut compile = detector.toolchain.rustc_command();
            command_temporary_directory(session, &mut compile);
            clean_environment(&mut compile);
            compile.env_remove("RUSTC_BOOTSTRAP");
            compile.arg(&case.source).args([
                "--edition=2021",
                "--target",
                &detector.toolchain.host,
            ]);
            compile.args(&detector.flags).arg("-o").arg(&binary);
            let output = session.run(&format!("{label}-compile"), &mut compile)?;
            let compiled = process_passed(&output);
            case.outcome = Outcome::from_process(&output);
            case.detector_compile = Some(output);
            verify_inputs(case)?;
            verify_detector_identity(detector, case.outcome)
                .inspect_err(|_| invalidate_identity(case))?;
            if !compiled {
                if case.outcome == Outcome::Fail {
                    case.outcome = Outcome::Unsupported;
                }
                return Ok(());
            }
            let artifact = record_artifact(binary).inspect_err(|_| invalidate_identity(case))?;
            let mut run = Command::new(&artifact.path);
            case.detector_artifact = Some(artifact);
            command_temporary_directory(session, &mut run);
            run.env("ASAN_OPTIONS", ASAN_OPTIONS);
            let execution = session.run(&format!("{label}-run"), &mut run)?;
            (detector.toolchain.host.clone(), execution)
        }
    };
    let (compatibility_target, execution) = execution;
    let expected = target_expectation(case, &compatibility_target)
        .unwrap_or_default()
        .to_owned();
    case.validity = detector_validity(detector.mode, &execution, &expected, case.invalid_control);
    case.outcome = detector_outcome(&execution, false);
    case.detector_execution = Some(execution);
    verify_inputs(case)?;
    verify_detector_identity(detector, case.outcome).inspect_err(|_| invalidate_identity(case))?;
    verify_artifact(
        case.detector_artifact.as_ref(),
        case.outcome,
        "memory executable",
    )
    .inspect_err(|_| invalidate_identity(case))?;
    if case.invalid_control {
        if case.validity == Validity::DetectorRejected {
            case.verdict = Verdict::InvalidControlRejected;
            case.outcome = Outcome::Pass;
        } else {
            case.verdict = Verdict::DetectorControlFailed;
            if case.outcome == Outcome::Pass {
                case.outcome = Outcome::Unverified;
            }
        }
    } else if case.validity == Validity::DetectorRejected {
        case.verdict = Verdict::ValidCaseRejected;
        case.outcome = Outcome::Unverified;
    } else if matches!(case.outcome, Outcome::Pass | Outcome::Fail) {
        case.outcome = Outcome::Unverified;
    }
    if detector.mode == DetectorMode::Miri {
        let mut seed_difference = false;
        let mut model_difference = false;
        for cell in case.seed_cells.iter().filter(|cell| {
            cell.seed != 0
                || cell.borrow_model != MiriBorrowModel::Default
                || cell.provenance != MiriProvenance::Permissive
        }) {
            if case.invalid_control && cell.validity != Validity::DetectorRejected {
                case.verdict = Verdict::DetectorControlFailed;
                if cell.outcome == Outcome::Pass {
                    case.outcome = Outcome::Unverified;
                }
            } else if !case.invalid_control && cell.validity == Validity::DetectorRejected {
                let compatibility_rejected = case.seed_cells.iter().any(|other| {
                    other.target == cell.target
                        && other.seed == 0
                        && other.borrow_model == MiriBorrowModel::Default
                        && other.provenance == MiriProvenance::Permissive
                        && other.validity == Validity::DetectorRejected
                });
                let baseline_accepted = case.seed_cells.iter().any(|other| {
                    other.target == cell.target
                        && other.seed == 0
                        && other.borrow_model == cell.borrow_model
                        && other.provenance == cell.provenance
                        && other.validity != Validity::DetectorRejected
                });
                if cell.seed != 0 && baseline_accepted && !compatibility_rejected {
                    seed_difference = true;
                } else if cell.borrow_model != MiriBorrowModel::Default
                    || cell.provenance != MiriProvenance::Permissive
                {
                    model_difference = true;
                } else {
                    case.verdict = Verdict::ValidCaseRejected;
                }
                case.outcome = Outcome::Unverified;
            }
        }
        if seed_difference {
            case.verdict = Verdict::SeedDifference;
        } else if model_difference && case.verdict != Verdict::ValidCaseRejected {
            case.verdict = Verdict::ModelDifference;
        }
    }
    Ok(())
}
fn unexecuted_cell(
    target: &DetectorTarget,
    seed: u64,
    borrow_model: MiriBorrowModel,
    provenance: MiriProvenance,
    flags: String,
    note: String,
) -> SeedCell {
    SeedCell {
        target: target.triple.clone(),
        target_host: target.host,
        state: CellState::Unsupported,
        seed,
        borrow_model,
        provenance,
        flags,
        validity: Validity::Unknown,
        outcome: Outcome::Unsupported,
        note: Some(note),
        replay: None,
        detector_execution: None,
    }
}

fn unattempted_cell(
    target: &DetectorTarget,
    seed: u64,
    borrow_model: MiriBorrowModel,
    provenance: MiriProvenance,
    flags: String,
    note: String,
) -> SeedCell {
    SeedCell {
        target: target.triple.clone(),
        target_host: target.host,
        state: CellState::Unattempted,
        seed,
        borrow_model,
        provenance,
        flags,
        validity: Validity::Unknown,
        outcome: Outcome::Unverified,
        note: Some(note),
        replay: None,
        detector_execution: None,
    }
}

fn fill_unattempted(
    case: &mut CaseReport,
    detector: &DetectorIdentity,
    seeds: &[u64],
    models: &[MiriBorrowModel],
    provenances: &[MiriProvenance],
    stop: &str,
) {
    if detector.mode != DetectorMode::Miri {
        return;
    }
    for target in &detector.targets {
        for seed in seeds {
            for model in models {
                for provenance in provenances {
                    case.seed_cells.push(unattempted_cell(
                        target,
                        *seed,
                        *model,
                        *provenance,
                        miri_flags(*seed, *model, *provenance),
                        format!("The matrix stopped at {stop}. This cell is unattempted."),
                    ));
                }
            }
        }
    }
}

fn replay_path(
    index: usize,
    target: &str,
    seed: u64,
    model: MiriBorrowModel,
    provenance: MiriProvenance,
) -> String {
    let target: String = target
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect();
    format!("replay/{index:04}-{target}-seed-{seed}-{model:?}-{provenance:?}.json")
}

fn target_expectation<'a>(case: &'a CaseReport, target: &str) -> Option<&'a str> {
    recorded_expectation(&case.expected_by_target, &case.expected_stdout, target)
}

fn recorded_expectation<'a>(
    by_target: &'a BTreeMap<String, String>,
    fallback: &'a str,
    target: &str,
) -> Option<&'a str> {
    if by_target.is_empty() {
        Some(fallback)
    } else {
        by_target.get(target).map(String::as_str)
    }
}

fn detector_output_complete(output: &ProcessOutput) -> bool {
    output.stdout.len() <= OUTPUT_LIMIT && output.stderr.len() <= OUTPUT_LIMIT
}

fn detector_validity(
    mode: DetectorMode,
    output: &ProcessOutput,
    expected: &str,
    invalid: bool,
) -> Validity {
    detector_validity_with_provenance(mode, false, output, expected, invalid)
}

fn detector_validity_with_provenance(
    mode: DetectorMode,
    strict_provenance: bool,
    output: &ProcessOutput,
    expected: &str,
    invalid: bool,
) -> Validity {
    if !detector_output_complete(output) {
        return Validity::Unknown;
    }
    if process_passed(output)
        && output.stderr_matches("")
        && (invalid || output.stdout_matches(expected))
    {
        return Validity::DetectorAccepted;
    }
    if output.status != ProcessStatus::Failure || output.exit_code != Some(DETECTOR_ERROR_EXIT_CODE)
    {
        return Validity::Unknown;
    }
    let diagnostic = match mode {
        DetectorMode::Miri => {
            output.stderr.contains("error: Undefined Behavior")
                || (strict_provenance && provenance_rejection(&output.stderr))
        }
        DetectorMode::Address => {
            output.stderr.contains("ERROR: AddressSanitizer:")
                && output.stderr.contains("heap-buffer-overflow")
        }
    };
    if diagnostic {
        Validity::DetectorRejected
    } else {
        Validity::Unknown
    }
}

fn provenance_rejection(stderr: &str) -> bool {
    stderr.contains("error: unsupported operation")
        && stderr.contains("integer-to-pointer casts")
        && stderr.contains("strict-provenance")
}

fn detector_outcome(output: &ProcessOutput, strict_provenance: bool) -> Outcome {
    let mut outcome = Outcome::from_process(output);
    if outcome == Outcome::Fail
        && output.stderr.contains("unsupported operation")
        && !(strict_provenance && provenance_rejection(&output.stderr))
    {
        outcome = Outcome::Unsupported;
    }
    outcome
}
fn exact_result(output: &ProcessOutput, expected: &str) -> bool {
    process_passed(output) && output.stdout_matches(expected) && output.stderr_matches("")
}
fn native_verdict(validity: Validity, reference_ok: bool, candidate_ok: bool) -> Verdict {
    if validity != Validity::DetectorAccepted {
        Verdict::Unverified
    } else if !reference_ok {
        Verdict::ReferenceInvalid
    } else if !candidate_ok {
        Verdict::CandidateDefect
    } else {
        Verdict::Pass
    }
}
fn compare_native(
    session: &mut Session,
    reference: &Toolchain,
    candidate: &Compiler,
    index: usize,
    case: &mut CaseReport,
) -> Result<()> {
    verify_inputs(case)?;
    verify_native_compilers(reference, candidate, case.outcome)
        .inspect_err(|_| invalidate_identity(case))?;
    let expected = target_expectation(case, &reference.host)
        .unwrap_or_default()
        .to_owned();
    let reference_binary = case
        .source
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("reference");
    let mut compile = reference.rustc_command();
    command_temporary_directory(session, &mut compile);
    clean_environment(&mut compile);
    compile.env_remove("RUSTC_BOOTSTRAP");
    compile.arg(&case.source).args([
        "--edition=2021",
        "-Copt-level=0",
        "--target",
        &reference.host,
    ]);
    compile.args(PROGRAM_FLAGS);
    compile.arg("-o").arg(&reference_binary);
    let output = session.run(
        &format!("memory-{index:04}-reference-compile"),
        &mut compile,
    )?;
    let compiled = process_passed(&output);
    case.outcome = Outcome::from_process(&output);
    case.reference_compile = Some(output);
    verify_inputs(case)?;
    verify_native_compilers(reference, candidate, case.outcome)
        .inspect_err(|_| invalidate_identity(case))?;
    let reference_ok = if compiled {
        let artifact =
            record_artifact(reference_binary).inspect_err(|_| invalidate_identity(case))?;
        let mut command = Command::new(&artifact.path);
        case.reference_artifact = Some(artifact);
        command_temporary_directory(session, &mut command);
        let output = session.run(&format!("memory-{index:04}-reference-run"), &mut command)?;
        let valid = exact_result(&output, &expected);
        case.outcome = Outcome::from_process(&output);
        case.reference_execution = Some(output);
        verify_inputs(case)?;
        verify_native_compilers(reference, candidate, case.outcome)
            .inspect_err(|_| invalidate_identity(case))?;
        verify_artifact(
            case.reference_artifact.as_ref(),
            case.outcome,
            "memory executable",
        )
        .inspect_err(|_| invalidate_identity(case))?;
        valid
    } else {
        false
    };
    if !reference_ok {
        case.verdict = native_verdict(case.validity, false, false);
        if matches!(case.outcome, Outcome::Pass | Outcome::Fail) {
            case.outcome = Outcome::Unverified;
        }
        return Ok(());
    }
    let binary = case
        .source
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("candidate");
    let mut compile = candidate.command(2)?;
    command_temporary_directory(session, &mut compile);
    // Keep backend environment settings from the shared compiler command.
    compile
        .arg(&case.source)
        .args(["--edition=2021", "--target", &reference.host]);
    compile.args(PROGRAM_FLAGS);
    compile.arg("-o").arg(&binary);
    let output = session.run(
        &format!("memory-{index:04}-candidate-compile"),
        &mut compile,
    )?;
    let compiled = process_passed(&output);
    case.outcome = Outcome::from_process(&output);
    case.candidate_compile = Some(output);
    verify_inputs(case)?;
    verify_native_compilers(reference, candidate, case.outcome)
        .inspect_err(|_| invalidate_identity(case))?;
    let candidate_ok = if compiled {
        let artifact = record_artifact(binary).inspect_err(|_| invalidate_identity(case))?;
        let mut command = Command::new(&artifact.path);
        case.candidate_artifact = Some(artifact);
        command_temporary_directory(session, &mut command);
        let output = session.run(&format!("memory-{index:04}-candidate-run"), &mut command)?;
        let valid = exact_result(&output, &expected);
        case.outcome = Outcome::from_process(&output);
        case.candidate_execution = Some(output);
        verify_inputs(case)?;
        verify_native_compilers(reference, candidate, case.outcome)
            .inspect_err(|_| invalidate_identity(case))?;
        verify_artifact(
            case.candidate_artifact.as_ref(),
            case.outcome,
            "memory executable",
        )
        .inspect_err(|_| invalidate_identity(case))?;
        valid
    } else {
        false
    };
    if matches!(case.outcome, Outcome::Timeout | Outcome::StorageLimit) {
        case.verdict = Verdict::Unverified;
        return Ok(());
    }
    if candidate_ok
        && matches!(
            case.verdict,
            Verdict::ModelDifference | Verdict::SeedDifference
        )
    {
        case.outcome = Outcome::Unverified;
        return Ok(());
    }
    case.verdict = native_verdict(case.validity, true, candidate_ok);
    case.compiler_defect = case.verdict == Verdict::CandidateDefect;
    case.outcome = if candidate_ok {
        Outcome::Pass
    } else {
        Outcome::Fail
    };
    Ok(())
}

fn export_failure(
    session: &Session,
    reference: &Toolchain,
    candidate: &Compiler,
    detector: &serde_json::Value,
    index: usize,
    case: &CaseReport,
) -> Result<()> {
    let Some((kind, diagnostic, expected_exit)) = export_kind(case, &reference.host) else {
        return Ok(());
    };
    let command = candidate.command(2)?;
    let mut rustc_args = command
        .get_args()
        .map(|argument| {
            argument
                .to_str()
                .map(str::to_owned)
                .context("Compiler arguments must use UTF-8")
        })
        .collect::<Result<Vec<_>>>()?;
    rustc_args.extend([
        "--edition=2021".to_owned(),
        "--target".to_owned(),
        reference.host.clone(),
    ]);
    rustc_args.extend(PROGRAM_FLAGS.map(str::to_owned));
    let mut commands = Vec::new();
    let prefix = format!("memory-{index:04}-");
    for entry in fs::read_dir(session.root.join("commands"))? {
        let entry = entry?;
        let name = entry.file_name();
        if !name.to_string_lossy().contains(&prefix) {
            continue;
        }
        let command: serde_json::Value =
            serde_json::from_slice(&fs::read(entry.path().join("command.json"))?)?;
        let process: serde_json::Value =
            serde_json::from_slice(&fs::read(entry.path().join("process.json"))?)?;
        commands.push(serde_json::json!({"archive": name, "command": command, "process": process}));
    }
    let compiler_identity = serde_json::from_slice(&fs::read(session.root.join("compiler.json"))?)?;
    let failure = SourceFailure {
        schema: 1,
        source: PathBuf::from("src/main.rs"),
        source_blake3: case.source_blake3.clone(),
        rustc_args,
        kind,
        diagnostic,
        expected_exit,
        toolchain: candidate.toolchain.name.clone(),
        compiler_identity,
        commands: serde_json::json!(commands),
        source_origin: serde_json::json!({
            "area": "memory", "case": case, "detector": detector, "reference": reference,
            "detector_control_rejected": true
        }),
        fuzzer_origin: serde_json::Value::Null,
        eligibility: Outcome::Pass,
        reference_outcome: Some(Outcome::Pass),
        build: case
            .candidate_compile
            .as_ref()
            .context("Missing candidate build evidence")?
            .clone(),
        execution: case.candidate_execution.clone(),
    };
    save_source_failure(
        session,
        &PathBuf::from(format!("case-{index:04}")),
        &failure,
    )
}

fn export_kind(case: &CaseReport, host: &str) -> Option<(FailureKind, String, Option<i32>)> {
    let expected = target_expectation(case, host)?;
    if case.invalid_control
        || case.validity != Validity::DetectorAccepted
        || case.outcome != Outcome::Fail
        || !case.compiler_defect
        || !process_passed(case.reference_compile.as_ref()?)
        || !exact_result(case.reference_execution.as_ref()?, expected)
    {
        return None;
    }
    let build = case.candidate_compile.as_ref()?;
    if preserves_ice(build, &build.stderr, None) {
        return Some((FailureKind::Ice, build.stderr.clone(), build.exit_code));
    }
    let execution = case.candidate_execution.as_ref()?;
    let diagnostic = assertion_diagnostic(&execution.stderr)?;
    if preserves_assertion(build, execution, &diagnostic, execution.exit_code) {
        Some((FailureKind::Assertion, diagnostic, execution.exit_code))
    } else {
        None
    }
}

fn builtin_cases() -> Vec<Case> {
    let fixtures = [
        (
            "heap_slice",
            include_str!("memory_fixtures/heap_slice.rs"),
            "44:13:17\n",
            "All slice indices are in bounds. The slice copy has equal lengths. Integer sums do not overflow.",
        ),
        (
            "pointer_allocation",
            include_str!("memory_fixtures/pointer_allocation.rs"),
            "10:20:27:12\n",
            "Pointer offsets 0 through 3 remain in one live, aligned allocation of initialized i64 values. No reference overlaps a write.",
        ),
        (
            "alias_safe",
            include_str!("memory_fixtures/alias_safe.rs"),
            "12:2:3:6\n",
            "Mutable slices are disjoint. The later mutable borrow ends before shared reads. All arithmetic remains in range.",
        ),
        (
            "destructor_move",
            include_str!("memory_fixtures/destructor_move.rs"),
            "2:1:2\n",
            "Each Item has one owner. Moves do not invoke Drop. Explicit drops append IDs 1 and 2 exactly once. RefCell borrows do not overlap.",
        ),
        (
            "provenance_safe",
            include_str!("memory_fixtures/provenance_safe.rs"),
            "13\n",
            "Pointer offsets stay in bounds. map_addr preserves provenance. The case passes under permissive and strict provenance.",
        ),
        (
            "provenance_int_to_pointer",
            include_str!("memory_fixtures/provenance_int_to_pointer.rs"),
            "4096\n",
            "Permissive provenance accepts the integer-to-pointer cast. Strict provenance rejects the cast. The strict rejection is a provenance control, not a compiler defect.",
        ),
        (
            "alias_model_write",
            include_str!("memory_fixtures/alias_model_write.rs"),
            "1:2\n",
            "The second raw write follows a shared reborrow. Stacked Borrows accepts it. Tree Borrows rejects it. The rejection is a model difference, not a compiler defect.",
        ),
        (
            "seed_address_control",
            include_str!("memory_fixtures/seed_address_control.rs"),
            "safe\n",
            "Seed 0 takes the safe path. A nonzero seed branches on one allocation address bit. The unsafe path reads past the allocation. The rejection is a seed difference, not a compiler defect.",
        ),
    ];
    let mut cases: Vec<_> = fixtures
        .into_iter()
        .map(|(name, source, expected, contract)| Case {
            name: name.to_owned(),
            source: source.to_owned(),
            origin: format!("builtin:{name}"),
            contract: contract.to_owned(),
            expected: expected.to_owned(),
            target_expected: BTreeMap::new(),
            invalid_control: false,
        })
        .collect();
    cases.push(Case {
        name: "target_layout".to_owned(),
        source: include_str!("memory_fixtures/target_layout.rs").to_owned(),
        origin: "builtin:target_layout".to_owned(),
        contract: "The program prints pointer width and target endianness. Each selected target has its own expected line.".to_owned(),
        expected: String::new(),
        target_expected: layout_expectations(),
        invalid_control: false,
    });
    cases.push(Case {
        name: "invalid_heap_control".to_owned(), source: include_str!("memory_fixtures/invalid_heap.rs").to_owned(),
        origin: "builtin:invalid_heap_control".to_owned(),
        contract: "Deliberately invalid. A volatile u64 read starts one element beyond a two-element heap allocation. Use only as a detector control. Never compare native compiler results.".to_owned(),
        expected: String::new(), target_expected: BTreeMap::new(), invalid_control: true,
    });
    cases
}

fn layout_expectations() -> BTreeMap<String, String> {
    [
        ("aarch64-apple-darwin", "64:little\n"),
        ("aarch64-unknown-linux-gnu", "64:little\n"),
        ("x86_64-apple-darwin", "64:little\n"),
        ("x86_64-unknown-linux-gnu", "64:little\n"),
        ("i686-unknown-linux-gnu", "32:little\n"),
        ("wasm32-unknown-unknown", "32:little\n"),
        ("powerpc64-unknown-linux-gnu", "64:big\n"),
        ("s390x-unknown-linux-gnu", "64:big\n"),
    ]
    .into_iter()
    .map(|(target, expected)| (target.to_owned(), expected.to_owned()))
    .collect()
}
fn bounded_read(path: &Path) -> Result<String> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .with_context(|| format!("Cannot read {}", path.display()))?;
    let metadata = file
        .metadata()
        .with_context(|| format!("Inspect the memory input at {}", path.display()))?;
    ensure!(
        metadata.is_file() && metadata.len() <= INPUT_LIMIT,
        "Input must be a regular file of at most one MiB: {}",
        path.display()
    );
    bounded_contents(file, metadata.len() as usize)
        .with_context(|| format!("Cannot read {}", path.display()))
}

fn bounded_contents(input: impl Read, capacity: usize) -> Result<String> {
    let mut bytes = Vec::with_capacity(capacity + 1);
    input.take(INPUT_LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= INPUT_LIMIT, "Input exceeds one MiB");
    String::from_utf8(bytes).context("The memory input is not valid UTF-8")
}

// Decode retained bytes relative to their resolved manifest directory.
fn import_cases(root: &Path, contents: &str) -> Result<Vec<Case>> {
    let manifest: ImportManifest = serde_json::from_str(contents)?;
    ensure!(
        manifest.schema == 1,
        "The source manifest must use schema 1"
    );
    ensure!(
        !manifest.cases.is_empty() && manifest.cases.len() <= 256,
        "The manifest must contain 1 to 256 cases"
    );
    manifest
        .cases
        .into_iter()
        .map(|case| {
            ensure!(
                !case.name.trim().is_empty(),
                "Each imported case needs a name"
            );
            let contract = case
                .validity_contract
                .filter(|value| !value.trim().is_empty())
                .context("Reject imported unsafe cases without a validity contract")?;
            safe_relative(&case.source)?;
            let mut source = root.to_path_buf();
            for component in case.source.components() {
                source.push(component);
                ensure!(
                    !fs::symlink_metadata(&source)?.file_type().is_symlink(),
                    "Imported sources cannot traverse symbolic links"
                );
            }
            let source = source.canonicalize()?;
            ensure!(
                source.starts_with(root),
                "Imported source escapes its manifest directory"
            );
            Ok(Case {
                name: case.name,
                source: bounded_read(&source)?,
                origin: source.display().to_string(),
                contract,
                expected: case.expected_stdout,
                target_expected: case.target_expected_stdout,
                invalid_control: false,
            })
        })
        .collect()
}

/// The refusal quotes the first error line of the failed setup.
#[test]
fn the_first_error_line_names_the_setup_failure() {
    assert_eq!(
        first_error_line("Preparing a sysroot\nerror: no matching package\nnote: offline"),
        Some("error: no matching package")
    );
    assert_eq!(first_error_line("\n\n"), None);
    assert_eq!(first_error_line("Preparing a sysroot"), None);
}

#[cfg(test)]
mod tests {
    use super::*;
    fn output(status: ProcessStatus, stderr: &str) -> ProcessOutput {
        ProcessOutput {
            termination: crate::process::ProcessTermination::unknown(
                crate::process::UnknownTermination::Unavailable,
            ),
            status,
            exit_code: Some(1),
            stdout: String::new(),
            stderr: stderr.to_owned(),
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
            peak_group_rss_bytes: None,
            elapsed_ms: 1,
        }
    }

    #[test]
    fn the_target_list_defaults_to_the_host() {
        assert_eq!(
            requested_targets(&[], "aarch64-apple-darwin"),
            vec!["aarch64-apple-darwin".to_owned()]
        );
        let configured = vec![
            "wasm32-unknown-unknown".to_owned(),
            "s390x-unknown-linux-gnu".to_owned(),
        ];
        assert_eq!(
            requested_targets(&configured, "host"),
            vec![
                "host".to_owned(),
                "wasm32-unknown-unknown".to_owned(),
                "s390x-unknown-linux-gnu".to_owned(),
            ]
        );
    }

    #[test]
    fn the_target_list_refuses_empty_repeated_and_oversized_values() {
        assert!(validate_targets(&[String::new()]).is_err());
        assert!(validate_targets(&["a".to_owned(), "a".to_owned()]).is_err());
        let oversized: Vec<_> = (0..=MAX_MIRI_TARGETS)
            .map(|index| format!("target-{index}"))
            .collect();
        assert!(validate_targets(&oversized).is_err());
        assert!(validate_targets(&["a".to_owned(), "b".to_owned()]).is_ok());
    }

    #[test]
    fn a_target_case_uses_its_recorded_line_or_the_shared_line() {
        let empty = BTreeMap::new();
        assert_eq!(
            recorded_expectation(&empty, "42\n", "s390x-unknown-linux-gnu"),
            Some("42\n")
        );
        let mut by_target = BTreeMap::new();
        by_target.insert(
            "wasm32-unknown-unknown".to_owned(),
            "32:little\n".to_owned(),
        );
        assert_eq!(
            recorded_expectation(&by_target, "", "wasm32-unknown-unknown"),
            Some("32:little\n")
        );
        assert_eq!(
            recorded_expectation(&by_target, "", "s390x-unknown-linux-gnu"),
            None
        );
    }

    #[test]
    fn the_target_layout_fixture_names_width_and_endian() {
        let expectations = layout_expectations();
        assert_eq!(
            expectations
                .get("wasm32-unknown-unknown")
                .map(String::as_str),
            Some("32:little\n")
        );
        assert_eq!(
            expectations
                .get("s390x-unknown-linux-gnu")
                .map(String::as_str),
            Some("64:big\n")
        );
        assert_eq!(
            expectations.get("aarch64-apple-darwin").map(String::as_str),
            Some("64:little\n")
        );
    }

    #[test]
    fn imports_read_target_expectations() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("case.rs"), "fn main() {}\n").unwrap();
        fs::write(
            directory.path().join("manifest.json"),
            r#"{"schema":1,"cases":[{"name":"layout","source":"case.rs","expected_stdout":"64:little\n","target_expected_stdout":{"wasm32-unknown-unknown":"32:little\n"},"validity_contract":"The program prints defined layout values."}]}"#,
        )
        .unwrap();
        let root = directory.path().canonicalize().unwrap();
        let captured = bounded_read(&root.join("manifest.json")).unwrap();
        let cases = import_cases(&root, &captured).unwrap();
        assert_eq!(
            cases[0]
                .target_expected
                .get("wasm32-unknown-unknown")
                .map(String::as_str),
            Some("32:little\n")
        );
    }

    #[test]
    fn target_layout_names_width_endian_and_data_layout() {
        let layout = parse_target_layout(
            "target_endian=\"big\"\ntarget_pointer_width=\"64\"\n",
            r#"{"data-layout":"E-m:e-i64:64-n32:64"}"#,
        );
        assert_eq!(layout.pointer_width.as_deref(), Some("64"));
        assert_eq!(layout.endian.as_deref(), Some("big"));
        assert_eq!(layout.data_layout.as_deref(), Some("E-m:e-i64:64-n32:64"));
    }

    #[test]
    fn replay_paths_stay_inside_the_run() {
        let path = replay_path(
            3,
            "../../host target",
            9,
            MiriBorrowModel::TreeBorrows,
            MiriProvenance::Strict,
        );
        assert!(path.starts_with("replay/"));
        assert!(!path.contains(".."));
        assert!(path.contains("seed-9"));
        assert!(path.contains("TreeBorrows"));
        assert!(path.contains("Strict"));
        assert!(
            Path::new(&path)
                .components()
                .all(|component| matches!(component, std::path::Component::Normal(_)))
        );
    }

    #[test]
    fn unattempted_cells_do_not_claim_detector_evidence() {
        let target = DetectorTarget {
            triple: "aarch64-apple-darwin".to_owned(),
            host: true,
            sysroot: PathBuf::from("/tmp/sysroot"),
            libraries: true,
            layout: TargetLayout {
                pointer_width: Some("64".to_owned()),
                endian: Some("little".to_owned()),
                data_layout: None,
            },
            setup: None,
        };
        let cell = unattempted_cell(
            &target,
            3,
            MiriBorrowModel::Default,
            MiriProvenance::Permissive,
            miri_flags(3, MiriBorrowModel::Default, MiriProvenance::Permissive),
            "The matrix stopped at case.".to_owned(),
        );
        assert_eq!(cell.state, CellState::Unattempted);
        assert_eq!(cell.outcome, Outcome::Unverified);
        assert!(cell.detector_execution.is_none());
    }

    #[test]
    fn miri_flags_name_the_seed_for_replay() {
        let flags = miri_flags(7, MiriBorrowModel::Default, MiriProvenance::Permissive);
        assert!(flags.contains("-Zmiri-seed=7"));
        assert!(flags.contains("-Zmiri-env-set=COMPILER_LAB_MIRI_SEED=7"));
        assert!(flags.contains("-Zmiri-permissive-provenance"));
    }

    #[test]
    fn strict_provenance_rejects_only_the_int_to_pointer_cast() {
        let rejected = output(
            ProcessStatus::Failure,
            "error: unsupported operation: integer-to-pointer casts and `ptr::with_exposed_provenance` are not supported with `-Zmiri-strict-provenance`",
        );
        assert_eq!(
            detector_validity_with_provenance(DetectorMode::Miri, true, &rejected, "4096\n", false,),
            Validity::DetectorRejected
        );
        assert_eq!(
            detector_validity_with_provenance(
                DetectorMode::Miri,
                false,
                &rejected,
                "4096\n",
                false,
            ),
            Validity::Unknown
        );
        assert_eq!(detector_outcome(&rejected, true), Outcome::Fail);
        assert_eq!(detector_outcome(&rejected, false), Outcome::Unsupported);
    }

    #[test]
    fn invalid_control_needs_a_detector_diagnostic() {
        let rejected = output(
            ProcessStatus::Failure,
            "error: Undefined Behavior: out-of-bounds pointer use",
        );
        assert_eq!(
            detector_validity(DetectorMode::Miri, &rejected, "", true),
            Validity::DetectorRejected
        );
        let panic = output(ProcessStatus::Failure, "thread 'main' panicked");
        assert_eq!(
            detector_validity(DetectorMode::Miri, &panic, "", true),
            Validity::Unknown
        );
        let timeout = output(ProcessStatus::Timeout, "error: Undefined Behavior");
        assert_eq!(
            detector_validity(DetectorMode::Miri, &timeout, "", true),
            Validity::Unknown
        );
        let asan = output(
            ProcessStatus::Failure,
            "ERROR: AddressSanitizer: heap-buffer-overflow",
        );
        assert_eq!(
            detector_validity(DetectorMode::Address, &asan, "", true),
            Validity::DetectorRejected
        );
    }

    #[test]
    fn detector_rejection_needs_the_expected_normal_exit() {
        for (mode, diagnostic) in [
            (DetectorMode::Miri, "error: Undefined Behavior"),
            (
                DetectorMode::Address,
                "ERROR: AddressSanitizer: heap-buffer-overflow",
            ),
        ] {
            for exit_code in [None, Some(23), Some(101)] {
                let mut observation = output(ProcessStatus::Failure, diagnostic);
                observation.exit_code = exit_code;
                assert_eq!(
                    detector_validity(mode, &observation, "", true),
                    Validity::Unknown,
                    "{mode:?}: {exit_code:?}"
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn exact_output_rejects_lossy_replacement_characters() {
        for (script, validity) in [
            ("printf '\\377'", Validity::Unknown),
            ("printf '\\357\\277\\275'", Validity::DetectorAccepted),
        ] {
            let mut command = Command::new("sh");
            command.args(["-c", script]);
            let observed =
                crate::process::run_command(&mut command, std::time::Duration::from_secs(30))
                    .unwrap();
            assert!(process_passed(&observed));
            assert_eq!(observed.stdout, "\u{fffd}");
            for mode in [DetectorMode::Miri, DetectorMode::Address] {
                assert_eq!(
                    detector_validity(mode, &observed, "\u{fffd}", false),
                    validity
                );
            }
            assert_eq!(
                exact_result(&observed, "\u{fffd}"),
                validity == Validity::DetectorAccepted
            );
        }
    }

    #[test]
    fn successful_detector_stderr_cannot_establish_validity() {
        for mode in [DetectorMode::Miri, DetectorMode::Address] {
            let mut observation = output(ProcessStatus::Success, "unexpected detector stderr\n");
            observation.exit_code = Some(0);
            observation.stdout = "34\n".to_owned();
            assert_eq!(
                detector_validity(mode, &observation, "34\n", false),
                Validity::Unknown
            );
        }
    }

    #[test]
    fn truncated_detector_observations_cannot_establish_validity() {
        let padding = "x".repeat(crate::process::OUTPUT_LIMIT + 1);
        for (mode, diagnostic) in [
            (DetectorMode::Miri, "error: Undefined Behavior"),
            (
                DetectorMode::Address,
                "ERROR: AddressSanitizer: heap-buffer-overflow",
            ),
        ] {
            let mut observation = output(ProcessStatus::Failure, diagnostic);
            observation.stdout.clone_from(&padding);
            assert_eq!(
                detector_validity(mode, &observation, "", true),
                Validity::Unknown,
                "{mode:?}: stdout"
            );
            observation.stdout.clear();
            observation.stderr.push_str(&padding);
            assert_eq!(
                detector_validity(mode, &observation, "", true),
                Validity::Unknown,
                "{mode:?}: stderr"
            );
            observation.status = ProcessStatus::Success;
            observation.exit_code = Some(0);
            observation.stderr.clear();
            observation.stdout.clone_from(&padding);
            assert_eq!(
                detector_validity(mode, &observation, "", true),
                Validity::Unknown,
                "{mode:?}: successful process"
            );
        }
    }

    #[test]
    fn complete_detector_output_at_the_capture_limit_keeps_its_verdict() {
        for (mode, diagnostic) in [
            (DetectorMode::Miri, "error: Undefined Behavior"),
            (
                DetectorMode::Address,
                "ERROR: AddressSanitizer: heap-buffer-overflow",
            ),
        ] {
            let mut observation = output(ProcessStatus::Failure, diagnostic);
            observation.stdout = "x".repeat(OUTPUT_LIMIT);
            assert_eq!(
                detector_validity(mode, &observation, "", true),
                Validity::DetectorRejected
            );
            observation.stdout.clear();
            observation
                .stderr
                .extend(std::iter::repeat_n('x', OUTPUT_LIMIT - diagnostic.len()));
            assert_eq!(
                detector_validity(mode, &observation, "", true),
                Validity::DetectorRejected
            );
        }
    }

    #[test]
    fn reference_failure_has_precedence() {
        assert_eq!(
            native_verdict(Validity::DetectorAccepted, false, false),
            Verdict::ReferenceInvalid
        );
        assert_eq!(
            native_verdict(Validity::Unknown, true, false),
            Verdict::Unverified
        );
        assert_eq!(
            native_verdict(Validity::DetectorRejected, true, false),
            Verdict::Unverified
        );
        assert_eq!(
            native_verdict(Validity::DetectorAccepted, true, false),
            Verdict::CandidateDefect
        );
    }

    #[cfg(unix)]
    #[test]
    fn detector_compilation_cannot_change_its_frozen_tool() {
        use std::os::unix::fs::PermissionsExt;

        for action in ["change", "remove"] {
            let directory = tempfile::tempdir().unwrap();
            let mut session = CommonOptions {
                out: directory.path().join("run"),
                toolchain: crate::PINNED_RUST.to_owned(),
                timeout_ms: 30_000,
                max_storage_mib: 64,
                min_free_mib: 0,
                check_lifecycle: false,
            }
            .session()
            .unwrap();
            fs::create_dir(session.root.join("tmp")).unwrap();
            let source = session.root.join("case/src/main.rs");
            fs::create_dir_all(source.parent().unwrap()).unwrap();
            fs::write(&source, "fn main() { println!(\"42\"); }\n").unwrap();
            let mut toolchain = Toolchain::resolve(&mut session, crate::PINNED_RUST).unwrap();
            let compiler = toolchain.rustc.to_str().unwrap().replace('\'', "'\\''");
            let change = if action == "change" {
                "printf '\\n# changed detector tool\\n' >> \"$0\""
            } else {
                "rm -f \"$0\""
            };
            let wrapper = directory.path().join("detector-rustc");
            fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\n'{compiler}' \"$@\"\nstatus=$?\nif [ \"$status\" -eq 0 ]; then\n{change}\nfi\nexit \"$status\"\n"
            ),
        )
        .unwrap();
            fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
            toolchain.rustc_blake3 = hash_file(&wrapper).unwrap();
            toolchain.rustc = wrapper;
            // Native compilation tests the tool boundary, not sanitizer coverage.
            let detector = DetectorIdentity {
                mode: DetectorMode::Address,
                toolchain,
                miri: None,
                miri_blake3: None,
                cargo_miri: None,
                cargo_miri_blake3: None,
                targets: Vec::new(),
                flags: Vec::new(),
                runtime_options: None,
            };
            let mut case = CaseReport {
                name: "detector-tool-identity".to_owned(),
                origin: "builtin:test".to_owned(),
                source_blake3: hash_file(&source).unwrap(),
                source,
                miri_manifest: None,
                validity_contract: "This control uses defined scalar Rust operations.".to_owned(),
                expected_stdout: "42\n".to_owned(),
                expected_stderr: String::new(),
                expected_by_target: BTreeMap::new(),
                invalid_control: false,
                seed_cells: Vec::new(),
                validity: Validity::Unknown,
                detector_compile: None,
                detector_execution: None,
                reference_compile: None,
                reference_execution: None,
                candidate_compile: None,
                candidate_execution: None,
                detector_artifact: None,
                reference_artifact: None,
                candidate_artifact: None,
                outcome: Outcome::Unverified,
                verdict: Verdict::Unverified,
                compiler_defect: false,
            };
            let result = screen_case(
                &mut session,
                &detector,
                0,
                &mut case,
                &[0],
                &[MiriBorrowModel::Default],
                &[MiriProvenance::Permissive],
            );
            assert!(
                result.is_err(),
                "Changed detector bytes reached execution: {action}"
            );
            assert_eq!(
                Outcome::from_error(result.as_ref().unwrap_err()),
                Outcome::HarnessError
            );
            assert_eq!(case.outcome, Outcome::HarnessError);
            assert_eq!(case.validity, Validity::Unknown);
            assert!(!case.compiler_defect);
            assert!(process_passed(case.detector_compile.as_ref().unwrap()));
            assert!(case.detector_execution.is_none());
        }
    }

    #[cfg(unix)]
    #[test]
    fn native_compilation_cannot_change_a_frozen_compiler() {
        use std::os::unix::fs::PermissionsExt;

        for stage in ["reference", "candidate"] {
            for action in ["change", "remove"] {
                let directory = tempfile::tempdir().unwrap();
                let mut session = CommonOptions {
                    out: directory.path().join("run"),
                    toolchain: crate::PINNED_RUST.to_owned(),
                    timeout_ms: 30_000,
                    max_storage_mib: 64,
                    min_free_mib: 0,
                    check_lifecycle: false,
                }
                .session()
                .unwrap();
                fs::create_dir(session.root.join("tmp")).unwrap();
                let source = session.root.join("case/src/main.rs");
                fs::create_dir_all(source.parent().unwrap()).unwrap();
                fs::write(&source, "fn main() { println!(\"34\"); }\n").unwrap();
                let mut reference = Toolchain::resolve(&mut session, crate::PINNED_RUST).unwrap();
                let mut candidate = Compiler::resolve(
                    &mut session,
                    crate::PINNED_RUST,
                    &CompilerOptions {
                        backend: crate::validation::Backend::Rustc,
                        gcc_backend: None,
                        gcc_library: None,
                        gcc_sysroot: None,
                    },
                )
                .unwrap();
                let compiler = reference.rustc.to_str().unwrap().replace('\'', "'\\''");
                let change = if action == "change" {
                    "printf '\\n# changed native compiler\\n' >> \"$0\""
                } else {
                    "rm -f \"$0\""
                };
                let wrapper = directory.path().join("native-rustc");
                fs::write(
                    &wrapper,
                    format!(
                        "#!/bin/sh\n'{compiler}' \"$@\"\nstatus=$?\nif [ \"$status\" -eq 0 ]; then\n{change}\nfi\nexit \"$status\"\n"
                    ),
                )
                .unwrap();
                fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
                let selected = if stage == "reference" {
                    &mut reference
                } else {
                    &mut candidate.toolchain
                };
                selected.rustc_blake3 = hash_file(&wrapper).unwrap();
                selected.rustc = wrapper;
                let mut case = CaseReport {
                    name: format!("{stage}-compiler-identity"),
                    origin: "builtin:test".to_owned(),
                    source_blake3: hash_file(&source).unwrap(),
                    source,
                    miri_manifest: None,
                    validity_contract: "The source uses defined scalar Rust operations.".to_owned(),
                    expected_stdout: "34\n".to_owned(),
                    expected_stderr: String::new(),
                    expected_by_target: BTreeMap::new(),
                    invalid_control: false,
                    seed_cells: Vec::new(),
                    validity: Validity::DetectorAccepted,
                    detector_compile: None,
                    detector_execution: None,
                    reference_compile: None,
                    reference_execution: None,
                    candidate_compile: None,
                    candidate_execution: None,
                    detector_artifact: None,
                    reference_artifact: None,
                    candidate_artifact: None,
                    outcome: Outcome::Unverified,
                    verdict: Verdict::Unverified,
                    compiler_defect: false,
                };
                let result = compare_native(&mut session, &reference, &candidate, 0, &mut case);
                assert!(result.is_err(), "{stage} {action}: {:?}", case.outcome);
                assert_eq!(
                    Outcome::from_error(result.as_ref().unwrap_err()),
                    Outcome::HarnessError
                );
                assert_eq!(case.outcome, Outcome::HarnessError);
                assert_eq!(case.validity, Validity::Unknown);
                assert_eq!(case.verdict, Verdict::Unverified);
                assert!(!case.compiler_defect);
                let completed = if stage == "reference" {
                    assert!(case.reference_execution.is_none());
                    assert!(case.candidate_compile.is_none());
                    case.reference_compile.as_ref().unwrap()
                } else {
                    assert!(case.candidate_execution.is_none());
                    case.candidate_compile.as_ref().unwrap()
                };
                assert!(process_passed(completed));
            }
        }
    }

    #[test]
    fn native_codegen_libraries_remain_frozen() {
        for selected in ["backend", "library", "sysroot"] {
            let directory = tempfile::tempdir().unwrap();
            let mut session = CommonOptions {
                out: directory.path().join("run"),
                toolchain: crate::PINNED_RUST.to_owned(),
                timeout_ms: 30_000,
                max_storage_mib: 64,
                min_free_mib: 0,
                check_lifecycle: false,
            }
            .session()
            .unwrap();
            let reference = Toolchain::resolve(&mut session, crate::PINNED_RUST).unwrap();
            let backend = directory.path().join("backend");
            let library = directory.path().join("library");
            let sysroot_file = directory.path().join("sysroot");
            fs::write(&backend, b"first").unwrap();
            fs::write(&library, b"first").unwrap();
            fs::write(&sysroot_file, b"first").unwrap();
            let candidate = Compiler {
                toolchain: reference.clone(),
                backend: super::super::Backend::CgGcc,
                selection: Some(crate::codegen::CodegenSelection {
                    backend: crate::codegen::FileIdentity {
                        path: backend.clone(),
                        blake3: hash_file(&backend).unwrap(),
                    },
                    rustc: crate::codegen::FileIdentity {
                        path: reference.rustc.clone(),
                        blake3: reference.rustc_blake3.clone(),
                    },
                    target: reference.host.clone(),
                    sysroot: reference.sysroot.clone(),
                    sysroot_files: vec![crate::codegen::FileIdentity {
                        path: sysroot_file.clone(),
                        blake3: hash_file(&sysroot_file).unwrap(),
                    }],
                    gcc_config: None,
                    library: Some(crate::codegen::FileIdentity {
                        path: library.clone(),
                        blake3: hash_file(&library).unwrap(),
                    }),
                    library_directory: Some(directory.path().to_owned()),
                }),
            };
            let selected = directory.path().join(selected);
            fs::write(&selected, b"other").unwrap();
            for outcome in [Outcome::Pass, Outcome::Fail] {
                let error = verify_native_compilers(&reference, &candidate, outcome).unwrap_err();
                assert_eq!(Outcome::from_error(&error), Outcome::HarnessError);
            }
            for outcome in [Outcome::Timeout, Outcome::StorageLimit] {
                assert!(verify_native_compilers(&reference, &candidate, outcome).is_ok());
            }
            fs::remove_file(&selected).unwrap();
            let error = verify_native_compilers(&reference, &candidate, Outcome::Pass).unwrap_err();
            assert_eq!(Outcome::from_error(&error), Outcome::HarnessError);
            fs::create_dir(&selected).unwrap();
            let error = verify_native_compilers(&reference, &candidate, Outcome::Pass).unwrap_err();
            assert_eq!(Outcome::from_error(&error), Outcome::HarnessError);
            #[cfg(unix)]
            {
                fs::remove_dir(&selected).unwrap();
                let target = directory.path().join("same-bytes");
                fs::write(&target, b"first").unwrap();
                std::os::unix::fs::symlink(&target, &selected).unwrap();
                assert!(verify_native_compilers(&reference, &candidate, Outcome::Pass).is_ok());
            }
        }
    }

    #[test]
    fn new_sysroot_library_cannot_enter_a_frozen_selection() {
        let directory = tempfile::tempdir().unwrap();
        let mut session = CommonOptions {
            out: directory.path().join("run"),
            toolchain: crate::PINNED_RUST.to_owned(),
            timeout_ms: 30_000,
            max_storage_mib: 64,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()
        .unwrap();
        let reference = Toolchain::resolve(&mut session, crate::PINNED_RUST).unwrap();
        let config = crate::codegen::GccConfig {
            backend: directory.path().join("backend"),
            sysroot: directory.path().join("sysroot"),
            library: directory.path().join("library"),
        };
        fs::write(&config.backend, b"backend").unwrap();
        fs::write(&config.library, b"library").unwrap();
        let libraries = config
            .sysroot
            .join("lib/rustlib")
            .join(&reference.host)
            .join("lib");
        fs::create_dir_all(&libraries).unwrap();
        fs::write(libraries.join("libcore-test.rlib"), b"core").unwrap();
        fs::write(libraries.join("libstd-test.rlib"), b"std").unwrap();
        let selection =
            crate::codegen::CodegenSelection::gcc(Some(&config), &reference.rustc, &reference.host)
                .unwrap();
        let candidate = Compiler {
            toolchain: reference.clone(),
            backend: super::super::Backend::CgGcc,
            selection: Some(selection),
        };
        assert!(verify_native_compilers(&reference, &candidate, Outcome::Pass).is_ok());
        fs::write(libraries.join("libunrecorded.rlib"), b"unrecorded").unwrap();
        for outcome in [Outcome::Pass, Outcome::Fail] {
            let error = verify_native_compilers(&reference, &candidate, outcome).unwrap_err();
            assert_eq!(Outcome::from_error(&error), Outcome::HarnessError);
        }
        for outcome in [Outcome::Timeout, Outcome::StorageLimit] {
            assert!(verify_native_compilers(&reference, &candidate, outcome).is_ok());
        }
    }

    #[cfg(unix)]
    #[test]
    fn native_sysroot_alias_cannot_switch_to_other_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let mut session = CommonOptions {
            out: directory.path().join("run"),
            toolchain: crate::PINNED_RUST.to_owned(),
            timeout_ms: 30_000,
            max_storage_mib: 64,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()
        .unwrap();
        let reference = Toolchain::resolve(&mut session, crate::PINNED_RUST).unwrap();
        let config = crate::codegen::GccConfig {
            backend: directory.path().join("backend"),
            sysroot: directory.path().join("sysroot"),
            library: directory.path().join("library"),
        };
        fs::write(&config.backend, b"backend").unwrap();
        fs::write(&config.library, b"library").unwrap();
        let libraries = config
            .sysroot
            .join("lib/rustlib")
            .join(&reference.host)
            .join("lib");
        fs::create_dir_all(&libraries).unwrap();
        fs::write(libraries.join("libstd-test.rlib"), b"std").unwrap();
        let original = directory.path().join("original");
        let same = libraries.join("same.bytes");
        let other = directory.path().join("other");
        fs::write(&original, b"first").unwrap();
        fs::write(&other, b"other").unwrap();
        let entry = libraries.join("libcore-test.rlib");
        std::os::unix::fs::symlink(&original, &entry).unwrap();
        let selection =
            crate::codegen::CodegenSelection::gcc(Some(&config), &reference.rustc, &reference.host)
                .unwrap();
        let candidate = Compiler {
            toolchain: reference.clone(),
            backend: super::super::Backend::CgGcc,
            selection: Some(selection),
        };
        assert!(verify_native_compilers(&reference, &candidate, Outcome::Pass).is_ok());
        fs::remove_file(&entry).unwrap();
        fs::write(&same, b"first").unwrap();
        std::os::unix::fs::symlink(&same, &entry).unwrap();
        assert!(verify_native_compilers(&reference, &candidate, Outcome::Pass).is_ok());
        fs::remove_file(&entry).unwrap();
        std::os::unix::fs::symlink(&other, &entry).unwrap();
        let error = verify_native_compilers(&reference, &candidate, Outcome::Pass).unwrap_err();
        assert_eq!(Outcome::from_error(&error), Outcome::HarnessError);
    }

    #[test]
    fn changed_artifacts_cannot_satisfy_the_retained_identity() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("executable");
        fs::write(&path, b"first").unwrap();
        let artifact = record_artifact(path.clone()).unwrap();
        assert!(verify_artifact(Some(&artifact), Outcome::Pass, "memory executable").is_ok());
        fs::write(&path, b"other").unwrap();
        assert!(verify_artifact(Some(&artifact), Outcome::Pass, "memory executable").is_err());
        fs::write(&path, b"longer replacement").unwrap();
        assert!(verify_artifact(Some(&artifact), Outcome::Pass, "memory executable").is_err());
        fs::remove_file(&path).unwrap();
        let missing =
            verify_artifact(Some(&artifact), Outcome::Pass, "memory executable").unwrap_err();
        assert_eq!(Outcome::from_error(&missing), Outcome::HarnessError);
        for outcome in [Outcome::Timeout, Outcome::StorageLimit] {
            assert!(verify_artifact(Some(&artifact), outcome, "memory executable").is_ok());
        }
        #[cfg(unix)]
        {
            let target = directory.path().join("same-bytes");
            fs::write(&target, b"first").unwrap();
            std::os::unix::fs::symlink(&target, &path).unwrap();
            assert!(verify_artifact(Some(&artifact), Outcome::Pass, "memory executable").is_err());
        }
    }

    #[test]
    fn native_optimization_preserves_the_checked_program_profile() {
        let directory = tempfile::tempdir().unwrap();
        let mut session = CommonOptions {
            out: directory.path().join("run"),
            toolchain: crate::PINNED_RUST.to_owned(),
            timeout_ms: 30_000,
            max_storage_mib: 64,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()
        .unwrap();
        fs::create_dir(session.root.join("tmp")).unwrap();
        let source = session.root.join("case/src/main.rs");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(
            &source,
            r#"fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let value = std::hint::black_box(u8::MAX);
    let overflow = std::panic::catch_unwind(|| value + 1).is_err();
    println!("{}:{overflow}", cfg!(debug_assertions));
}
"#,
        )
        .unwrap();
        let reference = Toolchain::resolve(&mut session, crate::PINNED_RUST).unwrap();
        let candidate = Compiler::resolve(
            &mut session,
            crate::PINNED_RUST,
            &CompilerOptions {
                backend: crate::validation::Backend::Rustc,
                gcc_backend: None,
                gcc_library: None,
                gcc_sysroot: None,
            },
        )
        .unwrap();
        let mut case = CaseReport {
            name: "checked-profile".to_owned(),
            origin: "builtin:test".to_owned(),
            source_blake3: hash_file(&source).unwrap(),
            source,
            miri_manifest: None,
            validity_contract: "The source uses defined arithmetic and catches checked overflow."
                .to_owned(),
            expected_stdout: "true:true\n".to_owned(),
            expected_stderr: String::new(),
            expected_by_target: BTreeMap::new(),
            invalid_control: false,
            seed_cells: Vec::new(),
            validity: Validity::DetectorAccepted,
            detector_compile: None,
            detector_execution: None,
            reference_compile: None,
            reference_execution: None,
            candidate_compile: None,
            candidate_execution: None,
            detector_artifact: None,
            reference_artifact: None,
            candidate_artifact: None,
            outcome: Outcome::Unverified,
            verdict: Verdict::Unverified,
            compiler_defect: false,
        };
        compare_native(&mut session, &reference, &candidate, 0, &mut case).unwrap();
        assert_eq!(
            case.outcome,
            Outcome::Pass,
            "{:?} {:?} {:?} {:?}",
            case.reference_compile,
            case.reference_execution,
            case.candidate_compile,
            case.candidate_execution
        );
        assert_eq!(case.verdict, Verdict::Pass);
        assert!(!case.compiler_defect);
        assert_eq!(
            case.reference_execution.as_ref().unwrap().stdout,
            "true:true\n"
        );
        assert_eq!(
            case.candidate_execution.as_ref().unwrap().stdout,
            "true:true\n"
        );
    }

    #[test]
    fn native_execution_cannot_change_frozen_inputs() {
        for (stage, changed) in [
            ("reference", "source"),
            ("candidate", "source"),
            ("reference", "executable"),
            ("candidate", "executable"),
            ("reference", "manifest"),
            ("candidate", "manifest"),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let mut session = CommonOptions {
                out: directory.path().join("run"),
                toolchain: crate::PINNED_RUST.to_owned(),
                timeout_ms: 30_000,
                max_storage_mib: 64,
                min_free_mib: 0,
                check_lifecycle: false,
            }
            .session()
            .unwrap();
            fs::create_dir(session.root.join("tmp")).unwrap();
            let source = session.root.join("case/src/main.rs");
            fs::create_dir_all(source.parent().unwrap()).unwrap();
            let miri_manifest = (changed == "manifest").then(|| {
                let path = source
                    .parent()
                    .unwrap()
                    .parent()
                    .unwrap()
                    .join("Cargo.toml");
                let text = b"[workspace]\n";
                fs::write(&path, text).unwrap();
                ArtifactIdentity {
                    path,
                    blake3: blake3::hash(text).to_hex().to_string(),
                    bytes: text.len() as u64,
                }
            });
            let mutation = match changed {
                "source" => {
                    r#"std::fs::write(file!(), "fn main() { println!(\"34\"); }\n").unwrap();"#
                }
                "manifest" => {
                    r#"std::fs::write(
                        std::path::Path::new(file!()).parent().unwrap().parent().unwrap().join("Cargo.toml"),
                        "[workspacE]\n"
                    ).unwrap();"#
                }
                _ => "std::fs::remove_file(std::env::current_exe().unwrap()).unwrap();",
            };
            fs::write(
                &source,
                format!(
                    r#"fn main() {{
    if std::env::current_exe().unwrap().file_name().unwrap() == "{stage}" {{
        {mutation}
    }}
    println!("34");
}}
"#
                ),
            )
            .unwrap();
            let reference = Toolchain::resolve(&mut session, crate::PINNED_RUST).unwrap();
            let candidate = Compiler::resolve(
                &mut session,
                crate::PINNED_RUST,
                &CompilerOptions {
                    backend: crate::validation::Backend::Rustc,
                    gcc_backend: None,
                    gcc_library: None,
                    gcc_sysroot: None,
                },
            )
            .unwrap();
            let mut case = CaseReport {
                name: stage.to_owned(),
                origin: "builtin:test".to_owned(),
                source_blake3: hash_file(&source).unwrap(),
                source,
                miri_manifest,
                validity_contract:
                    "The program changes one retained input or executable and prints a constant."
                        .to_owned(),
                expected_stdout: "34\n".to_owned(),
                expected_stderr: String::new(),
                expected_by_target: BTreeMap::new(),
                invalid_control: false,
                seed_cells: Vec::new(),
                validity: Validity::DetectorAccepted,
                detector_compile: None,
                detector_execution: None,
                reference_compile: None,
                reference_execution: None,
                candidate_compile: None,
                candidate_execution: None,
                detector_artifact: None,
                reference_artifact: None,
                candidate_artifact: None,
                outcome: Outcome::Unverified,
                verdict: Verdict::Unverified,
                compiler_defect: false,
            };
            let result = compare_native(&mut session, &reference, &candidate, 0, &mut case);
            assert!(result.is_err(), "{stage} {changed}: {:?}", case.outcome);
            assert_eq!(case.outcome, Outcome::HarnessError);
            assert_eq!(case.validity, Validity::Unknown);
            assert_eq!(case.verdict, Verdict::Unverified);
            assert!(!case.compiler_defect);
            let completed = if stage == "reference" {
                assert!(case.candidate_compile.is_none());
                case.reference_execution.as_ref().unwrap()
            } else {
                case.candidate_execution.as_ref().unwrap()
            };
            assert!(process_passed(completed));
            assert_eq!(completed.stdout, "34\n");
            if changed == "source" {
                assert_ne!(case.source_blake3, hash_file(&case.source).unwrap());
            } else if changed == "manifest" {
                assert_eq!(case.source_blake3, hash_file(&case.source).unwrap());
                let manifest = case.miri_manifest.as_ref().unwrap();
                assert_ne!(manifest.blake3, hash_file(&manifest.path).unwrap());
            } else {
                assert_eq!(case.source_blake3, hash_file(&case.source).unwrap());
                assert!(
                    !case
                        .source
                        .parent()
                        .unwrap()
                        .parent()
                        .unwrap()
                        .join(stage)
                        .exists()
                );
            }
        }
    }
    #[test]
    fn imports_use_captured_manifest_bytes_after_replacement() {
        let directory = tempfile::tempdir().unwrap();
        let first_source = "fn main() { println!(\"first\"); }\n";
        fs::write(directory.path().join("first.rs"), first_source).unwrap();
        fs::write(
            directory.path().join("second.rs"),
            "fn main() { println!(\"second\"); }\n",
        )
        .unwrap();
        let manifest = directory.path().join("cases.json");
        fs::write(
            &manifest,
            r#"{"schema":1,"cases":[{"name":"captured","source":"first.rs","expected_stdout":"first\n","validity_contract":"A defined first program."}]}"#,
        )
        .unwrap();
        let captured = bounded_read(&manifest).unwrap();
        let retained: ImportManifest = serde_json::from_str(&captured).unwrap();
        fs::write(
            &manifest,
            r#"{"schema":1,"cases":[{"name":"replacement","source":"second.rs","expected_stdout":"second\n","validity_contract":"A different defined program."}]}"#,
        )
        .unwrap();
        let manifest_root = directory.path().canonicalize().unwrap();
        let imported = import_cases(&manifest_root, &captured).unwrap();
        assert_eq!(imported[0].source, first_source);
        assert_eq!(imported[0].expected, retained.cases[0].expected_stdout);
        assert_eq!(
            Some(&imported[0].contract),
            retained.cases[0].validity_contract.as_ref()
        );
    }

    #[cfg(unix)]
    #[test]
    fn input_symbolic_links_cannot_pass() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("target");
        let link = directory.path().join("input");
        fs::write(&target, "input\n").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let error = bounded_read(&link).unwrap_err();
        assert_eq!(Outcome::from_error(&error), Outcome::HarnessError);
        assert_eq!(bounded_read(&target).unwrap(), "input\n");
    }

    #[cfg(unix)]
    #[test]
    fn input_fifos_need_no_writer() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::FileTypeExt;
        use std::time::Duration;

        const CONTROL_PATH: &str = "COMPILER_LAB_MEMORY_INPUT_FIFO_TEST_PATH";
        if let Some(path) = std::env::var_os(CONTROL_PATH) {
            let path = PathBuf::from(path);
            assert!(fs::symlink_metadata(&path).unwrap().file_type().is_fifo());
            let error = bounded_read(&path).unwrap_err();
            assert_eq!(Outcome::from_error(&error), Outcome::HarnessError);
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let fifo = directory.path().join("input");
        let name = CString::new(fifo.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let output = crate::process::run_command(
            Command::new(std::env::current_exe().unwrap())
                .env(CONTROL_PATH, &fifo)
                .args([
                    "--exact",
                    "validation::memory::tests::input_fifos_need_no_writer",
                    "--nocapture",
                ]),
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(output.status, ProcessStatus::Success, "{output:?}");
        assert_eq!(output.exit_code, Some(0));
    }

    #[test]
    fn input_growth_stops_at_the_byte_limit() {
        use std::io::{Seek, Write};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("input");
        let original = vec![b'x'; INPUT_LIMIT as usize];
        fs::write(&path, &original).unwrap();
        let mut input = fs::File::open(&path).unwrap();
        let capacity = input.metadata().unwrap().len() as usize;
        fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(&original)
            .unwrap();

        assert!(bounded_contents(&mut input, capacity).is_err());
        assert_eq!(input.stream_position().unwrap(), INPUT_LIMIT + 1);
    }

    #[test]
    fn an_input_at_the_byte_limit_keeps_utf8_text() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("input");
        let expected = "\u{fffd}".repeat(INPUT_LIMIT as usize / 3) + "x";
        assert_eq!(expected.len() as u64, INPUT_LIMIT);
        fs::write(&path, &expected).unwrap();

        assert_eq!(bounded_read(&path).unwrap(), expected);
    }

    #[test]
    fn imports_require_validity_contracts() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("case.rs"), "fn main() {}\n").unwrap();
        let manifest = directory.path().join("cases.json");
        fs::write(
            &manifest,
            r#"{"schema":1,"cases":[{"name":"unsafe","source":"case.rs","expected_stdout":""}]}"#,
        )
        .unwrap();
        let manifest_root = directory.path().canonicalize().unwrap();
        let captured = bounded_read(&manifest).unwrap();
        assert!(import_cases(&manifest_root, &captured).is_err());
    }
    #[test]
    fn export_requires_validity_reference_and_a_reproducible_failure_kind() {
        let mut success = output(ProcessStatus::Success, "");
        success.exit_code = Some(0);
        let mut case = CaseReport {
            name: "case".to_owned(),
            origin: "builtin:test".to_owned(),
            source: PathBuf::from("src/main.rs"),
            source_blake3: String::new(),
            miri_manifest: None,
            validity_contract: "A valid allocation".to_owned(),
            expected_stdout: String::new(),
            expected_stderr: String::new(),
            expected_by_target: BTreeMap::new(),
            invalid_control: false,
            seed_cells: Vec::new(),
            validity: Validity::DetectorAccepted,
            detector_compile: None,
            detector_execution: Some(success.clone()),
            reference_compile: Some(success.clone()),
            reference_execution: Some(success.clone()),
            candidate_compile: Some(output(
                ProcessStatus::Failure,
                "error: internal compiler error: selected defect",
            )),
            candidate_execution: None,
            detector_artifact: None,
            reference_artifact: None,
            candidate_artifact: None,
            outcome: Outcome::Fail,
            verdict: Verdict::CandidateDefect,
            compiler_defect: true,
        };
        assert!(matches!(
            export_kind(&case, "aarch64-apple-darwin"),
            Some((FailureKind::Ice, _, _))
        ));
        case.validity = Validity::Unknown;
        assert!(export_kind(&case, "aarch64-apple-darwin").is_none());
        case.validity = Validity::DetectorAccepted;
        case.invalid_control = true;
        assert!(export_kind(&case, "aarch64-apple-darwin").is_none());
        case.invalid_control = false;
        case.reference_execution = Some(output(ProcessStatus::Failure, "reference failed"));
        assert!(export_kind(&case, "aarch64-apple-darwin").is_none());
        case.reference_execution = Some(success.clone());
        case.candidate_compile = Some(success.clone());
        success.stdout = "different output".to_owned();
        case.candidate_execution = Some(success);
        assert!(export_kind(&case, "aarch64-apple-darwin").is_none());
        case.candidate_execution = Some(output(
            ProcessStatus::Failure,
            "thread 'main' panicked at src/main.rs:1:1:\nassertion failed: selected invariant",
        ));
        assert!(matches!(
            export_kind(&case, "aarch64-apple-darwin"),
            Some((FailureKind::Assertion, _, _))
        ));
    }

    fn real_detector(mode: &str) {
        use clap::Parser;
        #[derive(Parser)]
        struct Cli {
            #[command(flatten)]
            options: Options,
        }
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("evidence");
        let cli = Cli::parse_from([
            "memory",
            "--out",
            output.to_str().unwrap(),
            "--timeout-ms",
            "180000",
            "--detector",
            mode,
        ]);
        assert!(run(cli.options).unwrap());
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(output.join("report.json")).unwrap()).unwrap();
        let cases = report["cases"].as_array().unwrap();
        assert!(
            cases
                .iter()
                .filter(|case| case["invalid_control"] == false)
                .all(|case| case["validity"] == "detector_accepted" && case["verdict"] == "pass")
        );
        let control = cases
            .iter()
            .find(|case| case["invalid_control"] == true)
            .unwrap();
        assert_eq!(control["verdict"], "invalid_control_rejected");
        assert_eq!(control["compiler_defect"], false);
        assert!(control["candidate_execution"].is_null());
    }
    #[test]
    #[ignore = "Requires pinned Miri, rust-src, cached sysroot dependencies, and native toolchains"]
    fn real_miri_accepts_valid_cases_and_rejects_control() {
        real_detector("miri");
    }

    #[test]
    #[ignore = "Requires pinned Miri, rust-src, cached sysroot dependencies, and native toolchains"]
    fn real_miri_matrix_names_the_seed_difference() {
        use clap::Parser;
        #[derive(Parser)]
        struct Cli {
            #[command(flatten)]
            options: Options,
        }
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("evidence");
        let cli = Cli::parse_from([
            "memory",
            "--out",
            output.to_str().unwrap(),
            "--timeout-ms",
            "180000",
            "--detector",
            "miri",
            "--miri-seeds",
            "0,1",
            "--miri-borrow-models",
            "default,tree-borrows",
            "--miri-provenances",
            "permissive,strict",
        ]);
        assert!(!run(cli.options).unwrap());
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(output.join("report.json")).unwrap()).unwrap();
        let cases = report["cases"].as_array().unwrap();
        let verdict = |name: &str| {
            cases
                .iter()
                .find(|case| case["name"] == name)
                .unwrap()["verdict"]
                .clone()
        };
        assert_eq!(verdict("seed_address_control"), "seed_difference");
        assert_eq!(verdict("provenance_int_to_pointer"), "model_difference");
        assert_eq!(verdict("alias_model_write"), "model_difference");
        assert!(
            report["detail"]
                .as_str()
                .unwrap()
                .contains("seed_address_control at seed 1")
        );
    }
    #[test]
    #[ignore = "Requires a pinned nightly toolchain with address sanitizer support"]
    fn real_address_sanitizer_accepts_valid_cases_and_rejects_control() {
        real_detector("address");
    }

    #[test]
    fn a_memory_pass_names_its_case_count() {
        assert_eq!(pass_detail(0), None);
        let one = pass_detail(1).expect("One case names itself");
        assert!(one.contains("1 memory case"), "{one}");
        assert!(one.ends_with('.'), "{one}");
        let five = pass_detail(5).expect("Five cases name themselves");
        assert!(five.contains("5 memory cases"), "{five}");
        assert_eq!(five.matches('.').count(), 1, "{five}");
    }
}
