use crate::{lab, self_probe::ProbeReport};
use anyhow::{Context, Result, ensure};
use compiler_lab::{
    case::generate,
    codegen::CodegenConfig,
    process::ProcessStatus,
    rust_backend::{
        CompilerSetupTimeout, CompilerStorageStop, RustBackend, RustRun, RustRunner,
        UnavailableTool, cleanup_run_targets,
    },
    storage::{StorageBudget, StorageLimitError, StorageLimits},
};
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Pass,
    CompilerFailure,
    Unsupported,
    ExecutionFailure,
    Timeout,
    Unavailable,
    Unverified,
    ProbeFailure,
    Mismatch,
    NoReference,
    HarnessError,
    StorageLimit,
    NotRun,
}

impl Outcome {
    fn name(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::CompilerFailure => "compiler_failure",
            Self::Unsupported => "unsupported",
            Self::ExecutionFailure => "execution_failure",
            Self::Timeout => "timeout",
            Self::Unavailable => "unavailable",
            Self::Unverified => "unverified",
            Self::ProbeFailure => "probe_failure",
            Self::Mismatch => "mismatch",
            Self::NoReference => "no_reference",
            Self::HarnessError => "harness_error",
            Self::StorageLimit => "storage_limit",
            Self::NotRun => "not_run",
        }
    }
}

#[derive(Serialize)]
struct Config {
    schema: u32,
    manifest: PathBuf,
    source: PathBuf,
    cases: u32,
    seed: u64,
    size: usize,
    toolchain: String,
    timeout_ms: u64,
    daemons: Vec<RustBackend>,
    codegen_backends: Vec<RustBackend>,
    codegen: CodegenConfig,
    storage_limits: StorageLimits,
}

pub struct Settings<'a> {
    pub cases: u32,
    pub seed: u64,
    pub size: usize,
    pub toolchain: &'a str,
    pub timeout: Duration,
    pub daemons: Vec<RustBackend>,
    pub codegen_backends: Vec<RustBackend>,
    pub codegen: CodegenConfig,
    pub storage_limits: StorageLimits,
}

#[derive(Clone, Copy)]
struct Request {
    backend: RustBackend,
    opt_level: u8,
}

impl Request {
    fn numeric_only(self) -> bool {
        matches!(self.backend, RustBackend::CgClif | RustBackend::CgGcc)
    }
}

#[derive(Default, Serialize)]
struct Cleanup {
    removed_targets: Vec<PathBuf>,
    error: Option<String>,
}
#[derive(Serialize)]
struct Observation {
    backend: RustBackend,
    opt_level: u8,
    reference: bool,
    outcome: Outcome,
    numeric_accepted: bool,
    note: String,
    probe_work: PathBuf,
    rust_run: Option<RustRun>,
    probe: Option<ProbeReport>,
    cleanup: Cleanup,
}

#[derive(Serialize)]
struct Report<'a> {
    schema: u32,
    outcome: Outcome,
    passed: bool,
    numeric_accepted: bool,
    reference_valid: bool,
    note: String,
    complete: bool,
    storage_limits: StorageLimits,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    results: &'a [Observation],
}

/// The first backend that did not pass, so a refusal names its cause.
fn first_cause(results: &[Observation]) -> Option<String> {
    results
        .iter()
        .find(|result| result.outcome != Outcome::Pass)
        .map(|result| {
            if result.outcome == Outcome::StorageLimit {
                let note = result.note.trim().trim_end_matches('.');
                let cause = note
                    .split_once("The storage budget stopped the command: ")
                    .or_else(|| note.split_once("Storage limit reached: "))
                    .map(|(_, rest)| rest)
                    .unwrap_or(note);
                return compiler_lab::validation::sentence(format!(
                    "The storage budget stopped {} O{}: {cause}",
                    result.backend.name(),
                    result.opt_level
                ));
            }
            format!(
                "The {} O{} self-probe ended with {}.",
                result.backend.name(),
                result.opt_level,
                result.outcome.name()
            )
        })
}

/// A self-test pass names its backend count.
fn pass_detail(count: usize) -> String {
    if count == 1 {
        "One backend self-test passed.".to_owned()
    } else {
        format!("Every one of the {count} backend self-tests passed.")
    }
}

fn requests(daemons: &[RustBackend], codegen_backends: &[RustBackend]) -> Vec<Request> {
    let mut requests = Vec::with_capacity(2 + daemons.len() + codegen_backends.len() * 2);
    requests.push(Request {
        backend: RustBackend::Rustc,
        opt_level: 0,
    });
    requests.push(Request {
        backend: RustBackend::Rustc,
        opt_level: 2,
    });
    requests.extend(daemons.iter().map(|&backend| Request {
        backend,
        opt_level: 0,
    }));
    for &backend in codegen_backends {
        for opt_level in [0, 2] {
            requests.push(Request { backend, opt_level });
        }
    }
    requests
}

fn validate_manifest(manifest: &Path) -> Result<()> {
    let contents =
        fs::read_to_string(manifest).with_context(|| format!("Read {}", manifest.display()))?;
    let document: toml::Value =
        toml::from_str(&contents).with_context(|| format!("Parse {}", manifest.display()))?;
    ensure!(
        document
            .get("package")
            .and_then(|package| package.get("name"))
            .and_then(toml::Value::as_str)
            == Some("compiler-lab"),
        "The self-test needs the compiler-lab package"
    );
    Ok(())
}

fn snapshot(manifest: &Path, destination: &Path) -> Result<()> {
    let root = manifest
        .parent()
        .context("The manifest has no parent directory")?;
    // The probe needs every asset that the crate reads, not only Rust source.
    crate::build_inputs::copy(root, destination)
}

