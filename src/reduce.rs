use crate::lab::{self, CaseReport, Observation, Outcome, RunConfig};
use anyhow::{Context, Result, ensure};
use compiler_lab::{
    case::{Case, OperationMask},
    engine::{CheckStatus, CompilationProfile},
    evaluator::{Condition, Operand, Step},
    process::{ProcessOutput, ProcessStatus},
    source_backend::{
        C_DRIVER_NAMES, C_ZIG_DRIVER, CCompiler, CPP_DRIVER_NAMES, CPP_ZIG_DRIVER, c_compilers,
        executable_artifact, parse_values, tool_identity,
    },
};
use serde::Serialize;
use std::{fs, path::Path, process::Command, time::Duration};

const GUARANTEE: &str = "A complete search reaches a local minimum for the listed transformations. Each accepted change restarts the search. No global minimum is claimed. An evaluation limit can stop the search before a local minimum.";
const TRANSFORMATIONS: &str = "Contiguous input and step chunks at full, repeated half, and single sizes. Inputs retain one row. Constants decrease to zero, one, half, or one cleared bit. Branches become either scalar arm or a simpler condition. Switches lose arms or become scalar actions. Switch labels and immediates decrease without duplicate labels. Loops become scalar steps or use a smaller limit.";
const INPUT_TRANSFORMATIONS: &str = "Remove contiguous input rows at repeated half and single sizes. Keep at least one row. Reduce either input word to zero, one, half, or one cleared bit.";
const UNSUPPORTED: &str = "Reference failures, oracle disagreements, timeouts, invalid output, unavailable tools, unverified compilers, and harness errors are not reduction targets. Compiler failures need a verified panic diagnostic. This reducer does not admit signal exits.";

enum Search<'a> {
    WholeCase(&'a Case),
    RetainedInputs(&'a Case),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct FailureIdentity {
    backend: String,
    phase: String,
    outcome: Outcome,
    exit_code: Option<i32>,
    diagnostic: Option<String>,
    references: Vec<String>,
}

/// Return the reference backends that one lane requires before reduction.
///
/// The capability matrix calls this function, so a new reference backend
/// cannot leave the published inventory stale.
pub(crate) fn reference_names(lane: lab::Lane, compiler_matrix: bool) -> Vec<String> {
    let mut names = Vec::new();
    if lane.includes_clif() {
        names.push("clif-interpreter".to_owned());
    }
    if lane.includes_rust() {
        names.push("rustc-O0".to_owned());
    }
    if lane.includes_wasm() {
        names.push("wasm-cranelift".to_owned());
    }
    if lane.includes_c() {
        names.push("c-o0".to_owned());
        if compiler_matrix {
            names.extend(
                C_DRIVER_NAMES
                    .iter()
                    .copied()
                    .chain(std::iter::once(C_ZIG_DRIVER))
                    .map(|name| format!("c-{name}-o0")),
            );
        }
    }
    if lane.includes_cpp() {
        names.push("cpp-o0".to_owned());
        if compiler_matrix {
            names.extend(
                CPP_DRIVER_NAMES
                    .iter()
                    .copied()
                    .chain(std::iter::once(CPP_ZIG_DRIVER))
                    .map(|name| format!("cpp-{name}-o0")),
            );
        }
    }
    if lane.verilog_reduction() {
        // The profile expands to the three simulator backends in `verilog_failure`.
        names.push("verilog-simulators".to_owned());
    }
    names
}

/// The three simulator backends that the Verilog lane always runs.
const VERILOG_BACKENDS: [&str; 3] = [
    "verilog-icarus",
    "verilog-verilator-O0",
    "verilog-verilator-O3",
];

fn process(observation: &Observation) -> Option<&ProcessOutput> {
    observation.process.as_ref().or_else(|| {
        let run = observation.rust_run.as_ref()?;
        if observation.phase == "build" {
            Some(&run.build)
        } else {
            run.execution.as_ref()
        }
    })
}

fn compiler_verified(observation: &Observation) -> bool {
    if observation.backend.starts_with("clif-") || observation.backend.starts_with("wasm-") {
        observation.phase == "compile_and_execute" && observation.process.is_some()
    } else if observation.backend.starts_with("verilog-") {
        verilog_verified(observation)
    } else if observation.backend.starts_with("c-") || observation.backend.starts_with("cpp-") {
        observation.phase == "execute"
            && matches!(observation.outcome, Outcome::Pass | Outcome::Mismatch)
            && observation.compile_process.as_ref().is_some_and(|build| {
                build.status == ProcessStatus::Success && build.exit_code == Some(0)
            })
            && observation.process.is_some()
    } else {
        observation
            .rust_run
            .as_ref()
            .is_some_and(|run| run.backend_verified)
    }
}

/// One simulator backend produced complete output after a successful build.
///
/// Icarus keeps its elaboration process, and each Verilator mode keeps its
/// build artifact identity in the note.
fn verilog_verified(observation: &Observation) -> bool {
    if observation.phase != "execute"
        || !matches!(
            observation.outcome,
            Outcome::Pass | Outcome::Mismatch | Outcome::OracleDisagreement
        )
    {
        return false;
    }
    if observation
        .process
        .as_ref()
        .is_none_or(|output| output.status != ProcessStatus::Success)
    {
        return false;
    }
    observation
        .compile_process
        .as_ref()
        .is_some_and(|build| build.status == ProcessStatus::Success && build.exit_code == Some(0))
        || observation.note.contains("Artifact: ") && observation.note.contains("BLAKE3: ")
}

fn environment_diagnostic(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    [
        "no such file or directory",
        "no such command:",
        "not installed",
        "permission denied",
        "operation not permitted",
        "no space left",
        "out of memory",
        "memory allocation",
        "cannot allocate memory",
        "resource temporarily unavailable",
        "failed to download",
        "could not resolve host",
        "failed to get",
        "failed to connect",
        "connection refused",
        "dyld:",
        "error while loading shared libraries",
        "failed to load codegen backend",
        "could not load codegen backend",
        "incompatible rustc version",
        "rustc version does not match",
        "failed to load libgccjit",
        "linking with",
        "linker command failed",
        "failed to run custom build command",
    ]
    .iter()
    .any(|marker| text.contains(marker))
}

fn valid_report(case: &Case, config: &RunConfig, report: &CaseReport) -> bool {
    if config.lane.verilog_reduction() {
        return verilog_failure(case, config, report).is_some();
    }
    report.seed == case.seed
        && report.expected == case.expected()
        && valid_compilations(case, config, report)
        && valid_observations(
            report,
            &reference_names(config.lane, config.compiler_matrix),
        )
}

fn valid_compilations(case: &Case, config: &RunConfig, report: &CaseReport) -> bool {
    report.observations.iter().all(|observation| {
        let Some(mode) = observation.backend.strip_prefix("clif-checked-") else {
            return true;
        };
        if !config.clif_profiles.contains(&CompilationProfile::Checked) {
            return false;
        }
        let Some(evidence) = report.compilations.get(&observation.backend) else {
            return false;
        };
        if evidence
            .validate_for_case(case, &format!("checked-{mode}"))
            .is_err()
        {
            return false;
        }
        if matches!(observation.outcome, Outcome::Pass | Outcome::Mismatch) {
            evidence.compilation == CheckStatus::Pass
                && evidence.ir_verification == CheckStatus::Pass
                && evidence.allocation_checking == CheckStatus::Pass
        } else {
            true
        }
    })
}

fn valid_observations(report: &CaseReport, required_references: &[String]) -> bool {
    if report.schema != 1 || report.expected.is_empty() || required_references.is_empty() {
        return false;
    }
    for name in required_references {
        let mut references = report
            .observations
            .iter()
            .filter(|item| &item.backend == name);
        let Some(reference) = references.next() else {
            return false;
        };
        if references.next().is_some()
            || reference.outcome != Outcome::Pass
            || reference.values.as_deref() != Some(report.expected.as_slice())
            || !compiler_verified(reference)
            || process(reference).is_none_or(|output| output.status != ProcessStatus::Success)
        {
            return false;
        }
    }
    !report.observations.iter().any(|item| {
        matches!(
            item.outcome,
            Outcome::Unavailable
                | Outcome::Unverified
                | Outcome::HarnessError
                | Outcome::StorageLimit
        ) || environment_diagnostic(&item.note)
            || process(item).is_some_and(|output| {
                environment_diagnostic(&output.stderr) || environment_diagnostic(&output.stdout)
            })
    })
}

fn panic_diagnostic(text: &str) -> String {
    let mut diagnostic = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if let Some((thread, rest)) = line.split_once("' (")
            && thread.starts_with("thread '")
            && let Some((id, location)) = rest.split_once(") panicked at")
            && !id.is_empty()
            && id.bytes().all(|byte| byte.is_ascii_digit())
        {
            diagnostic.push_str(thread);
            diagnostic.push_str("' panicked at");
            diagnostic.push_str(location);
        } else {
            diagnostic.push_str(line);
        }
    }
    diagnostic
}

fn identity(
    observation: &Observation,
    references: &[String],
    report: &CaseReport,
) -> Option<FailureIdentity> {
    if references.contains(&observation.backend) || !compiler_verified(observation) {
        return None;
    }
    for family in ["c-", "cpp-"] {
        if observation.backend.starts_with(family)
            && observation
                .backend
                .strip_suffix("-o2")
                .is_none_or(|prefix| {
                    !references
                        .iter()
                        .any(|name| name.strip_suffix("-o0") == Some(prefix))
                })
        {
            return None;
        }
    }
    let output = process(observation)?;
    let diagnostic = match observation.outcome {
        Outcome::Mismatch if output.status == ProcessStatus::Success => None,
        Outcome::ExecutionFailure | Outcome::CompilerFailure
            if output.status == ProcessStatus::Failure && output.exit_code.is_some() =>
        {
            let text = output.stderr.trim();
            let checker_failure = report
                .compilations
                .get(&observation.backend)
                .filter(|evidence| evidence.allocation_checking == CheckStatus::Fail);
            if observation.outcome == Outcome::CompilerFailure
                && !text.contains("internal compiler error")
                && !text.contains("panicked at")
                && checker_failure.is_none()
            {
                return None;
            }
            // Remove only the variable thread ID. Preserve the panic location and message.
            Some(match checker_failure {
                Some(evidence) => format!(
                    "{}: {}",
                    evidence.stage,
                    panic_diagnostic(evidence.detail.as_deref()?),
                ),
                None => panic_diagnostic(text),
            })
        }
        _ => return None,
    };
    if observation.outcome == Outcome::Mismatch
        && observation.values.as_ref().is_none_or(Vec::is_empty)
    {
        return None;
    }
    Some(FailureIdentity {
        backend: observation.backend.clone(),
        phase: observation.phase.clone(),
        outcome: observation.outcome,
        exit_code: output.exit_code,
        diagnostic,
        references: references.to_vec(),
    })
}

fn select_failure(case: &Case, config: &RunConfig, report: &CaseReport) -> Option<FailureIdentity> {
    if config.lane.verilog_reduction() {
        return verilog_failure(case, config, report);
    }
    if !valid_report(case, config, report) {
        return None;
    }
    select_observation(
        report,
        &reference_names(config.lane, config.compiler_matrix),
    )
}

