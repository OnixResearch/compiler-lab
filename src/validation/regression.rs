use super::{CommonOptions, Outcome, Session, Toolchain, process_passed, safe_relative};
use crate::{
    case::Case,
    process::{ProcessOutput, ProcessStatus},
};
use anyhow::{Context, Result, ensure};
use clap::{Args, ValueEnum};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum FailureKind {
    Ice,
    Assertion,
}

#[derive(Debug, Clone, Args)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// A lab, reduction, or source-fuzz trial directory.
    #[arg(long, conflicts_with = "source")]
    pub bundle: Option<PathBuf>,
    /// A standalone Rust source with an explicit failure predicate.
    #[arg(long, conflicts_with = "bundle")]
    pub source: Option<PathBuf>,
    #[arg(long, value_enum, requires = "source")]
    pub failure_kind: Option<FailureKind>,
    /// An exact diagnostic marker for the selected failure.
    #[arg(long, requires = "source")]
    pub diagnostic: Option<String>,
    #[arg(long, allow_hyphen_values = true)]
    pub rustc_arg: Vec<String>,
    /// Mark an intentional fault or diagnostic-panic control.
    #[arg(long, requires = "source")]
    pub control: bool,
    #[arg(long)]
    pub backend: Option<String>,
    /// Recheck the installed nightly. Do not install or update it.
    #[arg(long)]
    pub latest_nightly: bool,
    #[arg(long)]
    pub bisect: bool,
    #[arg(long, requires = "bisect")]
    pub bisect_start: Option<String>,
    #[arg(long, requires = "bisect")]
    pub bisect_end: Option<String>,
    #[arg(long, hide = true, conflicts_with_all = ["bundle", "source", "bisect", "latest_nightly"])]
    pub predicate: Option<PathBuf>,
}

/// Store this record as failure.json beside the source and original evidence.
/// Keep source paths relative to that evidence directory.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceFailure {
    pub schema: u32,
    pub source: PathBuf,
    pub source_blake3: String,
    pub rustc_args: Vec<String>,
    pub kind: FailureKind,
    pub diagnostic: String,
    pub expected_exit: Option<i32>,
    pub toolchain: String,
    pub compiler_identity: Value,
    pub commands: Value,
    pub source_origin: Value,
    pub fuzzer_origin: Value,
    pub eligibility: Outcome,
    pub reference_outcome: Option<Outcome>,
    pub build: ProcessOutput,
    pub execution: Option<ProcessOutput>,
}