fn error_outcome(error: &anyhow::Error) -> Outcome {
    if error.downcast_ref::<StorageLimitError>().is_some()
        || error.downcast_ref::<CompilerStorageStop>().is_some()
    {
        Outcome::StorageLimit
    } else if error.downcast_ref::<CompilerSetupTimeout>().is_some() {
        Outcome::Timeout
    } else if error.downcast_ref::<UnavailableTool>().is_some()
        || error.chain().any(|source| {
            source
                .downcast_ref::<std::io::Error>()
                .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        })
    {
        Outcome::Unavailable
    } else {
        Outcome::HarnessError
    }
}

fn failed_observation(
    request: Request,
    index: usize,
    probe_work: PathBuf,
    outcome: Outcome,
    note: String,
) -> Observation {
    Observation {
        backend: request.backend,
        opt_level: request.opt_level,
        reference: index == 0,
        outcome,
        numeric_accepted: false,
        note,
        probe_work,
        rust_run: None,
        probe: None,
        cleanup: Cleanup::default(),
    }
}

fn validate_probe(
    probe: &ProbeReport,
    expected: &[(u64, Vec<u64>)],
    numeric_only: bool,
) -> Result<()> {
    ensure!(
        probe.schema == crate::self_probe::SCHEMA,
        "Unsupported probe schema {}",
        probe.schema
    );
    ensure!(
        !expected.is_empty() && probe.cases.len() == expected.len(),
        "The probe case count differs from the request"
    );
    for (case, (seed, values)) in probe.cases.iter().zip(expected) {
        ensure!(
            case.seed == *seed,
            "The probe seed differs from the request"
        );
        ensure!(
            !values.is_empty() && case.expected == *values,
            "The probe model values differ for seed {seed}"
        );
    }
    ensure!(probe.numeric_passed(), "The numeric modes failed");
    if numeric_only {
        ensure!(
            probe.panics.is_empty()
                && probe.unsupported_panics == crate::panic_probe::Scenario::ALL,
            "The numeric probe must list every unsupported panic scenario"
        );
        return Ok(());
    }
    ensure!(
        probe.unsupported_panics.is_empty(),
        "The full probe cannot contain unsupported panic checks"
    );
    ensure!(
        probe.panics.len() == crate::panic_probe::Scenario::ALL.len(),
        "The probe does not contain every panic scenario"
    );
    for check in &probe.panics {
        ensure!(
            check.passed(),
            "Panic scenario {} failed. Process status: {:?}. Exit code: {:?}",
            check.scenario.name(),
            check.execution.status,
            check.execution.exit_code,
        );
    }
    ensure!(probe.passed(), "The numeric modes or panic checks failed");
    Ok(())
}