/// Admit one RTL failure from three simulator observations.
///
/// Two backends must agree with the integer model in full.
/// Exactly one backend may diverge, and that backend keeps its own outcome.
fn verilog_failure(
    case: &Case,
    config: &RunConfig,
    report: &CaseReport,
) -> Option<FailureIdentity> {
    if !config.lane.verilog_reduction()
        || report.schema != 1
        || report.seed != case.seed
        || report.expected != case.expected()
        || report.expected.is_empty()
    {
        return None;
    }
    if report
        .observations
        .iter()
        .any(|item| !VERILOG_BACKENDS.contains(&item.backend.as_str()))
    {
        return None;
    }
    if report.observations.iter().any(|item| {
        matches!(
            item.outcome,
            Outcome::Unavailable
                | Outcome::Unverified
                | Outcome::HarnessError
                | Outcome::StorageLimit
                | Outcome::InvalidOutput
                | Outcome::Timeout
                | Outcome::CompilerFailure
                | Outcome::ExecutionFailure
        ) || environment_diagnostic(&item.note)
            || process(item).is_some_and(|output| {
                environment_diagnostic(&output.stderr) || environment_diagnostic(&output.stdout)
            })
    }) {
        return None;
    }
    let mut agreeing = Vec::new();
    let mut diverging = Vec::new();
    for backend in VERILOG_BACKENDS {
        let mut items = report
            .observations
            .iter()
            .filter(|item| item.backend == backend);
        let item = items.next()?;
        if items.next().is_some() || !verilog_verified(item) {
            return None;
        }
        let values = item.values.as_ref()?;
        if values.len() != report.expected.len() {
            return None;
        }
        if *values == report.expected {
            agreeing.push(backend.to_owned());
        } else {
            diverging.push((backend, item));
        }
    }
    if diverging.len() == 1 && agreeing.len() == VERILOG_BACKENDS.len() - 1 {
        let (backend, item) = diverging[0];
        if !matches!(
            item.outcome,
            Outcome::Mismatch | Outcome::OracleDisagreement
        ) {
            return None;
        }
        let output = process(item)?;
        return Some(FailureIdentity {
            backend: backend.to_owned(),
            phase: item.phase.clone(),
            outcome: item.outcome,
            exit_code: output.exit_code,
            diagnostic: None,
            references: agreeing,
        });
    }
    // Every simulator agrees with the others, and no simulator matches the model.
    // The relation failure has no backend attribution.
    if agreeing.is_empty() && diverging.len() == VERILOG_BACKENDS.len() {
        let (_, first) = diverging[0];
        let values = first.values.as_ref()?;
        let outcome = first.outcome;
        if !matches!(outcome, Outcome::Mismatch | Outcome::OracleDisagreement)
            || diverging
                .iter()
                .any(|(_, item)| item.values.as_ref() != Some(values) || item.outcome != outcome)
        {
            return None;
        }
        let exit_code = process(first)?.exit_code;
        if diverging
            .iter()
            .any(|(_, item)| process(item).is_none_or(|output| output.exit_code != exit_code))
        {
            return None;
        }
        return Some(FailureIdentity {
            backend: "verilog-simulators".to_owned(),
            phase: first.phase.clone(),
            outcome,
            exit_code,
            diagnostic: None,
            references: vec!["integer-model".to_owned()],
        });
    }
    None
}

fn select_observation(report: &CaseReport, references: &[String]) -> Option<FailureIdentity> {
    report.observations.iter().find_map(|item| {
        let failure = identity(item, references, report)?;
        if failure.outcome == Outcome::Mismatch
            && (item
                .values
                .as_ref()
                .is_none_or(|values| values.len() != report.expected.len())
                || item.values.as_deref() == Some(report.expected.as_slice()))
        {
            return None;
        }
        Some(failure)
    })
}

pub(crate) fn supported(case: &Case, config: &RunConfig, report: &CaseReport) -> bool {
    select_failure(case, config, report).is_some()
}

fn reproduces(
    case: &Case,
    config: &RunConfig,
    report: &CaseReport,
    target: &FailureIdentity,
) -> bool {
    if config.lane.verilog_reduction() {
        return verilog_failure(case, config, report).as_ref() == Some(target);
    }
    valid_report(case, config, report)
        && report.observations.iter().any(|item| {
            identity(item, &target.references, report).as_ref() == Some(target)
                && (item.outcome != Outcome::Mismatch
                    || item.values.as_ref().is_some_and(|values| {
                        values.len() == report.expected.len() && *values != report.expected
                    }))
        })
}

#[derive(Serialize)]
struct Attempt {
    evaluation: u32,
    transformation: String,
    accepted: bool,
    case: Case,
    report: Option<CaseReport>,
    error: Option<String>,
}

#[derive(Serialize)]
struct ReductionReport {
    schema: u32,
    /// The original mask, even when the reduced case uses fewer operations.
    #[serde(skip_serializing_if = "Option::is_none")]
    operation_mask: Option<OperationMask>,
    max_evaluations: u32,
    evaluations: u32,
    success: bool,
    status: String,
    failure: Option<FailureIdentity>,
    local_minimum: bool,
    guarantee: &'static str,
    transformations: &'static str,
    unsupported_failures: &'static str,
    accepted_reductions: Vec<u32>,
    attempts: Vec<Attempt>,
    final_evaluation: Option<u32>,
    /// Standalone reproduction of the minimized C-family wrong result.
    #[serde(skip_serializing_if = "Option::is_none")]
    reproduction: Option<serde_json::Value>,
    /// RTL witness mode and simulator closure for one Verilog target.
    #[serde(skip_serializing_if = "Option::is_none")]
    rtl: Option<serde_json::Value>,
    /// The overall verdict, so a machine reader needs no status text.
    outcome: &'static str,
}

/// Name the observations that stay unsupported, so a refusal is never bare.
fn unsupported_status(saved: &CaseReport) -> String {
    let mut labels: Vec<String> = Vec::new();
    for observation in &saved.observations {
        let label = format!("{} on {}", observation.outcome.label(), observation.backend);
        if !labels.contains(&label) {
            labels.push(label);
        }
    }
    let cause = "The original report has no supported compiler defect.";
    match labels.len() {
        0 => format!("{cause} It holds no observations."),
        1 => format!("{cause} The observation is {}.", labels[0]),
        _ => format!("{cause} The observations are {}.", join_and(&labels)),
    }
}

/// Join names with a final "and", keeping an Oxford comma for three or more.
fn join_and(names: &[String]) -> String {
    match names {
        [only] => only.clone(),
        [first, second] => format!("{first} and {second}"),
        _ => {
            let (last, rest) = names.split_last().expect("a list holds a name");
            format!("{} and {last}", rest.join(", "))
        }
    }
}

impl ReductionReport {
    fn new(
        max_evaluations: u32,
        failure: Option<FailureIdentity>,
        saved: &CaseReport,
        transformations: &'static str,
    ) -> Self {
        Self {
            schema: 1,
            operation_mask: None,
            max_evaluations,
            evaluations: 0,
            success: false,
            status: unsupported_status(saved),
            failure,
            local_minimum: false,
            guarantee: GUARANTEE,
            transformations,
            unsupported_failures: UNSUPPORTED,
            accepted_reductions: Vec::new(),
            attempts: Vec::new(),
            final_evaluation: None,
            reproduction: None,
            rtl: None,
            outcome: "unverified",
        }
    }

    fn attempt<F>(
        &mut self,
        case: &Case,
        transformation: String,
        config: &RunConfig,
        target: &FailureIdentity,
        evaluate: &mut F,
    ) -> Result<bool>
    where
        F: FnMut(&Case) -> Result<CaseReport>,
    {
        if let Some(mask) = &config.mask {
            mask.validate_case(case)?;
        }
        ensure!(
            self.evaluations < self.max_evaluations,
            "The evaluation limit is exhausted"
        );
        self.evaluations += 1;
        let (report, error) = match evaluate(case) {
            Ok(report) => (Some(report), None),
            Err(error) => (None, Some(format!("{error:#}"))),
        };
        let accepted = report
            .as_ref()
            .is_some_and(|report| reproduces(case, config, report, target));
        self.attempts.push(Attempt {
            evaluation: self.evaluations,
            transformation,
            accepted,
            case: case.clone(),
            report,
            error,
        });
        Ok(accepted)
    }
}

fn smaller_integers(value: u64) -> Vec<u64> {
    let mut values = vec![0, 1, value / 2];
    for bit in 0..64 {
        if value & (1u64 << bit) != 0 {
            values.push(value & !(1u64 << bit));
        }
    }
    values.retain(|candidate| *candidate < value);
    values.sort_unstable();
    values.dedup();
    values
}

