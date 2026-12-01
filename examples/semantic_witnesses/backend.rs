use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use clap::ValueEnum;
use compiler_lab::case::Case;
use compiler_lab::evaluator::Step;
use compiler_lab::integer::Op;
use compiler_lab::process::{ProcessOutput, ProcessStatus, run_command_with_capture_budget};
use compiler_lab::semantic_trace::Target;
use compiler_lab::source_backend::{parse_values, tool_identity};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::search::{Input, Witness};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Lane {
    #[value(name = "rustc-o0")]
    RustcO0,
    #[value(name = "rustc-o3")]
    RustcO3,
    #[value(name = "cc-o2")]
    CcO2,
    WrongArm,
    BufferOnly,
}

impl Lane {
    fn name(self) -> &'static str {
        match self {
            Self::RustcO0 => "rustc-o0",
            Self::RustcO3 => "rustc-o3",
            Self::CcO2 => "cc-o2",
            Self::WrongArm => "wrong-arm",
            Self::BufferOnly => "buffer-only",
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Backend {
    pub lane: Lane,
    program: String,
    flags: Vec<String>,
}

impl Backend {
    pub(super) fn new(lane: Lane, rustc: &str, cc: &str) -> Self {
        let (program, flags): (_, &[_]) = match lane {
            Lane::CcO2 => (cc, &["-std=c11", "-O2"]),
            Lane::RustcO0 => (rustc, &["--edition=2024", "-Copt-level=0"]),
            _ => (rustc, &["--edition=2024", "-Copt-level=3"]),
        };
        Self { lane, program: program.into(), flags: flags.iter().map(|&flag| flag.into()).collect() }
    }

    pub(super) fn validate(&self) -> Result<()> {
        ensure!(!self.program.is_empty(), "Empty compiler name");
        ensure!(self.flags == Self::new(self.lane, &self.program, &self.program).flags, "Unexpected compiler flags");
        Ok(())
    }

    fn filename(&self) -> &'static str {
        if self.lane == Lane::CcO2 { "case.c" } else { "case.rs" }
    }

    pub(super) fn source(&self, child: &Case, wrong_arm: Option<&Target>) -> Result<String> {
        match self.lane {
            Lane::CcO2 => Ok(child.to_c()),
            Lane::WrongArm => Ok(wrong_variant(child, wrong_arm.context("Missing wrong-arm control target")?)?.to_rust()),
            Lane::BufferOnly => {
                let source = child.to_rust();
                let print = "for word in output { println!(\"{word}\"); }";
                ensure!(child.output_stride() > 1 && source.matches(print).count() == 1,
                    "The buffer-only control needs an output buffer");
                // Change one reported buffer word, not the scalar or buffer state.
                Ok(source.replace(print, "for (index, word) in output.into_iter().enumerate() { println!(\"{}\", word ^ u64::from(index == 0)); }"))
            }
            _ => Ok(child.to_rust()),
        }
    }
}

fn wrong_variant(case: &Case, target: &Target) -> Result<Case> {
    let (step, taken) = match *target {
        Target::BranchTaken { step } => (step, true),
        Target::BranchFallthrough { step } => (step, false),
        _ => bail!("The wrong-arm control needs a branch target"),
    };
    let mut variant = case.clone();
    let Some(Step::Branch { then_op, else_op, .. }) = variant.steps.get_mut(step) else {
        bail!("No branch at control step {step}");
    };
    let op = if taken { then_op } else { else_op };
    *op = if *op == Op::Add { Op::Sub } else { Op::Add };
    Ok(variant)
}

pub(super) fn choose_wrong_arm(child: &Case, witnesses: &[Witness], expected: &[u64]) -> Result<Target> {
    // Gains exclude all baseline targets. Change only an arm reached by a child row.
    for target in witnesses.iter().flat_map(|witness| &witness.gains) {
        if matches!(target, Target::BranchTaken { .. } | Target::BranchFallthrough { .. })
            && wrong_variant(child, target)?.expected().as_slice() != expected
        {
            return Ok(target.clone());
        }
    }
    bail!("The wrong-arm control needs a selected witness with a divergent branch arm")
}

#[derive(Serialize)]
struct Capture {
    command: String,
    output: Option<ProcessOutput>,
    truncated: bool,
    error: Option<String>,
}

impl Capture {
    fn run(command: &mut Command, timeout: Duration, remaining: &mut usize) -> Self {
        let description = format!("{command:?}");
        match run_command_with_capture_budget(command, timeout, remaining) {
            Ok((output, truncated)) => Self { command: description, output: Some(output), truncated, error: None },
            Err(error) => Self { command: description, output: None, truncated: false, error: Some(format!("{error:#}")) },
        }
    }

