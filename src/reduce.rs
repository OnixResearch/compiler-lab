use crate::lab::{self, CaseReport, Observation, Outcome, RunConfig};
use anyhow::{Context, Result, ensure};
use compiler_lab::{
    case::Case,
    evaluator::{Condition, Step},
    process::{ProcessOutput, ProcessStatus},
    source_backend::{C_DRIVER_NAMES, C_ZIG_DRIVER},
};
use serde::Serialize;
use std::{fs, path::Path};

const GUARANTEE: &str = "A complete search reaches a local minimum for the listed transformations. Each accepted change restarts the search. No global minimum is claimed. An evaluation limit can stop the search before a local minimum.";
const TRANSFORMATIONS: &str = "Contiguous input and step chunks at full, repeated half, and single sizes. Inputs retain one row. Constants decrease to zero, one, half, or one cleared bit. Branches become either scalar arm or a simpler condition. Switches lose arms or become scalar actions. Switch labels and immediates decrease without duplicate labels. Loops become scalar steps or use a smaller limit.";
const UNSUPPORTED: &str = "Reference failures, oracle disagreements, timeouts, invalid output, unavailable tools, unverified compilers, harness errors, and compiler failures without a verified panic diagnostic are not reduction targets. Signal exits lack a signal number in the process schema and are not reduction targets.";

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
    names
}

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
    } else if observation.backend.starts_with("c-") {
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
    report.seed == case.seed
        && report.expected == case.expected()
        && valid_observations(
            report,
            &reference_names(config.lane, config.compiler_matrix),
        )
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

fn identity(observation: &Observation, references: &[String]) -> Option<FailureIdentity> {
    if references.contains(&observation.backend) || !compiler_verified(observation) {
        return None;
    }
    if observation.backend.starts_with("c-")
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
    let output = process(observation)?;
    let diagnostic = match observation.outcome {
        Outcome::Mismatch if output.status == ProcessStatus::Success => None,
        Outcome::ExecutionFailure | Outcome::CompilerFailure
            if output.status == ProcessStatus::Failure && output.exit_code.is_some() =>
        {
            let text = output.stderr.trim();
            if observation.outcome == Outcome::CompilerFailure
                && !text.contains("internal compiler error")
                && !text.contains("panicked at")
            {
                return None;
            }
            // Remove only the variable thread ID. Preserve the panic location and message.
            Some(panic_diagnostic(text))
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
    if !valid_report(case, config, report) {
        return None;
    }
    select_observation(
        report,
        &reference_names(config.lane, config.compiler_matrix),
    )
}

fn select_observation(report: &CaseReport, references: &[String]) -> Option<FailureIdentity> {
    report.observations.iter().find_map(|item| {
        let failure = identity(item, references)?;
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
    valid_report(case, config, report)
        && report.observations.iter().any(|item| {
            identity(item, &target.references).as_ref() == Some(target)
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
}

impl ReductionReport {
    fn new(max_evaluations: u32, failure: Option<FailureIdentity>) -> Self {
        Self {
            schema: 1,
            max_evaluations,
            evaluations: 0,
            success: false,
            status: "The original report has no supported compiler defect".to_owned(),
            failure,
            local_minimum: false,
            guarantee: GUARANTEE,
            transformations: TRANSFORMATIONS,
            unsupported_failures: UNSUPPORTED,
            accepted_reductions: Vec::new(),
            attempts: Vec::new(),
            final_evaluation: None,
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
fn neighbors<F>(case: &Case, mut visit: F) -> Result<bool>
where
    F: FnMut(Case, String) -> Result<bool>,
{
    for inputs in [true, false] {
        let len = if inputs {
            case.inputs.len()
        } else {
            case.steps.len()
        };
        let mut chunk = len;
        while chunk != 0 {
            if !inputs || chunk < len {
                for start in 0..=len - chunk {
                    let mut candidate = case.clone();
                    if inputs {
                        candidate.inputs.drain(start..start + chunk);
                    } else {
                        candidate.steps.drain(start..start + chunk);
                    }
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
                let mut candidate = case.clone();
                candidate.inputs[index][column] = value;
                if visit(
                    candidate,
                    format!("Reduce input {index} column {column} to {value}"),
                )? {
                    return Ok(true);
                }
            }
        }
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
            | Step::Loop { immediate, .. } => immediate,
            Step::Switch { default, .. } => default.1,
            Step::Load { index } | Step::Store { index } => index as u64,
        };
        for value in smaller_integers(operand) {
            let mut candidate = case.clone();
            match &mut candidate.steps[index] {
                Step::Scalar { immediate, .. }
                | Step::Branch { immediate, .. }
                | Step::Loop { immediate, .. } => *immediate = value,
                Step::Switch { default, .. } => default.1 = value,
                Step::Load { index } | Step::Store { index } => *index = value as usize,
            }
            if visit(candidate, format!("Reduce step {index} operand to {value}"))? {
                return Ok(true);
            }
        }
        match *step {
            Step::Scalar { .. } | Step::Load { .. } | Step::Store { .. } => {}
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
            } => {
                for (arm, op) in [then_op, else_op].into_iter().enumerate() {
                    if arm == 1 && then_op == else_op {
                        continue;
                    }
                    let mut candidate = case.clone();
                    candidate.steps[index] = Step::Scalar { op, immediate };
                    if visit(candidate, format!("Replace branch {index} with {op:?}"))? {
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
                    candidate.steps[index] = Step::Scalar { op, immediate };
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
            } => {
                let mut candidate = case.clone();
                candidate.steps[index] = Step::Scalar { op, immediate };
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
    original: &Case,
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
    let failure = select_failure(original, config, saved);
    let mut evidence = ReductionReport::new(max_evaluations, failure.clone());
    let mut current = original.clone();
    let Some(target) = failure else {
        return Ok((current, evidence));
    };
    if !evidence.attempt(
        &current,
        "Reproduce the original failure".to_owned(),
        config,
        &target,
        &mut evaluate,
    )? {
        evidence.status = "The original failure does not reproduce".to_owned();
        evidence.final_evaluation = Some(evidence.evaluations);
        return Ok((current, evidence));
    }
    if max_evaluations > 1 {
        loop {
            let mut accepted = None;
            let mut limited = false;
            let stopped = neighbors(&current, |candidate, transformation| {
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
    evidence.status = if !evidence.success {
        "The final failure does not reproduce"
    } else if evidence.local_minimum {
        "The final failure reproduces at a local minimum"
    } else {
        "The final failure reproduces. The evaluation limit prevents a local-minimum guarantee"
    }
    .to_owned();
    Ok((current, evidence))
}

/// Reduce a saved failure and preserve the original and final replay bundles.
pub fn run(bundle: &Path, out: &Path, max_evaluations: u32) -> Result<bool> {
    ensure!(
        max_evaluations != 0,
        "The evaluation limit must be positive"
    );
    ensure!(
        !bundle.join("case.json").exists() || bundle.join("case.json").is_file(),
        "The reduction bundle case.json is not a file at {}",
        bundle.join("case.json").display()
    );
    let case_bytes = fs::read(bundle.join("case.json")).with_context(|| {
        format!(
            "The reduction bundle needs case.json at {}",
            bundle.join("case.json").display()
        )
    })?;
    ensure!(
        !bundle.join("config.json").exists() || bundle.join("config.json").is_file(),
        "The reduction bundle config.json is not a file at {}",
        bundle.join("config.json").display()
    );
    let config_bytes = fs::read(bundle.join("config.json")).with_context(|| {
        format!(
            "The reduction bundle needs config.json at {}",
            bundle.join("config.json").display()
        )
    })?;
    ensure!(
        !bundle.join("report.json").exists() || bundle.join("report.json").is_file(),
        "The reduction bundle report.json is not a file at {}",
        bundle.join("report.json").display()
    );
    let report_bytes = fs::read(bundle.join("report.json")).with_context(|| {
        format!(
            "The reduction bundle needs report.json at {}",
            bundle.join("report.json").display()
        )
    })?;
    let case: Case = serde_json::from_slice(&case_bytes).with_context(|| {
        format!(
            "Read the case schema at {}",
            bundle.join("case.json").display()
        )
    })?;
    let config: RunConfig = serde_json::from_slice(&config_bytes).with_context(|| {
        format!(
            "Read the configuration schema at {}",
            bundle.join("config.json").display()
        )
    })?;
    let saved: CaseReport = serde_json::from_slice(&report_bytes).with_context(|| {
        format!(
            "Read the report schema at {}",
            bundle.join("report.json").display()
        )
    })?;
    case.validate()?;
    config.validate()?;
    lab::reserve_directory(out)?;
    let out = fs::canonicalize(out)?;
    let original = out.join("original");
    fs::create_dir(&original)?;
    fs::write(original.join("case.json"), case_bytes)?;
    fs::write(original.join("config.json"), config_bytes)?;
    fs::write(original.join("report.json"), report_bytes)?;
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
    let work = out.join("work");
    fs::create_dir(&work)?;
    let mut rust = None;
    let (final_case, evidence) =
        reduce_with(&case, &config, &saved, max_evaluations, |candidate| {
            lab::evaluate(candidate, &config, &work, &mut rust)
        })?;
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
    lab::write_json(&out.join("reduction.json"), &evidence)?;
    println!("{}", evidence.status);
    println!(
        "Inputs: {} -> {}",
        case.inputs.len(),
        final_case.inputs.len()
    );
    println!("Steps: {} -> {}", case.steps.len(), final_case.steps.len());
    println!(
        "Evaluations: {} / {}",
        evidence.evaluations, max_evaluations
    );
    println!("Report: {}", out.join("reduction.json").display());
    Ok(evidence.success)
}

#[cfg(test)]
mod tests {
    use super::*;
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
                Step::Scalar {
                    op: Op::Add,
                    immediate: 8,
                },
                Step::Loop {
                    limit: 5,
                    op: Op::Xor,
                    immediate: 13,
                },
                Step::Branch {
                    condition: Condition::SignedLess,
                    pivot: 6,
                    then_op: Op::Add,
                    else_op: Op::Sub,
                    immediate: 11,
                },
                Step::Scalar {
                    op: Op::Mul,
                    immediate: 3,
                },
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
                status: ProcessStatus::Success,
                exit_code: Some(0),
                stdout: serde_json::to_string(&values).unwrap(),
                stderr: String::new(),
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
                        immediate: 3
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
        let (reduced, evidence) = reduce_with(&original, &config, &saved, 2_000, evaluate).unwrap();
        assert!(evidence.success);
        assert!(evidence.local_minimum);
        assert_eq!(reduced.inputs, vec![[9, 0]]);
        assert_eq!(reduced.steps.len(), 1);
        assert!(matches!(
            reduced.steps[0],
            Step::Scalar {
                op: Op::Mul,
                immediate: 3
            }
        ));
        assert!(!evidence.accepted_reductions.is_empty());
        let (_, repeated) = reduce_with(&original, &config, &saved, 2_000, evaluate).unwrap();
        assert_eq!(
            serde_json::to_value(&evidence).unwrap(),
            serde_json::to_value(&repeated).unwrap()
        );
        assert_eq!(original.inputs.len(), 3);
        assert_eq!(original.steps.len(), 4);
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
        let (reduced, evidence) =
            reduce_with(&original, &RunConfig::default(), &saved, 2_000, evaluate).unwrap();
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
        let (_, evidence) = reduce_with(&original, &RunConfig::default(), &saved, 50, |_| {
            panic!("A passing case cannot need evaluation")
        })
        .unwrap();
        assert!(!evidence.success);
        assert_eq!(evidence.evaluations, 0);
    }

    #[test]
    fn a_changed_failure_type_cannot_replace_a_mismatch() {
        let original = case();
        let saved = report(&original, true);
        let (_, evidence) =
            reduce_with(&original, &RunConfig::default(), &saved, 50, |candidate| {
                let mut changed = report(candidate, true);
                let failure = &mut changed.observations[1];
                failure.outcome = Outcome::CompilerFailure;
                failure.values = None;
                let output = failure.process.as_mut().unwrap();
                output.status = ProcessStatus::Failure;
                output.exit_code = Some(101);
                output.stderr = "thread 'main' panicked at compiler invariant".to_owned();
                Ok(changed)
            })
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
            let (_, evidence) =
                reduce_with(&original, &RunConfig::default(), &saved, 50, |candidate| {
                    let mut changed = report(candidate, true);
                    changed.observations[0].values.as_mut().unwrap()[0] ^= 2;
                    if disagreement {
                        changed.observations[0].outcome = Outcome::OracleDisagreement;
                    }
                    Ok(changed)
                })
                .unwrap();
            assert!(!evidence.success);
            assert_eq!(evidence.evaluations, 1);
        }
    }

    #[test]
    fn a_missing_reference_cannot_validate_a_mismatch() {
        let original = case();
        let saved = report(&original, true);
        let (_, evidence) =
            reduce_with(&original, &RunConfig::default(), &saved, 50, |candidate| {
                let mut changed = report(candidate, true);
                changed.observations.remove(0);
                Ok(changed)
            })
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
            let (_, evidence) =
                reduce_with(&original, &RunConfig::default(), &saved, 50, |candidate| {
                    let mut changed = report(candidate, true);
                    changed.observations[1].outcome = outcome;
                    Ok(changed)
                })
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
        let (_, evidence) = reduce_with(&original, &RunConfig::default(), &saved, 3, |candidate| {
            calls += 1;
            Ok(report(candidate, calls < 3))
        })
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
                &original,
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
        original.steps = vec![Step::Branch {
            condition: Condition::Equal,
            pivot: 0,
            then_op: Op::Mul,
            else_op: Op::Mul,
            immediate: 0,
        }];
        let mut scalar_seen = false;
        neighbors(&original, |candidate, _| {
            scalar_seen |= matches!(
                candidate.steps.as_slice(),
                [Step::Scalar {
                    op: Op::Mul,
                    immediate: 0
                }]
            );
            Ok(false)
        })
        .unwrap();
        assert!(scalar_seen);
        original.steps = vec![Step::Loop {
            limit: 4,
            op: Op::Mul,
            immediate: 0,
        }];
        let mut limits = Vec::new();
        neighbors(&original, |candidate, _| {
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
                    status: ProcessStatus::Success,
                    exit_code: Some(0),
                    stdout: String::new(),
                    stderr: String::new(),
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