// Return true when the visitor stops the search.
fn neighbors<F>(case: &Case, fixed_program: Option<&Case>, mut visit: F) -> Result<bool>
where
    F: FnMut(Case, String) -> Result<bool>,
{
    // Every retained input edit uses the original program.
    let program = fixed_program.unwrap_or(case);
    let with_inputs = |inputs| Case {
        schema: program.schema,
        seed: program.seed,
        inputs,
        steps: program.steps.clone(),
        buffers: program.buffers.clone(),
        contract: program.contract.clone(),
    };
    for inputs in [true, false] {
        if !inputs && fixed_program.is_some() {
            break;
        }
        let len = if inputs {
            case.inputs.len()
        } else {
            case.steps.len()
        };
        let mut chunk = len;
        while chunk != 0 {
            if !inputs || chunk < len {
                for start in 0..=len - chunk {
                    let candidate = if inputs {
                        let rows = case.inputs[..start]
                            .iter()
                            .chain(&case.inputs[start + chunk..]);
                        with_inputs(rows.copied().collect())
                    } else {
                        let mut candidate = case.clone();
                        candidate.steps.drain(start..start + chunk);
                        candidate
                    };
                    let name = if inputs { "inputs" } else { "steps" };
                    if visit(
                        candidate,
                        format!("Remove {name} {start}..{}", start + chunk),
                    )? {
                        return Ok(true);
                    }
                }
            }
            chunk = if chunk == 1 { 0 } else { chunk.div_ceil(2) };
        }
    }
    for index in 0..case.inputs.len() {
        for column in 0..2 {
            for value in smaller_integers(case.inputs[index][column]) {
                let mut rows = case.inputs.clone();
                rows[index][column] = value;
                if visit(
                    with_inputs(rows),
                    format!("Reduce input {index} column {column} to {value}"),
                )? {
                    return Ok(true);
                }
            }
        }
    }
    if fixed_program.is_some() {
        return Ok(false);
    }
    if let Some(buffers) = &case.buffers {
        for index in 0..buffers.input.len() {
            for value in smaller_integers(buffers.input[index]) {
                let mut candidate = case.clone();
                candidate
                    .buffers
                    .as_mut()
                    .expect("The buffer shape is unchanged")
                    .input[index] = value;
                if visit(candidate, format!("Reduce buffer input {index} to {value}"))? {
                    return Ok(true);
                }
            }
        }
    }
    for (index, step) in case.steps.iter().enumerate() {
        let operand = match *step {
            Step::Scalar { immediate, .. }
            | Step::Branch { immediate, .. }
            | Step::Loop { immediate, .. }
            | Step::Narrow { immediate, .. } => immediate,
            Step::Switch { default, .. } => default.1,
            Step::Load { index } | Step::Store { index } => index as u64,
            Step::Save { slot } => slot as u64,
        };
        for value in smaller_integers(operand) {
            let mut candidate = case.clone();
            match &mut candidate.steps[index] {
                Step::Scalar { immediate, .. }
                | Step::Branch { immediate, .. }
                | Step::Loop { immediate, .. }
                | Step::Narrow { immediate, .. } => *immediate = value,
                Step::Switch { default, .. } => default.1 = value,
                Step::Load { index } | Step::Store { index } => *index = value as usize,
                Step::Save { slot } => *slot = value as usize,
            }
            if visit(candidate, format!("Reduce step {index} operand to {value}"))? {
                return Ok(true);
            }
        }
        if step.operand().is_some_and(|operand| !operand.is_mixed()) {
            let mut candidate = case.clone();
            match &mut candidate.steps[index] {
                Step::Scalar { operand, .. }
                | Step::Branch { operand, .. }
                | Step::Loop { operand, .. }
                | Step::Narrow { operand, .. } => *operand = Operand::Mixed,
                _ => unreachable!("The step holds an operand"),
            }
            if visit(
                candidate,
                format!("Reduce step {index} operand to y ^ immediate"),
            )? {
                return Ok(true);
            }
        }
        match *step {
            Step::Load { .. } | Step::Store { .. } | Step::Save { .. } => {}
            Step::Scalar {
                op,
                immediate,
                operand,
                wide,
            } => {
                if wide {
                    let mut candidate = case.clone();
                    candidate.steps[index] = Step::Scalar {
                        op,
                        immediate,
                        operand,
                        wide: false,
                    };
                    if visit(candidate, format!("Compute step {index} in 64 bits"))? {
                        return Ok(true);
                    }
                }
            }
            Step::Narrow {
                op,
                immediate,
                operand,
                ..
            } => {
                let mut candidate = case.clone();
                candidate.steps[index] = Step::Scalar {
                    op,
                    immediate,
                    operand,
                    wide: false,
                };
                if visit(
                    candidate,
                    format!("Replace narrow step {index} with a scalar step"),
                )? {
                    return Ok(true);
                }
            }
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
                operand,
                mask,
                select,
            } => {
                for (arm, op) in [then_op, else_op].into_iter().enumerate() {
                    if arm == 1 && then_op == else_op {
                        continue;
                    }
                    let mut candidate = case.clone();
                    candidate.steps[index] = Step::Scalar {
                        op,
                        immediate,
                        operand,
                        wide: false,
                    };
                    if visit(candidate, format!("Replace branch {index} with {op:?}"))? {
                        return Ok(true);
                    }
                }
                if select || mask != u64::MAX {
                    let mut candidate = case.clone();
                    if let Step::Branch { mask, select, .. } = &mut candidate.steps[index] {
                        (*mask, *select) = (u64::MAX, false);
                    }
                    if visit(
                        candidate,
                        format!("Compare every bit in branch {index} with a jump"),
                    )? {
                        return Ok(true);
                    }
                }
                for value in smaller_integers(pivot) {
                    let mut candidate = case.clone();
                    if let Step::Branch { pivot, .. } = &mut candidate.steps[index] {
                        *pivot = value;
                    }
                    if visit(candidate, format!("Reduce branch {index} pivot to {value}"))? {
                        return Ok(true);
                    }
                }
                for simpler in [Condition::Equal, Condition::UnsignedLess] {
                    let rank = |value| match value {
                        Condition::Equal => 0,
                        Condition::UnsignedLess => 1,
                        Condition::SignedLess => 2,
                    };
                    if rank(simpler) >= rank(condition) {
                        continue;
                    }
                    let mut candidate = case.clone();
                    if let Step::Branch { condition, .. } = &mut candidate.steps[index] {
                        *condition = simpler;
                    }
                    if visit(
                        candidate,
                        format!("Reduce branch {index} condition to {simpler:?}"),
                    )? {
                        return Ok(true);
                    }
                }
            }
            Step::Switch { ref cases, default } => {
                for &(_, op, immediate) in cases
                    .iter()
                    .chain(std::iter::once(&(0, default.0, default.1)))
                {
                    let mut candidate = case.clone();
                    candidate.steps[index] = Step::scalar(op, immediate);
                    if visit(candidate, format!("Replace switch {index} with {op:?}"))? {
                        return Ok(true);
                    }
                }
                for (arm, &(label, _, immediate)) in cases.iter().enumerate() {
                    let mut candidate = case.clone();
                    if let Step::Switch { cases, .. } = &mut candidate.steps[index] {
                        cases.remove(arm);
                    }
                    if visit(candidate, format!("Remove switch {index} arm {arm}"))? {
                        return Ok(true);
                    }
                    for value in smaller_integers(label) {
                        if cases.iter().any(|entry| entry.0 == value) {
                            continue;
                        }
                        let mut candidate = case.clone();
                        if let Step::Switch { cases, .. } = &mut candidate.steps[index] {
                            cases[arm].0 = value;
                        }
                        if visit(
                            candidate,
                            format!("Reduce switch {index} label {arm} to {value}"),
                        )? {
                            return Ok(true);
                        }
                    }
                    for value in smaller_integers(immediate) {
                        let mut candidate = case.clone();
                        if let Step::Switch { cases, .. } = &mut candidate.steps[index] {
                            cases[arm].2 = value;
                        }
                        if visit(
                            candidate,
                            format!("Reduce switch {index} operand {arm} to {value}"),
                        )? {
                            return Ok(true);
                        }
                    }
                }
            }
            Step::Loop {
                limit,
                op,
                immediate,
                operand,
            } => {
                let mut candidate = case.clone();
                candidate.steps[index] = Step::Scalar {
                    op,
                    immediate,
                    operand,
                    wide: false,
                };
                if visit(
                    candidate,
                    format!("Replace loop {index} with a scalar step"),
                )? {
                    return Ok(true);
                }
                for value in 0..limit {
                    let mut candidate = case.clone();
                    if let Step::Loop { limit, .. } = &mut candidate.steps[index] {
                        *limit = value;
                    }
                    if visit(candidate, format!("Reduce loop {index} limit to {value}"))? {
                        return Ok(true);
                    }
                }
            }
        }
    }
    Ok(false)
}

fn reduce_with<F>(
    search: Search<'_>,
    config: &RunConfig,
    saved: &CaseReport,
    max_evaluations: u32,
    mut evaluate: F,
) -> Result<(Case, ReductionReport)>
where
    F: FnMut(&Case) -> Result<CaseReport>,
{
    ensure!(
        max_evaluations != 0,
        "The evaluation limit must be positive"
    );
    // r[impl reduction.retained_reference]
    let (original, fixed_program, transformations) = match search {
        Search::WholeCase(case) => (case, None, TRANSFORMATIONS),
        Search::RetainedInputs(case) => (case, Some(case), INPUT_TRANSFORMATIONS),
    };
    let failure = select_failure(original, config, saved);
    let mut evidence =
        ReductionReport::new(max_evaluations, failure.clone(), saved, transformations);
    let mut current = original.clone();
    let Some(target) = failure else {
        if saved.schema != 1 {
            evidence.status = compiler_lab::validation::sentence(format!(
                "The original report holds schema {}, not 1",
                saved.schema
            ));
        }
        return Ok((current, evidence));
    };
    if !evidence.attempt(
        &current,
        "Reproduce the original failure".to_owned(),
        config,
        &target,
        &mut evaluate,
    )? {
        evidence.status = compiler_lab::validation::sentence(
            "The original failure does not reproduce".to_owned(),
        );
        evidence.final_evaluation = Some(evidence.evaluations);
        return Ok((current, evidence));
    }
    if max_evaluations > 1 {
        loop {
            let mut accepted = None;
            let mut limited = false;
            let stopped = neighbors(&current, fixed_program, |candidate, transformation| {
                // Reserve one evaluation for the final reproduction.
                if evidence.evaluations >= max_evaluations - 1 {
                    limited = true;
                    return Ok(true);
                }
                if evidence.attempt(&candidate, transformation, config, &target, &mut evaluate)? {
                    evidence.accepted_reductions.push(evidence.evaluations);
                    accepted = Some(candidate);
                    return Ok(true);
                }
                Ok(false)
            })?;
            if let Some(candidate) = accepted {
                current = candidate;
            } else {
                evidence.local_minimum = !stopped && !limited;
                break;
            }
        }
        evidence.success = evidence.attempt(
            &current,
            "Reproduce the final failure".to_owned(),
            config,
            &target,
            &mut evaluate,
        )?;
    } else {
        evidence.success = true;
    }
    evidence.final_evaluation = Some(evidence.evaluations);
    evidence.outcome = if evidence.success {
        "pass"
    } else {
        "unverified"
    };
    evidence.status = compiler_lab::validation::sentence(
        if !evidence.success {
            "The final failure does not reproduce"
        } else if evidence.local_minimum {
            "The final failure reproduces at a local minimum"
        } else {
            "The final failure reproduces. The evaluation limit prevents a local-minimum guarantee"
        }
        .to_owned(),
    );
    Ok((current, evidence))
}

const EXPORT_TIMEOUT: Duration = Duration::from_secs(120);
const REPRODUCTION_SCHEMA: u32 = 1;

#[derive(Debug, Serialize)]
struct Reproduction {
    schema: u32,
    status: &'static str,
    verified: bool,
    backend: String,
    phase: String,
    outcome: Outcome,
    source: String,
    program: String,
    argv: Vec<String>,
    run: String,
    expected: Vec<u64>,
    observed: Vec<u64>,
    note: String,
    compiler: serde_json::Value,
}

fn is_c_family(backend: &str) -> bool {
    backend.starts_with("c-") || backend.starts_with("cpp-")
}

/// Return the compiler and optimization level that one C-family backend names.
fn c_program(config: &RunConfig, backend: &str) -> Option<(CCompiler, u8)> {
    let cpp = backend.starts_with("cpp-");
    let rest = backend.strip_prefix(if cpp { "cpp-" } else { "c-" })?;
    let (name, optimization) = match rest.rsplit_once("-o") {
        Some((name, optimization)) => (name, optimization),
        None => ("selected", rest.strip_prefix('o')?),
    };
    let optimization: u8 = optimization.parse().ok()?;
    let program = if cpp {
        &config.cpp_compiler
    } else {
        &config.c_compiler
    };
    let compiler = c_compilers(program, cpp, config.compiler_matrix, &config.zig_compiler)
        .into_iter()
        .find(|compiler| compiler.name == name)?;
    Some((compiler, optimization))
}

fn shell_quote(argument: &str) -> String {
    format!("'{}'", argument.replace('\'', "'\\''"))
}