    fn success(&self) -> bool {
        !self.truncated && self.output.as_ref().is_some_and(|output| output.status == ProcessStatus::Success)
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub(super) struct Difference {
    pub row: usize,
    pub input: Input,
    /// Word zero holds the return. Word one holds the first buffer value.
    pub word: usize,
    pub expected: u64,
    pub observed: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Outcome {
    NoSelectedRows,
    Unavailable,
    BuildFailed,
    ExecutionFailed,
    InvalidOutput,
    Agreement,
    Mismatch,
}

#[derive(Serialize)]
pub(super) struct Observation {
    lane: Lane,
    pub outcome: Outcome,
    tool: Option<Value>,
    compile: Option<Capture>,
    execution: Option<Capture>,
    parse_error: Option<String>,
    pub observed_words: Option<Vec<u64>>,
    pub differences: Vec<Difference>,
}

pub(super) fn execute(
    out: &Path,
    backend: &Backend,
    batch: Option<(&Case, &[u64], &str)>,
    timeout_ms: u64,
    capture_bytes: usize,
) -> Result<Observation> {
    let mut evidence = Observation {
        lane: backend.lane,
        outcome: Outcome::NoSelectedRows,
        tool: None,
        compile: None,
        execution: None,
        parse_error: None,
        observed_words: None,
        differences: Vec::new(),
    };
    let Some((child, expected, source)) = batch else { return Ok(evidence) };
    let dir = out.join(backend.lane.name());
    fs::create_dir(&dir)?;
    let source_file = dir.join(backend.filename());
    fs::write(&source_file, source)?;
    let binary = dir.join("case-executable");
    let timeout = Duration::from_millis(timeout_ms);
    let version = if backend.lane == Lane::CcO2 { "--version" } else { "-vV" };
    let tool = tool_identity(&backend.program, &[version], timeout);
    let compiler = tool["path"].as_str().filter(|_| {
        tool["blake3"].is_string() && tool["version"]["status"] == "success"
    });
    let mut remaining = capture_bytes;
    let compile = compiler.map(|path| {
        let mut command = Command::new(path);
        command.args(&backend.flags).arg(source_file).arg("-o").arg(&binary);
        Capture::run(&mut command, timeout, &mut remaining)
    });
    evidence.tool = Some(tool);
    let Some(compile) = compile else {
        evidence.outcome = Outcome::Unavailable;
        return Ok(evidence);
    };
    let success = compile.success();
    evidence.compile = Some(compile);
    if !success {
        evidence.outcome = Outcome::BuildFailed;
        return Ok(evidence);
    }
    let execution = Capture::run(&mut Command::new(binary), timeout, &mut remaining);
    let parsed = execution.output.as_ref().filter(|_| execution.success()).map(|output| {
        ensure!(output.stdout_utf8 != Some(false), "The output is not UTF-8");
        parse_values(&output.stdout, expected.len())
    });
    evidence.execution = Some(execution);
    let observed = match parsed {
        None => {
            evidence.outcome = Outcome::ExecutionFailed;
            return Ok(evidence);
        }
        Some(Err(error)) => {
            evidence.outcome = Outcome::InvalidOutput;
            evidence.parse_error = Some(format!("{error:#}"));
            return Ok(evidence);
        }
        Some(Ok(words)) => words,
    };
    let stride = child.output_stride();
    for (index, (&expected, &observed)) in expected.iter().zip(&observed).enumerate() {
        if expected != observed {
            let row = index / stride;
            evidence.differences.push(Difference { row, input: child.inputs[row], word: index % stride, expected, observed });
        }
    }
    evidence.outcome = if evidence.differences.is_empty() { Outcome::Agreement } else { Outcome::Mismatch };
    evidence.observed_words = Some(observed);
    Ok(evidence)
}
