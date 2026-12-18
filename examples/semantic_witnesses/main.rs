//! Execute model-guided witness rows in a separate backend batch.

mod backend;
mod search;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, ensure};
use backend::{Backend, Lane, Outcome};
use clap::{Parser, Subcommand};
use compiler_lab::case::{Case, MAX_INPUTS};
use compiler_lab::semantic_trace::{self, Target};
use search::Coverage;
use serde::{Deserialize, Serialize};

const PROFILE: &str = "semantic-witness-execution-v1";
const TIMEOUT_MS: u64 = 30_000;
const CAPTURE_BYTES: usize = 1024 * 1024;

#[derive(Parser)]
#[command(about = "Execute or replay semantic witnesses outside a saved case")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Run {
        /// Saved parent case, for example case.json from a guided corpus bundle.
        #[arg(long)]
        case: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 512)]
        search_budget: usize,
        #[arg(long, default_value_t = 16)]
        row_limit: usize,
        #[arg(long = "backend", value_enum, default_value = "rustc-o3", value_delimiter = ',')]
        backends: Vec<Lane>,
        #[arg(long, default_value = "rustc")]
        rustc: String,
        #[arg(long, default_value = "cc")]
        cc: String,
    },
    /// Re-execute a trusted local bundle with its recorded compiler settings.
    Replay {
        #[arg(long)]
        bundle: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    search_budget: usize,
    row_limit: usize,
    backends: Vec<Backend>,
    timeout_ms: u64,
    capture_bytes: usize,
}

impl Config {
    fn validate(&self) -> Result<()> {
        ensure!(self.row_limit <= MAX_INPUTS, "Row limit exceeds the saved-case input cap of {MAX_INPUTS}");
        ensure!(self.timeout_ms == TIMEOUT_MS && self.capture_bytes == CAPTURE_BYTES, "Unsupported process limits");
        ensure!(!self.backends.is_empty(), "Select at least one backend");
        let mut seen = BTreeSet::new();
        for backend in &self.backends {
            ensure!(seen.insert(backend.lane), "Duplicate backend {:?}", backend.lane);
            backend.validate()?;
        }
        Ok(())
    }