/// Export one standalone reproduction of the minimized C-family wrong result.
///
/// The bundle needs no private Rust internals.
/// A no-longer-reproducing export stays unverified, and the original evidence remains.
fn export_standalone(
    out: &Path,
    case: &Case,
    config: &RunConfig,
    target: &FailureIdentity,
    report: Option<&CaseReport>,
) -> Result<Option<serde_json::Value>> {
    if !is_c_family(&target.backend) {
        return Ok(None);
    }
    let Some((compiler, optimization)) = c_program(config, &target.backend) else {
        return Ok(None);
    };
    let retained = report.and_then(|report| {
        report
            .observations
            .iter()
            .find(|item| item.backend == target.backend)
            .and_then(|item| item.values.clone())
    });
    let cpp = target.backend.starts_with("cpp-");
    let source_name = if cpp { "case.cpp" } else { "case.c" };
    let source_text = if cpp { case.to_cpp() } else { case.to_c() };
    let directory = out.join("export");
    fs::create_dir_all(&directory)?;
    fs::write(directory.join(source_name), &source_text)?;
    let artifact = directory.join("program");
    let _ = fs::remove_file(&artifact);
    let mut compile =
        compiler.compile_command(cpp, optimization, &directory.join(source_name), &artifact);
    compile.current_dir(&directory);
    let compiled = compiler_lab::process::run_command(&mut compile, EXPORT_TIMEOUT)?;
    let mut observed = Vec::new();
    let note;
    let mut verified = false;
    if compiled.status == ProcessStatus::Success
        && compiled.exit_code == Some(0)
        && executable_artifact(&artifact)
    {
        let mut run = Command::new(&artifact);
        run.current_dir(&directory);
        let execution = compiler_lab::process::run_command(&mut run, EXPORT_TIMEOUT)?;
        if execution.status == ProcessStatus::Success {
            match parse_values(&execution.stdout, case.output_word_count()) {
                Ok(values) => {
                    verified = retained.as_deref() == Some(values.as_slice())
                        && values.len() == case.expected().len()
                        && values != case.expected();
                    note = if verified {
                        "The exported program reproduces the retained wrong result".to_owned()
                    } else {
                        "The exported program does not reproduce the retained wrong result"
                            .to_owned()
                    };
                    observed = values;
                }
                Err(error) => {
                    note = format!("The exported program returned malformed output: {error:#}");
                }
            }
        } else {
            note = format!(
                "The exported program exited as {} without complete output",
                execution.status.label()
            );
        }
    } else {
        note = format!(
            "The exported compiler exited as {} without an eligible artifact",
            compiled.status.label()
        );
    }
    let mut argv = vec![compiler.program.clone()];
    argv.extend(compiler.arguments.iter().cloned());
    argv.extend([
        if cpp { "-std=c++20" } else { "-std=c11" }.to_owned(),
        format!("-O{optimization}"),
        source_name.to_owned(),
        "-o".to_owned(),
        "program".to_owned(),
    ]);
    let command_line = argv
        .iter()
        .map(|argument| shell_quote(argument))
        .collect::<Vec<_>>()
        .join(" ");
    fs::write(
        directory.join("reproduce.sh"),
        format!(
            "#!/usr/bin/env bash\nset -euo pipefail\ncd \"$(dirname \"$0\")\"\n{command_line}\n./program\n"
        ),
    )?;
    let reproduction = Reproduction {
        schema: REPRODUCTION_SCHEMA,
        status: if verified { "verified" } else { "unverified" },
        verified,
        backend: target.backend.clone(),
        phase: target.phase.clone(),
        outcome: target.outcome,
        source: source_name.to_owned(),
        program: compiler.program.clone(),
        argv,
        run: "./program".to_owned(),
        expected: case.expected(),
        observed,
        note,
        compiler: tool_identity(&compiler.program, &["--version"], EXPORT_TIMEOUT),
    };
    lab::write_json(&directory.join("reproduction.json"), &reproduction)?;
    Ok(Some(serde_json::json!({
        "directory": "export",
        "status": reproduction.status,
        "verified": verified,
        "source": source_name,
        "source_sha256": blake3::hash(source_text.as_bytes()).to_hex().to_string(),
        "command": command_line,
        "detail": reproduction.note,
    })))
}

