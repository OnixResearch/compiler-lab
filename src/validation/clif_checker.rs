//! Bounded allocation checks, actual spill ranges, and native comparisons.

use super::{CommonOptions, Outcome, Session, hash_file};
use crate::case::Case;
use crate::engine::allocation_control::{self, CheckerOutcome, ControlReport};
use crate::engine::{
    CheckStatus, CompilationEvidence, CompilationFailure, NativeProgram, ValueLocationRange,
    pressure,
};
use crate::process::ProcessOutput;
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

const SCHEMA: u32 = 1;
const MODES: [&str; 4] = [
    "none",
    "checked-none",
    "checked-speed",
    "checked-speed_and_size",
];
const SCOPE: &str = "Bounded integer pressure fixture, real allocation-checker controls, and sampled native agreement on this host. No whole-compiler proof or performance claim.";
const SOURCES: [(&str, &str); 4] = [
    ("pressure.rs", include_str!("../engine/pressure.rs")),
    (
        "allocation_control.rs",
        include_str!("../engine/allocation_control.rs"),
    ),
    ("engine.rs", include_str!("../engine.rs")),
    ("clif_checker.rs", include_str!("clif_checker.rs")),
];

#[derive(Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Repeat the exact retained subject and controls from this report or directory.
    #[arg(long)]
    pub replay: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Artifact {
    path: PathBuf,
    blake3: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerRequest {
    schema: u32,
    subject: String,
    mode: String,
    inputs: Vec<[u64; 2]>,
    expected: Vec<u64>,
    source_blake3: BTreeMap<String, String>,
    compiler_binary_blake3: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct SpillReload {
    value_label: u32,
    stack_range: [u32; 2],
    stack_offset: i64,
    stack_location: String,
    register_range: [u32; 2],
    register_location: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerRecord {
    schema: u32,
    subject: String,
    mode: String,
    stage: String,
    outcome: Outcome,
    compilation: Option<CompilationEvidence>,
    allocator_control: Option<ControlReport>,
    pressure: CheckStatus,
    spill_reload: Vec<SpillReload>,
    inputs: Vec<[u64; 2]>,
    expected: Vec<u64>,
    actual: Option<Vec<u64>>,
    native_agreement: CheckStatus,
    detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ModeReport {
    mode: String,
    outcome: Outcome,
    process: Option<ProcessOutput>,
    worker: Option<WorkerRecord>,
    receipts: BTreeMap<String, Artifact>,
    replay_identity: CheckStatus,
    detail: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Report {
    schema: u32,
    subject: String,
    scope: String,
    outcome: Outcome,
    executable_blake3: Option<String>,
    inputs: Vec<[u64; 2]>,
    expected: Vec<u64>,
    sources: BTreeMap<String, Artifact>,
    modes: Vec<ModeReport>,
    replay_original: Option<Artifact>,
    replay_receipts: Vec<Artifact>,
    detail: Option<String>,
}

fn source_digests() -> BTreeMap<String, String> {
    SOURCES
        .iter()
        .map(|(name, text)| (name.to_string(), digest(text.as_bytes())))
        .collect()
}

fn digest(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn first_mismatch<T: PartialEq + std::fmt::Debug>(stored: &[T], current: &[T]) -> String {
    match stored
        .iter()
        .zip(current)
        .position(|(left, right)| left != right)
    {
        Some(index) => format!(
            "index {index} holds {:?}, not {:?}",
            stored[index], current[index]
        ),
        None => format!("{} entries, not {}", stored.len(), current.len()),
    }
}

fn inputs() -> Vec<[u64; 2]> {
    let mut result = Vec::with_capacity(64);
    for a in [
        0,
        1,
        2,
        u64::MAX,
        1 << 63,
        0x5555_5555_5555_5555,
        0xaaaa_aaaa_aaaa_aaaa,
        0x0123_4567_89ab_cdef,
    ] {
        for b in [0, 1, 2, 3, 4, 5, 6, u64::MAX] {
            result.push([a, b]);
        }
    }
    result
}

fn expected(inputs: &[[u64; 2]]) -> Vec<u64> {
    inputs
        .iter()
        .map(|&[a, b]| pressure::reference(a, b))
        .collect()
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    let inputs = inputs();
    let mut report = Report {
        schema: SCHEMA,
        subject: pressure::SUBJECT.into(),
        scope: SCOPE.into(),
        outcome: Outcome::Unverified,
        executable_blake3: None,
        expected: expected(&inputs),
        inputs,
        sources: BTreeMap::new(),
        modes: Vec::new(),
        replay_original: None,
        replay_receipts: Vec::new(),
        detail: None,
    };
    if let Err(error) = qualify(&mut session, &options, &mut report) {
        report.outcome = Outcome::from_error(&error);
        report.detail = Some(super::sentence(format!("{error:#}")));
    }
    session.finish(&report, report.outcome == Outcome::Pass)
}

fn qualify(session: &mut Session, options: &Options, report: &mut Report) -> Result<()> {
    session.write("request.json", options)?;
    if !cfg!(unix) {
        report.outcome = Outcome::Unsupported;
        report.detail = Some("Bounded qualification needs Unix process groups.".into());
        return Ok(());
    }
    let executable = std::env::current_exe()?.canonicalize()?;
    let executable_blake3 = hash_file(&executable)?;
    report.executable_blake3 = Some(executable_blake3.clone());
    for (name, source) in SOURCES {
        report.sources.insert(
            name.into(),
            write_bytes(session, &format!("sources/{name}"), source.as_bytes())?,
        );
    }
    let previous = match &options.replay {
        Some(path) => Some(load_replay(session, path, &executable_blake3, report)?),
        None => None,
    };
    if let Some(previous) = &previous {
        report.inputs.clone_from(&previous.inputs);
        report.expected.clone_from(&previous.expected);
    }
    for (index, mode) in MODES.iter().enumerate() {
        let mut result = ModeReport {
            mode: (*mode).into(),
            outcome: Outcome::Unverified,
            process: None,
            worker: None,
            receipts: BTreeMap::new(),
            replay_identity: CheckStatus::NotReached,
            detail: None,
        };
        let original = previous.as_ref().map(|report| &report.modes[index]);
        if let Err(error) = execute_mode(
            session,
            &executable,
            &executable_blake3,
            report,
            &mut result,
            original,
        ) {
            if matches!(result.outcome, Outcome::Pass | Outcome::Unverified) {
                result.outcome = Outcome::from_error(&error);
            }
            append_detail(&mut result.detail, format!("{error:#}"));
        }
        report.modes.push(result);
    }
    report.outcome = report
        .modes
        .iter()
        .find(|mode| mode.outcome != Outcome::Pass)
        .map_or(Outcome::Pass, |mode| mode.outcome);
    if report.outcome == Outcome::Pass {
        report.detail = Some("All four bounded processes retain complete compilation, spill/reload, allocator-control, and native agreement evidence.".into());
    } else if let Some(mode) = report
        .modes
        .iter()
        .find(|mode| mode.outcome != Outcome::Pass)
    {
        report.detail = Some(super::sentence(format!(
            "The {} process ended with {}",
            mode.mode,
            mode.outcome.label()
        )));
    }
    Ok(())
}

fn execute_mode(
    session: &mut Session,
    executable: &Path,
    executable_blake3: &str,
    report: &Report,
    result: &mut ModeReport,
    original: Option<&ModeReport>,
) -> Result<()> {
    let directory = format!("workers/{}", result.mode);
    let request = WorkerRequest {
        schema: SCHEMA,
        subject: pressure::SUBJECT.into(),
        mode: result.mode.clone(),
        inputs: report.inputs.clone(),
        expected: report.expected.clone(),
        source_blake3: source_digests(),
        compiler_binary_blake3: executable_blake3.into(),
    };
    let request_path = format!("{directory}/request.json");
    session.write(&request_path, &request)?;
    result
        .receipts
        .insert("request".into(), artifact(session, &request_path)?);
    let mut command = Command::new(executable);
    command
        .arg("__clif-checker-worker")
        .arg("--mode")
        .arg(&result.mode)
        .arg("--out")
        .arg(session.root.join(&directory));
    let process = session.run(&format!("clif-checker-{}", result.mode), &mut command);
    if let Some(archive) = session.archive(&format!("clif-checker-{}", result.mode)) {
        for file in ["command.json", "process.json", "error.json"] {
            let path = archive.join(file);
            if path.is_file() {
                let relative = path
                    .strip_prefix(&session.root)?
                    .to_str()
                    .context("The command path is not UTF-8")?;
                result
                    .receipts
                    .insert(file.into(), artifact(session, relative)?);
            }
        }
    }
    let process_outcome = match process {
        Ok(process) => {
            let outcome = Outcome::from_process(&process);
            result.process = Some(process);
            outcome
        }
        Err(error) => {
            result.outcome = Outcome::from_error(&error);
            result.detail = Some(super::sentence(format!("{error:#}")));
            result.outcome
        }
    };
    result.outcome = process_outcome;
    let worker_path = format!("{directory}/worker.json");
    let worker_result = (|| -> Result<WorkerRecord> {
        let bytes =
            fs::read(session.root.join(&worker_path)).context("The worker receipt is absent")?;
        let worker: WorkerRecord =
            serde_json::from_slice(&bytes).context("The worker receipt is incomplete")?;
        result
            .receipts
            .insert("worker".into(), artifact(session, &worker_path)?);
        Ok(worker)
    })();
    let worker = match worker_result {
        Ok(worker) => worker,
        Err(error) => {
            if process_outcome == Outcome::Pass {
                result.outcome = Outcome::Unverified;
            }
            append_detail(&mut result.detail, format!("{error:#}"));
            return Ok(());
        }
    };
    result.worker = Some(worker);
    let worker = result
        .worker
        .as_ref()
        .context("The worker receipt is absent")?;
    if let Some(evidence) = &worker.compilation {
        let clif_path = format!("{directory}/generated.clif");
        result.receipts.insert(
            "clif".into(),
            write_bytes(session, &clif_path, evidence.clif.as_bytes())?,
        );
        if let Some(disassembly) = &evidence.disassembly {
            result.receipts.insert(
                "disassembly".into(),
                write_bytes(
                    session,
                    &format!("{directory}/disassembly.txt"),
                    disassembly.as_bytes(),
                )?,
            );
        }
    }
    let validation = validate_worker(worker, &request);
    if let Err(error) = validation {
        if process_outcome == Outcome::Pass {
            result.outcome = Outcome::Unverified;
        }
        append_detail(&mut result.detail, format!("{error:#}"));
        return Ok(());
    }
    if let Some(original) = original {
        let old = original
            .worker
            .as_ref()
            .and_then(|worker| worker.compilation.as_ref())
            .context("The original compilation receipt is absent")?;
        let fresh = worker
            .compilation
            .as_ref()
            .context("The fresh compilation receipt is absent")?;
        if let Err(error) = fresh.compatible_with(old) {
            result.replay_identity = CheckStatus::Fail;
            if process_outcome == Outcome::Pass {
                result.outcome = Outcome::Fail;
            }
            append_detail(
                &mut result.detail,
                format!("Replay identity differs: {error:#}"),
            );
            return Ok(());
        }
        result.replay_identity = CheckStatus::Pass;
    }
    if process_outcome == Outcome::Pass
        || (process_outcome == Outcome::Fail
            && worker.outcome != Outcome::Pass
            && worker.detail.is_some())
    {
        result.outcome = worker.outcome;
    }
    if let Some(detail) = &worker.detail {
        append_detail(&mut result.detail, detail.clone());
    }
    Ok(())
}

fn append_detail(detail: &mut Option<String>, text: String) {
    let text = super::sentence(text);
    if let Some(detail) = detail {
        detail.push('\n');
        detail.push_str(&text);
    } else {
        *detail = Some(text);
    }
}

/// The caller must supply an existing directory with a parent-generated request.
pub fn run_worker(mode: &str, out: &Path) -> Result<bool> {
    let mut record = WorkerRecord {
        schema: SCHEMA,
        subject: pressure::SUBJECT.into(),
        mode: mode.into(),
        stage: "request".into(),
        outcome: Outcome::Unverified,
        compilation: None,
        allocator_control: None,
        pressure: CheckStatus::NotReached,
        spill_reload: Vec::new(),
        inputs: Vec::new(),
        expected: Vec::new(),
        actual: None,
        native_agreement: CheckStatus::NotReached,
        detail: None,
    };
    checkpoint(out, &record)?;
    if let Err(error) = worker_inner(mode, out, &mut record) {
        record.outcome = if let Some(failure) = error.downcast_ref::<CompilationFailure>() {
            record.compilation = Some(failure.evidence.clone());
            if failure.evidence.compilation == CheckStatus::Unsupported {
                Outcome::Unsupported
            } else if failure.evidence.compilation == CheckStatus::Exhausted {
                Outcome::Unverified
            } else {
                Outcome::Fail
            }
        } else {
            Outcome::from_error(&error)
        };
        record.detail = Some(super::sentence(format!("{error:#}")));
    }
    checkpoint(out, &record)?;
    Ok(record.outcome == Outcome::Pass)
}

fn worker_inner(mode: &str, out: &Path, record: &mut WorkerRecord) -> Result<()> {
    ensure!(
        MODES.contains(&mode),
        "The qualification mode is not supported"
    );
    let request: WorkerRequest = serde_json::from_slice(&fs::read(out.join("request.json"))?)?;
    validate_request(&request, mode)?;
    record.inputs.clone_from(&request.inputs);
    record.expected.clone_from(&request.expected);
    record.stage = "allocator_control".into();
    checkpoint(out, record)?;
    record.allocator_control = Some(allocation_control::run()?);
    record.stage = "compilation".into();
    checkpoint(out, record)?;
    let (program, evidence) = NativeProgram::compile_pressure_with_evidence(mode)?;
    record.compilation = Some(evidence);
    let evidence = record
        .compilation
        .as_ref()
        .context("The compilation receipt is absent")?;
    evidence.validate_for_pressure(mode)?;
    record.spill_reload = spill_reload(&evidence.value_locations);
    record.pressure = if record.spill_reload.is_empty() {
        CheckStatus::NotReached
    } else {
        CheckStatus::Pass
    };
    record.stage = "native_execution".into();
    checkpoint(out, record)?;
    let case = Case {
        schema: crate::case::SCHEMA,
        seed: 0,
        inputs: record.inputs.clone(),
        steps: Vec::new(),
        buffers: None,
        contract: None,
    };
    case.validate()?;
    let actual = program.execute(&case);
    record.native_agreement = if actual == record.expected {
        CheckStatus::Pass
    } else {
        CheckStatus::Fail
    };
    record.actual = Some(actual);
    record.stage = "complete".into();
    record.outcome = worker_outcome(record);
    if record.native_agreement == CheckStatus::Fail {
        record.detail = Some(
            "Native outputs differ from the independent wrapping-arithmetic reference.".into(),
        );
    } else if record.pressure != CheckStatus::Pass {
        record.detail = Some("No value has both an actual stack range and a later register range. Pressure remains unverified.".into());
    } else if !control_passed(record.allocator_control.as_ref()) {
        record.detail = Some(
            "The complete positive and intended damaged-allocation controls did not pass.".into(),
        );
    }
    Ok(())
}

fn validate_request(request: &WorkerRequest, mode: &str) -> Result<()> {
    ensure!(
        request.schema == SCHEMA && request.subject == pressure::SUBJECT && request.mode == mode,
        "The worker subject or mode differs"
    );
    ensure!(
        request.inputs == inputs(),
        "The pressure input controls differ"
    );
    ensure!(
        request.expected == expected(&request.inputs),
        "The retained expected outputs differ from the reference"
    );
    ensure!(
        request.source_blake3 == source_digests(),
        "The pressure or checker source identity differs"
    );
    ensure!(
        request.compiler_binary_blake3 == hash_file(&std::env::current_exe()?)?,
        "The compiler executable identity differs"
    );
    Ok(())
}

fn checkpoint(out: &Path, record: &WorkerRecord) -> Result<()> {
    let temporary = out.join("worker.json.tmp");
    let mut file = fs::File::create(&temporary)?;
    serde_json::to_writer_pretty(&mut file, record)?;
    file.write_all(b"\n")?;
    file.flush()?;
    fs::rename(temporary, out.join("worker.json"))?;
    Ok(())
}

fn control_passed(control: Option<&ControlReport>) -> bool {
    control.is_some_and(|control| {
        control.schema == 1 && control.passed
            && matches!(control.positive, CheckerOutcome::Pass)
            && matches!(&control.damaged, CheckerOutcome::Rejected { intended_defect: true, diagnostic } if !diagnostic.is_empty())
            && control.damaged_output.is_some() && control.change.is_some()
            && !control.machine_environment.is_empty() && !control.original_output.raw_debug.is_empty()
    })
}

fn spill_reload(ranges: &[ValueLocationRange]) -> Vec<SpillReload> {
    let mut result = Vec::new();
    for stack in ranges {
        let Some(stack_offset) = stack.stack_offset else {
            continue;
        };
        if stack.start >= stack.end {
            continue;
        }
        if let Some(register) = ranges
            .iter()
            .filter(|range| {
                range.value_label == stack.value_label
                    && range.stack_offset.is_none()
                    && range.start >= stack.end
                    && range.start < range.end
                    && range.location.starts_with("Reg(")
            })
            .min_by_key(|range| range.start)
        {
            result.push(SpillReload {
                value_label: stack.value_label,
                stack_range: [stack.start, stack.end],
                stack_offset,
                stack_location: stack.location.clone(),
                register_range: [register.start, register.end],
                register_location: register.location.clone(),
            });
        }
    }
    result
}

fn worker_outcome(record: &WorkerRecord) -> Outcome {
    if record.native_agreement == CheckStatus::Fail
        || !control_passed(record.allocator_control.as_ref())
    {
        return Outcome::Fail;
    }
    let Some(evidence) = &record.compilation else {
        return Outcome::Unverified;
    };
    let allocation = if record.mode == "none" {
        CheckStatus::Disabled
    } else {
        CheckStatus::Pass
    };
    if evidence.ir_verification != CheckStatus::Pass
        || evidence.compilation != CheckStatus::Pass
        || evidence.allocation_checking != allocation
    {
        return Outcome::Unverified;
    }
    if record.pressure != CheckStatus::Pass || record.native_agreement != CheckStatus::Pass {
        return Outcome::Unverified;
    }
    Outcome::Pass
}

fn validate_worker(record: &WorkerRecord, request: &WorkerRequest) -> Result<()> {
    ensure!(
        record.schema == SCHEMA && record.subject == request.subject && record.mode == request.mode,
        "The worker identity differs"
    );
    ensure!(
        record.inputs == request.inputs && record.expected == request.expected,
        "The worker inputs or expected outputs differ"
    );
    if let Some(evidence) = &record.compilation {
        evidence.validate_for_pressure(&record.mode)?;
        ensure!(
            evidence.compiler_binary_blake3 == request.compiler_binary_blake3,
            "The compiled executable identity differs"
        );
        ensure!(
            record.spill_reload == spill_reload(&evidence.value_locations),
            "The spill/reload receipt differs from the actual allocation ranges"
        );
    }
    if record.stage == "complete" {
        let actual = record
            .actual
            .as_ref()
            .context("The native outputs are absent")?;
        let agreement = if actual == &record.expected {
            CheckStatus::Pass
        } else {
            CheckStatus::Fail
        };
        ensure!(
            record.native_agreement == agreement,
            "The native agreement result differs from the retained outputs"
        );
        ensure!(
            record.outcome == worker_outcome(record),
            "The worker outcome differs from its stage evidence"
        );
    } else {
        ensure!(
            record.outcome != Outcome::Pass,
            "An incomplete worker cannot pass"
        );
    }
    if record.outcome == Outcome::Pass {
        let evidence = record
            .compilation
            .as_ref()
            .context("The compilation receipt is absent")?;
        ensure!(
            evidence
                .disassembly
                .as_ref()
                .is_some_and(|text| !text.is_empty()),
            "The disassembly is absent"
        );
        ensure!(
            evidence
                .machine_code_blake3
                .as_ref()
                .is_some_and(|text| !text.is_empty()),
            "The machine-code identity is absent"
        );
        ensure!(
            !record.spill_reload.is_empty() && record.pressure == CheckStatus::Pass,
            "Actual spill/reload evidence is absent"
        );
    }
    Ok(())
}

fn load_replay(
    session: &Session,
    path: &Path,
    executable_blake3: &str,
    current: &mut Report,
) -> Result<Report> {
    let path = if path.is_dir() {
        path.join("report.json")
    } else {
        path.to_owned()
    };
    let bytes = fs::read(&path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            crate::process::AbsentInput {
                subject: "The original qualification report".to_owned(),
                path: path.display().to_string(),
            }
            .into()
        } else {
            anyhow::Error::new(error).context(format!(
                "The original qualification report is unreadable at {}",
                path.display()
            ))
        }
    })?;
    current.replay_original = Some(write_bytes(session, "replay/original-report.json", &bytes)?);
    let old: Report = serde_json::from_slice(&bytes).with_context(|| {
        format!(
            "The original qualification report does not decode at {}",
            path.display()
        )
    })?;
    ensure!(
        old.schema == SCHEMA,
        "The original report schema is {}, not {SCHEMA}",
        old.schema
    );
    ensure!(
        old.subject == pressure::SUBJECT,
        "The original qualification subject is {}, not {}",
        old.subject,
        pressure::SUBJECT
    );
    ensure!(
        old.scope == SCOPE,
        "The original qualification scope is {}, not {SCOPE}",
        old.scope
    );
    ensure!(
        old.executable_blake3.as_deref() == Some(executable_blake3),
        "The original compiler executable is {}, and the current executable is {executable_blake3}",
        old.executable_blake3.as_deref().unwrap_or("absent")
    );
    let current_inputs = inputs();
    ensure!(
        old.inputs == current_inputs,
        "The original pressure inputs differ: {}",
        first_mismatch(&old.inputs, &current_inputs)
    );
    let current_expected = expected(&current_inputs);
    ensure!(
        old.expected == current_expected,
        "The original pressure outputs differ: {}",
        first_mismatch(&old.expected, &current_expected)
    );
    ensure!(
        old.sources.len() == SOURCES.len(),
        "The original source receipts are incomplete: {} receipts, not {}",
        old.sources.len(),
        SOURCES.len()
    );
    let root = path
        .parent()
        .context("The original report has no directory")?;
    if let Some(receipt) = &old.replay_original {
        let retained = read_receipt(root, receipt)?;
        current.replay_receipts.push(write_bytes(
            session,
            "replay/ancestor-report.json",
            &retained,
        )?);
    }
    for (index, receipt) in old.replay_receipts.iter().enumerate() {
        let retained = read_receipt(root, receipt)?;
        current.replay_receipts.push(write_bytes(
            session,
            &format!("replay/history/{index:04}"),
            &retained,
        )?);
    }
    for (name, text) in SOURCES {
        let receipt = old
            .sources
            .get(name)
            .context("An original source receipt is absent")?;
        let retained = read_receipt(root, receipt)?;
        ensure!(
            retained == text.as_bytes(),
            "The retained source differs: {name}"
        );
        current.replay_receipts.push(write_bytes(
            session,
            &format!("replay/sources/{name}"),
            &retained,
        )?);
    }
    ensure!(
        old.modes.len() == MODES.len(),
        "The original mode controls are incomplete"
    );
    for (mode, original) in MODES.iter().zip(&old.modes) {
        ensure!(
            original.mode == *mode,
            "The original optimization controls differ"
        );
        for (name, receipt) in &original.receipts {
            ensure!(
                name.chars()
                    .all(|character| character.is_ascii_alphanumeric()
                        || matches!(character, '-' | '_' | '.')),
                "The receipt name is not safe"
            );
            let retained = read_receipt(root, receipt)?;
            current.replay_receipts.push(write_bytes(
                session,
                &format!("replay/{mode}/{name}"),
                &retained,
            )?);
        }
        let worker = original
            .worker
            .as_ref()
            .context("The original worker receipt is absent")?;
        let worker_bytes = read_receipt(
            root,
            original
                .receipts
                .get("worker")
                .context("The original worker binding is absent")?,
        )?;
        ensure!(
            serde_json::from_slice::<serde_json::Value>(&worker_bytes)?
                == serde_json::to_value(worker)?,
            "The original worker receipt differs from the report"
        );
        let request_bytes = read_receipt(
            root,
            original
                .receipts
                .get("request")
                .context("The original request binding is absent")?,
        )?;
        let request: WorkerRequest = serde_json::from_slice(&request_bytes)?;
        validate_request(&request, mode)?;
        validate_worker(worker, &request)?;
        ensure!(
            worker.allocator_control.is_some()
                && (worker.stage == "complete"
                    || (worker.stage == "compilation"
                        && worker.compilation.as_ref().is_some_and(|evidence| {
                            evidence.compilation != CheckStatus::Pass
                        }))
                    || (worker.stage == "native_execution"
                        && worker.compilation.as_ref().is_some_and(|evidence| {
                            evidence.compilation == CheckStatus::Pass
                        }))),
            "The original compilation or execution checkpoint is incomplete"
        );
        let evidence = worker
            .compilation
            .as_ref()
            .context("The original compilation receipt is absent")?;
        evidence.validate_for_pressure(mode)?;
        let clif_bytes = read_receipt(
            root,
            original
                .receipts
                .get("clif")
                .context("The retained CLIF binding is absent")?,
        )?;
        ensure!(
            clif_bytes == evidence.clif.as_bytes() && digest(&clif_bytes) == evidence.clif_blake3,
            "The retained CLIF differs"
        );
        if let Some(disassembly) = &evidence.disassembly {
            let disassembly_bytes = read_receipt(
                root,
                original
                    .receipts
                    .get("disassembly")
                    .context("The disassembly binding is absent")?,
            )?;
            ensure!(
                disassembly_bytes == disassembly.as_bytes(),
                "The retained disassembly differs"
            );
        } else {
            ensure!(
                !original.receipts.contains_key("disassembly"),
                "The report binds disassembly that compilation did not produce"
            );
        }
        let process = original
            .process
            .as_ref()
            .context("The original process receipt is absent")?;
        let process_bytes = read_receipt(
            root,
            original
                .receipts
                .get("process.json")
                .context("The original process binding is absent")?,
        )?;
        ensure!(
            serde_json::from_slice::<serde_json::Value>(&process_bytes)?
                == serde_json::to_value(process)?,
            "The original process receipt differs"
        );
        read_receipt(
            root,
            original
                .receipts
                .get("command.json")
                .context("The original command binding is absent")?,
        )?;
    }
    Ok(old)
}

fn read_receipt(root: &Path, artifact: &Artifact) -> Result<Vec<u8>> {
    super::safe_relative(&artifact.path)?;
    let mut path = root.to_owned();
    for component in artifact.path.components() {
        path.push(component);
        ensure!(
            !fs::symlink_metadata(&path)
                .with_context(|| format!(
                    "The retained receipt is absent or unreadable at {}",
                    path.display()
                ))?
                .file_type()
                .is_symlink(),
            "A retained receipt cannot traverse a symbolic link"
        );
    }
    let bytes = fs::read(&path)
        .with_context(|| format!("The retained receipt is unreadable at {}", path.display()))?;
    let actual = digest(&bytes);
    ensure!(
        actual == artifact.blake3,
        "The retained receipt {} holds {}, not {}",
        artifact.path.display(),
        actual,
        artifact.blake3
    );
    Ok(bytes)
}

fn artifact(session: &Session, relative: &str) -> Result<Artifact> {
    super::safe_relative(Path::new(relative))?;
    Ok(Artifact {
        path: relative.into(),
        blake3: hash_file(&session.root.join(relative))?,
    })
}

fn write_bytes(session: &Session, relative: &str, bytes: &[u8]) -> Result<Artifact> {
    super::safe_relative(Path::new(relative))?;
    let path = session.root.join(relative);
    fs::create_dir_all(
        path.parent()
            .context("The receipt has no parent directory")?,
    )?;
    let mut file = session.budget.create_stdout(&path)?;
    file.write_all(bytes)?;
    file.flush()?;
    artifact(session, relative)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(label: u32, start: u32, end: u32, offset: Option<i64>) -> ValueLocationRange {
        ValueLocationRange {
            value_label: label,
            start,
            end,
            location: if offset.is_some() {
                "CFAOffset(-16)"
            } else {
                "Reg(p0)"
            }
            .into(),
            stack_offset: offset,
        }
    }

    #[test]
    fn pressure_needs_a_later_register_for_the_same_value() {
        let stack = range(1, 10, 20, Some(-16));
        assert!(spill_reload(std::slice::from_ref(&stack)).is_empty());
        assert!(spill_reload(&[stack.clone(), range(2, 20, 30, None)]).is_empty());
        assert!(spill_reload(&[range(1, 0, 10, None), stack.clone()]).is_empty());
        assert!(spill_reload(&[stack.clone(), range(1, 15, 25, None)]).is_empty());
        let actual = spill_reload(&[stack, range(1, 20, 30, None)]);
        assert_eq!(actual.len(), 1);
        assert_eq!(actual[0].stack_offset, -16);
        assert_eq!(actual[0].register_range, [20, 30]);
    }

    #[test]
    fn unknown_locations_cannot_prove_a_reload() {
        let stack = range(1, 10, 20, Some(-16));
        let mut unknown = range(1, 20, 30, None);
        unknown.location = "Unassigned".into();
        assert!(spill_reload(&[stack, unknown]).is_empty());
    }

    #[test]
    fn replay_rejects_changed_and_missing_receipts() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("generated.clif");
        let original = b"function original";
        fs::write(&path, original).unwrap();
        let receipt = Artifact {
            path: "generated.clif".into(),
            blake3: digest(original),
        };
        assert_eq!(read_receipt(directory.path(), &receipt).unwrap(), original);
        fs::write(&path, b"function changed").unwrap();
        assert!(read_receipt(directory.path(), &receipt).is_err());
        fs::remove_file(&path).unwrap();
        assert!(read_receipt(directory.path(), &receipt).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn replay_rejects_receipt_symlinks() {
        let directory = tempfile::tempdir().unwrap();
        let external = tempfile::NamedTempFile::new().unwrap();
        fs::write(external.path(), b"retained").unwrap();
        std::os::unix::fs::symlink(external.path(), directory.path().join("receipt")).unwrap();
        let receipt = Artifact {
            path: "receipt".into(),
            blake3: digest(b"retained"),
        };
        assert!(read_receipt(directory.path(), &receipt).is_err());
    }
}