    fn selects(&self, lane: Lane) -> bool {
        self.backends.iter().any(|backend| backend.lane == lane)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    case: Case,
    case_blake3: String,
    stride: usize,
    expected_words: Vec<u64>,
    wrong_arm: Option<Target>,
    source_blake3: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    schema: u32,
    profile: String,
    evaluator: String,
    parent: Case,
    parent_blake3: String,
    config: Config,
    coverage: Coverage,
    batch: Option<Batch>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    record_blake3: String,
    record: Record,
}

fn digest(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn record_digest(record: &Record) -> Result<String> {
    Ok(digest(&serde_json::to_vec(record)?))
}

fn child_of(parent: &Case, witnesses: &[search::Witness]) -> Case {
    let mut child = parent.clone();
    child.inputs = witnesses.iter().map(|witness| witness.input).collect();
    child
}

fn check_returns(case: &Case, expected: &[u64], selected: &[search::Witness]) -> Result<()> {
    ensure!(expected.chunks_exact(case.output_stride()).zip(selected)
        .all(|(words, witness)| words[0] == witness.result), "Witness return differs from the reference batch");
    Ok(())
}

fn prepare(parent: Case, config: Config) -> Result<(Bundle, Vec<String>)> {
    parent.validate()?;
    config.validate()?;
    let coverage = search::run(&parent, config.search_budget, search::candidates(&parent))?;
    let selected = &coverage.witnesses[..coverage.witnesses.len().min(config.row_limit)];
    let mut sources = Vec::new();
    let batch = if selected.is_empty() {
        None
    } else {
        let case = child_of(&parent, selected);
        let expected_words = case.expected();
        check_returns(&case, &expected_words, selected)?;
        let wrong_arm = if config.selects(Lane::WrongArm) {
            Some(backend::choose_wrong_arm(&case, selected, &expected_words)?)
        } else {
            None
        };
        for backend in &config.backends {
            sources.push(backend.source(&case, wrong_arm.as_ref())?);
        }
        Some(Batch {
            stride: case.output_stride(),
            case_blake3: semantic_trace::case_digest(&case)?,
            case,
            expected_words,
            wrong_arm,
            source_blake3: sources.iter().map(|source| digest(source.as_bytes())).collect(),
        })
    };
    let record = Record {
        schema: 1,
        profile: PROFILE.into(),
        evaluator: semantic_trace::evaluator_identity(),
        parent_blake3: semantic_trace::case_digest(&parent)?,
        parent,
        config,
        coverage,
        batch,
    };
    Ok((Bundle { record_blake3: record_digest(&record)?, record }, sources))
}

// Replay checks the retained binding and reruns the child, not the witness search.
fn replay_sources(bundle: &Bundle) -> Result<Vec<String>> {
    let record = &bundle.record;
    ensure!(record.schema == 1 && record.profile == PROFILE, "Unsupported witness execution profile");
    ensure!(record.evaluator == semantic_trace::evaluator_identity(), "Reference evaluator differs from the retained evaluator");
    ensure!(bundle.record_blake3 == record_digest(record)?, "Witness bundle digest differs");
    record.parent.validate()?;
    record.config.validate()?;
    ensure!(record.parent_blake3 == semantic_trace::case_digest(&record.parent)?, "Parent digest differs");
    let coverage = &record.coverage;
    ensure!(coverage.baseline_evaluations == record.parent.inputs.len(), "Incorrect baseline count");
    ensure!(coverage.search_evaluations == coverage.evaluated_candidates.len() && coverage.search_evaluations <= record.config.search_budget,
        "Incorrect search count");
    let selected = &coverage.witnesses[..coverage.witnesses.len().min(record.config.row_limit)];
    ensure!(selected.is_empty() == record.batch.is_none(), "Incorrect batch presence");
    let Some(batch) = &record.batch else { return Ok(Vec::new()) };
    let mut seen: BTreeSet<_> = record.parent.inputs.iter().copied().collect();
    ensure!(selected.iter().all(|witness| seen.insert(witness.input)), "Child inputs must be fresh and distinct");
    ensure!(batch.case == child_of(&record.parent, selected), "Child case differs from selected witness rows or parent semantics");
    batch.case.validate()?;
    ensure!(batch.case_blake3 == semantic_trace::case_digest(&batch.case)?, "Child digest differs");
    ensure!(batch.stride == batch.case.output_stride() && batch.expected_words == batch.case.expected(), "Child reference words differ");
    check_returns(&batch.case, &batch.expected_words, selected)?;
    ensure!(record.config.selects(Lane::WrongArm) == batch.wrong_arm.is_some(), "Wrong-arm control binding differs");
    if let Some(target) = &batch.wrong_arm {
        ensure!(!coverage.baseline_targets.contains(target) && selected.iter().any(|witness| witness.gains.contains(target)),
            "Wrong-arm control target is not a selected gain outside the baseline");
    }
    let sources = record.config.backends.iter().map(|backend| backend.source(&batch.case, batch.wrong_arm.as_ref())).collect::<Result<Vec<_>>>()?;
    ensure!(sources.iter().map(|source| digest(source.as_bytes())).eq(batch.source_blake3.iter().cloned()), "Child source digest differs");
    Ok(sources)
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    fs::write(path, serde_json::to_vec_pretty(value)?).with_context(|| format!("Write {}", path.display()))
}

fn execute(bundle: &Bundle, sources: &[String], out: &Path, replay: bool) -> Result<Vec<backend::Observation>> {
    let record = &bundle.record;
    fs::create_dir(out).with_context(|| format!("Reserve a new evidence directory: {}", out.display()))?;
    let out = fs::canonicalize(out)?;
    write_json(&out.join("bundle.json"), bundle)?;
    let config = &record.config;
    let mut observations = Vec::new();
    for (index, backend) in config.backends.iter().enumerate() {
        let batch = record.batch.as_ref().map(|batch| (&batch.case, batch.expected_words.as_slice(), sources[index].as_str()));
        observations.push(backend::execute(&out, backend, batch, config.timeout_ms, config.capture_bytes)?);
    }
    let selected = record.batch.as_ref().map_or(0, |batch| batch.case.inputs.len());
    #[derive(Serialize)]
    struct Report<'a> {
        profile: &'static str,
        scope: &'static str,
        record_blake3: &'a str,
        replay: bool,
        selected_rows: usize,
        untested: &'a [search::Witness],
        observations: &'a [backend::Observation],
    }
    write_json(&out.join("backend.json"), &Report {
        profile: PROFILE,
        scope: "selected_child_rows_only",
        record_blake3: &bundle.record_blake3,
        replay,
        selected_rows: selected,
        untested: &record.coverage.witnesses[selected..],
        observations: &observations,
    })?;
    Ok(observations)
}

fn run(command: Command) -> Result<ExitCode> {
    let observations = match command {
        Command::Run { case, out, search_budget, row_limit, backends, rustc, cc } => {
            let parent = compiler_lab::dataset::read_case(&case)?;
            let config = Config {
                search_budget, row_limit, timeout_ms: TIMEOUT_MS, capture_bytes: CAPTURE_BYTES,
                backends: backends.into_iter().map(|lane| Backend::new(lane, &rustc, &cc)).collect(),
            };
            let (bundle, sources) = prepare(parent, config)?;
            execute(&bundle, &sources, &out, false)?
        }
        Command::Replay { bundle, out } => {
            let retained: Bundle = serde_json::from_slice(&fs::read(bundle.join("bundle.json"))?)?;
            let sources = replay_sources(&retained)?;
            let parent = out.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
            ensure!(!fs::canonicalize(parent)?.starts_with(fs::canonicalize(bundle)?), "Replay output must be outside the retained bundle");
            execute(&retained, &sources, &out, true)?
        }
    };
    Ok(if observations.iter().any(|lane| lane.outcome == Outcome::Mismatch) {
        ExitCode::from(1)
    } else if observations.iter().any(|lane| lane.outcome != Outcome::Agreement) {
        ExitCode::from(2)
    } else {
        ExitCode::SUCCESS
    })
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::from(2)
        }
    }
}
