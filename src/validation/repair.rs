//! Run an external proof repair tool and recheck each candidate.
//!
//! ExVerus owns counterexample generation and proof mutation. This module
//! supplies the independent acceptance check. A candidate needs a Verus
//! verdict and a Lean verdict.

use super::{CommonOptions, Outcome, Session, process_passed, tools};
use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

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
pub struct AcceptanceOptions {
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
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    runner: String,
    invoking: bool,
    external_exit_code: Option<i32>,
    external_detail: Option<String>,
    summary: Summary,
    candidates: Vec<Row>,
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
}

#[derive(Debug, Deserialize)]
struct ExternalStatus {
    verification_status: String,
    last_phase: Option<String>,
    last_repaired_code_path: Option<PathBuf>,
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
            recheck
                .acceptance
                .validate()
                .map_err(|error| anyhow::anyhow!("{error}"))?;
            let (rows, files) = collect_rows(
                &mut session,
                &recheck.results_dir,
                None,
                &recheck.acceptance,
                recheck.limit,
            )?;
            finish(&session, "exverus-recheck", false, None, None, rows, files)
        }
    }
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
    if let Err(error) = options.acceptance.validate() {
        missing.push(error);
    }
    if !missing.is_empty() {
        return unavailable(session, &missing.join(". "));
    }
    let started = SystemTime::now();
    let mut command = Command::new(uv);
    command
        .current_dir(&options.exverus_root)
        .args(["run", "vinv", "pipeline", "repair"])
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
    let output = session.run("exverus-repair", &mut command)?;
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
    )?;
    finish(
        session,
        "exverus-repair",
        true,
        output.exit_code,
        (!process_passed(&output) || rows.is_empty()).then(|| external_detail(&output)),
        rows,
        files,
    )
}

impl AcceptanceOptions {
    fn validate(&self) -> std::result::Result<(), String> {
        if !self.rust_verify.is_file() {
            return Err(format!(
                "The Verus rust_verify binary does not exist at {}",
                self.rust_verify.display()
            ));
        }
        if !self
            .vermilion_root
            .join(".verus-checkout/source/target-verus/release/rust_verify")
            .is_file()
        {
            return Err("The Vermilion checkout has no pinned Verus binary".to_owned());
        }
        if !self.vermilion_root.join("scripts/run_example.sh").is_file() {
            return Err("The Vermilion checkout has no Lean runner".to_owned());
        }
        if let Err(error) = tools::locate(None, "lake") {
            return Err(format!("The Lean runner needs lake: {error:#}"));
        }
        if let Err(error) = tools::locate(None, "rustup") {
            return Err(format!("The Verus runtime needs rustup: {error:#}"));
        }
        Ok(())
    }
}