/// Save an export record without a compiler-defect claim.
pub fn save_source_failure(
    session: &Session,
    directory: &Path,
    failure: &SourceFailure,
) -> Result<()> {
    safe_relative(directory)?;
    safe_relative(&failure.source)?;
    let relative = directory.join("failure.json");
    session.write(
        relative
            .to_str()
            .context("The evidence path is not UTF-8")?,
        failure,
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Predicate {
    schema: u32,
    source: PathBuf,
    working_directory: PathBuf,
    args: Vec<String>,
    kind: FailureKind,
    diagnostic: String,
    expected_exit: Option<i32>,
    source_failure: Option<super::source_fuzz::Failure>,
    origin: Value,
    #[serde(default)]
    exact: Option<ExactContext>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ExactContext {
    compiler: Toolchain,
    source_blake3: String,
    source_argument: PathBuf,
    backend_files: BTreeMap<PathBuf, String>,
    environment: BTreeMap<String, Option<String>>,
    dependencies: Vec<(PathBuf, String)>,
}

#[derive(Debug, Serialize)]
struct Observation {
    outcome: Outcome,
    reproduced: bool,
    baseline: bool,
    compiler: Option<Toolchain>,
    build: Option<ProcessOutput>,
    execution: Option<ProcessOutput>,
    note: String,
}

impl Observation {
    fn error(error: &anyhow::Error) -> Self {
        Self {
            outcome: Outcome::from_error(error),
            reproduced: false,
            baseline: false,
            compiler: None,
            build: None,
            execution: None,
            note: format!("{error:#}"),
        }
    }
}

fn read_json(path: &Path) -> Result<Value> {
    let bytes = fs::read(path).with_context(|| format!("Read {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("Decode {}", path.display()))
}

fn validate_args(args: &[String]) -> Result<()> {
    // The harness owns source and output paths.
    for arg in args {
        ensure!(
            !arg.starts_with('@'),
            "Response files need an explicit source archive"
        );
        ensure!(
            arg != "-o" && !arg.starts_with("--out-dir"),
            "The harness owns compiler output paths"
        );
        ensure!(
            !arg.starts_with("--emit=") || !arg[7..].contains('='),
            "Compiler output filenames need harness paths"
        );
        ensure!(
            !arg.ends_with(".rs") && arg != "--",
            "Compiler arguments contain another source or separator"
        );
    }
    Ok(())
}

fn environment_failure(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "no such file",
        "permission denied",
        "not installed",
        "out of memory",
        "memory allocation",
        "cannot allocate",
        "no space left",
        "failed to load",
        "could not load",
        "linking with",
        "linker command failed",
        "failed to download",
        "could not resolve host",
        "connection refused",
        "resource temporarily unavailable",
        "dyld:",
        "error while loading shared libraries",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn panic_identity(text: &str) -> String {
    let mut lines = Vec::new();
    let mut next_message = false;
    for line in text.lines() {
        if line.starts_with("thread '") && line.contains(" panicked at") {
            let location = line
                .split_once(" panicked at")
                .map(|(_, value)| value)
                .unwrap_or("");
            if let Some((_, path)) = location.split_once("/compiler/") {
                lines.push(format!("compiler/{path}"));
            } else if location.contains("compiler/") {
                lines.push(location.to_owned());
            } else {
                lines.push("compiler panic".to_owned());
            }
            next_message = true;
        } else if next_message && !line.trim().is_empty() {
            lines.push(line.trim().to_owned());
            next_message = false;
        } else if line.contains("internal compiler error")
            || line.starts_with("query stack during panic:")
            || line.starts_with("#") && line.contains('[')
        {
            lines.push(line.trim().to_owned());
        }
    }
    if lines.is_empty() {
        text.trim().to_owned()
    } else {
        lines.join("\n")
    }
}

/// An exit code alone does not identify an ICE.
pub fn preserves_ice(output: &ProcessOutput, diagnostic: &str, exit_code: Option<i32>) -> bool {
    output.status == ProcessStatus::Failure
        && output.exit_code.is_some()
        && exit_code.is_none_or(|code| output.exit_code == Some(code))
        && !environment_failure(&output.stderr)
        && (output.stderr.contains("internal compiler error")
            || output.stderr.contains("panicked at"))
        && !diagnostic.trim().is_empty()
        && panic_identity(&output.stderr).contains(&panic_identity(diagnostic))
}

/// Return the assertion message without its source location or backtrace.
pub fn assertion_diagnostic(text: &str) -> Option<String> {
    let mut lines = text.lines();
    lines.find(|line| line.starts_with("thread '") && line.contains(" panicked at"))?;
    let mut message = Vec::new();
    for line in lines {
        let line = line.trim();
        if line.starts_with("note: run with")
            || line == "stack backtrace:"
            || line.starts_with("fatal runtime error:")
        {
            break;
        }
        message.push(line);
    }
    let message = message.join("\n").trim().to_owned();
    let first = message.lines().next()?;
    (first.starts_with("assertion ") || first.starts_with("compiler-lab:")).then_some(message)
}

/// A different panic does not preserve the selected assertion.
pub fn preserves_assertion(
    build: &ProcessOutput,
    execution: &ProcessOutput,
    diagnostic: &str,
    exit_code: Option<i32>,
) -> bool {
    if !process_passed(build)
        || execution.status != ProcessStatus::Failure
        || execution.exit_code != exit_code
        || diagnostic.trim().is_empty()
        || environment_failure(&execution.stderr)
    {
        return false;
    }
    let expected =
        assertion_diagnostic(diagnostic).unwrap_or_else(|| normalized_diagnostic(diagnostic));
    assertion_diagnostic(&execution.stderr).is_some_and(|actual| actual == expected)
}

/// Normalize a stored diagnostic the same way as an observed one.
pub fn normalized_diagnostic(diagnostic: &str) -> String {
    diagnostic
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

fn evaluate(
    session: &mut Session,
    predicate: &Predicate,
    toolchain: &str,
    label: &str,
) -> Result<Observation> {
    let compiler = Toolchain::resolve(session, toolchain)?;
    let work = session.root.join(label);
    fs::create_dir(&work)?;
    let source = fs::canonicalize(&predicate.source).with_context(|| {
        format!(
            "The regression source is absent at {}",
            predicate.source.display()
        )
    })?;
    let executable = work.join("regression");
    let mut command = compiler.rustc_command();
    if let Some(exact) = &predicate.exact {
        if label == "standalone" {
            ensure!(
                compiler.rustc_blake3 == exact.compiler.rustc_blake3
                    && compiler.version == exact.compiler.version
                    && compiler.sysroot == exact.compiler.sysroot,
                "The original compiler identity differs from the source trial"
            );
        }
        ensure!(
            super::hash_file(&source)? == exact.source_blake3,
            "The replay source identity differs"
        );
        for (path, identity) in &exact.backend_files {
            ensure!(
                super::hash_file(path)? == *identity,
                "A replay backend file differs from its identity"
            );
        }
        let context = work.join("context");
        fs::create_dir(&context)?;
        safe_relative(&exact.source_argument)?;
        let destination = context.join(&exact.source_argument);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        copy_tree(session, &source, &destination)?;
        for (path, identity) in &exact.dependencies {
            safe_relative(path)?;
            let input = predicate.working_directory.join(path);
            ensure!(
                super::hash_file(&input)? == *identity,
                "A replay dependency differs from its identity"
            );
            let destination = context.join(path);
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent)?;
            }
            copy_tree(session, &input, &destination)?;
        }
        fs::create_dir_all(context.join("output"))?;
        fs::create_dir_all(context.join("ice"))?;
        command.env_clear();
        for (name, value) in &exact.environment {
            if let Some(value) = value {
                command.env(name, value);
            }
        }
        command.current_dir(context).args(&predicate.args);
    } else {
        let source_argument = source
            .strip_prefix(&predicate.working_directory)
            .unwrap_or(&source);
        command
            .current_dir(&predicate.working_directory)
            .arg(source_argument)
            .args(&predicate.args)
            .arg("-o")
            .arg(&executable);
    }
    let build = session.run(&format!("{label}-compile"), &mut command)?;
    let mut execution = None;
    let (reproduced, baseline) = match predicate.kind {
        FailureKind::Ice => {
            let reproduced = if let Some(expected) = &predicate.source_failure {
                super::source_fuzz::exact_failure_matches(expected, &build)
            } else {
                preserves_ice(&build, &predicate.diagnostic, predicate.expected_exit)
            };
            (reproduced, process_passed(&build))
        }
        FailureKind::Assertion if process_passed(&build) => {
            let mut command = Command::new(&executable);
            command.current_dir(&predicate.working_directory);
            let output = session.run(&format!("{label}-execute"), &mut command)?;
            let pair = (
                preserves_assertion(
                    &build,
                    &output,
                    &predicate.diagnostic,
                    predicate.expected_exit,
                ),
                process_passed(&output),
            );
            execution = Some(output);
            pair
        }
        FailureKind::Assertion => (false, false),
    };
    let process = execution.as_ref().unwrap_or(&build);
    let outcome = if reproduced {
        Outcome::Pass
    } else if matches!(
        process.status,
        ProcessStatus::Timeout | ProcessStatus::StorageLimit
    ) {
        Outcome::from_process(process)
    } else {
        Outcome::Fail
    };
    let note =
        if reproduced && predicate.kind == FailureKind::Assertion && process.exit_code.is_none() {
            "The assertion reproduces. This predicate does not bind the exact signal"
        } else if reproduced {
            "The selected failure reproduces"
        } else if baseline {
            "The selected failure is absent"
        } else {
            "The result does not identify the selected failure"
        }
        .to_owned();
    Ok(Observation {
        outcome,
        reproduced,
        baseline,
        compiler: Some(compiler),
        build: Some(build),
        execution,
        note,
    })
}

fn copy_tree(session: &Session, source: &Path, destination: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(source)
        .with_context(|| format!("The copied source is absent at {}", source.display()))?;
    ensure!(
        !metadata.file_type().is_symlink(),
        "Source evidence contains a symbolic link"
    );
    if metadata.is_dir() {
        fs::create_dir(destination)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_tree(session, &entry.path(), &destination.join(entry.file_name()))?;
        }
    } else {
        ensure!(
            metadata.is_file(),
            "Source evidence is not a regular file: {}",
            source.display()
        );
        let mut input = fs::File::open(source)?;
        let mut output = fs::File::create(destination)?;
        let mut buffer = [0u8; 65536];
        loop {
            session.check_storage()?;
            let length = input.read(&mut buffer)?;
            if length == 0 {
                break;
            }
            output.write_all(&buffer[..length])?;
        }
    }
    session.check_storage()
}

fn observation_process(observation: &Value) -> Option<ProcessOutput> {
    let value = if !observation["process"].is_null() {
        &observation["process"]
    } else if observation["phase"] == "build" {
        &observation["rust_run"]["build"]
    } else {
        &observation["rust_run"]["execution"]
    };
    serde_json::from_value(value.clone()).ok()
}

fn verified(observation: &Value) -> bool {
    let backend = observation["backend"].as_str().unwrap_or("");
    if backend.starts_with("clif-") || backend.starts_with("wasm-") {
        observation["phase"] == "compile_and_execute" && !observation["process"].is_null()
    } else {
        observation["rust_run"]["backend_verified"] == true
    }
}

fn required_references(config: &Value) -> Vec<&'static str> {
    match config["lane"].as_str() {
        Some("clif") => vec!["clif-interpreter"],
        Some("rust") => vec!["rustc-O0"],
        Some("both") => vec!["clif-interpreter", "rustc-O0"],
        Some("wasm") => vec!["wasm-cranelift"],
        Some("all") => vec!["clif-interpreter", "rustc-O0", "wasm-cranelift"],
        _ => Vec::new(),
    }
}

fn valid_lab_report(case: &Case, config: &Value, report: &Value) -> bool {
    let Some(observations) = report["observations"].as_array() else {
        return false;
    };
    let references = required_references(config);
    if references.is_empty()
        || report["schema"] != 1
        || report["seed"] != case.seed
        || report["expected"] != json!(case.expected())
    {
        return false;
    }
    references.iter().all(|backend| {
        let candidates: Vec<_> = observations
            .iter()
            .filter(|item| item["backend"] == *backend)
            .collect();
        candidates.len() == 1
            && candidates[0]["outcome"] == "pass"
            && candidates[0]["values"] == report["expected"]
            && verified(candidates[0])
            && observation_process(candidates[0]).is_some_and(|process| process_passed(&process))
    }) && !observations.iter().any(|item| {
        matches!(
            item["outcome"].as_str(),
            Some("unavailable" | "unverified" | "harness_error" | "storage_limit")
        ) || environment_failure(item["note"].as_str().unwrap_or(""))
            || observation_process(item).is_some_and(|process| environment_failure(&process.stderr))
    })
}

/// Name the saved observations, so an unsupported regression refusal is never bare.
fn lab_missing_detail(saved: &serde_json::Value) -> String {
    let mut labels: Vec<String> = Vec::new();
    for observation in saved["observations"].as_array().into_iter().flatten() {
        let outcome = observation["outcome"].as_str().unwrap_or("unknown");
        let backend = observation["backend"]
            .as_str()
            .unwrap_or("an unnamed backend");
        let label = format!("{outcome} on {backend}");
        if !labels.contains(&label) {
            labels.push(label);
        }
    }
    let cause = "The bundle has no supported compiler failure";
    match labels.len() {
        0 => format!("{cause}, and its report holds no observations"),
        1 => format!("{cause}, and its observation is {}", labels[0]),
        _ => format!("{cause}, and its observations are {}", join_and(&labels)),
    }
}

/// Join names with a final "and".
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

fn lab_failure(
    case: &Case,
    config: &Value,
    report: &Value,
    backend: Option<&str>,
) -> Option<Value> {
    if !valid_lab_report(case, config, report) {
        return None;
    }
    let references = required_references(config);
    report["observations"].as_array()?.iter().find_map(|item| {
        let name = item["backend"].as_str()?;
        if backend.is_some_and(|selected| selected != name) || references.contains(&name) || !verified(item) { return None; }
        let process = observation_process(item)?;
        let supported = match item["outcome"].as_str()? {
            "mismatch" => process_passed(&process) && item["values"].as_array().is_some_and(|values| {
                values.len() == case.inputs.len() && item["values"] != report["expected"]
            }),
            "compiler_failure" => preserves_ice(&process, &process.stderr, process.exit_code), _ => false,
        };
        supported.then(|| json!({"backend": name, "phase": item["phase"], "outcome": item["outcome"],
            "values": item["values"], "exit_code": process.exit_code,
            "diagnostic": if item["outcome"] == "compiler_failure" { Some(panic_identity(&process.stderr)) } else { None }}))
    })
}

fn assertion_source(case: &Case, observed: &[u64]) -> Result<(String, String)> {
    let expected = case.expected();
    ensure!(
        observed.len() == expected.len(),
        "The mismatch output has an invalid length"
    );
    let index = observed
        .iter()
        .zip(&expected)
        .position(|(actual, model)| actual != model)
        .context("The saved values do not contain a mismatch")?;
    let identity = blake3::hash(&serde_json::to_vec(case)?)
        .to_hex()
        .to_string();
    let marker = format!(
        "compiler-lab:{identity}:input={index}:got={}:expected={}",
        observed[index], expected[index]
    );
    let source = case.to_rust();
    let (function, _) = source
        .split_once("\nfn main() {")
        .context("The generated source has no main function")?;
    let mut source = format!("{function}\nfn main() {{\n");
    for (row, (&[a, b], expected)) in case.inputs.iter().zip(&expected).enumerate() {
        source.push_str(&format!("    let actual = generated(std::hint::black_box({a}u64), std::hint::black_box({b}u64));\n"));
        source.push_str(&format!("    assert!(actual == {expected}u64, \"compiler-lab:{identity}:input={row}:got={{}}:expected={expected}\", actual);\n"));
    }
    source.push_str("}\n");
    Ok((source, marker))
}

fn lab_args(backend: &str) -> Option<Vec<String>> {
    match backend {
        "rustc-O2" => Some(vec![
            "--edition=2024".into(),
            "-Copt-level=2".into(),
            "-Cdebuginfo=0".into(),
            "-Ccodegen-units=1".into(),
            "-Coverflow-checks=false".into(),
        ]),
        _ => None,
    }
}

fn predicate_from_lab(
    session: &Session,
    bundle: &Path,
    case: &Case,
    failure: &Value,
) -> Result<Predicate> {
    let (source, kind, diagnostic) = if failure["outcome"] == "mismatch" {
        let observed: Vec<u64> = serde_json::from_value(failure["values"].clone())?;
        let (source, diagnostic) = assertion_source(case, &observed)?;
        (source, FailureKind::Assertion, diagnostic)
    } else {
        (
            fs::read_to_string(bundle.join("case.rs"))?,
            FailureKind::Ice,
            failure["diagnostic"]
                .as_str()
                .context("The ICE diagnostic is absent")?
                .to_owned(),
        )
    };
    fs::write(session.root.join("regression.rs"), source)?;
    Ok(Predicate {
        schema: 1,
        source: session.root.join("regression.rs"),
        working_directory: session.root.clone(),
        args: lab_args(failure["backend"].as_str().unwrap_or("")).unwrap_or_default(),
        kind,
        diagnostic,
        expected_exit: if kind == FailureKind::Assertion {
            Some(101)
        } else {
            failure["exit_code"]
                .as_i64()
                .and_then(|value| i32::try_from(value).ok())
        },
        source_failure: None,
        exact: None,
        origin: json!({"bundle": bundle, "selected_failure": failure}),
    })
}

fn source_predicate(session: &Session, options: &Options) -> Result<Predicate> {
    let source = options
        .source
        .as_ref()
        .context("Specify --bundle or --source")?;
    let metadata = fs::symlink_metadata(source).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            anyhow::anyhow!(
                "The standalone regression source is absent at {}",
                source.display()
            )
        } else {
            anyhow::Error::new(error).context(format!(
                "The standalone regression source is unreadable at {}",
                source.display()
            ))
        }
    })?;
    ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink(),
        "The source is not a regular file: {}",
        source.display()
    );
    let destination = session.root.join("regression.rs");
    let original = session.root.join("original");
    fs::create_dir(&original)?;
    copy_tree(session, source, &original.join("source.rs"))?;
    copy_tree(session, source, &destination)?;
    let diagnostic = options
        .diagnostic
        .clone()
        .context("A source export needs --diagnostic")?;
    ensure!(!diagnostic.trim().is_empty(), "The diagnostic is empty");
    validate_args(&options.rustc_arg)?;
    let kind = options
        .failure_kind
        .context("A source export needs --failure-kind")?;
    let expected_exit = if kind == FailureKind::Assertion
        && !options
            .rustc_arg
            .iter()
            .any(|arg| arg.contains("panic=abort"))
    {
        Some(101)
    } else {
        None
    };
    Ok(Predicate {
        schema: 1,
        source: destination,
        working_directory: session.root.clone(),
        args: options.rustc_arg.clone(),
        kind,
        diagnostic,
        expected_exit,
        source_failure: None,
        exact: None,
        origin: json!({"source": fs::canonicalize(source)?, "source_blake3": super::hash_file(source)?,
            "request": "explicit-source", "control": options.control}),
    })
}