fn observe(
    request: Request,
    index: usize,
    probe_work: PathBuf,
    rust_run: RustRun,
    expected: &[(u64, Vec<u64>)],
) -> Observation {
    let probe = rust_run
        .execution
        .as_ref()
        .and_then(|execution| serde_json::from_str::<ProbeReport>(&execution.stdout).ok())
        .or_else(|| {
            fs::read(probe_work.join("report.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<ProbeReport>(&bytes).ok())
        });
    let (outcome, note) = match rust_run.build.status {
        ProcessStatus::StorageLimit => (
            Outcome::StorageLimit,
            format!("Storage stopped the compiler: {}", rust_run.build.stderr),
        ),
        ProcessStatus::Timeout => (
            Outcome::Timeout,
            "The compiler exceeded the time limit".to_owned(),
        ),
        ProcessStatus::Failure => (Outcome::CompilerFailure, "The compiler failed".to_owned()),
        ProcessStatus::Success
            if !rust_run.backend_verified
                && !rust_run
                    .execution
                    .as_ref()
                    .is_some_and(|output| output.status == ProcessStatus::StorageLimit) =>
        {
            (
                Outcome::Unverified,
                "Compiler selection has no valid evidence".to_owned(),
            )
        }
        ProcessStatus::Success => match rust_run.execution.as_ref() {
            None => (
                Outcome::ExecutionFailure,
                "The compiled program did not execute".to_owned(),
            ),
            Some(execution) if execution.status == ProcessStatus::StorageLimit => (
                Outcome::StorageLimit,
                format!("Storage stopped the probe: {}", execution.stderr),
            ),
            Some(execution) if execution.status == ProcessStatus::Timeout => (
                Outcome::Timeout,
                "The probe exceeded the time limit".to_owned(),
            ),
            Some(execution) => {
                if execution.status != ProcessStatus::Success {
                    if probe.as_ref().is_some_and(|probe| {
                        validate_probe(probe, expected, request.numeric_only()).is_err()
                    }) {
                        (
                            Outcome::ProbeFailure,
                            "The probe reported a failure".to_owned(),
                        )
                    } else {
                        (
                            Outcome::ExecutionFailure,
                            "The compiled program failed".to_owned(),
                        )
                    }
                } else {
                    match probe.as_ref() {
                        None => (
                            Outcome::ProbeFailure,
                            "The probe output is not a valid ProbeReport".to_owned(),
                        ),
                        Some(probe) => {
                            match validate_probe(probe, expected, request.numeric_only()) {
                                Ok(()) if request.numeric_only() => (
                                    Outcome::Unsupported,
                                    "Numeric checks passed. Panic checks are unsupported"
                                        .to_owned(),
                                ),
                                Ok(()) => (Outcome::Pass, "The probe passed".to_owned()),
                                Err(error) => (Outcome::ProbeFailure, format!("{error:#}")),
                            }
                        }
                    }
                }
            }
        },
    };
    Observation {
        backend: request.backend,
        opt_level: request.opt_level,
        reference: index == 0,
        outcome,
        numeric_accepted: matches!(outcome, Outcome::Pass | Outcome::Unsupported),
        note,
        probe_work,
        rust_run: Some(rust_run),
        probe,
        cleanup: Cleanup::default(),
    }
}

fn compare(results: &mut [Observation]) -> bool {
    let Some((reference, candidates)) = results.split_first_mut() else {
        return false;
    };
    let reference_valid = reference.outcome == Outcome::Pass
        && reference.probe.as_ref().is_some_and(ProbeReport::passed);
    reference.numeric_accepted = reference_valid && reference.cleanup.error.is_none();
    for candidate in candidates {
        candidate.numeric_accepted = false;
        if !matches!(candidate.outcome, Outcome::Pass | Outcome::Unsupported) {
            continue;
        }
        if !reference_valid {
            candidate.outcome = Outcome::NoReference;
            candidate.note = "No valid rustc O0 reference is available".to_owned();
        } else if !candidate
            .probe
            .as_ref()
            .zip(reference.probe.as_ref())
            .is_some_and(|(candidate_probe, reference)| {
                if candidate.outcome == Outcome::Unsupported {
                    candidate_probe.numeric_semantic_eq(reference)
                } else {
                    candidate_probe.semantic_eq(reference)
                }
            })
        {
            candidate.outcome = Outcome::Mismatch;
            candidate.note = "The semantic probe result differs from rustc O0".to_owned();
        } else {
            candidate.note = "The semantic probe result matches rustc O0".to_owned();
            candidate.numeric_accepted = candidate
                .probe
                .as_ref()
                .is_some_and(ProbeReport::numeric_passed)
                && candidate.cleanup.error.is_none();
        }
    }
    reference_valid
}

fn stop_remaining(results: &mut [Observation], outcome: Outcome, reason: &str) {
    for result in results {
        if result.outcome == Outcome::NotRun {
            result.outcome = outcome;
            result.note = format!("The request did not start: {reason}");
        }
    }
}
fn cleanup_probe_targets(run_root: &Path, work: &Path) -> Result<Vec<PathBuf>> {
    let relative = work
        .strip_prefix(run_root)
        .context("Probe cleanup is outside the current run")?;
    ensure!(
        !relative.as_os_str().is_empty(),
        "Probe cleanup cannot use the run root"
    );
    let mut path = run_root.to_owned();
    for component in relative.components() {
        ensure!(
            matches!(component, std::path::Component::Normal(_)),
            "Probe cleanup has an invalid path component"
        );
        path.push(component);
        match fs::symlink_metadata(&path) {
            Ok(metadata) => ensure!(
                metadata.is_dir() && !metadata.file_type().is_symlink(),
                "Probe cleanup cannot traverse a link or a file"
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error).context("Inspect the probe cleanup path"),
        }
    }
    cleanup_run_targets(work)
}

fn save_report(
    out: &Path,
    results: &mut [Observation],
    storage_limits: StorageLimits,
    complete: bool,
) -> Result<bool> {
    let reference_valid = compare(results);
    let passed = complete
        && reference_valid
        && results
            .iter()
            .all(|result| result.outcome == Outcome::Pass && result.cleanup.error.is_none());
    let report = Report {
        schema: 4,
        outcome: results
            .iter()
            .map(|result| result.outcome)
            .find(|outcome| *outcome != Outcome::Pass)
            .unwrap_or(Outcome::Pass),
        passed,
        numeric_accepted: complete
            && reference_valid
            && results.iter().all(|result| result.numeric_accepted),
        reference_valid,
        note: if reference_valid {
            "All candidates use the successful rustc O0 reference".to_owned()
        } else {
            "No valid rustc O0 reference is available".to_owned()
        },
        complete,
        storage_limits,
        detail: first_cause(results).or_else(|| passed.then(|| pass_detail(results.len()))),
        results,
    };
    let path = out.join("report.json");
    lab::write_json(&path, &report)?;
    if complete {
        for result in report.results {
            crate::output::line(format_args!(
                "{} O{}: {}",
                result.backend.name(),
                result.opt_level,
                result.outcome.name()
            ));
        }
        crate::output::line(format_args!("Self-test: {}", report.outcome.name()));
        crate::output::line(format_args!("Report: {}", path.display()));
    }
    Ok(report.passed)
}

pub fn run(manifest: &Path, out: &Path, settings: Settings<'_>) -> Result<bool> {
    let Settings {
        cases,
        seed,
        size,
        toolchain,
        timeout,
        daemons,
        codegen_backends,
        codegen,
        storage_limits,
    } = settings;
    ensure!(
        (1..=32).contains(&cases),
        "The probe case count must be 1 through 32"
    );
    ensure!(
        (3..=256).contains(&size),
        "The probe size must be 3 through 256"
    );
    ensure!(!toolchain.is_empty(), "The Rust toolchain is empty");
    let timeout_ms =
        u64::try_from(timeout.as_millis()).context("The process timeout is too large")?;
    ensure!(
        timeout_ms > 0,
        "The process timeout must be at least one millisecond"
    );
    ensure!(
        daemons.iter().all(|backend| {
            !matches!(
                backend,
                RustBackend::Rustc | RustBackend::CgClif | RustBackend::CgGcc
            )
        }),
        "The daemon list must contain only daemon backends"
    );
    ensure!(
        codegen_backends
            .iter()
            .all(|backend| matches!(backend, RustBackend::CgClif | RustBackend::CgGcc)),
        "The codegen list must contain only cg-clif or cg-gcc"
    );
    ensure!(
        manifest.is_file(),
        "The manifest is not a file at {}",
        manifest.display()
    );
    let manifest = manifest
        .canonicalize()
        .with_context(|| format!("Find manifest {}", manifest.display()))?;
    validate_manifest(&manifest)?;
    lab::reserve_directory(out)?;
    let out = out.canonicalize()?;
    let budget = StorageBudget::new(&out, storage_limits)?;
    let config = Config {
        schema: 3,
        manifest,
        source: out.join("source"),
        cases,
        seed,
        size,
        toolchain: toolchain.to_owned(),
        timeout_ms,
        daemons,
        codegen_backends,
        codegen,
        storage_limits,
    };
    lab::write_json(&out.join("config.json"), &config)?;
    let requests = requests(&config.daemons, &config.codegen_backends);
    let probe_work = |index: usize, request: Request| {
        out.join("probes").join(format!(
            "{index}-{}-o{}",
            request.backend.name(),
            request.opt_level
        ))
    };
    if let Err(error) = snapshot(&config.manifest, &config.source) {
        let mut results: Vec<_> = requests
            .iter()
            .enumerate()
            .map(|(index, &request)| {
                failed_observation(
                    request,
                    index,
                    probe_work(index, request),
                    Outcome::HarnessError,
                    format!("Source snapshot failed: {error:#}"),
                )
            })
            .collect();
        return save_report(&out, &mut results, storage_limits, true);
    }
    let mut runner = match budget
        .check()
        .and_then(|_| RustRunner::new(&out, toolchain, timeout))
    {
        Ok(runner) => runner,
        Err(error) => {
            let mut results: Vec<_> = requests
                .iter()
                .enumerate()
                .map(|(index, &request)| {
                    failed_observation(
                        request,
                        index,
                        probe_work(index, request),
                        error_outcome(&error),
                        format!("Compiler setup failed: {error:#}"),
                    )
                })
                .collect();
            return save_report(&out, &mut results, storage_limits, true);
        }
    };
    runner.set_storage_budget(budget.clone());
    runner.set_codegen_config(config.codegen.clone());
    let expected: Vec<_> = (0..cases)
        .map(|index| {
            let seed = seed.wrapping_add(u64::from(index));
            (seed, generate(seed, size).expected())
        })
        .collect();
    let mut results: Vec<_> = requests
        .iter()
        .enumerate()
        .map(|(index, &request)| {
            failed_observation(
                request,
                index,
                probe_work(index, request),
                Outcome::NotRun,
                "The request did not start".to_owned(),
            )
        })
        .collect();
    save_report(&out, &mut results, storage_limits, false)?;
    let mut stop: Option<(Outcome, String)> = None;
    for (index, request) in requests.into_iter().enumerate() {
        if let Some((outcome, reason)) = &stop {
            stop_remaining(&mut results[index..], *outcome, reason);
            break;
        }
        if let Err(error) = budget.check() {
            let outcome = error_outcome(&error);
            stop = Some((outcome, format!("{error:#}")));
            results[index].outcome = outcome;
            results[index].note = format!("The request did not start: {error:#}");
            save_report(&out, &mut results, storage_limits, false)?;
            continue;
        }
        let work = probe_work(index, request);
        let mut arguments = vec![
            "self-probe".to_owned(),
            "--cases".to_owned(),
            cases.to_string(),
            "--seed".to_owned(),
            seed.to_string(),
            "--size".to_owned(),
            size.to_string(),
            "--work".to_owned(),
            work.to_string_lossy().into_owned(),
            "--toolchain".to_owned(),
            toolchain.to_owned(),
            "--timeout-ms".to_owned(),
            timeout_ms.to_string(),
        ];
        if request.numeric_only() {
            arguments.push("--numeric-only".to_owned());
        }
        let mut observation = match runner.run_project(
            &config.source.join("Cargo.toml"),
            "compiler-lab",
            request.backend,
            request.opt_level,
            &arguments,
        ) {
            Ok(rust_run) => observe(request, index, work, rust_run, &expected),
            Err(error) => failed_observation(
                request,
                index,
                work,
                error_outcome(&error),
                format!("{error:#}"),
            ),
        };
        if observation.outcome == Outcome::StorageLimit {
            stop = Some((Outcome::StorageLimit, observation.note.clone()));
        }
        match runner.cleanup_project_target(request.backend, request.opt_level) {
            Ok(removed) => observation.cleanup.removed_targets.extend(removed),
            Err(error) => observation.cleanup.error = Some(format!("{error:#}")),
        }
        match cleanup_probe_targets(&out, &observation.probe_work) {
            Ok(removed) => observation.cleanup.removed_targets.extend(removed),
            Err(error) => {
                let note = format!("{error:#}");
                observation.cleanup.error = Some(match observation.cleanup.error.take() {
                    Some(previous) => format!("{previous}\n{note}"),
                    None => note,
                });
            }
        }
        if stop.is_none()
            && let Some(error) = &observation.cleanup.error
        {
            stop = Some((
                Outcome::HarnessError,
                format!("Target cleanup failed: {error}"),
            ));
        }
        results[index] = observation;
        save_report(&out, &mut results, storage_limits, false)?;
    }
    save_report(&out, &mut results, storage_limits, true)
}

#[test]
fn a_self_test_pass_names_its_backend_count() {
    assert_eq!(pass_detail(1), "One backend self-test passed.");
    assert_eq!(
        pass_detail(3),
        "Every one of the 3 backend self-tests passed."
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::self_probe::ProbeCase;
    use compiler_lab::process::ProcessOutput;

    #[test]
    fn invalid_manifest_paths_do_not_create_a_session() {
        let directory = tempfile::tempdir().unwrap();
        let out = directory.path().join("out");
        for manifest in [
            directory.path().to_path_buf(),
            directory.path().join("missing.toml"),
        ] {
            let error = run(
                &manifest,
                &out,
                Settings {
                    cases: 1,
                    seed: 1,
                    size: 3,
                    toolchain: "unused",
                    timeout: Duration::from_secs(1),
                    daemons: Vec::new(),
                    codegen_backends: Vec::new(),
                    codegen: CodegenConfig::default(),
                    storage_limits: StorageLimits::default(),
                },
            )
            .unwrap_err();
            assert!(error.to_string().contains(&manifest.display().to_string()));
            assert!(!out.exists());
        }
    }

    fn probe(value: u64) -> ProbeReport {
        ProbeReport {
            schema: crate::self_probe::SCHEMA,
            cases: vec![ProbeCase {
                seed: 9,
                expected: vec![value],
                interpreter: vec![value],
                none: vec![value],
                speed: vec![value],
                speed_and_size: vec![value],
                rustc: vec![value],
                wasm_cranelift: vec![value],
                wasm_winch: vec![value],
            }],
            panics: crate::panic_probe::passing_checks(),
            unsupported_panics: Vec::new(),
        }
    }

    fn numeric_probe(value: u64) -> ProbeReport {
        let mut report = probe(value);
        report.panics.clear();
        report.unsupported_panics = crate::panic_probe::Scenario::ALL.to_vec();
        report
    }

    fn numeric_observation(report: ProbeReport, status: ProcessStatus) -> Observation {
        observe(
            Request {
                backend: RustBackend::CgClif,
                opt_level: 2,
            },
            1,
            PathBuf::new(),
            RustRun {
                build: ProcessOutput {
                    peak_group_rss_bytes: None,
                    termination: compiler_lab::process::ProcessTermination::unknown(
                        compiler_lab::process::UnknownTermination::Unavailable,
                    ),
                    status: ProcessStatus::Success,
                    exit_code: Some(0),
                    stdout_utf8: Some(true),
                    stderr_utf8: Some(true),
                    stdout_raw: None,
                    stderr_raw: None,
                    stdout: String::new(),
                    stderr: String::new(),
                    elapsed_ms: 0,
                },
                execution: Some(ProcessOutput {
                    peak_group_rss_bytes: None,
                    termination: compiler_lab::process::ProcessTermination::unknown(
                        compiler_lab::process::UnknownTermination::Unavailable,
                    ),
                    exit_code: Some(if status == ProcessStatus::Success {
                        0
                    } else {
                        1
                    }),
                    status,
                    stdout_utf8: Some(true),
                    stderr_utf8: Some(true),
                    stdout_raw: None,
                    stderr_raw: None,
                    stdout: serde_json::to_string(&report).unwrap(),
                    stderr: String::new(),
                    elapsed_ms: 0,
                }),
                backend_verified: true,
                evidence: String::new(),
                preparation: None,
            },
            &[(9, vec![7])],
        )
    }

    #[test]
    fn codegen_requests_use_both_levels_and_daemons_keep_level_zero() {
        let requests = requests(
            &[RustBackend::Rustd],
            &[RustBackend::CgClif, RustBackend::CgGcc],
        );
        assert_eq!(requests.len(), 7);
        assert_eq!(requests[2].backend, RustBackend::Rustd);
        assert_eq!(requests[2].opt_level, 0);
        assert!(!requests[2].numeric_only());
        for (request, (backend, opt_level)) in requests[3..].iter().zip([
            (RustBackend::CgClif, 0),
            (RustBackend::CgClif, 2),
            (RustBackend::CgGcc, 0),
            (RustBackend::CgGcc, 2),
        ]) {
            assert_eq!(request.backend, backend);
            assert_eq!(request.opt_level, opt_level);
            assert!(request.numeric_only());
        }
    }

    #[test]
    fn numeric_success_is_unsupported_and_never_a_complete_pass() {
        let directory = tempfile::tempdir().unwrap();
        let limits = StorageLimits {
            max_bytes: 1024 * 1024,
            min_free_bytes: 0,
        };
        let candidate = numeric_observation(numeric_probe(7), ProcessStatus::Success);
        assert_eq!(candidate.outcome, Outcome::Unsupported);
        let mut results = vec![observation(true, Outcome::Pass, Some(probe(7))), candidate];
        assert!(!save_report(directory.path(), &mut results, limits, true).unwrap());
        assert_eq!(results[1].outcome, Outcome::Unsupported);
        assert!(results[1].numeric_accepted);
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(directory.path().join("report.json")).unwrap())
                .unwrap();
        assert_eq!(report["schema"], 4);
        assert_eq!(report["passed"], false);
        assert_eq!(report["numeric_accepted"], true);
        assert_eq!(report["results"][1]["outcome"], "unsupported");
        assert_eq!(report["results"][1]["numeric_accepted"], true);
        assert_eq!(
            report["results"][1]["probe"]["unsupported_panics"],
            serde_json::to_value(crate::panic_probe::Scenario::ALL).unwrap()
        );
    }

    #[test]
    fn numeric_only_reports_need_explicit_unsupported_panic_checks() {
        let mut missing = numeric_probe(7);
        missing.unsupported_panics.pop();
        assert_eq!(
            numeric_observation(missing, ProcessStatus::Success).outcome,
            Outcome::ProbeFailure
        );
        assert_eq!(
            numeric_observation(probe(7), ProcessStatus::Success).outcome,
            Outcome::ProbeFailure
        );
        assert!(validate_probe(&numeric_probe(7), &[(9, vec![7])], false).is_err());
    }

    #[test]
    fn numeric_mismatch_fails_before_unsupported_acceptance() {
        for mode in 0..7 {
            let mut report = numeric_probe(7);
            let case = &mut report.cases[0];
            let values = match mode {
                0 => &mut case.interpreter,
                1 => &mut case.none,
                2 => &mut case.speed,
                3 => &mut case.speed_and_size,
                4 => &mut case.rustc,
                5 => &mut case.wasm_cranelift,
                _ => &mut case.wasm_winch,
            };
            values[0] = 8;
            let candidate = numeric_observation(report, ProcessStatus::Success);
            assert_eq!(candidate.outcome, Outcome::ProbeFailure);
            assert!(!candidate.numeric_accepted);
        }

        let mut candidate = numeric_observation(numeric_probe(7), ProcessStatus::Success);
        candidate.probe.as_mut().unwrap().cases[0].seed = 10;
        let mut results = vec![observation(true, Outcome::Pass, Some(probe(7))), candidate];
        assert!(compare(&mut results));
        assert_eq!(results[1].outcome, Outcome::Mismatch);
        assert!(!results[1].numeric_accepted);
    }

    #[test]
    fn failed_reference_precedes_numeric_acceptance_without_hiding_failures() {
        let mut results = vec![
            observation(true, Outcome::CompilerFailure, None),
            numeric_observation(numeric_probe(7), ProcessStatus::Success),
            numeric_observation(numeric_probe(7), ProcessStatus::Timeout),
            numeric_observation(numeric_probe(7), ProcessStatus::Failure),
        ];
        assert!(!compare(&mut results));
        assert_eq!(results[1].outcome, Outcome::NoReference);
        assert!(!results[1].numeric_accepted);
        assert_eq!(results[2].outcome, Outcome::Timeout);
        assert_eq!(results[3].outcome, Outcome::ExecutionFailure);
    }

    #[test]
    fn invalid_reference_cannot_accept_numeric_candidates() {
        let mut invalid = probe(7);
        invalid.panics.clear();
        let mut results = vec![
            observation(true, Outcome::Pass, Some(invalid)),
            numeric_observation(numeric_probe(7), ProcessStatus::Success),
        ];
        assert!(!compare(&mut results));
        assert_eq!(results[1].outcome, Outcome::NoReference);
        assert!(!results[1].numeric_accepted);
    }

    #[test]
    fn numeric_cleanup_failure_prevents_numeric_acceptance() {
        let mut candidate = numeric_observation(numeric_probe(7), ProcessStatus::Success);
        candidate.cleanup.error = Some("The cleanup path is a symbolic link".to_owned());
        let mut results = vec![observation(true, Outcome::Pass, Some(probe(7))), candidate];
        assert!(compare(&mut results));
        assert_eq!(results[1].outcome, Outcome::Unsupported);
        assert!(!results[1].numeric_accepted);
    }

    #[test]
    fn numeric_evidence_cannot_hide_compiler_or_storage_failures() {
        for (verified, build_status, execution_status, outcome) in [
            (
                false,
                ProcessStatus::Success,
                ProcessStatus::Success,
                Outcome::Unverified,
            ),
            (
                true,
                ProcessStatus::Failure,
                ProcessStatus::Success,
                Outcome::CompilerFailure,
            ),
            (
                true,
                ProcessStatus::Timeout,
                ProcessStatus::Success,
                Outcome::Timeout,
            ),
            (
                true,
                ProcessStatus::StorageLimit,
                ProcessStatus::Success,
                Outcome::StorageLimit,
            ),
            (
                false,
                ProcessStatus::Success,
                ProcessStatus::StorageLimit,
                Outcome::StorageLimit,
            ),
        ] {
            let mut run = numeric_observation(numeric_probe(7), ProcessStatus::Success)
                .rust_run
                .unwrap();
            run.backend_verified = verified;
            run.build.status = build_status;
            run.execution.as_mut().unwrap().status = execution_status;
            let result = observe(
                Request {
                    backend: RustBackend::CgGcc,
                    opt_level: 0,
                },
                1,
                PathBuf::new(),
                run,
                &[(9, vec![7])],
            );
            assert_eq!(result.outcome, outcome);
            assert!(!result.numeric_accepted);
        }
    }

    fn observation(reference: bool, outcome: Outcome, probe: Option<ProbeReport>) -> Observation {
        Observation {
            backend: RustBackend::Rustc,
            opt_level: if reference { 0 } else { 2 },
            reference,
            outcome,
            numeric_accepted: false,
            note: String::new(),
            probe_work: PathBuf::new(),
            rust_run: None,
            probe,
            cleanup: Cleanup::default(),
        }
    }

    #[test]
    fn a_storage_stop_names_the_budget() {
        let mut result = observation(true, Outcome::StorageLimit, None);
        result.note = "Compiler setup failed: The storage budget stopped the command: used 1 byte, maximum 0 bytes, free 2 bytes, minimum free 0 bytes.".to_owned();
        assert_eq!(
            first_cause(&[result]).as_deref(),
            Some(
                "The storage budget stopped rustc O0: used 1 byte, maximum 0 bytes, free 2 bytes, minimum free 0 bytes."
            )
        );
    }

    #[test]
    fn failed_reference_cannot_pass_candidates() {
        let mut results = vec![
            observation(true, Outcome::CompilerFailure, None),
            observation(false, Outcome::Pass, Some(probe(7))),
            observation(false, Outcome::Timeout, None),
        ];
        assert!(!compare(&mut results));
        assert_eq!(results[1].outcome, Outcome::NoReference);
        assert_eq!(results[2].outcome, Outcome::Timeout);
    }

    #[test]
    fn comparison_checks_every_probe_mode() {
        for mode in 0..7 {
            let reference = probe(7);
            let mut candidate = probe(7);
            let case = &mut candidate.cases[0];
            let values = match mode {
                0 => &mut case.interpreter,
                1 => &mut case.none,
                2 => &mut case.speed,
                3 => &mut case.speed_and_size,
                4 => &mut case.rustc,
                5 => &mut case.wasm_cranelift,
                _ => &mut case.wasm_winch,
            };
            values[0] = 8;
            let mut results = vec![
                observation(true, Outcome::Pass, Some(reference)),
                observation(false, Outcome::Pass, Some(candidate)),
            ];
            assert!(compare(&mut results));
            assert_eq!(results[1].outcome, Outcome::Mismatch);
        }
    }

    #[test]
    fn empty_and_truncated_probe_reports_fail() {
        let expected = vec![(9, vec![7, 8])];
        assert!(
            validate_probe(
                &ProbeReport {
                    schema: crate::self_probe::SCHEMA,
                    cases: Vec::new(),
                    panics: crate::panic_probe::passing_checks(),
                    unsupported_panics: Vec::new(),
                },
                &expected,
                false,
            )
            .is_err()
        );
        assert!(validate_probe(&probe(7), &expected, false).is_err());
    }

    #[test]
    fn panic_failure_fails_the_compiler_build() {
        let request = Request {
            backend: RustBackend::Rustc,
            opt_level: 0,
        };
        for scenario in 0..crate::panic_probe::Scenario::ALL.len() {
            let mut report = probe(7);
            report.panics[scenario].execution.stdout = report.panics[scenario]
                .execution
                .stdout
                .replace("drop:middle\n", "");
            for status in [ProcessStatus::Success, ProcessStatus::Failure] {
                let build = ProcessOutput {
                    peak_group_rss_bytes: None,
                    termination: compiler_lab::process::ProcessTermination::unknown(
                        compiler_lab::process::UnknownTermination::Unavailable,
                    ),
                    status: ProcessStatus::Success,
                    exit_code: Some(0),
                    stdout_utf8: Some(true),
                    stderr_utf8: Some(true),
                    stdout_raw: None,
                    stderr_raw: None,
                    stdout: String::new(),
                    stderr: String::new(),
                    elapsed_ms: 0,
                };
                let execution = ProcessOutput {
                    peak_group_rss_bytes: None,
                    termination: compiler_lab::process::ProcessTermination::unknown(
                        compiler_lab::process::UnknownTermination::Unavailable,
                    ),
                    exit_code: Some(if status == ProcessStatus::Success {
                        0
                    } else {
                        1
                    }),
                    status,
                    stdout_utf8: Some(true),
                    stderr_utf8: Some(true),
                    stdout_raw: None,
                    stderr_raw: None,
                    stdout: serde_json::to_string(&report).unwrap(),
                    stderr: String::new(),
                    elapsed_ms: 0,
                };
                let run = RustRun {
                    build,
                    execution: Some(execution),
                    backend_verified: true,
                    evidence: String::new(),
                    preparation: None,
                };
                let result = observe(request, 0, PathBuf::new(), run, &[(9, vec![7])]);
                assert_eq!(result.outcome, Outcome::ProbeFailure);
                assert!(!result.probe.unwrap().panics[scenario].passed());
            }
        }
    }

    #[test]
    fn process_locations_and_elapsed_times_do_not_cause_mismatch() {
        let reference = probe(7);
        let mut candidate = probe(7);
        for check in &mut candidate.panics {
            check.execution.elapsed_ms = 17;
            check.execution.stderr = format!(
                "thread 'candidate' panicked at /other/file.rs:42:2:\n{}\n",
                check.expected.panic_payload,
            );
        }
        let mut results = vec![
            observation(true, Outcome::Pass, Some(reference)),
            observation(false, Outcome::Pass, Some(candidate)),
        ];
        assert!(compare(&mut results));
        assert_eq!(results[1].outcome, Outcome::Pass);
    }

    #[test]
    fn successful_probe_cannot_hide_process_or_compiler_failures() {
        let request = Request {
            backend: RustBackend::Rustc,
            opt_level: 0,
        };
        let output = ProcessOutput {
            peak_group_rss_bytes: None,
            termination: compiler_lab::process::ProcessTermination::unknown(
                compiler_lab::process::UnknownTermination::Unavailable,
            ),
            status: ProcessStatus::Success,
            exit_code: Some(0),
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
            stdout: serde_json::to_string(&probe(7)).unwrap(),
            stderr: String::new(),
            elapsed_ms: 0,
        };
        let expected = vec![(9, vec![7])];
        for (verified, build_status, execution_status, outcome) in [
            (
                false,
                ProcessStatus::Success,
                ProcessStatus::Success,
                Outcome::Unverified,
            ),
            (
                true,
                ProcessStatus::Failure,
                ProcessStatus::Success,
                Outcome::CompilerFailure,
            ),
            (
                true,
                ProcessStatus::Timeout,
                ProcessStatus::Success,
                Outcome::Timeout,
            ),
            (
                true,
                ProcessStatus::StorageLimit,
                ProcessStatus::Success,
                Outcome::StorageLimit,
            ),
            (
                true,
                ProcessStatus::Success,
                ProcessStatus::StorageLimit,
                Outcome::StorageLimit,
            ),
            (
                false,
                ProcessStatus::Success,
                ProcessStatus::StorageLimit,
                Outcome::StorageLimit,
            ),
            (
                true,
                ProcessStatus::Success,
                ProcessStatus::Timeout,
                Outcome::Timeout,
            ),
            (
                true,
                ProcessStatus::Success,
                ProcessStatus::Failure,
                Outcome::ExecutionFailure,
            ),
        ] {
            let mut build = output.clone();
            build.status = build_status;
            let mut execution = output.clone();
            execution.status = execution_status;
            let run = RustRun {
                build,
                execution: Some(execution),
                backend_verified: verified,
                evidence: String::new(),
                preparation: None,
            };
            let result = observe(request, 0, PathBuf::new(), run, &expected);
            assert_eq!(result.outcome, outcome);
        }
    }

    #[test]
    fn storage_stop_keeps_completed_results_and_marks_every_remaining_request() {
        let mut results = vec![
            observation(true, Outcome::Pass, Some(probe(7))),
            observation(false, Outcome::CompilerFailure, None),
            observation(false, Outcome::NotRun, None),
            observation(false, Outcome::NotRun, None),
        ];
        stop_remaining(
            &mut results,
            Outcome::StorageLimit,
            "The run exceeds its storage limit",
        );
        assert_eq!(results[0].outcome, Outcome::Pass);
        assert!(results[0].probe.is_some());
        assert_eq!(results[1].outcome, Outcome::CompilerFailure);
        assert_eq!(results[2].outcome, Outcome::StorageLimit);
        assert_eq!(results[3].outcome, Outcome::StorageLimit);
        assert!(compare(&mut results));
        assert_eq!(results[2].outcome, Outcome::StorageLimit);
    }

    #[test]
    fn storage_errors_are_resource_results() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("evidence.txt"), b"evidence").unwrap();
        let budget = StorageBudget::new(
            directory.path(),
            StorageLimits {
                max_bytes: 1,
                min_free_bytes: 0,
            },
        )
        .unwrap();
        let error = budget.check().unwrap_err().context("Request storage check");
        assert_eq!(error_outcome(&error), Outcome::StorageLimit);
        let error = anyhow::Error::new(CompilerStorageStop {
            evidence: directory.path().to_owned(),
            detail: "The process exceeded the storage limit".to_owned(),
        })
        .context("Daemon readiness check");
        assert_eq!(error_outcome(&error), Outcome::StorageLimit);
        assert_eq!(
            fs::read(directory.path().join("evidence.txt")).unwrap(),
            b"evidence"
        );
    }

    #[test]
    fn progress_report_cannot_claim_success_before_all_requests_finish() {
        let directory = tempfile::tempdir().unwrap();
        let limits = StorageLimits {
            max_bytes: 1024 * 1024,
            min_free_bytes: 0,
        };
        let mut results = vec![
            observation(true, Outcome::Pass, Some(probe(7))),
            observation(false, Outcome::NotRun, None),
        ];
        assert!(!save_report(directory.path(), &mut results, limits, false).unwrap());
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(directory.path().join("report.json")).unwrap())
                .unwrap();
        assert_eq!(report["complete"], false);
        assert_eq!(report["passed"], false);
        assert_eq!(report["results"][0]["outcome"], "pass");
        assert_eq!(report["results"][1]["outcome"], "not_run");
        stop_remaining(&mut results, Outcome::StorageLimit, "Storage limit");
        assert!(!save_report(directory.path(), &mut results, limits, true).unwrap());
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(directory.path().join("report.json")).unwrap())
                .unwrap();
        assert_eq!(report["complete"], true);
        assert_eq!(report["results"][0]["outcome"], "pass");
        assert_eq!(report["results"][1]["outcome"], "storage_limit");
    }

    #[test]
    fn cleanup_error_prevents_a_successful_campaign_result() {
        let directory = tempfile::tempdir().unwrap();
        let limits = StorageLimits {
            max_bytes: 1024 * 1024,
            min_free_bytes: 0,
        };
        let mut results = vec![observation(true, Outcome::Pass, Some(probe(7)))];
        results[0]
            .cleanup
            .removed_targets
            .push(PathBuf::from("owned/target"));
        results[0].cleanup.error = Some("The cleanup path is a symbolic link".to_owned());
        assert!(!save_report(directory.path(), &mut results, limits, true).unwrap());
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(directory.path().join("report.json")).unwrap())
                .unwrap();
        assert_eq!(report["results"][0]["outcome"], "pass");
        assert_eq!(
            report["results"][0]["cleanup"]["removed_targets"][0],
            "owned/target"
        );
        assert!(report["results"][0]["cleanup"]["error"].is_string());
    }

    #[cfg(unix)]
    #[test]
    fn probe_cleanup_rejects_links_between_the_run_and_probe_root() {
        use std::os::unix::fs::symlink;
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("run");
        let other = directory.path().join("other");
        let target = other.join("request/rust-workspaces/rustc-o0/target");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("evidence.txt"), b"other run").unwrap();
        symlink(&other, root.join("probes")).unwrap();
        assert!(cleanup_probe_targets(&root, &root.join("probes/request")).is_err());
        assert!(cleanup_probe_targets(&root, &other.join("request")).is_err());
        assert_eq!(fs::read(target.join("evidence.txt")).unwrap(), b"other run");
    }
}