fn unavailable(session: &Session, detail: &str) -> Result<bool> {
    session.finish(
        &Report {
            schema: 1,
            outcome: Outcome::Unavailable,
            runner: "exverus-repair".to_owned(),
            invoking: true,
            external_exit_code: None,
            external_detail: Some(detail.to_owned()),
            summary: Summary::default(),
            candidates: Vec::new(),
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

fn collect_rows(
    session: &mut Session,
    results: &Path,
    since: Option<SystemTime>,
    acceptance: &AcceptanceOptions,
    limit: u32,
) -> Result<(Vec<Row>, usize)> {
    let files = status_files(results, since)?;
    let file_count = files.len();
    let sysroot = rust_sysroot(session, &acceptance.rust_toolchain)?;
    let mut rows = Vec::new();
    for path in files {
        let statuses = decode_statuses(&path)?;
        for (task, status) in statuses {
            if rows.len() >= limit as usize {
                break;
            }
            let external = status.verification_status.clone();
            let mut row = Row {
                task: task.clone(),
                external_status: external.clone(),
                verus: "not-run".to_owned(),
                lean: "not-run".to_owned(),
                accepted: false,
                reason: String::new(),
                candidate: None,
                detail: None,
            };
            if external != "verification_pass" {
                row.reason = format!("ExVerus status is {external}");
                rows.push(row);
                continue;
            }
            let Some(candidate) = status.last_repaired_code_path else {
                row.reason = format!(
                    "ExVerus passed in {} without a repaired file",
                    status.last_phase.as_deref().unwrap_or("an unknown phase")
                );
                rows.push(row);
                continue;
            };
            let candidate = if candidate.is_relative() {
                results.join(&candidate)
            } else {
                candidate
            };
            if !candidate.is_file() {
                row.reason = format!("The candidate does not exist at {}", candidate.display());
                rows.push(row);
                continue;
            }
            let copy = session.root.join("candidates").join(format!(
                "{:04}-{}.rs",
                rows.len(),
                sanitize(&task)
            ));
            if let Some(parent) = copy.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&candidate, &copy).with_context(|| format!("Copy {}", candidate.display()))?;
            row.candidate = Some(copy.display().to_string());
            let (verus, verus_detail) = verus_verdict(session, acceptance, &sysroot, &copy, &task)?;
            let (lean, lean_detail) = lean_verdict(session, acceptance, &copy, &task)?;
            let (accepted, reason) = decide(&external, &verus, &lean);
            row.verus = verus;
            row.lean = lean;
            row.accepted = accepted;
            row.reason = reason;
            row.detail = verus_detail.or(lean_detail);
            rows.push(row);
        }
        if rows.len() >= limit as usize {
            break;
        }
    }
    Ok((rows, file_count))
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

fn decide(external: &str, verus: &str, lean: &str) -> (bool, String) {
    if external != "verification_pass" {
        return (false, format!("ExVerus status is {external}"));
    }
    if verus != "pass" {
        return (
            false,
            "The pinned Verus run rejected the candidate".to_owned(),
        );
    }
    match lean {
        "pass" => (
            true,
            "Both independent provers accept the candidate".to_owned(),
        ),
        "unknown" => (
            false,
            "Lean automation left a goal open. The proof is unverified.".to_owned(),
        ),
        "unsupported" => (
            false,
            "The Vermilion adapter refused the candidate".to_owned(),
        ),
        "translation" => (false, "The Vermilion translation stopped".to_owned()),
        _ => (false, format!("The Lean run reports {lean}")),
    }
}

fn verus_verdict(
    session: &mut Session,
    acceptance: &AcceptanceOptions,
    sysroot: &Path,
    source: &Path,
    task: &str,
) -> Result<(String, Option<String>)> {
    let root = acceptance
        .rust_verify
        .parent()
        .context("The Verus binary needs a parent directory")?;
    let mut command = Command::new(&acceptance.rust_verify);
    command
        .arg(source)
        .arg("--crate-type=lib")
        .env("VERUS_ROOT", root)
        .env("DYLD_LIBRARY_PATH", sysroot.join("lib"))
        .env("LD_LIBRARY_PATH", sysroot.join("lib"));
    if let Some(z3) = verus_z3(acceptance) {
        command.env("VERUS_Z3_PATH", z3);
    }
    let output = session.run(&format!("repair-verus-{}", sanitize(task)), &mut command)?;
    if process_passed(&output) {
        return Ok(("pass".to_owned(), None));
    }
    Ok(("fail".to_owned(), diagnostic_line(&output.stderr).into()))
}

fn verus_z3(acceptance: &AcceptanceOptions) -> Option<PathBuf> {
    if acceptance
        .verus_z3
        .as_ref()
        .is_some_and(|path| path.is_file())
    {
        return acceptance.verus_z3.clone();
    }
    let root = acceptance.rust_verify.parent()?;
    [root.join("z3"), root.join("libexec/verus/z3")]
        .into_iter()
        .find(|path| path.is_file())
}

fn lean_verdict(
    session: &mut Session,
    acceptance: &AcceptanceOptions,
    source: &Path,
    task: &str,
) -> Result<(String, Option<String>)> {
    let label = sanitize(task);
    let case = session.root.join("lean-cases").join(&label);
    fs::create_dir_all(&case)?;
    let file = "candidate.rs";
    fs::copy(source, case.join(file)).with_context(|| format!("Copy {}", source.display()))?;
    let mut command = Command::new(acceptance.vermilion_root.join("scripts/run_example.sh"));
    command
        .current_dir(&acceptance.vermilion_root)
        .arg(&case)
        .arg(file)
        .args(["--lib", &acceptance.lake_lib]);
    let output = session.run(&format!("repair-lean-{label}"), &mut command)?;
    let verdict = match output.exit_code {
        Some(0) => "pass",
        Some(1)
            if output.stderr.contains("automation could not prove")
                || output.stderr.contains("no ladder rung closed the goal") =>
        {
            "unknown"
        }
        Some(1) => "fail",
        Some(3) => "unsupported",
        Some(4) => "translation",
        _ => "error",
    };
    let detail = (verdict != "pass").then(|| diagnostic_line(&output.stderr));
    Ok((verdict.to_owned(), detail))
}

fn finish(
    session: &Session,
    runner: &str,
    invoking: bool,
    external_exit_code: Option<i32>,
    external_detail: Option<String>,
    rows: Vec<Row>,
    status_files: usize,
) -> Result<bool> {
    let mut summary = Summary {
        status_files,
        checked: rows.len(),
        ..Summary::default()
    };
    for row in &rows {
        if row.external_status == "verification_pass" {
            summary.external_passed += 1;
        }
        if row.verus == "pass" {
            summary.verus_passed += 1;
        }
        if row.lean == "pass" {
            summary.lean_passed += 1;
        }
        if row.accepted {
            summary.accepted += 1;
        } else {
            summary.rejected += 1;
        }
    }
    summary.status_files = rows
        .iter()
        .map(|row| &row.task)
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    let external_failed = invoking && external_exit_code.is_some_and(|code| code != 0);
    let outcome = if rows.is_empty() || external_failed {
        Outcome::Fail
    } else if summary.accepted == summary.checked {
        Outcome::Pass
    } else {
        Outcome::Fail
    };
    let report = Report {
        schema: 1,
        outcome,
        runner: runner.to_owned(),
        invoking,
        external_exit_code,
        external_detail,
        summary,
        candidates: rows,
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
        .find(|line| line.starts_with("error") || line.starts_with("note:"))
        .or_else(|| lines.first())
        .copied()
        .unwrap_or("no output")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acceptance_needs_both_provers() {
        assert_eq!(
            decide("verification_pass", "pass", "pass"),
            (
                true,
                "Both independent provers accept the candidate".to_owned()
            )
        );
        assert!(!decide("verification_error", "pass", "pass").0);
        assert!(!decide("verification_pass", "fail", "pass").0);
        assert!(!decide("verification_pass", "pass", "unknown").0);
        assert!(!decide("verification_pass", "pass", "unsupported").0);
    }

    #[test]
    fn status_json_keeps_a_null_candidate() {
        let statuses: BTreeMap<String, ExternalStatus> = serde_json::from_str(
            r#"{"task": {"verification_status": "verification_pass", "last_phase": "init_gen", "last_repaired_code_path": null}}"#,
        )
        .unwrap();
        let status = statuses.get("task").unwrap();
        assert_eq!(status.verification_status, "verification_pass");
        assert!(status.last_repaired_code_path.is_none());
    }

    #[test]
    fn external_detail_prefers_the_task_error() {
        let output = crate::process::ProcessOutput {
            status: crate::process::ProcessStatus::Success,
            exit_code: Some(0),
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