fn trial_predicate(session: &Session, bundle: &Path) -> Result<Predicate> {
    let trial = read_json(&bundle.join("trial.json"))?;
    let schema = trial["schema"]
        .as_u64()
        .and_then(|schema| u32::try_from(schema).ok())
        .context("The source trial schema is absent or invalid")?;
    ensure!(
        super::source_fuzz::trial_compatibility(schema)?.is_none(),
        "Schema-1 source trials do not support exact termination replay"
    );
    ensure!(
        !trial["failure"].is_null(),
        "The source trial has no selected failure"
    );
    let source = PathBuf::from(
        trial["source"]
            .as_str()
            .context("The trial source is absent")?,
    );
    safe_relative(&source)?;
    copy_tree(
        session,
        &session.root.join("original"),
        &session.root.join("source-context"),
    )?;
    let original = session.root.join("source-context").join(&source);
    ensure!(
        super::hash_file(&original)? == trial["source_blake3"].as_str().unwrap_or(""),
        "The trial source identity differs"
    );
    let output: ProcessOutput = serde_json::from_value(trial["process"].clone())?;
    let saved_failure: super::source_fuzz::Failure =
        serde_json::from_value(trial["failure"].clone())?;
    super::source_fuzz::validate_saved_failure(
        schema,
        &output,
        serde_json::from_value(trial["outcome"].clone())?,
        trial["compilation"]
            .as_str()
            .context("The source trial compilation result is absent")?,
        Some(&saved_failure),
    )?;
    ensure!(
        saved_failure.kind == "ice",
        "Source-trial regression export needs a named ICE failure"
    );
    let args: Vec<String> = serde_json::from_value(trial["flags"].clone())?;
    ensure!(
        args.last().map(String::as_str)
            == Some(source.to_str().context("The source path is not UTF-8")?),
        "The source trial arguments do not identify its source"
    );
    let mut checked = Vec::new();
    let mut index = 0;
    while index + 1 < args.len() {
        if args[index] == "--out-dir" {
            ensure!(
                args.get(index + 1).map(String::as_str) == Some("output"),
                "The trial output directory is not owned"
            );
            index += 2;
        } else {
            checked.push(args[index].clone());
            index += 1;
        }
    }
    validate_args(&checked)?;
    let dependencies = trial["input"]["dependencies"]
        .as_array()
        .context("The trial dependency identities are absent")?
        .iter()
        .map(|dependency| {
            let path = PathBuf::from(
                dependency["path"]
                    .as_str()
                    .context("The dependency path is absent")?,
            );
            safe_relative(&path)?;
            Ok((
                path,
                dependency["blake3"]
                    .as_str()
                    .context("The dependency identity is absent")?
                    .to_owned(),
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let exact = ExactContext {
        compiler: serde_json::from_value(trial["compiler"].clone())?,
        source_blake3: trial["source_blake3"]
            .as_str()
            .context("The source identity is absent")?
            .to_owned(),
        source_argument: source,
        backend_files: serde_json::from_value(trial["backend_files"].clone())?,
        environment: serde_json::from_value(trial["environment"].clone())?,
        dependencies,
    };
    copy_tree(session, &original, &session.root.join("regression.rs"))?;
    Ok(Predicate {
        schema: 1,
        source: original,
        working_directory: session.root.join("source-context"),
        args,
        kind: FailureKind::Ice,
        diagnostic: panic_identity(&output.stderr),
        expected_exit: output.exit_code,
        source_failure: Some(saved_failure),
        exact: Some(exact),
        origin: trial,
    })
}

fn manifest_predicate(session: &Session, bundle: &Path) -> Result<(Predicate, String)> {
    let manifest_path = bundle.join("failure.json");
    let manifest: SourceFailure = serde_json::from_slice(
        &fs::read(&manifest_path)
            .with_context(|| format!("Read the failure record at {}", manifest_path.display()))?,
    )
    .with_context(|| format!("Decode the failure record at {}", manifest_path.display()))?;
    ensure!(manifest.schema == 1, "Unsupported source failure schema");
    ensure!(
        manifest.eligibility == Outcome::Pass,
        "The validation preconditions do not pass"
    );
    ensure!(
        manifest
            .reference_outcome
            .is_none_or(|outcome| outcome == Outcome::Pass),
        "The reference validation does not pass"
    );
    ensure!(
        manifest.kind != FailureKind::Assertion
            || manifest.reference_outcome == Some(Outcome::Pass),
        "An assertion export needs a valid reference"
    );
    safe_relative(&manifest.source)?;
    validate_args(&manifest.rustc_args)?;
    let preserved = match manifest.kind {
        FailureKind::Ice => preserves_ice(
            &manifest.build,
            &manifest.diagnostic,
            manifest.expected_exit,
        ),
        FailureKind::Assertion => manifest.execution.as_ref().is_some_and(|execution| {
            preserves_assertion(
                &manifest.build,
                execution,
                &manifest.diagnostic,
                manifest.expected_exit,
            )
        }),
    };
    ensure!(
        preserved,
        "The saved process does not identify the selected failure"
    );
    copy_tree(
        session,
        &session.root.join("original"),
        &session.root.join("source-context"),
    )?;
    let source = session.root.join("source-context").join(&manifest.source);
    ensure!(
        super::hash_file(&source)? == manifest.source_blake3,
        "The source failure identity differs"
    );
    copy_tree(session, &source, &session.root.join("regression.rs"))?;
    let predicate = Predicate {
        schema: 1,
        source,
        working_directory: session.root.join("source-context"),
        args: manifest.rustc_args.clone(),
        kind: manifest.kind,
        diagnostic: manifest.diagnostic.clone(),
        expected_exit: manifest.expected_exit,
        source_failure: None,
        exact: None,
        origin: json!(&manifest),
    };
    Ok((predicate, manifest.toolchain))
}

fn nightly_recheck(session: &mut Session, predicate: &Predicate) -> Value {
    let result = (|| -> Result<Value> {
        let rustup = super::find_tool("rustup")?;
        let mut command = Command::new(rustup);
        command.arg("check");
        let freshness = session.run("latest-nightly-freshness", &mut command)?;
        let observation = evaluate(session, predicate, "nightly", "latest-nightly")
            .unwrap_or_else(|error| Observation::error(&error));
        let current = process_passed(&freshness)
            && observation.compiler.as_ref().is_some_and(|compiler| {
                let channel = format!("nightly-{}", compiler.host);
                freshness.stdout.lines().any(|line| {
                    line.trim_start()
                        .strip_prefix(&channel)
                        .is_some_and(|tail| {
                            tail.trim_start()
                                .to_ascii_lowercase()
                                .starts_with("- up to date")
                        })
                })
            });
        let passed = current && (observation.reproduced || observation.baseline);
        Ok(
            json!({"outcome": if passed { Outcome::Pass } else if current { observation.outcome } else { Outcome::Unverified },
            "passed": passed, "freshness": freshness, "current": current, "observation": observation}),
        )
    })();
    result.unwrap_or_else(|error| {
        json!({"outcome": Outcome::from_error(&error),
        "passed": false, "error": format!("{error:#}")})
    })
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn write_bisect_script(session: &Session, options: &Options) -> Result<PathBuf> {
    let executable = std::env::current_exe()?;
    let root = session.root.join("bisect-trials");
    fs::create_dir(&root)?;
    let script = session.root.join("predicate.sh");
    let content = format!(
        "#!/bin/sh\n# Only the selected defect returns a regression status.\nset -u\nroot={}\ntrial=$(mktemp -d \"$root/trial.XXXXXXXX\") || {{ : > \"$root/invalid\"; exit 0; }}\nif [ -z \"${{RUSTUP_TOOLCHAIN:-}}\" ]; then\n  : > \"$root/invalid\"\n  exit 0\nfi\nif {} validate regression --predicate {} --out \"$trial/run\" --toolchain \"$RUSTUP_TOOLCHAIN\" --timeout-ms {} --max-storage-mib {} --min-free-mib {}; then\n  exit 1\nfi\nif [ ! -f \"$trial/run/predicate-baseline\" ]; then\n  : > \"$root/invalid\"\nfi\nexit 0\n",
        shell_quote(&root.to_string_lossy()),
        shell_quote(&executable.to_string_lossy()),
        shell_quote(&session.root.join("predicate.json").to_string_lossy()),
        session.timeout.as_millis(),
        options.common.max_storage_mib,
        options.common.min_free_mib
    );
    fs::write(&script, content)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755))?;
    }
    Ok(script)
}

fn bisect_arguments(
    script: &Path,
    start: Option<&str>,
    end: Option<&str>,
) -> Vec<std::ffi::OsString> {
    let mut args = vec![
        std::ffi::OsString::from("bisect-rustc"),
        std::ffi::OsString::from("--script"),
        script.as_os_str().to_owned(),
    ];
    for (flag, value) in [("--start", start), ("--end", end)] {
        if let Some(value) = value {
            args.push(std::ffi::OsString::from(flag));
            args.push(std::ffi::OsString::from(value));
        }
    }
    args
}

fn is_control(predicate: &Predicate) -> bool {
    predicate
        .args
        .iter()
        .any(|arg| arg.contains("treat-err-as-bug"))
        || predicate.origin["control"] == true
        || predicate.origin["source_origin"]["control"] == true
        || predicate.origin["fuzzer_origin"]["control"] == true
}

fn write_reproduction_script(session: &Session, options: &Options, toolchain: &str) -> Result<()> {
    let executable = std::env::current_exe()?;
    let script = session.root.join("reproduce.sh");
    let content = format!(
        "#!/bin/sh\nset -eu\nif [ \"$#\" -lt 1 ]; then\n  echo 'Usage: reproduce.sh NEW_OUTPUT_DIRECTORY [TOOLCHAIN]' >&2\n  exit 2\nfi\nexec {} validate regression --predicate {} --out \"$1\" --toolchain \"${{2:-{}}}\" --timeout-ms {} --max-storage-mib {} --min-free-mib {}\n",
        shell_quote(&executable.to_string_lossy()),
        shell_quote(&session.root.join("predicate.json").to_string_lossy()),
        toolchain
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('$', "\\$")
            .replace('`', "\\`"),
        options.common.timeout_ms,
        options.common.max_storage_mib,
        options.common.min_free_mib
    );
    fs::write(&script, content)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

fn bug_report(session: &Session, predicate: Option<&Predicate>, reproduced: bool) -> Result<()> {
    let mut text = String::from(if reproduced {
        "Compiler regression candidate\n\n"
    } else {
        "Unverified export. No compiler defect reproduces.\n\n"
    });
    let control = predicate.is_some_and(is_control);
    if control {
        text = String::from(
            "Deliberate compiler diagnostic control\n\nThis export is not a discovered compiler bug.\n",
        );
    }
    text.push_str(if reproduced { "The selected original failure reproduces.\n" } else { "The selected original failure does not reproduce. Do not report this export as a reproduced defect.\n" });
    text.push_str("Original evidence: original/\nCommands and process evidence: command archives and report.json\nSource provenance and fuzzer origin: predicate.json\nDiagnostic groups are advisory. They do not establish a shared defect.\n\n");
    if let Some(predicate) = predicate {
        text.push_str(match predicate.kind {
            FailureKind::Assertion => "Compiletest: place regression.rs in tests/ui.\nAdd //@ run-pass and the required //@ compile-flags directive.\nThe test must pass after the compiler fix.\nDo not use check-run-results for an assertion-only program.\nFor stdout tests, use //@ run-pass, //@ check-run-results, and a matching .run.stdout file.\n",
            FailureKind::Ice => "Compiletest: place the source in tests/crashes before the fix.\nUse the real issue number in the filename and the //@ known-bug directive.\nPreserve exact compile flags and original ICE evidence.\nUse tests/ui after the fix when rejection is correct.\nUse a run-pass test only when the source must compile and execute.\nDo not encode an ICE as an expected syntax error.\n",
        });
        if predicate.kind == FailureKind::Assertion && predicate.expected_exit.is_none() {
            text.push_str("The assertion diagnostic identifies the abort failure.\nThis predicate does not bind the exact signal.\n");
        }
        if control {
            text.push_str("Do not submit this deliberate control as a crash regression.\n");
        }
        text.push_str("Compiler arguments: ");
        text.push_str(&serde_json::to_string(&predicate.args)?);
        text.push_str("\nReproduce with ./reproduce.sh NEW_OUTPUT_DIRECTORY.\n");
    }
    text.push_str("\nNightly checks use a separate directory and preserve the original report.\nBisection uses predicate.sh and rejects unrelated failures as regression evidence.\nBisection needs installed cargo-bisect-rustc and network access to Rust toolchains.\nBisection protocol: https://rust-lang.github.io/cargo-bisect-rustc/usage.html#scripting\nCompiletest protocol: https://rustc-dev-guide.rust-lang.org/tests/compiletest.html\n");
    fs::write(session.root.join("bug-report.txt"), text)?;
    Ok(())
}

fn export_passed(
    original_reproduced: bool,
    standalone: Option<&Observation>,
    latest_requested: bool,
    nightly: &Value,
    bisect_requested: bool,
    bisection: &Value,
) -> bool {
    original_reproduced
        && standalone.is_some_and(|item| item.reproduced && item.outcome == Outcome::Pass)
        && (!latest_requested || nightly["passed"] == true)
        && (!bisect_requested || bisection["passed"] == true)
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    if let Some(path) = &options.predicate {
        let bytes = fs::read(path)
            .with_context(|| format!("Cannot read the regression predicate {}", path.display()))?;
        let predicate: Predicate = serde_json::from_slice(&bytes)
            .with_context(|| format!("Decode the regression predicate at {}", path.display()))?;
        ensure!(
            predicate.schema == 1 && !predicate.diagnostic.trim().is_empty(),
            "Invalid predicate schema or diagnostic"
        );
        if predicate.exact.is_none() {
            validate_args(&predicate.args)?;
        }
        let observation = evaluate(
            &mut session,
            &predicate,
            &options.common.toolchain,
            "predicate",
        )
        .unwrap_or_else(|error| Observation::error(&error));
        if observation.baseline {
            fs::write(session.root.join("predicate-baseline"), b"baseline\n")?;
        }
        let passed = observation.reproduced;
        return session.finish(
            &json!({"schema": 1, "outcome": observation.outcome, "predicate": predicate,
                "detail": super::sentence(observation.note.clone()),
                "observation": observation, "passed": passed}),
            passed,
        );
    }
    let mut original_reproduced = false;
    let mut selected = Value::Null;
    let mut original = Value::Null;
    let mut toolchain = options.common.toolchain.clone();
    let mut supported_standalone = true;
    let predicate = if let Some(bundle) = &options.bundle {
        let bundle = fs::canonicalize(bundle).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                anyhow::anyhow!("The regression bundle is absent at {}", bundle.display())
            } else {
                anyhow::Error::new(error).context(format!(
                    "The regression bundle is unreadable at {}",
                    bundle.display()
                ))
            }
        })?;
        ensure!(
            !session.root.starts_with(&bundle),
            "The output must not reside inside the input bundle"
        );
        copy_tree(&session, &bundle, &session.root.join("original"))?;
        if bundle.join("failure.json").is_file() {
            let manifest = read_json(&bundle.join("failure.json"))?;
            let reference = manifest["reference_outcome"].as_str();
            if manifest["eligibility"] != "pass"
                || reference.is_some_and(|outcome| outcome != "pass")
            {
                original = json!({"outcome": if manifest["eligibility"] != "pass" { manifest["eligibility"].clone() }
                    else { manifest["reference_outcome"].clone() }, "reproduced": false,
                    "note": "The validation eligibility or reference does not pass"});
                None
            } else {
                match manifest_predicate(&session, &bundle) {
                    Ok((predicate, saved_toolchain)) => {
                        toolchain = saved_toolchain;
                        Some(predicate)
                    }
                    Err(error) => {
                        original = json!({"outcome": Outcome::from_error(&error), "reproduced": false,
                            "error": format!("{error:#}")});
                        None
                    }
                }
            }
        } else if bundle.join("trial.json").is_file() {
            let trial = read_json(&bundle.join("trial.json"))?;
            if trial["schema"] == 1 {
                supported_standalone = false;
                original = json!({"outcome": Outcome::Unsupported, "reproduced": false,
                    "note": "Schema-1 source trials do not support exact termination replay"});
                None
            } else {
                match trial_predicate(&session, &bundle) {
                    Ok(predicate) => {
                        if let Some(saved_toolchain) = predicate.origin["compiler"]["name"].as_str()
                        {
                            toolchain = saved_toolchain.to_owned();
                        }
                        Some(predicate)
                    }
                    Err(error) => {
                        original = json!({"outcome": Outcome::from_error(&error), "reproduced": false,
                            "error": format!("{error:#}")});
                        None
                    }
                }
            }
        } else {
            let case_path = bundle.join("case.json");
            ensure!(
                case_path.is_file(),
                "The regression bundle holds no failure.json, trial.json, or case.json at {}",
                bundle.display()
            );
            let case: Case = serde_json::from_slice(&fs::read(&case_path)?)
                .with_context(|| format!("Decode the case program at {}", case_path.display()))?;
            case.validate()?;
            let config = read_json(&bundle.join("config.json"))?;
            let saved = read_json(&bundle.join("report.json"))?;
            if let Some(failure) = lab_failure(&case, &config, &saved, options.backend.as_deref()) {
                selected = failure.clone();
                toolchain = config["toolchain"]
                    .as_str()
                    .context("The saved toolchain is absent")?
                    .to_owned();
                let replay = session.root.join("original-replay");
                let mut command = Command::new(std::env::current_exe()?);
                command.arg("replay").arg(&bundle).arg("--out").arg(&replay);
                match session.run("original-replay", &mut command) {
                    Ok(process) => {
                        if matches!(
                            process.status,
                            ProcessStatus::Success | ProcessStatus::Failure
                        ) && let Ok(report) = read_json(&replay.join("report.json"))
                        {
                            original_reproduced =
                                lab_failure(&case, &config, &report, failure["backend"].as_str())
                                    .as_ref()
                                    == Some(&failure);
                        }
                        original = json!({"process": process, "reproduced": original_reproduced});
                    }
                    Err(error) => {
                        original = json!({"outcome": Outcome::from_error(&error), "error": format!("{error:#}")})
                    }
                }
                supported_standalone =
                    lab_args(failure["backend"].as_str().unwrap_or("")).is_some();
                Some(predicate_from_lab(&session, &bundle, &case, &failure)?)
            } else {
                original = json!({
                    "outcome": Outcome::Unverified,
                    "note": lab_missing_detail(&saved)
                });
                None
            }
        }
    } else {
        Some(source_predicate(&session, &options)?)
    };
    let mut standalone = None;
    if let Some(predicate) = &predicate {
        session.write("predicate.json", predicate)?;
        if supported_standalone {
            let observation = evaluate(&mut session, predicate, &toolchain, "standalone")
                .unwrap_or_else(|error| Observation::error(&error));
            if selected.is_null() {
                original_reproduced = observation.reproduced;
                original = json!(&observation);
            }
            standalone = Some(observation);
        }
    }
    let nightly = if options.latest_nightly {
        if let Some(predicate) = predicate
            .as_ref()
            .filter(|_| supported_standalone && original_reproduced)
        {
            nightly_recheck(&mut session, predicate)
        } else {
            json!({"outcome": Outcome::Unsupported, "reproduced": false,
            "note": "The original defect has no verified standalone rustc predicate"})
        }
    } else {
        Value::Null
    };
    let bisect_script = if predicate.is_some() && supported_standalone {
        Some(write_bisect_script(&session, &options)?)
    } else {
        None
    };
    let bisection = if options.bisect {
        if !original_reproduced
            || !supported_standalone
            || standalone.as_ref().is_none_or(|item| !item.reproduced)
        {
            json!({"outcome": Outcome::Unsupported, "note": "Bisection needs a reproduced standalone predicate"})
        } else {
            match super::find_tool("cargo-bisect-rustc") {
                Err(error) => {
                    json!({"outcome": Outcome::Unavailable, "error": format!("{error:#}")})
                }
                Ok(tool) => {
                    let script = bisect_script.as_deref().context("The bisect script is absent")?;
                    let mut command = Command::new(tool);
                    command
                        .current_dir(&session.root)
                        .args(bisect_arguments(script, options.bisect_start.as_deref(), options.bisect_end.as_deref()));
                    let rustup_home = session.root.join("bisect-rustup");
                    fs::create_dir(&rustup_home)?;
                    command.env("RUSTUP_HOME", &rustup_home);
                    match session.run("cargo-bisect-rustc", &mut command) {
                        Ok(process) => {
                            let valid = process_passed(&process)
                                && !session.root.join("bisect-trials/invalid").exists();
                            let outcome = if valid {
                                Outcome::Pass
                            } else if process_passed(&process) {
                                Outcome::Unverified
                            } else {
                                Outcome::from_process(&process)
                            };
                            json!({"outcome": outcome, "passed": valid, "process": process})
                        }
                        Err(error) => {
                            json!({"outcome": Outcome::from_error(&error), "error": format!("{error:#}")})
                        }
                    }
                }
            }
        }
    } else {
        Value::Null
    };
    if predicate.is_some() && supported_standalone {
        write_reproduction_script(&session, &options, &toolchain)?;
    }
    let control = predicate.as_ref().is_some_and(is_control);
    let standalone_reproduced = standalone.as_ref().is_some_and(|item| item.reproduced);
    bug_report(
        &session,
        predicate.as_ref(),
        original_reproduced && standalone_reproduced,
    )?;
    let original_detail = ["error", "note"]
        .iter()
        .find_map(|key| original.get(*key).and_then(serde_json::Value::as_str))
        .map(str::to_owned);
    let original_failed = original.get("error").is_some();
    let passed = export_passed(
        original_reproduced,
        standalone.as_ref(),
        options.latest_nightly,
        &nightly,
        options.bisect,
        &bisection,
    );
    session.finish(&json!({"schema": 1, "request": {"bundle": options.bundle, "source": options.source,
        "toolchain": options.common.toolchain, "backend": options.backend, "latest_nightly": options.latest_nightly,
        "bisect": options.bisect, "bisect_start": options.bisect_start, "bisect_end": options.bisect_end,
        "timeout_ms": options.common.timeout_ms, "max_storage_mib": options.common.max_storage_mib,
        "min_free_mib": options.common.min_free_mib, "rustc_args": options.rustc_arg,
        "diagnostic": options.diagnostic, "control": options.control},
        "control": control, "classification": if control { "deliberate_control" }
            else if original_reproduced { "regression_candidate" } else { "no_reproduced_failure" },
        "selected_failure": selected, "original": original, "original_reproduced": original_reproduced,
        "standalone": standalone, "standalone_supported": supported_standalone, "standalone_reproduced": standalone_reproduced,
        "detail": original_detail.as_deref().map(|detail| super::sentence(detail.to_owned())),
        "outcome": if passed {
            Outcome::Pass
        } else if original_failed {
            Outcome::HarnessError
        } else if !supported_standalone {
            Outcome::Unsupported
        } else {
            Outcome::Fail
        },
        "latest_nightly": nightly,
        "bisection": bisection, "diagnostic_groups": {"advisory_only": true}, "passed": passed}), passed)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn output(status: ProcessStatus, stderr: &str) -> ProcessOutput {
        ProcessOutput {
            peak_group_rss_bytes: None,
            exit_code: Some(if status == ProcessStatus::Success {
                0
            } else {
                101
            }),
            termination: crate::process::ProcessTermination::exit(
                if status == ProcessStatus::Success {
                    0
                } else {
                    101
                },
            ),
            status,
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
            stdout: String::new(),
            stderr: stderr.into(),
            elapsed_ms: 1,
        }
    }
    /// An unsupported regression refusal names the saved observations.
    #[test]
    fn an_unsupported_regression_names_the_saved_observations() {
        let single = json!({"observations": [{"backend": "rustc-O0", "outcome": "timeout"}]});
        assert_eq!(
            lab_missing_detail(&single),
            "The bundle has no supported compiler failure, and its observation is timeout on rustc-O0"
        );
        let repeated = json!({"observations": [
            {"backend": "c-o0", "outcome": "mismatch"},
            {"backend": "c-o2", "outcome": "mismatch"},
            {"backend": "c-o2", "outcome": "mismatch"}
        ]});
        assert_eq!(
            lab_missing_detail(&repeated),
            "The bundle has no supported compiler failure, and its observations are mismatch on c-o0 and mismatch on c-o2"
        );
        assert_eq!(
            lab_missing_detail(&json!({})),
            "The bundle has no supported compiler failure, and its report holds no observations"
        );
    }

    #[test]
    fn timeout_and_syntax_errors_do_not_preserve_an_ice() {
        let diagnostic = "internal compiler error: selected defect";
        assert!(!preserves_ice(
            &output(ProcessStatus::Timeout, diagnostic),
            diagnostic,
            Some(101)
        ));
        assert!(!preserves_ice(
            &output(ProcessStatus::Failure, "error: expected expression"),
            diagnostic,
            Some(101)
        ));
        assert!(!preserves_ice(
            &output(
                ProcessStatus::Failure,
                "internal compiler error: another defect"
            ),
            diagnostic,
            Some(101)
        ));
        assert!(preserves_ice(
            &output(ProcessStatus::Failure, diagnostic),
            diagnostic,
            Some(101)
        ));
    }
    /// A stored diagnostic with its source indentation still reproduces.
    #[test]
    fn an_indented_stored_assertion_reproduces() {
        let build = output(ProcessStatus::Success, "");
        let failure = output(
            ProcessStatus::Failure,
            "thread 'main' (7) panicked at assert.rs:3:5:\nassertion `left == right` failed\n  left: 42\n right: 41\nnote: run with `RUST_BACKTRACE=1`",
        );
        let stored = "assertion `left == right` failed\n  left: 42\n right: 41";
        assert!(preserves_assertion(&build, &failure, stored, Some(101)));
        let wrong = "assertion `left == right` failed\n  left: 42\n right: 40";
        assert!(!preserves_assertion(&build, &failure, wrong, Some(101)));
    }

    #[test]
    fn an_unrelated_panic_does_not_preserve_the_assertion() {
        let build = output(ProcessStatus::Success, "");
        let marker = "compiler-lab:input=0:got=4:expected=3";
        assert!(!preserves_assertion(
            &build,
            &output(
                ProcessStatus::Failure,
                "thread 'main' panicked at unrelated.rs:4"
            ),
            marker,
            Some(101)
        ));
        let failure = output(
            ProcessStatus::Failure,
            &format!("thread 'main' panicked at regression.rs:4\n{marker}"),
        );
        assert!(preserves_assertion(&build, &failure, marker, Some(101)));
        assert!(!preserves_assertion(
            &output(ProcessStatus::Failure, "syntax error"),
            &failure,
            marker,
            Some(101)
        ));
    }
    #[test]
    fn an_abort_needs_the_exact_assertion_diagnostic() {
        let build = output(ProcessStatus::Success, "");
        let mut failure = output(
            ProcessStatus::Failure,
            "thread 'main' panicked at source.rs:8:2:\nassertion `left == right` failed\n  left: 4\n right: 3\nnote: run with RUST_BACKTRACE=1\n",
        );
        failure.exit_code = None;
        let diagnostic = assertion_diagnostic(&failure.stderr).unwrap();
        assert!(preserves_assertion(&build, &failure, &diagnostic, None));
        assert!(!preserves_assertion(
            &build,
            &failure,
            "assertion failed: another defect",
            None
        ));
        assert!(!preserves_assertion(
            &build,
            &output(ProcessStatus::Failure, "signal 6"),
            &diagnostic,
            None
        ));
    }
    fn lab_report(case: &Case, candidate: &str) -> Value {
        let expected = case.expected();
        let process = output(ProcessStatus::Success, "");
        json!({"schema": 1, "seed": case.seed, "expected": expected, "observations": [
            {"backend": "rustc-O0", "phase": "execute", "outcome": "pass", "values": expected,
                "rust_run": {"backend_verified": true, "execution": process}},
            {"backend": "rustc-O2", "phase": "execute", "outcome": candidate,
                "values": if candidate == "pass" { expected } else { vec![0] },
                "rust_run": {"backend_verified": true, "execution": process}}
        ]})
    }
    #[test]
    fn a_passing_lab_bundle_has_no_exportable_failure() {
        let case = Case {
            buffers: None,
            contract: None,
            schema: 1,
            seed: 7,
            inputs: vec![[1, 2]],
            steps: vec![],
        };
        assert!(
            lab_failure(
                &case,
                &json!({"lane": "rust"}),
                &lab_report(&case, "pass"),
                None
            )
            .is_none()
        );
    }
    #[test]
    fn a_mismatch_needs_a_successful_model_reference() {
        let case = Case {
            buffers: None,
            contract: None,
            schema: 1,
            seed: 7,
            inputs: vec![[1, 2]],
            steps: vec![],
        };
        let mut report = lab_report(&case, "mismatch");
        assert!(lab_failure(&case, &json!({"lane": "rust"}), &report, None).is_some());
        report["observations"][0]["outcome"] = json!("timeout");
        assert!(lab_failure(&case, &json!({"lane": "rust"}), &report, None).is_none());
    }
    #[test]
    fn an_export_needs_a_reproduced_standalone_and_requested_checks() {
        let mut standalone = Observation {
            outcome: Outcome::Fail,
            reproduced: false,
            baseline: true,
            compiler: None,
            build: Some(output(ProcessStatus::Success, "")),
            execution: Some(output(ProcessStatus::Success, "")),
            note: String::new(),
        };
        assert!(!export_passed(
            true,
            Some(&standalone),
            false,
            &Value::Null,
            false,
            &Value::Null
        ));
        standalone.outcome = Outcome::Pass;
        standalone.reproduced = true;
        standalone.baseline = false;
        assert!(export_passed(
            true,
            Some(&standalone),
            false,
            &Value::Null,
            false,
            &Value::Null
        ));
        assert!(!export_passed(
            true,
            Some(&standalone),
            true,
            &json!({"passed": false}),
            false,
            &Value::Null
        ));
        assert!(!export_passed(
            true,
            Some(&standalone),
            false,
            &Value::Null,
            true,
            &json!({"passed": false})
        ));
        assert!(!export_passed(
            true,
            None,
            false,
            &Value::Null,
            false,
            &Value::Null
        ));
    }

    #[cfg(unix)]
    #[test]
    fn source_trial_consumer_checks_signal_bound_ice_evidence() {
        let diagnostic = "error: internal compiler error: selected defect\nquery stack during panic:\n#0 [type_of] selected\nend of query stack\n";
        let observe = |signal: &str| {
            let mut command = Command::new("/bin/sh");
            command.args([
                "-c",
                "ulimit -c 0 || exit 125\nprintf '%s' \"$1\" >&2\nkill -\"$2\" $$",
                "regression-child",
                diagnostic,
                signal,
            ]);
            crate::process::run_command(&mut command, std::time::Duration::from_secs(5)).unwrap()
        };
        let abort = observe("ABRT");
        let segfault = observe("SEGV");
        let selected = super::super::source_fuzz::failure_from_process(&abort).unwrap();
        assert_eq!(selected.kind, "ice");
        let source = "fn main() {}";
        let compiler = Toolchain {
            name: "controlled-child".into(),
            rustc: PathBuf::from("/unused-compiler"),
            cargo: PathBuf::from("/unused-cargo"),
            sysroot: PathBuf::from("/unused-sysroot"),
            host: std::env::consts::ARCH.into(),
            version: "controlled-child".into(),
            rustc_blake3: "controlled-compiler".into(),
            cargo_blake3: "controlled-cargo".into(),
            cc: std::path::PathBuf::from("/usr/bin/cc"),
            linker: std::path::PathBuf::from("/usr/bin/cc"),
            tool_paths: vec![
                std::path::PathBuf::from("/usr/bin"),
                std::path::PathBuf::from("/bin"),
            ],
        };
        let original = json!({
            "schema": 2,
            "source": "source.rs",
            "source_blake3": blake3::hash(source.as_bytes()).to_hex().to_string(),
            "process": abort,
            "compilation": "ice",
            "outcome": "fail",
            "failure": selected,
            "flags": ["-Copt-level=0", "--out-dir", "output", "source.rs"],
            "input": {"dependencies": []},
            "compiler": compiler,
            "backend_files": {},
            "environment": {},
        });
        for case in ["exact", "substituted_signal", "changed_evidence", "legacy"] {
            let directory = tempfile::tempdir().unwrap();
            let session = CommonOptions {
                out: directory.path().join("result"),
                toolchain: "unused".into(),
                timeout_ms: 1000,
                max_storage_mib: 8,
                min_free_mib: 0,
                check_lifecycle: false,
            }
            .session()
            .unwrap();
            let bundle = session.root.join("original");
            fs::create_dir(&bundle).unwrap();
            fs::write(bundle.join("source.rs"), source).unwrap();
            let mut trial = original.clone();
            match case {
                "substituted_signal" => trial["process"] = json!(segfault),
                "changed_evidence" => trial["failure"]["evidence"] = json!(["another defect"]),
                "legacy" => {
                    trial["schema"] = json!(1);
                    trial["process"]
                        .as_object_mut()
                        .unwrap()
                        .remove("termination");
                    trial["failure"]
                        .as_object_mut()
                        .unwrap()
                        .remove("termination");
                }
                _ => {}
            }
            super::super::write_json(&bundle.join("trial.json"), &trial).unwrap();
            let result = trial_predicate(&session, &bundle);
            if case == "exact" {
                let predicate = result.unwrap();
                let expected = predicate.source_failure.as_ref().unwrap();
                assert!(super::super::source_fuzz::exact_failure_matches(
                    expected, &abort
                ));
                assert!(!super::super::source_fuzz::exact_failure_matches(
                    expected, &segfault
                ));
            } else {
                assert!(result.is_err(), "{case}");
            }
        }
    }

    #[test]
    fn bisect_arguments_keep_the_script_and_bounds() {
        use std::ffi::OsString;
        let script = Path::new("/tmp/predicate.sh");
        assert_eq!(
            bisect_arguments(script, None, None),
            vec![
                OsString::from("bisect-rustc"),
                OsString::from("--script"),
                script.as_os_str().to_owned(),
            ]
        );
        assert_eq!(
            bisect_arguments(script, Some("1.90.0"), Some("1.99.0")),
            vec![
                OsString::from("bisect-rustc"),
                OsString::from("--script"),
                script.as_os_str().to_owned(),
                OsString::from("--start"),
                OsString::from("1.90.0"),
                OsString::from("--end"),
                OsString::from("1.99.0"),
            ]
        );
    }

    #[test]
    fn a_missing_bisect_tool_is_reported() {
        assert!(crate::validation::find_tool("compiler-lab-missing-bisect-tool").is_err());
    }
}