/// Reduce a saved failure and preserve the original and final replay bundles.
pub fn run(bundle: &Path, out: &Path, max_evaluations: u32) -> Result<bool> {
    ensure!(
        max_evaluations != 0,
        "The evaluation limit must be positive"
    );
    if bundle.exists() {
        ensure!(
            bundle.is_dir(),
            "The reduction bundle is not a directory at {}",
            bundle.display()
        );
    }
    ensure!(
        !bundle.join("case.json").exists() || bundle.join("case.json").is_file(),
        "The reduction bundle case.json is not a file at {}",
        bundle.join("case.json").display()
    );
    let case_path = bundle.join("case.json");
    let case_bytes = fs::read(&case_path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            anyhow::anyhow!(
                "The reduction bundle needs case.json at {}",
                case_path.display()
            )
        } else {
            anyhow::Error::new(error).context(format!(
                "The reduction bundle cannot read case.json at {}",
                case_path.display()
            ))
        }
    })?;
    ensure!(
        !bundle.join("config.json").exists() || bundle.join("config.json").is_file(),
        "The reduction bundle config.json is not a file at {}",
        bundle.join("config.json").display()
    );
    let config_path = bundle.join("config.json");
    let config_bytes = fs::read(&config_path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            anyhow::anyhow!(
                "The reduction bundle needs config.json at {}",
                config_path.display()
            )
        } else {
            anyhow::Error::new(error).context(format!(
                "The reduction bundle cannot read config.json at {}",
                config_path.display()
            ))
        }
    })?;
    ensure!(
        !bundle.join("report.json").exists() || bundle.join("report.json").is_file(),
        "The reduction bundle report.json is not a file at {}",
        bundle.join("report.json").display()
    );
    let report_path = bundle.join("report.json");
    let report_bytes = fs::read(&report_path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            anyhow::anyhow!(
                "The reduction bundle needs report.json at {}",
                report_path.display()
            )
        } else {
            anyhow::Error::new(error).context(format!(
                "The reduction bundle cannot read report.json at {}",
                report_path.display()
            ))
        }
    })?;
    let case: Case = serde_json::from_slice(&case_bytes).with_context(|| {
        format!(
            "The case schema does not decode at {}",
            bundle.join("case.json").display()
        )
    })?;
    let config: RunConfig = serde_json::from_slice(&config_bytes).with_context(|| {
        format!(
            "The configuration schema does not decode at {}",
            bundle.join("config.json").display()
        )
    })?;
    let saved: CaseReport = serde_json::from_slice(&report_bytes).with_context(|| {
        format!(
            "The report schema does not decode at {}",
            bundle.join("report.json").display()
        )
    })?;
    case.validate().with_context(|| {
        format!(
            "The case at {} fails validation",
            bundle.join("case.json").display()
        )
    })?;
    config.validate().with_context(|| {
        format!(
            "Validate the configuration at {}",
            bundle.join("config.json").display()
        )
    })?;
    crate::operation_masks::validate(bundle, &case, config.mask.as_ref())
        .context("Validate the reduction operation mask identity")?;
    let previous = lab::replay_compilations(bundle, &case, &config)?;
    let retained = lab::retained_verilog_module(bundle, &case, &config)?;
    lab::reserve_directory(out)?;
    let out = fs::canonicalize(out)?;
    let original = out.join("original");
    fs::create_dir(&original)?;
    fs::write(original.join("case.json"), case_bytes)?;
    fs::write(original.join("config.json"), config_bytes)?;
    fs::write(original.join("report.json"), report_bytes)?;
    if let Some(module) = &retained {
        fs::write(original.join(compiler_lab::verilog::MODULE_FILE), module)?;
    }
    lab::preserve_compilations(&original, &saved)?;
    for name in [
        "case.rs",
        "case.clif",
        "case.c",
        "case.cpp",
        "case.zig",
        "case.go",
        "Case.java",
        "case.ml",
        "case.hs",
        "case.js",
        "case.bend",
        "case.bend.c",
        "case.v",
        "case.vo",
        "CaseRocq.ml",
        "CaseRocq.mli",
        "Extract.v",
        "DriverRocq.ml",
        "case.fst",
        "case.fst.checked",
        "Case.ml",
        "DriverFstar.ml",
        "tools.json",
        "case.wasm",
        "case.swift",
        "Case.kt",
    ] {
        let source = bundle.join(name);
        if source.is_file() {
            fs::copy(source, original.join(name))?;
        }
    }
    crate::operation_masks::save(&original, &case, config.mask.as_ref())?;
    let work = out.join("work");
    fs::create_dir(&work)?;
    let mut rust = None;
    let (final_case, mut evidence) = match &retained {
        Some(module) => {
            let (final_case, mut evidence) = reduce_with(
                Search::RetainedInputs(&case),
                &config,
                &saved,
                max_evaluations,
                |candidate| lab::evaluate_retained_verilog(candidate, &config, &work, module),
            )?;
            if evidence.failure.is_some() {
                evidence.rtl = Some(serde_json::json!({
                    "witness_mode": "retained-candidate",
                    "candidate_blake3": blake3::hash(module.as_bytes()).to_hex().to_string(),
                    "candidate_retained": true,
                    "simulators": {
                        "iverilog": config.iverilog,
                        "vvp": config.vvp,
                        "verilator": config.verilator,
                        "cxx": config.cpp_compiler,
                    },
                }));
            }
            (final_case, evidence)
        }
        None => {
            let mut original_compared = previous.is_empty();
            let (final_case, mut evidence) = reduce_with(
                Search::WholeCase(&case),
                &config,
                &saved,
                max_evaluations,
                |candidate| {
                    let report = lab::evaluate(candidate, &config, &work, &mut rust)?;
                    if !original_compared {
                        lab::write_json(&work.join("report.json"), &report)?;
                        lab::preserve_compilations(&work, &report)?;
                        lab::compare_compilations(&previous, &report)?;
                        original_compared = true;
                    }
                    Ok(report)
                },
            )?;
            if config.lane.verilog_reduction() && evidence.failure.is_some() {
                let module = compiler_lab::verilog::module(&final_case);
                evidence.rtl = Some(serde_json::json!({
                    "witness_mode": "generated-candidate",
                    "candidate_blake3": blake3::hash(module.as_bytes()).to_hex().to_string(),
                    "candidate_retained": false,
                    "simulators": {
                        "iverilog": config.iverilog,
                        "vvp": config.vvp,
                        "verilator": config.verilator,
                        "cxx": config.cpp_compiler,
                    },
                }));
            }
            (final_case, evidence)
        }
    };
    let final_report = evidence
        .final_evaluation
        .and_then(|evaluation| {
            evidence
                .attempts
                .iter()
                .find(|attempt| attempt.evaluation == evaluation)
        })
        .and_then(|attempt| attempt.report.as_ref());
    lab::save_bundle(&out, &final_case, &config, final_report)?;
    if config.lane.verilog_reduction() {
        // Retain the exact candidate module, so a replay needs no generation step.
        let module = retained.unwrap_or_else(|| compiler_lab::verilog::module(&final_case));
        fs::write(out.join("candidate.v"), module)?;
    }
    let reproduction = match evidence.failure.as_ref() {
        Some(failure) => export_standalone(&out, &final_case, &config, failure, final_report)?,
        None => None,
    };
    if let Some(reproduction) = &reproduction {
        evidence.reproduction = Some(reproduction.clone());
    }
    evidence.operation_mask = config.mask.clone();
    lab::write_json(&out.join("reduction.json"), &evidence)?;
    crate::output::line(format_args!("{}", evidence.status));
    crate::output::line(format_args!(
        "Inputs: {} -> {}",
        case.inputs.len(),
        final_case.inputs.len()
    ));
    crate::output::line(format_args!(
        "Steps: {} -> {}",
        case.steps.len(),
        final_case.steps.len()
    ));
    crate::output::line(format_args!(
        "Evaluations: {} / {}",
        evidence.evaluations, max_evaluations
    ));
    crate::output::line(format_args!(
        "Report: {}",
        out.join("reduction.json").display()
    ));
    if let Some(reproduction) = &reproduction {
        crate::output::line(format_args!(
            "Reproduction: {} ({})",
            reproduction["command"].as_str().unwrap_or_default(),
            reproduction["status"].as_str().unwrap_or_default()
        ));
    }
    Ok(evidence.success)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An unsupported reduction names its cause with one full stop.
    #[test]
    fn an_unsupported_reduction_ends_its_cause() {
        let saved = report(&case(), false);
        let evidence = ReductionReport::new(1, None, &saved, TRANSFORMATIONS);
        assert!(evidence.status.ends_with('.'), "{}", evidence.status);
        assert!(
            evidence.status.contains("no supported compiler defect"),
            "{}",
            evidence.status
        );
        assert!(
            evidence
                .status
                .contains("The observations are pass on clif-interpreter and pass on clif-speed."),
            "{}",
            evidence.status
        );
    }
    use crate::lab::Lane;
    use compiler_lab::{case::SCHEMA, integer::Op};

    fn case() -> Case {
        Case {
            buffers: None,
            contract: None,
            schema: SCHEMA,
            seed: 31,
            inputs: vec![[14, 12], [9, 7], [2, 8]],
            steps: vec![
                Step::scalar(Op::Add, 8),
                Step::repeat(5, Op::Xor, 13),
                Step::branch(Condition::SignedLess, 6, Op::Add, Op::Sub, 11),
                Step::scalar(Op::Mul, 3),
            ],
        }
    }

    fn observation(backend: &str, values: Vec<u64>, outcome: Outcome) -> Observation {
        Observation {
            backend: backend.to_owned(),
            phase: "compile_and_execute".to_owned(),
            outcome,
            values: Some(values.clone()),
            note: String::new(),
            process: Some(ProcessOutput {
                termination: compiler_lab::process::ProcessTermination::unknown(
                    compiler_lab::process::UnknownTermination::Unavailable,
                ),
                status: ProcessStatus::Success,
                exit_code: Some(0),
                stdout_utf8: Some(true),
                stderr_utf8: Some(true),
                stdout_raw: None,
                stderr_raw: None,
                stdout: serde_json::to_string(&values).unwrap(),
                stderr: String::new(),
                peak_group_rss_bytes: None,
                elapsed_ms: 0,
            }),
            compile_process: None,
            rust_run: None,
        }
    }

    fn report(case: &Case, defect: bool) -> CaseReport {
        let expected = case.expected();
        let mut values = expected.clone();
        if defect {
            values[0] ^= 1;
        }
        CaseReport {
            schema: 1,
            seed: case.seed,
            expected: expected.clone(),
            semantic: None,
            isolation: None,
            compilations: Default::default(),
            observations: vec![
                observation("clif-interpreter", expected, Outcome::Pass),
                observation(
                    "clif-speed",
                    values,
                    if defect {
                        Outcome::Mismatch
                    } else {
                        Outcome::Pass
                    },
                ),
            ],
        }
    }

    fn arithmetic_defect(case: &Case) -> bool {
        case.inputs.iter().any(|input| input[0] == 9)
            && case.steps.iter().any(|step| {
                matches!(
                    step,
                    Step::Scalar {
                        op: Op::Mul,
                        immediate: 3,
                        ..
                    }
                )
            })
    }

    #[test]
    fn reduction_preserves_the_defect_and_reaches_a_deterministic_local_minimum() {
        let original = case();
        let config = RunConfig::default();
        let saved = report(&original, true);
        let evaluate = |candidate: &Case| Ok(report(candidate, arithmetic_defect(candidate)));
        let (reduced, evidence) = reduce_with(
            Search::WholeCase(&original),
            &config,
            &saved,
            2_000,
            evaluate,
        )
        .unwrap();
        assert!(evidence.success);
        assert!(evidence.local_minimum);
        assert_eq!(reduced.inputs, vec![[9, 0]]);
        assert_eq!(reduced.steps.len(), 1);
        assert!(matches!(
            reduced.steps[0],
            Step::Scalar {
                op: Op::Mul,
                immediate: 3,
                ..
            }
        ));
        assert!(!evidence.accepted_reductions.is_empty());
        let (_, repeated) = reduce_with(
            Search::WholeCase(&original),
            &config,
            &saved,
            2_000,
            evaluate,
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(&evidence).unwrap(),
            serde_json::to_value(&repeated).unwrap()
        );
        assert_eq!(original.inputs.len(), 3);
        assert_eq!(original.steps.len(), 4);
    }

    /// The schema 2 neighbors turn narrow, wide, masked, and select steps into plain steps.
    #[test]
    fn reduction_simplifies_schema_2_steps_to_a_plain_scalar_step() {
        let mut original = case();
        original.schema = compiler_lab::case::OBSERVED_SCHEMA;
        original.steps = vec![
            Step::Narrow {
                bits: 16,
                signed: true,
                op: Op::Mul,
                immediate: 3,
                operand: Operand::First,
            },
            Step::Save { slot: 2 },
            Step::Branch {
                condition: Condition::Equal,
                pivot: 9,
                then_op: Op::PopCount,
                else_op: Op::SignedDiv,
                immediate: 4,
                operand: Operand::Saved(2),
                mask: 7,
                select: true,
            },
            Step::Scalar {
                op: Op::ByteSwap,
                immediate: 1,
                operand: Operand::Input,
                wide: true,
            },
        ];
        original.validate().unwrap();
        let config = RunConfig::default();
        let saved = report(&original, true);
        // The defect needs input 9 and a multiplication by 3 in any step kind.
        let defect = |candidate: &Case| {
            candidate.inputs.iter().any(|input| input[0] == 9)
                && candidate.steps.iter().any(|step| {
                    matches!(
                        step,
                        Step::Scalar {
                            op: Op::Mul,
                            immediate: 3,
                            ..
                        } | Step::Narrow {
                            op: Op::Mul,
                            immediate: 3,
                            ..
                        }
                    )
                })
        };
        let evaluate = |candidate: &Case| {
            candidate.validate()?;
            Ok(report(candidate, defect(candidate)))
        };
        let (reduced, evidence) = reduce_with(
            Search::WholeCase(&original),
            &config,
            &saved,
            2_000,
            evaluate,
        )
        .unwrap();
        assert!(evidence.success && evidence.local_minimum);
        assert_eq!(reduced.schema, compiler_lab::case::OBSERVED_SCHEMA);
        assert_eq!(reduced.inputs, vec![[9, 0]]);
        assert_eq!(
            reduced.steps,
            vec![Step::scalar(Op::Mul, 3)],
            "Only the plain multiplication keeps the defect"
        );
    }

    #[test]
    fn reduction_preserves_a_switch_arm_defect() {
        let original = Case {
            schema: SCHEMA,
            seed: 48,
            inputs: vec![[7, 0], [5, 8], [u64::MAX, 32]],
            steps: vec![Step::Switch {
                cases: vec![(7, Op::Xor, 9), (u64::MAX, Op::Or, 1), (0, Op::Add, 1)],
                default: (Op::And, 0),
            }],
            buffers: None,
            contract: None,
        };
        let evaluate = |candidate: &Case| {
            candidate.validate().unwrap();
            let mut wrong = candidate.clone();
            for step in &mut wrong.steps {
                if let Step::Switch { cases, .. } = step {
                    for (_, op, _) in cases {
                        if *op == Op::Xor {
                            *op = Op::Add;
                        }
                    }
                }
            }
            let values = wrong.expected();
            let mut observed = report(candidate, false);
            if values != observed.expected {
                observed.observations[1] = observation("clif-speed", values, Outcome::Mismatch);
            }
            Ok(observed)
        };
        let saved = evaluate(&original).unwrap();
        let (reduced, evidence) = reduce_with(
            Search::WholeCase(&original),
            &RunConfig::default(),
            &saved,
            2_000,
            evaluate,
        )
        .unwrap();
        assert!(evidence.success && evidence.local_minimum);
        assert_eq!(reduced.inputs, vec![[7, 0]]);
        assert_eq!(
            reduced.steps,
            vec![Step::Switch {
                cases: vec![(7, Op::Xor, 1)],
                default: (Op::And, 0),
            }]
        );
    }

    #[test]
    fn a_passing_saved_case_does_not_start_reduction() {
        let original = case();
        let saved = report(&original, false);
        let (_, evidence) = reduce_with(
            Search::WholeCase(&original),
            &RunConfig::default(),
            &saved,
            50,
            |_| panic!("A passing case cannot need evaluation"),
        )
        .unwrap();
        assert!(!evidence.success);
        assert_eq!(evidence.evaluations, 0);
    }

    #[test]
    fn a_changed_failure_type_cannot_replace_a_mismatch() {
        let original = case();
        let saved = report(&original, true);
        let (_, evidence) = reduce_with(
            Search::WholeCase(&original),
            &RunConfig::default(),
            &saved,
            50,
            |candidate| {
                let mut changed = report(candidate, true);
                let failure = &mut changed.observations[1];
                failure.outcome = Outcome::CompilerFailure;
                failure.values = None;
                let output = failure.process.as_mut().unwrap();
                output.status = ProcessStatus::Failure;
                output.exit_code = Some(101);
                output.stderr = "thread 'main' panicked at compiler invariant".to_owned();
                Ok(changed)
            },
        )
        .unwrap();
        assert!(!evidence.success);
        assert_eq!(evidence.evaluations, 1);
        assert!(evidence.accepted_reductions.is_empty());
    }

    #[test]
    fn a_reference_with_wrong_values_cannot_validate_a_mismatch() {
        let original = case();
        let saved = report(&original, true);
        for disagreement in [false, true] {
            let (_, evidence) = reduce_with(
                Search::WholeCase(&original),
                &RunConfig::default(),
                &saved,
                50,
                |candidate| {
                    let mut changed = report(candidate, true);
                    changed.observations[0].values.as_mut().unwrap()[0] ^= 2;
                    if disagreement {
                        changed.observations[0].outcome = Outcome::OracleDisagreement;
                    }
                    Ok(changed)
                },
            )
            .unwrap();
            assert!(!evidence.success);
            assert_eq!(evidence.evaluations, 1);
        }
    }

    #[test]
    fn a_missing_reference_cannot_validate_a_mismatch() {
        let original = case();
        let saved = report(&original, true);
        let (_, evidence) = reduce_with(
            Search::WholeCase(&original),
            &RunConfig::default(),
            &saved,
            50,
            |candidate| {
                let mut changed = report(candidate, true);
                changed.observations.remove(0);
                Ok(changed)
            },
        )
        .unwrap();
        assert!(!evidence.success);
        assert_eq!(evidence.evaluations, 1);
    }

    #[test]
    fn an_absent_or_unverified_compiler_cannot_receive_success() {
        let original = case();
        let saved = report(&original, true);
        for outcome in [
            Outcome::Unavailable,
            Outcome::Unverified,
            Outcome::HarnessError,
        ] {
            let (_, evidence) = reduce_with(
                Search::WholeCase(&original),
                &RunConfig::default(),
                &saved,
                50,
                |candidate| {
                    let mut changed = report(candidate, true);
                    changed.observations[1].outcome = outcome;
                    Ok(changed)
                },
            )
            .unwrap();
            assert!(!evidence.success);
        }
    }

    #[test]
    fn environment_diagnostics_cannot_be_compiler_defects() {
        let original = case();
        let mut saved = report(&original, true);
        let failure = &mut saved.observations[1];
        failure.outcome = Outcome::CompilerFailure;
        let output = failure.process.as_mut().unwrap();
        output.status = ProcessStatus::Failure;
        output.exit_code = Some(101);
        output.stderr = "thread 'main' panicked at no space left on device".to_owned();
        assert!(select_failure(&original, &RunConfig::default(), &saved).is_none());
    }

    #[test]
    fn panic_identity_preserves_the_exit_and_diagnostic() {
        let original = case();
        let config = RunConfig::default();
        let mut saved = report(&original, true);
        let failure = &mut saved.observations[1];
        failure.outcome = Outcome::CompilerFailure;
        failure.values = None;
        let output = failure.process.as_mut().unwrap();
        output.status = ProcessStatus::Failure;
        output.exit_code = Some(101);
        output.stderr = "thread 'main' panicked at integer invariant".to_owned();
        let target = select_failure(&original, &config, &saved).unwrap();
        assert!(reproduces(&original, &config, &saved, &target));
        saved.observations[1].process.as_mut().unwrap().stderr =
            "thread 'main' panicked at another invariant".to_owned();
        assert!(!reproduces(&original, &config, &saved, &target));
        saved.observations[1].process.as_mut().unwrap().stderr =
            "thread 'main' panicked at integer invariant".to_owned();
        saved.observations[1].process.as_mut().unwrap().exit_code = Some(1);
        assert!(!reproduces(&original, &config, &saved, &target));
    }

    #[test]
    fn a_final_reproduction_failure_cannot_receive_success() {
        let original = case();
        let saved = report(&original, true);
        let mut calls = 0;
        let (_, evidence) = reduce_with(
            Search::WholeCase(&original),
            &RunConfig::default(),
            &saved,
            3,
            |candidate| {
                calls += 1;
                Ok(report(candidate, calls < 3))
            },
        )
        .unwrap();
        assert!(!evidence.success);
        assert_eq!(evidence.evaluations, 3);
        assert_eq!(evidence.accepted_reductions, vec![2]);
        assert_eq!(evidence.final_evaluation, Some(3));
    }

    #[test]
    fn the_evaluation_limit_includes_initial_and_final_reproduction() {
        let original = case();
        let saved = report(&original, true);
        for limit in [1, 2, 3, 9] {
            let mut calls = 0;
            let (_, evidence) = reduce_with(
                Search::WholeCase(&original),
                &RunConfig::default(),
                &saved,
                limit,
                |candidate| {
                    calls += 1;
                    Ok(report(candidate, true))
                },
            )
            .unwrap();
            assert!(evidence.success);
            assert_eq!(evidence.evaluations, calls);
            assert!(calls <= limit);
            assert_eq!(evidence.local_minimum, limit == 9);
        }
    }

    #[test]
    fn structural_reductions_include_equal_branch_arms_and_loop_limits() {
        let mut original = case();
        original.inputs = vec![[0, 0]];
        original.steps = vec![Step::branch(Condition::Equal, 0, Op::Mul, Op::Mul, 0)];
        let mut scalar_seen = false;
        neighbors(&original, None, |candidate, _| {
            scalar_seen |= matches!(
                candidate.steps.as_slice(),
                [Step::Scalar {
                    op: Op::Mul,
                    immediate: 0,
                    ..
                }]
            );
            Ok(false)
        })
        .unwrap();
        assert!(scalar_seen);
        original.steps = vec![Step::repeat(4, Op::Mul, 0)];
        let mut limits = Vec::new();
        neighbors(&original, None, |candidate, _| {
            if let [Step::Loop { limit, .. }] = candidate.steps.as_slice() {
                limits.push(*limit);
            }
            Ok(false)
        })
        .unwrap();
        assert_eq!(limits, vec![0, 1, 2, 3]);
    }

    #[test]
    fn compiler_and_phase_changes_cannot_preserve_the_failure() {
        let original = case();
        let config = RunConfig::default();
        let saved = report(&original, true);
        let target = select_failure(&original, &config, &saved).unwrap();
        let mut changed = report(&original, true);
        changed.observations[1].backend = "clif-none".to_owned();
        assert!(!reproduces(&original, &config, &changed, &target));
        changed.observations[1].backend = "clif-speed".to_owned();
        changed.observations[1].phase = "execute".to_owned();
        assert!(!reproduces(&original, &config, &changed, &target));
    }

    #[test]
    fn a_rust_mismatch_needs_verified_reference_and_candidate_compilers() {
        use compiler_lab::rust_backend::RustRun;

        let original = case();
        let config = RunConfig {
            lane: Lane::Rust,
            ..RunConfig::default()
        };
        let mut saved = report(&original, true);
        for (index, name) in ["rustc-O0", "rustc-O2"].into_iter().enumerate() {
            let item = &mut saved.observations[index];
            let output = item.process.take().unwrap();
            item.backend = name.to_owned();
            item.phase = "execute".to_owned();
            item.rust_run = Some(RustRun {
                build: ProcessOutput {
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
                    peak_group_rss_bytes: None,
                    elapsed_ms: 0,
                },
                execution: Some(output),
                backend_verified: true,
                evidence: String::new(),
                preparation: None,
            });
        }
        assert!(select_failure(&original, &config, &saved).is_some());
        saved.observations[1]
            .rust_run
            .as_mut()
            .unwrap()
            .backend_verified = false;
        assert!(select_failure(&original, &config, &saved).is_none());
        saved.observations[1]
            .rust_run
            .as_mut()
            .unwrap()
            .backend_verified = true;
        saved.observations[0]
            .rust_run
            .as_mut()
            .unwrap()
            .backend_verified = false;
        assert!(select_failure(&original, &config, &saved).is_none());
    }

    #[test]
    fn eligibility_requires_a_defect_and_valid_references() {
        let original = case();
        let config = RunConfig::default();
        let mut saved = report(&original, true);
        assert!(supported(&original, &config, &saved));
        assert!(!supported(&original, &config, &report(&original, false)));
        saved.observations[0].values.as_mut().unwrap()[0] ^= 2;
        assert!(!supported(&original, &config, &saved));
        saved = report(&original, true);
        saved.observations[1].outcome = Outcome::Unavailable;
        assert!(!supported(&original, &config, &saved));
        saved = report(&original, true);
        saved.observations[1].outcome = Outcome::CompilerFailure;
        let output = saved.observations[1].process.as_mut().unwrap();
        output.status = ProcessStatus::Failure;
        output.exit_code = None;
        output.stderr =
            "thread 'main' panicked at src/engine.rs:12:3:\ninteger invariant".to_owned();
        assert!(!supported(&original, &config, &saved));
    }

    #[test]
    fn panic_thread_ids_can_change_but_locations_and_messages_cannot() {
        let original = case();
        let config = RunConfig::default();
        let mut saved = report(&original, true);
        saved.observations[1].outcome = Outcome::CompilerFailure;
        saved.observations[1].values = None;
        let output = saved.observations[1].process.as_mut().unwrap();
        output.status = ProcessStatus::Failure;
        output.exit_code = Some(101);
        output.stderr =
            "thread 'main' (123) panicked at src/engine.rs:12:3:\ninteger invariant".to_owned();
        let target = select_failure(&original, &config, &saved).unwrap();
        saved.observations[1].process.as_mut().unwrap().stderr =
            "thread 'main' (456) panicked at src/engine.rs:12:3:\ninteger invariant".to_owned();
        assert!(reproduces(&original, &config, &saved, &target));
        saved.observations[1].process.as_mut().unwrap().stderr =
            "thread 'main' (456) panicked at src/engine.rs:13:3:\ninteger invariant".to_owned();
        assert!(!reproduces(&original, &config, &saved, &target));
        saved.observations[1].process.as_mut().unwrap().stderr =
            "thread 'main' (456) panicked at src/engine.rs:12:3:\nanother invariant".to_owned();
        assert!(!reproduces(&original, &config, &saved, &target));
    }

    #[test]
    fn storage_stops_cannot_replace_or_validate_a_compiler_defect() {
        let original = case();
        let config = RunConfig::default();
        let mut saved = report(&original, true);
        let target = select_failure(&original, &config, &saved).unwrap();
        saved.observations[1].outcome = Outcome::StorageLimit;
        saved.observations[1].process.as_mut().unwrap().status = ProcessStatus::StorageLimit;
        assert!(!supported(&original, &config, &saved));
        assert!(!reproduces(&original, &config, &saved, &target));

        let mut saved = report(&original, true);
        let mut stopped = observation("clif-none", Vec::new(), Outcome::StorageLimit);
        stopped.process.as_mut().unwrap().status = ProcessStatus::StorageLimit;
        saved.observations.push(stopped);
        assert!(!supported(&original, &config, &saved));
        assert!(!reproduces(&original, &config, &saved, &target));
    }

    fn c_report(case: &Case) -> CaseReport {
        let mut report = report(case, true);
        for (observation, backend) in report.observations.iter_mut().zip(["c-o0", "c-o2"]) {
            observation.backend = backend.to_owned();
            observation.phase = "execute".to_owned();
            observation.compile_process = observation.process.clone();
        }
        report
    }

    #[test]
    fn c_mismatches_need_a_model_matched_baseline_and_both_builds() {
        let original = case();
        let config = RunConfig {
            lane: Lane::C,
            ..RunConfig::default()
        };
        let saved = c_report(&original);
        let target = select_failure(&original, &config, &saved).unwrap();
        assert_eq!(target.backend, "c-o2");
        assert_eq!(target.references, ["c-o0"]);
        assert!(reproduces(&original, &config, &saved, &target));
        let mut changed = c_report(&original);
        changed.expected[0] ^= 1;
        assert!(!supported(&original, &config, &changed));
        for index in 0..2 {
            let mut changed = c_report(&original);
            changed.observations[index].compile_process = None;
            assert!(!supported(&original, &config, &changed));
            for status in [ProcessStatus::Failure, ProcessStatus::Timeout] {
                let mut changed = c_report(&original);
                changed.observations[index]
                    .compile_process
                    .as_mut()
                    .unwrap()
                    .status = status;
                assert!(!supported(&original, &config, &changed));
            }
        }
        let mut changed = saved;
        changed.observations[0].outcome = Outcome::OracleDisagreement;
        changed.observations[0].values.as_mut().unwrap()[0] ^= 1;
        assert!(!supported(&original, &config, &changed));
    }

    #[test]
    fn c_matrix_mismatches_cannot_use_another_compilers_baseline() {
        let original = case();
        let config = RunConfig {
            lane: Lane::C,
            compiler_matrix: true,
            ..RunConfig::default()
        };
        let mut saved = c_report(&original);
        saved.observations[1].backend = "c-gcc-o2".to_owned();
        for backend in ["c-clang-o0", "c-gcc-o0", "c-tcc-o0", "c-zig-cc-o0"] {
            let mut reference = observation(backend, original.expected(), Outcome::Pass);
            reference.phase = "execute".to_owned();
            reference.compile_process = reference.process.clone();
            saved.observations.push(reference);
        }
        assert!(supported(&original, &config, &saved));
        saved
            .observations
            .iter_mut()
            .find(|observation| observation.backend == "c-gcc-o0")
            .unwrap()
            .values
            .as_mut()
            .unwrap()[0] ^= 1;
        assert!(!supported(&original, &config, &saved));
    }

    fn verilog_config() -> RunConfig {
        RunConfig {
            lane: Lane::Verilog,
            ..RunConfig::default()
        }
    }

    fn verilog_observation(backend: &str, values: Vec<u64>, outcome: Outcome) -> Observation {
        let mut observation = observation(backend, values, outcome);
        observation.phase = "execute".to_owned();
        observation.compile_process = Some(ProcessOutput {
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
            peak_group_rss_bytes: None,
            elapsed_ms: 0,
        });
        observation
    }

    fn verilog_report(case: &Case, divergent: &str, outcome: Outcome) -> CaseReport {
        let expected = case.expected();
        let mut wrong = expected.clone();
        wrong[0] ^= 1;
        CaseReport {
            schema: 1,
            seed: case.seed,
            semantic: None,
            isolation: None,
            compilations: Default::default(),
            observations: VERILOG_BACKENDS
                .iter()
                .map(|backend| {
                    let diverging = *backend == divergent;
                    verilog_observation(
                        backend,
                        if diverging {
                            wrong.clone()
                        } else {
                            expected.clone()
                        },
                        if diverging { outcome } else { Outcome::Pass },
                    )
                })
                .collect(),
            expected,
        }
    }

    #[test]
    fn verilog_failures_need_two_agreeing_simulators_and_complete_output() {
        let original = case();
        let config = verilog_config();
        for outcome in [Outcome::OracleDisagreement, Outcome::Mismatch] {
            let saved = verilog_report(&original, "verilog-icarus", outcome);
            let target = select_failure(&original, &config, &saved).unwrap();
            assert_eq!(target.backend, "verilog-icarus");
            assert_eq!(target.phase, "execute");
            assert_eq!(target.outcome, outcome);
            assert_eq!(
                target.references,
                ["verilog-verilator-O0", "verilog-verilator-O3"]
            );
            assert!(reproduces(&original, &config, &saved, &target));
        }
        for divergent in ["verilog-icarus", "verilog-verilator-O0", "verilog-vvp"] {
            for pattern in [(0..VERILOG_BACKENDS.len()).collect::<Vec<_>>(), vec![0, 1]] {
                let mut saved = verilog_report(&original, "verilog-icarus", Outcome::Mismatch);
                for index in &pattern {
                    saved.observations[*index].values.as_mut().unwrap()[0] ^= 1;
                }
                if divergent != "verilog-icarus" {
                    saved.observations[0].backend = divergent.to_owned();
                }
                assert!(
                    !supported(&original, &config, &saved),
                    "{divergent} {pattern:?}"
                );
            }
        }
        assert!(
            !supported(
                &original,
                &config,
                &verilog_report(&original, "verilog-icarus", Outcome::Pass)
            ),
            "an agreeing Pass outcome cannot be a target"
        );
    }

    #[test]
    fn an_incomplete_or_stale_verilog_report_cannot_become_a_mismatch() {
        let original = case();
        let config = verilog_config();
        for outcome in [
            Outcome::InvalidOutput,
            Outcome::Timeout,
            Outcome::Unavailable,
            Outcome::Unverified,
            Outcome::HarnessError,
            Outcome::StorageLimit,
            Outcome::CompilerFailure,
            Outcome::ExecutionFailure,
        ] {
            let mut saved = verilog_report(&original, "verilog-icarus", Outcome::Mismatch);
            saved.observations[0].outcome = outcome;
            assert!(!supported(&original, &config, &saved), "{outcome:?}");
        }
        let mut saved = verilog_report(&original, "verilog-icarus", Outcome::Mismatch);
        saved.observations.remove(0);
        assert!(!supported(&original, &config, &saved));
        let mut saved = verilog_report(&original, "verilog-icarus", Outcome::Mismatch);
        saved.observations.push(verilog_observation(
            "verilog-icarus",
            original.expected(),
            Outcome::Pass,
        ));
        assert!(!supported(&original, &config, &saved));
        let mut saved = verilog_report(&original, "verilog-icarus", Outcome::Mismatch);
        saved.observations[0].values.as_mut().unwrap().pop();
        assert!(!supported(&original, &config, &saved));
        let mut saved = verilog_report(&original, "verilog-icarus", Outcome::Mismatch);
        saved.expected[0] ^= 1;
        assert!(!supported(&original, &config, &saved));
        let mut saved = verilog_report(&original, "verilog-icarus", Outcome::Mismatch);
        saved.seed ^= 1;
        assert!(!supported(&original, &config, &saved));
        let mut saved = verilog_report(&original, "verilog-icarus", Outcome::Mismatch);
        saved.observations[0]
            .compile_process
            .as_mut()
            .unwrap()
            .status = ProcessStatus::Failure;
        assert!(!supported(&original, &config, &saved));
        let mut saved = verilog_report(&original, "verilog-icarus", Outcome::Mismatch);
        saved.observations[1].process.as_mut().unwrap().status = ProcessStatus::Timeout;
        assert!(!supported(&original, &config, &saved));
    }

    // r[verify reduction.retained_reference]
    #[test]
    #[cfg(unix)]
    fn verilog_retained_candidate_reduces_the_witness_and_keeps_its_bytes() {
        let root = tempfile::tempdir().unwrap();
        let config = verilog_config();
        let original = Case {
            schema: SCHEMA,
            seed: 104,
            inputs: vec![[u64::MAX, 1], [u64::MAX, 63], [1 << 63, 7], [0, 63]],
            steps: vec![Step::scalar(Op::SignedShr, 0)],
            buffers: None,
            contract: None,
        };
        let module = compiler_lab::verilog::module(&original).replace(
            "x = ashr64(x, rhs);",
            "x = (x[63]) ? ((x >>> rhs) + x - x) : ((x >>> rhs) + x - x);",
        );
        assert!(module.contains(">>>"));
        let lane = root.path().join("lane");
        fs::create_dir_all(&lane).unwrap();
        let saved = lab::evaluate_retained_verilog(&original, &config, &lane, &module).unwrap();
        // All three simulators agree with each other and differ from the model.
        // The relation failure stays unattributed.
        let target = select_failure(&original, &config, &saved).unwrap();
        assert_eq!(target.backend, "verilog-simulators");
        assert_eq!(target.outcome, Outcome::OracleDisagreement);
        assert_eq!(target.references, ["integer-model"]);
        let bundle = root.path().join("bundle");
        fs::create_dir_all(&bundle).unwrap();
        lab::write_json(&bundle.join("case.json"), &original).unwrap();
        lab::write_json(&bundle.join("config.json"), &config).unwrap();
        lab::write_json(&bundle.join("report.json"), &saved).unwrap();
        fs::write(bundle.join(compiler_lab::verilog::MODULE_FILE), &module).unwrap();
        let out = root.path().join("out");
        assert!(run(&bundle, &out, 10).unwrap());
        let reduction: serde_json::Value =
            serde_json::from_slice(&fs::read(out.join("reduction.json")).unwrap()).unwrap();
        assert_eq!(reduction["rtl"]["witness_mode"], "retained-candidate");
        assert_eq!(reduction["rtl"]["candidate_retained"], true);
        assert_eq!(
            reduction["rtl"]["candidate_blake3"],
            blake3::hash(module.as_bytes()).to_hex().to_string()
        );
        assert_eq!(reduction["failure"]["backend"], "verilog-simulators");
        assert_eq!(reduction["failure"]["phase"], "execute");
        assert_eq!(reduction["failure"]["outcome"], "oracle_disagreement");
        assert_eq!(
            reduction["failure"]["references"],
            serde_json::json!(["integer-model"])
        );
        assert!(!reduction["attempts"].as_array().unwrap().is_empty());
        let minimized: Case =
            serde_json::from_slice(&fs::read(out.join("case.json")).unwrap()).unwrap();
        assert!(minimized.inputs.len() < original.inputs.len());
        let reference = Case {
            inputs: minimized.inputs.clone(),
            ..original.clone()
        };
        assert_eq!(minimized, reference);
        let minimized_report: CaseReport =
            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
        assert_eq!(
            select_failure(&reference, &config, &minimized_report)
                .unwrap()
                .backend,
            "verilog-simulators"
        );
        assert_eq!(fs::read_to_string(out.join("candidate.v")).unwrap(), module);
        assert_eq!(
            fs::read_to_string(out.join("original/generated.v")).unwrap(),
            module
        );
        fs::write(
            out.join("candidate.v"),
            compiler_lab::verilog::module(&minimized),
        )
        .unwrap();
        let error = lab::replay(&out, &root.path().join("changed")).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("differs from the reduction digest")
        );
    }

    /// A repaired candidate cannot reuse the retained violation.
    #[test]
    #[cfg(unix)]
    fn a_repaired_verilog_candidate_leaves_no_reduction_target() {
        let root = tempfile::tempdir().unwrap();
        let config = verilog_config();
        let original = case();
        let module = compiler_lab::verilog::module(&original);
        let lane = root.path().join("lane");
        fs::create_dir_all(&lane).unwrap();
        let saved = lab::evaluate_retained_verilog(&original, &config, &lane, &module).unwrap();
        assert!(select_failure(&original, &config, &saved).is_none());
        let bundle = root.path().join("bundle");
        fs::create_dir_all(&bundle).unwrap();
        lab::write_json(&bundle.join("case.json"), &original).unwrap();
        lab::write_json(&bundle.join("config.json"), &config).unwrap();
        lab::write_json(&bundle.join("report.json"), &saved).unwrap();
        fs::write(bundle.join(compiler_lab::verilog::MODULE_FILE), &module).unwrap();
        let out = root.path().join("out");
        assert!(!run(&bundle, &out, 8).unwrap());
        let reduction: serde_json::Value =
            serde_json::from_slice(&fs::read(out.join("reduction.json")).unwrap()).unwrap();
        assert!(reduction["rtl"].is_null());
        assert_eq!(reduction["evaluations"], 0);
    }

    fn cpp_config(compiler_matrix: bool) -> RunConfig {
        RunConfig {
            lane: Lane::Cpp,
            compiler_matrix,
            ..RunConfig::default()
        }
    }

    fn cpp_report(case: &Case) -> CaseReport {
        let mut report = report(case, true);
        for (observation, backend) in report.observations.iter_mut().zip(["cpp-o0", "cpp-o2"]) {
            observation.backend = backend.to_owned();
            observation.phase = "execute".to_owned();
            observation.compile_process = observation.process.clone();
        }
        report
    }

    #[test]
    fn cpp_reference_selection_names_the_optimized_and_driver_baselines() {
        assert_eq!(reference_names(Lane::Cpp, false), ["cpp-o0".to_owned()]);
        assert_eq!(
            reference_names(Lane::Cpp, true),
            [
                "cpp-o0".to_owned(),
                "cpp-clang++-o0".to_owned(),
                "cpp-g++-o0".to_owned(),
                "cpp-zig-cpp-o0".to_owned(),
            ]
        );
        assert_eq!(
            reference_names(Lane::Native, false),
            [
                "rustc-O0".to_owned(),
                "c-o0".to_owned(),
                "cpp-o0".to_owned()
            ]
        );
        assert_eq!(reference_names(Lane::C, false), ["c-o0".to_owned()]);
    }

    #[test]
    fn cpp_wrong_results_need_an_agreed_baseline_and_both_builds() {
        let original = case();
        let config = cpp_config(false);
        let saved = cpp_report(&original);
        let target = select_failure(&original, &config, &saved).unwrap();
        assert_eq!(target.backend, "cpp-o2");
        assert_eq!(target.phase, "execute");
        assert_eq!(target.outcome, Outcome::Mismatch);
        assert_eq!(target.references, ["cpp-o0"]);
        assert!(reproduces(&original, &config, &saved, &target));
        let mut changed = cpp_report(&original);
        changed.expected[0] ^= 1;
        assert!(!supported(&original, &config, &changed));
        for index in 0..2 {
            let mut changed = cpp_report(&original);
            changed.observations[index].compile_process = None;
            assert!(!supported(&original, &config, &changed));
            for status in [ProcessStatus::Failure, ProcessStatus::Timeout] {
                let mut changed = cpp_report(&original);
                changed.observations[index]
                    .compile_process
                    .as_mut()
                    .unwrap()
                    .status = status;
                assert!(!supported(&original, &config, &changed));
            }
        }
        let mut changed = cpp_report(&original);
        changed.observations[0].outcome = Outcome::OracleDisagreement;
        changed.observations[0].values.as_mut().unwrap()[0] ^= 1;
        assert!(!supported(&original, &config, &changed));
        let mut changed = cpp_report(&original);
        changed.observations[1].phase = "compile".to_owned();
        assert!(!supported(&original, &config, &changed));
        let mut changed = cpp_report(&original);
        changed.observations[1].outcome = Outcome::CompilerFailure;
        let process = changed.observations[1].process.as_mut().unwrap();
        process.status = ProcessStatus::Failure;
        process.exit_code = Some(1);
        process.stderr = "error: expected ';' before 'return'".to_owned();
        assert!(!supported(&original, &config, &changed));
        let mut changed = cpp_report(&original);
        changed.observations.remove(0);
        assert!(!supported(&original, &config, &changed));
    }

    #[test]
    fn cpp_unavailable_malformed_and_interrupted_candidates_stay_investigations() {
        let original = case();
        let config = cpp_config(false);
        for outcome in [
            Outcome::Unavailable,
            Outcome::Unverified,
            Outcome::HarnessError,
            Outcome::InvalidOutput,
            Outcome::Timeout,
            Outcome::StorageLimit,
        ] {
            let mut changed = cpp_report(&original);
            changed.observations[1].outcome = outcome;
            assert!(!supported(&original, &config, &changed));
        }
        for truncated in [true, false] {
            let mut changed = cpp_report(&original);
            changed.observations[1].values = if truncated { Some(Vec::new()) } else { None };
            assert!(!supported(&original, &config, &changed));
        }
        let mut changed = cpp_report(&original);
        changed.observations[1].values.as_mut().unwrap()[0] = changed.expected[0];
        assert!(!supported(&original, &config, &changed));
    }

    #[test]
    fn cpp_matrix_mismatches_cannot_use_another_compilers_baseline() {
        let original = case();
        let config = cpp_config(true);
        let mut saved = cpp_report(&original);
        saved.observations[1].backend = "cpp-g++-o2".to_owned();
        for backend in ["cpp-clang++-o0", "cpp-g++-o0", "cpp-zig-cpp-o0"] {
            let mut reference = observation(backend, original.expected(), Outcome::Pass);
            reference.phase = "execute".to_owned();
            reference.compile_process = reference.process.clone();
            saved.observations.push(reference);
        }
        assert!(supported(&original, &config, &saved));
        let mut unmarked = cpp_report(&original);
        unmarked.observations[1].backend = "cpp-g++-o2".to_owned();
        assert!(!supported(&original, &config, &unmarked));
        saved
            .observations
            .iter_mut()
            .find(|observation| observation.backend == "cpp-g++-o0")
            .unwrap()
            .values
            .as_mut()
            .unwrap()[0] ^= 1;
        assert!(!supported(&original, &config, &saved));
    }

    #[cfg(unix)]
    fn mutating_cpp(root: &Path) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = root.join("mutating-c++");
        fs::write(
            &path,
            concat!(
                "#!/usr/bin/env bash\n",
                "set -euo pipefail\n",
                "directory=\"$(cd \"$(dirname \"$0\")\" && pwd)\"\n",
                "source=\"\"\n",
                "output=\"\"\n",
                "optimized=\"\"\n",
                "previous=\"\"\n",
                "for argument in \"$@\"; do\n",
                "    if [ \"$previous\" = \"-o\" ]; then output=\"$argument\"; fi\n",
                "    case \"$previous\" in -O[0-9]*) source=\"$argument\" ;; esac\n",
                "    if [ \"$argument\" = \"-O2\" ]; then optimized=\"1\"; fi\n",
                "    previous=\"$argument\"\n",
                "done\n",
                "if [ -z \"$source\" ] || [ -z \"$output\" ]; then\n",
                "    echo \"unexpected compiler arguments\" >&2\n",
                "    exit 2\n",
                "fi\n",
                "arguments=()\n",
                "for argument in \"$@\"; do\n",
                "    if [ \"$optimized\" = \"1\" ] && [ \"$argument\" = \"$source\" ]; then\n",
                "        sed 's/generated(inputs\\[index\\]\\[0\\], inputs\\[index\\]\\[1\\])/(generated(inputs[index][0], inputs[index][1]) ^ UINT64_C(1))/' \"$source\" > \"$directory/mutated.cpp\"\n",
                "        arguments+=(\"$directory/mutated.cpp\")\n",
                "    else\n",
                "        arguments+=(\"$argument\")\n",
                "    fi\n",
                "done\n",
                "exec c++ \"${arguments[@]}\"\n",
            ),
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[cfg(unix)]
    fn bundle(
        root: &Path,
        config: &RunConfig,
        case: &Case,
        report: &CaseReport,
    ) -> (std::path::PathBuf, std::path::PathBuf) {
        let source = root.join("bundle");
        let out = root.join("out");
        fs::create_dir_all(&source).unwrap();
        lab::write_json(&source.join("case.json"), case).unwrap();
        lab::write_json(&source.join("config.json"), config).unwrap();
        lab::write_json(&source.join("report.json"), report).unwrap();
        (source, out)
    }

    /// The deliberately wrong compiler is a control.
    /// Its optimized output is not a discovered compiler defect.
    #[test]
    #[cfg(unix)]
    fn cpp_wrong_result_reduces_and_exports_a_fresh_reproduction() {
        let root = tempfile::tempdir().unwrap();
        let compiler = mutating_cpp(root.path());
        let config = RunConfig {
            cpp_compiler: compiler.display().to_string(),
            ..cpp_config(false)
        };
        let original = case();
        let saved = cpp_report(&original);
        let (source, out) = bundle(root.path(), &config, &original, &saved);
        assert!(run(&source, &out, 200).unwrap());
        let minimized: CaseReport =
            serde_json::from_slice(&fs::read(out.join("report.json")).unwrap()).unwrap();
        let reproduction: serde_json::Value =
            serde_json::from_slice(&fs::read(out.join("export/reproduction.json")).unwrap())
                .unwrap();
        assert_eq!(reproduction["status"], "verified");
        assert_eq!(reproduction["verified"], true);
        assert_eq!(reproduction["backend"], "cpp-o2");
        assert_eq!(reproduction["phase"], "execute");
        assert_eq!(reproduction["outcome"], "mismatch");
        let observed: Vec<u64> = serde_json::from_value(reproduction["observed"].clone()).unwrap();
        assert_ne!(observed, minimized.expected);
        let candidate = minimized
            .observations
            .iter()
            .find(|item| item.backend == "cpp-o2")
            .unwrap()
            .values
            .clone()
            .unwrap();
        assert_eq!(observed, candidate);
        let reduction: serde_json::Value =
            serde_json::from_slice(&fs::read(out.join("reduction.json")).unwrap()).unwrap();
        assert_eq!(reduction["reproduction"]["status"], "verified");
        assert_eq!(reduction["failure"]["backend"], "cpp-o2");
        assert_eq!(reduction["failure"]["phase"], "execute");
        assert_eq!(reduction["failure"]["outcome"], "mismatch");
        assert_eq!(
            reduction["failure"]["references"],
            serde_json::json!(["cpp-o0"])
        );
        assert!(
            !reduction["accepted_reductions"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(!reduction["attempts"].as_array().unwrap().is_empty());
        assert!(reduction["final_evaluation"].is_u64());
        assert!(out.join("export/reproduce.sh").is_file());
        let mut shell = Command::new("bash");
        shell.arg(out.join("export/reproduce.sh"));
        let execution = compiler_lab::process::run_command(&mut shell, EXPORT_TIMEOUT).unwrap();
        assert_eq!(execution.status, ProcessStatus::Success);
        assert_eq!(
            parse_values(&execution.stdout, observed.len()).unwrap(),
            observed
        );
    }

    /// A stale export stays unverified, and the original evidence remains readable.
    #[test]
    #[cfg(unix)]
    fn a_stale_cpp_export_stays_unverified_and_keeps_the_original_evidence() {
        let root = tempfile::tempdir().unwrap();
        let config = cpp_config(false);
        let mut minimized = case();
        minimized.inputs.truncate(1);
        minimized.steps.truncate(2);
        let mut stale = cpp_report(&minimized);
        stale.observations[1].values.as_mut().unwrap()[0] ^= 3;
        let target = select_failure(&minimized, &config, &stale).unwrap();
        let out = root.path().join("out");
        fs::create_dir_all(&out).unwrap();
        let evidence = serde_json::json!({"status": "retained evidence"});
        lab::write_json(&out.join("reduction.json"), &evidence).unwrap();
        lab::write_json(&out.join("report.json"), &stale).unwrap();
        let exported = export_standalone(&out, &minimized, &config, &target, Some(&stale))
            .unwrap()
            .unwrap();
        assert_eq!(exported["status"], "unverified");
        assert_eq!(exported["verified"], false);
        let reproduction: serde_json::Value =
            serde_json::from_slice(&fs::read(out.join("export/reproduction.json")).unwrap())
                .unwrap();
        assert_eq!(reproduction["status"], "unverified");
        let observed: Vec<u64> = serde_json::from_value(reproduction["observed"].clone()).unwrap();
        assert_eq!(observed, minimized.expected());
        assert_ne!(
            observed,
            serde_json::from_value::<Vec<u64>>(reproduction["observed"].clone())
                .unwrap()
                .iter()
                .map(|value| value ^ 3)
                .collect::<Vec<u64>>()
        );
        let retained: serde_json::Value =
            serde_json::from_slice(&fs::read(out.join("reduction.json")).unwrap()).unwrap();
        assert_eq!(retained, evidence);
        let script = fs::read_to_string(out.join("export/reproduce.sh")).unwrap();
        assert!(script.contains("-std=c++20"));
        assert!(!script.contains("compiler-lab"));
        assert!(out.join("export/case.cpp").is_file());
        assert_eq!(
            fs::read_to_string(out.join("export/case.cpp")).unwrap(),
            minimized.to_cpp()
        );
    }

    #[test]
    fn buffer_mismatch_reproduction_checks_every_output_word() {
        let mut original = case();
        original.buffers = Some(compiler_lab::case::Buffers {
            input: vec![7],
            output_len: 1,
        });
        original.steps = vec![Step::Load { index: 0 }, Step::Store { index: 0 }];
        original.validate().unwrap();
        let config = RunConfig::default();
        let saved = report(&original, true);
        let target = select_failure(&original, &config, &saved).unwrap();
        assert!(reproduces(&original, &config, &saved, &target));
        let mut truncated = saved;
        truncated.observations[1].values.as_mut().unwrap().pop();
        assert!(!reproduces(&original, &config, &truncated, &target));
    }
}
