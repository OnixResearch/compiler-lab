//! Record llvm-mca estimates for a retained straight-line assembly block.
//!
//! The analyzer reads one extracted function block under a named CPU model.
//! Modeled cycles and the observed process time stay separate.
//! This profile is a diagnostic estimate, not a semantic or timing proof.

use super::{CommonOptions, Outcome, Session, Toolchain, hash_file, process_passed};
use crate::process::{ProcessOutput, ProcessStatus};
use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const SCHEMA: u32 = 1;
const PROFILE: &str = "llvm-mca-v1";
const SOURCE: &str = include_str!("mca_fixtures/analyze.rs");
const OPTIMIZATIONS: [u8; 2] = [2, 3];
const TRUST: &str = concat!(
    "A pinned llvm-mca estimated one extracted straight-line block under a named CPU model. ",
    "The modeled cycles are not observed runtime, a whole-process cost, a semantic admission, or a speedup proof."
);

#[derive(Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Select the pinned llvm-mca executable.
    #[arg(long)]
    pub llvm_mca: PathBuf,
    /// Name an explicitly supported CPU model.
    #[arg(long)]
    pub model: String,
    #[arg(long, default_value = "aarch64-apple-darwin")]
    pub triple: String,
    /// Read a Rust source from this file instead of the embedded fixture.
    #[arg(long)]
    pub source: Option<PathBuf>,
    #[arg(long, default_value = "analyze")]
    pub function: String,
    #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u64).range(1..))]
    pub iterations: u64,
    /// Replay retained blocks and analyzer output from this directory.
    #[arg(long)]
    pub replay: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Artifact {
    path: String,
    blake3: String,
    bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
struct CommandRecord {
    label: String,
    archive: Option<String>,
    process: ProcessOutput,
}

#[derive(Debug, Clone, Serialize)]
struct Metrics {
    iterations: Option<u64>,
    instructions: Option<u64>,
    total_cycles: Option<u64>,
    total_uops: Option<u64>,
    dispatch_width: Option<u64>,
    uops_per_cycle: Option<f64>,
    ipc: Option<f64>,
    block_rthroughput: Option<f64>,
    return_ignored: bool,
}

#[derive(Debug, Clone, Serialize)]
struct Candidate {
    optimization: u8,
    assembly: Option<Artifact>,
    assembly_compile: CommandRecord,
    binary_compile: CommandRecord,
    native: Option<CommandRecord>,
    block: Option<Artifact>,
    block_range: Option<[usize; 2]>,
    analyzer: Option<CommandRecord>,
    analyzer_output: Option<Artifact>,
    metrics: Option<Metrics>,
    detail: String,
}

#[derive(Debug, Clone, Serialize)]
struct Comparison {
    comparable: bool,
    eligible: bool,
    semantic_match: bool,
    cycles_delta: Option<i64>,
    block_rthroughput_delta: Option<f64>,
    native_elapsed_delta_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
struct ModelReport {
    model: String,
    triple: String,
    iterations: u64,
    function: String,
}

#[derive(Debug, Clone, Serialize)]
struct ReplayCandidate {
    optimization: u8,
    identities_match: bool,
    output_match: bool,
}

#[derive(Debug, Clone, Serialize)]
struct ReplayReport {
    source: String,
    identities_match: bool,
    analyzer_replayed: bool,
    original_outcome: Option<Outcome>,
    candidates: Vec<ReplayCandidate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Identity {
    schema: u32,
    profile: String,
    tool: Artifact,
    model: String,
    triple: String,
    iterations: u64,
    function: String,
    source: Artifact,
    candidates: BTreeMap<String, CandidateIdentity>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CandidateIdentity {
    assembly: Option<Artifact>,
    block: Option<Artifact>,
    analyzer_output: Option<Artifact>,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    profile: &'static str,
    outcome: Outcome,
    passed: bool,
    trust: &'static str,
    detail: String,
    tool: Option<Artifact>,
    version: Option<CommandRecord>,
    model: ModelReport,
    source: Option<Artifact>,
    candidates: Vec<Candidate>,
    comparison: Option<Comparison>,
    replay: Option<ReplayReport>,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    let report = match if let Some(retained) = &options.replay {
        replay(&mut session, &options, retained)
    } else {
        fresh(&mut session, &options)
    } {
        Ok(report) => report,
        Err(error) => Report {
            schema: SCHEMA,
            profile: PROFILE,
            outcome: Outcome::from_error(&error),
            passed: false,
            trust: TRUST,
            detail: super::sentence(format!("The llvm-mca check failed: {error:#}")),
            tool: None,
            version: None,
            model: model_report(&options),
            source: None,
            candidates: Vec::new(),
            comparison: None,
            replay: None,
        },
    };
    session.finish(&report, report.passed)
}

fn fresh(session: &mut Session, options: &Options) -> Result<Report> {
    let toolchain = Toolchain::resolve(session, &options.common.toolchain)?;
    let tool_path = match fs::canonicalize(&options.llvm_mca) {
        Ok(path) if path.is_file() => path,
        Ok(path) => {
            return Ok(unsupported_report(
                options,
                super::sentence(format!(
                    "The analyzer is not a file at {}",
                    path.display()
                )),
            ));
        }
        Err(_) => {
            return Ok(unsupported_report(
                options,
                super::sentence(format!(
                    "The analyzer is absent at {}",
                    options.llvm_mca.display()
                )),
            ));
        }
    };
    let tool = artifact(session, &tool_path)?;
    let mut version_command = Command::new(&tool_path);
    version_command.arg("--version");
    let version = run_command(session, "llvm-mca-version", &mut version_command)?;
    if !process_passed(&version.process) {
        return Ok(unsupported_report(
            options,
            "The analyzer version probe failed.".to_owned(),
        ));
    }
    let mut models_command = Command::new(&tool_path);
    models_command.args(["-march=aarch64", "-mcpu=help"]);
    let models = run_command(session, "llvm-mca-models", &mut models_command)?;
    let help = format!("{}\n{}", models.process.stdout, models.process.stderr);
    if !model_supported(&help, &options.model) {
        return Ok(unsupported_report(
            options,
            super::sentence(format!(
                "The analyzer does not list the model {}",
                options.model
            )),
        ));
    }
    let bytes = read_source(options.source.as_deref())?;
    let sources = session.root.join("sources");
    fs::create_dir_all(&sources)?;
    let source_path = sources.join("analyze.rs");
    fs::write(&source_path, &bytes)?;
    session.check_storage()?;
    let source = artifact(session, &source_path)?;
    let mut candidates = Vec::new();
    for optimization in OPTIMIZATIONS {
        candidates.push(run_candidate(
            session,
            options,
            &toolchain,
            &tool_path,
            &source_path,
            optimization,
        )?);
    }
    let comparison = comparison(&candidates);
    let passed = comparison
        .as_ref()
        .is_some_and(|comparison| comparison.eligible)
        && candidates.iter().all(candidate_ready);
    let outcome = if passed {
        Outcome::Pass
    } else if candidates
        .iter()
        .any(|candidate| candidate.has_status(ProcessStatus::Timeout))
    {
        Outcome::Timeout
    } else if candidates
        .iter()
        .any(|candidate| candidate.has_status(ProcessStatus::StorageLimit))
    {
        Outcome::StorageLimit
    } else {
        Outcome::Fail
    };
    let detail = if passed {
        "Both candidates retained a block estimate under one model, and their observed outputs agree.".to_owned()
    } else {
        candidates
            .iter()
            .find(|candidate| !candidate_ready(candidate))
            .map(|candidate| candidate.detail.clone())
            .filter(|detail| !detail.is_empty())
            .unwrap_or_else(|| "The modeled comparison is incomplete.".to_owned())
    };
    let identity = Identity {
        schema: SCHEMA,
        profile: PROFILE.to_owned(),
        tool: tool.clone(),
        model: options.model.clone(),
        triple: options.triple.clone(),
        iterations: options.iterations,
        function: options.function.clone(),
        source: source.clone(),
        candidates: candidates
            .iter()
            .map(|candidate| {
                (
                    candidate.optimization.to_string(),
                    CandidateIdentity {
                        assembly: candidate.assembly.clone(),
                        block: candidate.block.clone(),
                        analyzer_output: candidate.analyzer_output.clone(),
                    },
                )
            })
            .collect(),
    };
    session.write("identity.json", &identity)?;
    Ok(Report {
        schema: SCHEMA,
        profile: PROFILE,
        outcome,
        passed,
        trust: TRUST,
        detail,
        tool: Some(tool),
        version: Some(version),
        model: model_report(options),
        source: Some(source),
        candidates,
        comparison,
        replay: None,
    })
}

fn run_candidate(
    session: &mut Session,
    options: &Options,
    toolchain: &Toolchain,
    analyzer: &Path,
    source: &Path,
    optimization: u8,
) -> Result<Candidate> {
    let asm_dir = session.root.join("assembly").join(optimization.to_string());
    let bin_dir = session.root.join("bin").join(optimization.to_string());
    let block_dir = session.root.join("blocks").join(optimization.to_string());
    let analyzer_dir = session.root.join("analyzer").join(optimization.to_string());
    for directory in [&asm_dir, &bin_dir, &block_dir, &analyzer_dir] {
        fs::create_dir_all(directory)?;
    }
    let assembly_path = asm_dir.join("analyze.s");
    let mut asm_command = toolchain.rustc_command();
    asm_command
        .arg("--edition=2021")
        .arg(format!("-Copt-level={optimization}"))
        .arg("--emit=asm")
        .arg("-o")
        .arg(&assembly_path)
        .arg(source);
    let assembly_compile = run_command(
        session,
        &format!("assembly-{optimization}"),
        &mut asm_command,
    )?;
    let binary_path = bin_dir.join("analyze");
    let mut binary_command = toolchain.rustc_command();
    binary_command
        .arg("--edition=2021")
        .arg(format!("-Copt-level={optimization}"))
        .arg("-o")
        .arg(&binary_path)
        .arg(source);
    let binary_compile = run_command(
        session,
        &format!("binary-{optimization}"),
        &mut binary_command,
    )?;
    let native = if process_passed(&binary_compile.process) {
        let mut execute = Command::new(&binary_path);
        Some(run_command(
            session,
            &format!("native-{optimization}"),
            &mut execute,
        )?)
    } else {
        None
    };
    let mut detail = String::new();
    let assembly = if process_passed(&assembly_compile.process) {
        Some(artifact(session, &assembly_path)?)
    } else {
        detail = "The assembly compile failed.".to_owned();
        None
    };
    let mut block = None;
    let mut block_range = None;
    let mut analyzer_record = None;
    let mut analyzer_output = None;
    let mut metrics = None;
    if let Some(assembly) = &assembly {
        let text = fs::read_to_string(session.root.join(&assembly.path))?;
        match extract_block(&text, &options.function) {
            Ok(extracted) => {
                let block_path = block_dir.join("block.s");
                fs::write(&block_path, &extracted.text)?;
                block = Some(artifact(session, &block_path)?);
                block_range = Some([extracted.start, extracted.end]);
                let mut command = Command::new(analyzer);
                command
                    .arg(format!("-mtriple={}", options.triple))
                    .arg(format!("-mcpu={}", options.model))
                    .arg(format!("-iterations={}", options.iterations))
                    .arg(&block_path);
                let record = run_command(
                    session,
                    &format!("analyzer-{optimization}"),
                    &mut command,
                )?;
                if process_passed(&record.process) && !record.process.stdout.contains("error:") {
                    let combined = format!("{}\n{}", record.process.stdout, record.process.stderr);
                    metrics = Some(parse_metrics(&combined));
                    let output_path = analyzer_dir.join("output.txt");
                    fs::write(&output_path, &record.process.stdout)?;
                    analyzer_output = Some(artifact(session, &output_path)?);
                } else {
                    detail = "The analyzer rejected the block.".to_owned();
                }
                analyzer_record = Some(record);
            }
            Err(error) => {
                detail = super::sentence(format!("The block extraction failed: {error:#}"));
            }
        }
    }
    Ok(Candidate {
        optimization,
        assembly,
        assembly_compile,
        binary_compile,
        native,
        block,
        block_range,
        analyzer: analyzer_record,
        analyzer_output,
        metrics,
        detail,
    })
}

fn comparison(candidates: &[Candidate]) -> Option<Comparison> {
    let left = candidates.first()?;
    let right = candidates.get(1)?;
    let semantic_match = native_match(&left.native, &right.native);
    let comparable = left.metrics.is_some() && right.metrics.is_some();
    let cycles_delta = match (&left.metrics, &right.metrics) {
        (Some(left), Some(right)) => match (left.total_cycles, right.total_cycles) {
            (Some(left), Some(right)) => Some(right as i64 - left as i64),
            _ => None,
        },
        _ => None,
    };
    let block_rthroughput_delta = match (&left.metrics, &right.metrics) {
        (Some(left), Some(right)) => match (left.block_rthroughput, right.block_rthroughput) {
            (Some(left), Some(right)) => Some(right - left),
            _ => None,
        },
        _ => None,
    };
    let native_elapsed_delta_ms = match (&left.native, &right.native) {
        (Some(left), Some(right)) => {
            Some(right.process.elapsed_ms as i64 - left.process.elapsed_ms as i64)
        }
        _ => None,
    };
    let eligible = comparable && semantic_match;
    Some(Comparison {
        comparable,
        eligible,
        semantic_match,
        cycles_delta,
        block_rthroughput_delta,
        native_elapsed_delta_ms,
    })
}

fn native_match(left: &Option<CommandRecord>, right: &Option<CommandRecord>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => {
            left.process.status == ProcessStatus::Success
                && right.process.status == ProcessStatus::Success
                && left.process.stdout == right.process.stdout
                && left.process.exit_code == right.process.exit_code
        }
        _ => false,
    }
}

fn candidate_ready(candidate: &Candidate) -> bool {
    candidate.metrics.is_some()
        && candidate.analyzer_output.is_some()
        && candidate.assembly.is_some()
        && candidate.block.is_some()
        && candidate
            .native
            .as_ref()
            .is_some_and(|record| record.process.status == ProcessStatus::Success)
}

impl Candidate {
    fn has_status(&self, status: ProcessStatus) -> bool {
        self.assembly_compile.process.status == status
            || self.binary_compile.process.status == status
            || self
                .native
                .as_ref()
                .is_some_and(|record| record.process.status == status)
            || self
                .analyzer
                .as_ref()
                .is_some_and(|record| record.process.status == status)
    }
}

struct Extracted {
    text: String,
    start: usize,
    end: usize,
}

fn extract_block(assembly: &str, function: &str) -> Result<Extracted> {
    let lines: Vec<&str> = assembly.lines().collect();
    let label = format!("{function}:");
    let underscored = format!("_{function}:");
    let start = lines
        .iter()
        .position(|line| {
            let line = line.trim();
            line == label || line == underscored
        })
        .with_context(|| format!("The assembly has no {function} function"))?;
    let mut instructions = Vec::new();
    let mut end = start;
    for (offset, line) in lines.iter().enumerate().skip(start + 1) {
        let line = line.split("//").next().unwrap_or("").trim();
        if line.is_empty() || line.starts_with('.') {
            continue;
        }
        if line.ends_with(':') {
            if !instructions.is_empty() {
                break;
            }
            continue;
        }
        let mnemonic = line.split_whitespace().next().unwrap_or("");
        if matches!(
            mnemonic,
            "b" | "bl" | "br" | "blr" | "cbz" | "cbnz" | "tbz" | "tbnz"
        ) || mnemonic.starts_with("b.")
        {
            bail!("The block has the branch instruction {mnemonic}");
        }
        instructions.push(line.to_owned());
        end = offset;
        if mnemonic == "ret" {
            break;
        }
    }
    ensure!(
        instructions
            .last()
            .is_some_and(|instruction| instruction.split_whitespace().next() == Some("ret")),
        "The block has no terminating return"
    );
    let mut text = format!("{}\n", lines[start].trim());
    for instruction in &instructions {
        text.push('\t');
        text.push_str(instruction);
        text.push('\n');
    }
    Ok(Extracted {
        text,
        start: start + 1,
        end: end + 1,
    })
}

fn parse_metrics(text: &str) -> Metrics {
    Metrics {
        iterations: metric(text, "Iterations:"),
        instructions: metric(text, "Instructions:"),
        total_cycles: metric(text, "Total Cycles:"),
        total_uops: metric(text, "Total uOps:"),
        dispatch_width: metric(text, "Dispatch Width:"),
        uops_per_cycle: float_metric(text, "uOps Per Cycle:"),
        ipc: float_metric(text, "IPC:"),
        block_rthroughput: float_metric(text, "Block RThroughput:"),
        return_ignored: text.contains("found a return instruction"),
    }
}

fn metric(text: &str, label: &str) -> Option<u64> {
    text.lines()
        .find_map(|line| line.trim().strip_prefix(label))
        .and_then(|value| value.trim().parse().ok())
}

fn float_metric(text: &str, label: &str) -> Option<f64> {
    text.lines()
        .find_map(|line| line.trim().strip_prefix(label))
        .and_then(|value| value.trim().parse().ok())
}

fn model_supported(help: &str, model: &str) -> bool {
    help.lines()
        .any(|line| line.trim_start().starts_with(&format!("{model} ")))
}

fn model_report(options: &Options) -> ModelReport {
    ModelReport {
        model: options.model.clone(),
        triple: options.triple.clone(),
        iterations: options.iterations,
        function: options.function.clone(),
    }
}

fn read_source(path: Option<&Path>) -> Result<Vec<u8>> {
    match path {
        Some(path) => fs::read(path)
            .with_context(|| format!("Read the source at {}", path.display())),
        None => Ok(SOURCE.as_bytes().to_vec()),
    }
}

fn run_command(
    session: &mut Session,
    label: &str,
    command: &mut Command,
) -> Result<CommandRecord> {
    let process = session.run(label, command)?;
    let archive = session
        .archive(label)
        .and_then(|path| relative(&session.root, &path));
    Ok(CommandRecord {
        label: label.to_owned(),
        archive,
        process,
    })
}

fn artifact(session: &Session, path: &Path) -> Result<Artifact> {
    let path = fs::canonicalize(path)
        .with_context(|| format!("Resolve the artifact at {}", path.display()))?;
    let relative = path
        .strip_prefix(&session.root)
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| path.to_string_lossy().into_owned());
    let bytes = fs::metadata(&path)?.len();
    Ok(Artifact {
        path: relative,
        blake3: hash_file(&path)?,
        bytes,
    })
}

fn relative(root: &Path, path: &Path) -> Option<String> {
    path.strip_prefix(root)
        .ok()
        .map(|path| path.to_string_lossy().replace('\\', "/"))
}

fn matches(root: &Path, artifact: &Artifact) -> bool {
    hash_file(&root.join(&artifact.path)).is_ok_and(|hash| hash == artifact.blake3)
}

fn unsupported_report(options: &Options, detail: String) -> Report {
    Report {
        schema: SCHEMA,
        profile: PROFILE,
        outcome: Outcome::Unsupported,
        passed: false,
        trust: TRUST,
        detail,
        tool: None,
        version: None,
        model: model_report(options),
        source: None,
        candidates: Vec::new(),
        comparison: None,
        replay: None,
    }
}

fn replay(session: &mut Session, options: &Options, source: &Path) -> Result<Report> {
    let identity_path = source.join("identity.json");
    let identity: Identity = serde_json::from_slice(
        &fs::read(&identity_path)
            .with_context(|| format!("Read the retained identity at {}", identity_path.display()))?,
    )
    .context("The retained identity does not decode")?;
    ensure!(
        identity.schema == SCHEMA && identity.profile == PROFILE,
        "The retained identity is not a {PROFILE} schema {SCHEMA} identity"
    );
    ensure!(
        identity.model == options.model
            && identity.triple == options.triple
            && identity.iterations == options.iterations
            && identity.function == options.function,
        "The replay model, triple, iterations, or function differs"
    );
    let tool_path = fs::canonicalize(&options.llvm_mca).with_context(|| {
        format!(
            "The analyzer is absent at {}",
            options.llvm_mca.display()
        )
    })?;
    let tool = artifact(session, &tool_path)?;
    ensure!(
        tool.blake3 == identity.tool.blake3,
        "The replay analyzer differs from the retained analyzer"
    );
    let mut all_match = matches(source, &identity.source);
    let mut candidates = Vec::new();
    for (name, candidate) in &identity.candidates {
        let mut identities_match = candidate
            .assembly
            .as_ref()
            .is_none_or(|artifact| matches(source, artifact))
            && candidate
                .block
                .as_ref()
                .is_none_or(|artifact| matches(source, artifact))
            && candidate
                .analyzer_output
                .as_ref()
                .is_none_or(|artifact| matches(source, artifact));
        let mut output_match = true;
        if let Some(block) = &candidate.block {
            let block_path = source.join(&block.path);
            let copy = session.root.join("replay").join(name);
            fs::create_dir_all(&copy)?;
            let target = copy.join("block.s");
            fs::copy(&block_path, &target)?;
            let mut command = Command::new(&tool_path);
            command
                .arg(format!("-mtriple={}", identity.triple))
                .arg(format!("-mcpu={}", identity.model))
                .arg(format!("-iterations={}", identity.iterations))
                .arg(&target);
            let result = session.run(&format!("replay-analyzer-{name}"), &mut command)?;
            let retained = candidate
                .analyzer_output
                .as_ref()
                .and_then(|artifact| fs::read(source.join(&artifact.path)).ok());
            if !process_passed(&result) || retained.as_deref() != Some(result.stdout.as_bytes()) {
                output_match = false;
                identities_match = false;
            }
        }
        all_match &= identities_match;
        candidates.push(ReplayCandidate {
            optimization: name.parse().unwrap_or(0),
            identities_match,
            output_match,
        });
    }
    let original = fs::read(source.join("report.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let original_outcome = original
        .as_ref()
        .and_then(|value| value.get("outcome"))
        .and_then(|value| serde_json::from_value(value.clone()).ok());
    let original_passed = original
        .as_ref()
        .and_then(|value| value.get("passed"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let passed = all_match && original_passed && !identity.candidates.is_empty();
    Ok(Report {
        schema: SCHEMA,
        profile: PROFILE,
        outcome: if passed { Outcome::Pass } else { Outcome::Fail },
        passed,
        trust: TRUST,
        detail: if passed {
            "The retained blocks and analyzer output match the replay.".to_owned()
        } else if !all_match {
            "A retained block or analyzer output differs from the replay.".to_owned()
        } else {
            "The retained report did not pass, so the replay does not pass.".to_owned()
        },
        tool: Some(tool),
        version: None,
        model: model_report(options),
        source: Some(identity.source),
        candidates: Vec::new(),
        comparison: None,
        replay: Some(ReplayReport {
            source: source.display().to_string(),
            identities_match: all_match,
            analyzer_replayed: true,
            original_outcome,
            candidates,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_analyzer_metrics_decode() {
        let text = "Iterations:        100\nInstructions:      800\nTotal Cycles:      1303\nTotal uOps:        900\n\nDispatch Width:    6\nuOps Per Cycle:    0.69\nIPC:               0.61\nBlock RThroughput: 5.0\n";
        let metrics = parse_metrics(text);
        assert_eq!(metrics.iterations, Some(100));
        assert_eq!(metrics.instructions, Some(800));
        assert_eq!(metrics.total_cycles, Some(1303));
        assert_eq!(metrics.dispatch_width, Some(6));
        assert_eq!(metrics.ipc, Some(0.61));
    }

    #[test]
    fn a_supported_model_is_listed() {
        let help = "  apple-m4       - Select the apple-m4 processor.\n  generic        - Select the generic processor.\n";
        assert!(model_supported(help, "apple-m4"));
        assert!(!model_supported(help, "not-a-model"));
    }

    #[test]
    fn a_straight_line_block_is_extracted() {
        let assembly = "_analyze:\n\tadd\tx8, x0, x0, lsl #1\n\tret\n\n\t.globl\t_main\n_main:\n";
        let block = extract_block(assembly, "analyze").expect("The block extracts");
        assert!(block.text.contains("add"));
        assert!(block.text.contains("ret"));
        assert_eq!(block.start, 1);
        assert_eq!(block.end, 3);
    }

    #[test]
    fn a_branch_is_rejected() {
        let assembly = "_analyze:\n\tb\tLBB0_1\nLBB0_1:\n\tret\n";
        assert!(extract_block(assembly, "analyze").is_err());
    }

    #[test]
    fn a_missing_function_is_rejected() {
        assert!(extract_block("_other:\n\tret\n", "analyze").is_err());
    }
}
