//! Bounded ELF observations and reviewed queries over exact retained inputs.

mod extract;
mod independent;
mod queries;

use super::{CommonOptions, Outcome, Session, find_tool, hash_file, process_passed};
use crate::process::{OUTPUT_LIMIT, ProcessOutput, ProcessStatus};
use anyhow::{Context, Result, ensure};
use clap::Args;
use extract::{ArtifactFacts, FactError, FailureKind, Limits};
use independent::IndependentFacts;
use queries::QueryResult;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

const SCHEMA: u32 = 1;
const PROFILE: &str = "elf-facts-v1";
const INVENTORY_SCOPE: &str = "explicit-input-inventory";
const SCOPE: &str = "ELF parsing and reviewed queries over explicit retained inputs. Provider rows are name matches, not loader bindings. No execution, closure, ABI, upgrade, or proof admission claim.";
const MANIFEST_LIMIT: u64 = 1024 * 1024;
const REPORT_LIMIT: u64 = 64 * 1024 * 1024;
const RECEIPT_LIMIT: usize = 1024;
const SOURCES: [(&str, &str); 4] = [
    ("elf_facts.rs", include_str!("elf_facts.rs")),
    ("extract.rs", include_str!("elf_facts/extract.rs")),
    ("queries.rs", include_str!("elf_facts/queries.rs")),
    ("independent.rs", include_str!("elf_facts/independent.rs")),
];

#[derive(Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Capture the exact files in this versioned inventory.
    #[arg(long, required_unless_present = "replay", conflicts_with = "replay")]
    pub request: Option<PathBuf>,
    /// Repeat a complete retained diagnostic receipt without original input paths.
    #[arg(long)]
    pub replay: Option<PathBuf>,
    /// Select GNU readelf 2.46. Replay checks its retained identity.
    #[arg(long)]
    pub readelf: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Input {
    locator: String,
    path: PathBuf,
    blake3: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_bundle: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Request {
    schema: u32,
    profile: String,
    scope: String,
    inputs: Vec<Input>,
    queries: Vec<String>,
    runtime_bindings: String,
    #[serde(default)]
    limits: Limits,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Artifact {
    path: PathBuf,
    blake3: String,
    bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Producer {
    executable: PathBuf,
    executable_blake3: String,
    lab_version: String,
    parser: String,
    dependency_lock_blake3: String,
    sources: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct IndependentTool {
    executable: PathBuf,
    executable_blake3: String,
    version: String,
    version_process: ProcessOutput,
    archive: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct WorkerRequest {
    schema: u32,
    profile: String,
    locator: String,
    input: PathBuf,
    input_blake3: String,
    producer_blake3: String,
    limits: Limits,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerRecord {
    schema: u32,
    profile: String,
    locator: String,
    input_blake3: String,
    producer_blake3: String,
    complete: bool,
    outcome: Outcome,
    failure_kind: Option<FailureKind>,
    facts: Option<ArtifactFacts>,
    detail: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InputObservation {
    locator: String,
    input: Artifact,
    worker_request: Option<Artifact>,
    raw_producer: Option<Artifact>,
    producer_process: Option<ProcessOutput>,
    producer_archive: Option<PathBuf>,
    independent_output: Option<Artifact>,
    independent_process: Option<ProcessOutput>,
    independent_archive: Option<PathBuf>,
    independent_facts: Option<IndependentFacts>,
    facts: Option<ArtifactFacts>,
    complete: bool,
    outcome: Outcome,
    detail: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RuntimeBindings {
    requested: String,
    outcome: Outcome,
    observed: bool,
    detail: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    schema: u32,
    profile: String,
    scope: String,
    outcome: Outcome,
    detail: String,
    complete: bool,
    inventory_complete: bool,
    runtime_closure_complete: bool,
    producer: Option<Producer>,
    independent_tool: Option<IndependentTool>,
    request: Option<Request>,
    binding_blake3: Option<String>,
    inputs: Vec<InputObservation>,
    queries: Vec<QueryResult>,
    receipts: BTreeMap<PathBuf, Artifact>,
    prior_report: Option<Artifact>,
    replay_identity: String,
    runtime_bindings: RuntimeBindings,
    #[serde(default)]
    passed: bool,
    #[serde(default)]
    host_os: String,
    #[serde(default)]
    host_arch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lifecycle_checker: Option<serde_json::Value>,
}

fn digest(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn valid_locator(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

fn validate_request(request: &Request) -> Result<()> {
    ensure!(
        request.schema == SCHEMA,
        "The ELF inventory schema {} is not {}",
        request.schema,
        SCHEMA
    );
    ensure!(
        request.profile == PROFILE,
        "The inventory profile {} is not {}",
        request.profile,
        PROFILE
    );
    ensure!(
        request.scope == INVENTORY_SCOPE,
        "The inventory scope {} is not {}",
        request.scope,
        INVENTORY_SCOPE
    );
    ensure!(
        matches!(
            request.runtime_bindings.as_str(),
            "not-requested" | "required"
        ),
        "The runtime binding policy {} is unsupported",
        request.runtime_bindings
    );
    request.limits.validate()?;
    ensure!(
        !request.inputs.is_empty(),
        "The explicit input inventory is empty."
    );
    if request.inputs.len() > request.limits.max_files {
        return Err(FactError::exhausted(format!(
            "The inventory holds {} inputs, more than the {}-file bound",
            request.inputs.len(),
            request.limits.max_files
        ))
        .into());
    }
    let mut locators = BTreeSet::new();
    for input in &request.inputs {
        ensure!(
            valid_locator(&input.locator),
            "The input locator {} is invalid",
            input.locator
        );
        ensure!(
            locators.insert(&input.locator),
            "The input locator {} repeats",
            input.locator
        );
        if let Some(value) = &input.blake3 {
            ensure!(
                value.len() == 64
                    && value
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')),
                "The input {} holds a digest that is not lowercase BLAKE3 hex",
                input.locator
            );
        }
        if let Some(value) = &input.source_bundle {
            ensure!(
                !value.is_empty(),
                "The input {} holds an empty source bundle reference",
                input.locator
            );
            ensure!(
                value.len() <= 4096,
                "The input {} holds a source bundle reference of {} bytes, more than 4096",
                input.locator,
                value.len()
            );
        }
    }
    let mut ids = BTreeSet::new();
    ensure!(
        !request.queries.is_empty(),
        "The reviewed query selection is empty."
    );
    for id in &request.queries {
        ensure!(ids.insert(id), "The reviewed query {} repeats", id);
        queries::definition(id)?;
    }
    Ok(())
}

fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            crate::process::AbsentInput {
                subject: "The input metadata".to_owned(),
                path: path.display().to_string(),
            }
            .into()
        } else {
            anyhow::Error::new(error).context(format!(
                "The input metadata is unreadable at {}",
                path.display()
            ))
        }
    })?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(FactError::invalid(format!(
            "The input at {} is not a regular file.",
            path.display()
        ))
        .into());
    }
    if metadata.len() > limit {
        return Err(FactError::exhausted(format!(
            "The input at {} exceeds its byte bound.",
            path.display()
        ))
        .into());
    }
    let mut bytes = Vec::with_capacity(usize::try_from(metadata.len())?);
    File::open(path)?
        .take(
            limit
                .checked_add(1)
                .context("The byte bound is too large.")?,
        )
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(FactError::exhausted(format!(
            "The input at {} grew beyond its byte bound.",
            path.display()
        ))
        .into());
    }
    Ok(bytes)
}

fn safe_relative(path: &Path) -> Result<()> {
    ensure!(
        !path.as_os_str().is_empty()
            && path
                .components()
                .all(|component| matches!(component, Component::Normal(_))),
        "A receipt path is not a safe relative path."
    );
    Ok(())
}

fn read_artifact(root: &Path, artifact: &Artifact, limit: u64) -> Result<Vec<u8>> {
    safe_relative(&artifact.path)?;
    let mut path = root.to_owned();
    for component in artifact.path.components() {
        path.push(component.as_os_str());
        ensure!(
            !fs::symlink_metadata(&path)?.file_type().is_symlink(),
            "A retained receipt traverses a symbolic link."
        );
    }
    ensure!(
        artifact.bytes <= limit,
        "A retained receipt exceeds its byte bound."
    );
    let bytes = read_limited(&path, limit)?;
    ensure!(
        bytes.len() as u64 == artifact.bytes && digest(&bytes) == artifact.blake3,
        "A retained receipt digest or size differs: {}.",
        artifact.path.display()
    );
    Ok(bytes)
}

fn retain_bytes(session: &Session, relative: &Path, bytes: &[u8]) -> Result<Artifact> {
    safe_relative(relative)?;
    let path = session.root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut output = session.budget.create_stdout(&path)?;
    output.write_all(bytes)?;
    output.flush()?;
    session.check_storage()?;
    Ok(Artifact {
        path: relative.to_owned(),
        blake3: digest(bytes),
        bytes: bytes.len() as u64,
    })
}

fn record_file(session: &Session, relative: &Path, limit: u64) -> Result<Artifact> {
    safe_relative(relative)?;
    let bytes = read_limited(&session.root.join(relative), limit)?;
    Ok(Artifact {
        path: relative.to_owned(),
        blake3: digest(&bytes),
        bytes: bytes.len() as u64,
    })
}

fn add_receipt(report: &mut Report, artifact: Artifact) -> Result<()> {
    ensure!(
        report.receipts.len() < RECEIPT_LIMIT,
        "The receipt inventory exceeds its bound."
    );
    ensure!(
        report
            .receipts
            .insert(artifact.path.clone(), artifact)
            .is_none(),
        "A retained receipt repeats its path."
    );
    Ok(())
}

fn producer_identity() -> Result<Producer> {
    let executable = std::env::current_exe()?.canonicalize()?;
    Ok(Producer {
        executable_blake3: hash_file(&executable)?,
        executable,
        lab_version: env!("CARGO_PKG_VERSION").into(),
        parser: "object 0.40.0 ELF reader".into(),
        dependency_lock_blake3: digest(include_bytes!("../../Cargo.lock")),
        sources: SOURCES
            .iter()
            .map(|(name, text)| ((*name).into(), digest(text.as_bytes())))
            .collect(),
    })
}

fn controlled_command(program: &Path, directory: &Path, output_limit: u64) -> Command {
    let mut command = Command::new(program);
    command
        .current_dir(directory)
        .env_clear()
        .env("LC_ALL", "C")
        .env("LANG", "C");
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: The child calls only setrlimit before exec.
        unsafe {
            command.pre_exec(move || {
                let limit = libc::rlimit {
                    rlim_cur: output_limit,
                    rlim_max: output_limit,
                };
                if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    command
}

fn capture_archives(session: &Session, report: &mut Report, label: &str) -> Result<PathBuf> {
    let archive = session
        .archive(label)
        .context("The command archive is absent.")?;
    for name in [
        "command.json",
        "process.json",
        "error.json",
        "lifecycle-trace.json",
        "lifecycle-check.json",
    ] {
        let path = archive.join(name);
        if path.is_file() {
            add_receipt(
                report,
                record_file(session, path.strip_prefix(&session.root)?, REPORT_LIMIT)?,
            )?;
        }
    }
    Ok(archive.strip_prefix(&session.root)?.to_owned())
}

fn complete_process(process: &ProcessOutput, output_bytes: u64, limit: u64) -> Result<()> {
    ensure!(
        process.stdout.len() <= OUTPUT_LIMIT && process.stderr.len() <= OUTPUT_LIMIT,
        "The process observation is truncated."
    );
    ensure!(
        output_bytes <= limit,
        "The producer output exceeds its byte bound."
    );
    ensure!(
        process_passed(process),
        "The process did not complete: {}, exit {:?}.",
        process.status.label(),
        process.exit_code
    );
    Ok(())
}

fn process_outcome(process: &ProcessOutput) -> Outcome {
    match process.status {
        ProcessStatus::Timeout => Outcome::Timeout,
        ProcessStatus::StorageLimit => Outcome::StorageLimit,
        ProcessStatus::Failure => Outcome::HarnessError,
        ProcessStatus::Success => Outcome::Unverified,
    }
}

fn failure_outcome(kind: &FailureKind) -> Outcome {
    match kind {
        FailureKind::Invalid => Outcome::HarnessError,
        FailureKind::Unsupported => Outcome::Unsupported,
        FailureKind::Exhausted => Outcome::Unverified,
    }
}

fn binding(request: &Request, producer: &Producer, tool: &IndependentTool) -> Result<String> {
    let inputs: Vec<_> = request.inputs.iter().map(|input| serde_json::json!({
        "locator": input.locator, "blake3": input.blake3, "source_bundle": input.source_bundle,
    })).collect();
    let definitions = request
        .queries
        .iter()
        .map(|id| queries::definition(id))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(digest(&serde_json::to_vec(&serde_json::json!({
        "schema": SCHEMA, "profile": PROFILE, "scope": SCOPE,
        "inventory_scope": request.scope, "runtime_bindings": request.runtime_bindings,
        "inputs": inputs, "queries": definitions, "limits": request.limits,
        "producer_blake3": producer.executable_blake3,
        "parser": producer.parser, "dependency_lock": producer.dependency_lock_blake3,
        "sources": producer.sources, "readelf_blake3": tool.executable_blake3, "readelf_version": tool.version,
        "environment": {"inherit": false, "LC_ALL": "C", "LANG": "C"},
    }))?))
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write("invocation.json", &options)?;
    let mut report = Report {
        schema: SCHEMA, profile: PROFILE.into(), scope: SCOPE.into(),
        outcome: Outcome::Unverified, detail: "The diagnostic observation did not complete.".into(),
        complete: false, inventory_complete: false, runtime_closure_complete: false,
        producer: None, independent_tool: None, request: None, binding_blake3: None,
        inputs: Vec::new(), queries: Vec::new(), receipts: BTreeMap::new(),
        prior_report: None, replay_identity: "not-requested".into(),
        runtime_bindings: RuntimeBindings {
            requested: "not-requested".into(), outcome: Outcome::Unavailable, observed: false,
            detail: "This diagnostic profile has no admitted isolated ELF loader runner. No input ELF executes.".into(),
        },
        passed: false, host_os: std::env::consts::OS.into(), host_arch: std::env::consts::ARCH.into(),
        lifecycle_checker: None,
    };
    if let Err(error) = execute(&mut session, &options, &mut report) {
        if let Some(failure) = error.downcast_ref::<FactError>() {
            report.outcome = failure_outcome(&failure.kind);
        } else if report.outcome == Outcome::Unverified {
            report.outcome = if error.chain().any(|cause| {
                cause
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
            }) {
                Outcome::Unavailable
            } else {
                Outcome::from_error(&error)
            };
        }
        report.detail = super::sentence(format!("{error:#}"));
        report.complete = false;
    }
    report.passed = report.complete && report.outcome == Outcome::Pass;
    report.lifecycle_checker = session
        .lifecycle_checker
        .as_ref()
        .map(serde_json::to_value)
        .transpose()?;
    if let Some(request) = &report.request {
        let allowance = request.limits.max_output_bytes.saturating_sub(1);
        if queries::encoded_size_pretty(&report, allowance).is_err() {
            report.complete = false;
            report.passed = false;
            report.outcome = Outcome::Unverified;
            report.detail = "The enclosing receipt exceeds its output byte bound. Raw observations remain in the named receipt files.".into();
            report.queries.clear();
            for input in &mut report.inputs {
                input.facts = None;
                input.independent_facts = None;
                input.producer_process = None;
                input.independent_process = None;
            }
            if queries::encoded_size_pretty(&report, allowance).is_err() {
                report.detail =
                    "The output byte bound is exhausted. Read request.json and workers/.".into();
                report.inputs.clear();
                report.receipts.clear();
                report.request = None;
                report.producer = None;
                report.independent_tool = None;
                report.binding_blake3 = None;
                report.prior_report = None;
                report.runtime_bindings.detail =
                    "No admitted isolated ELF loader runner exists.".into();
            }
            queries::encoded_size_pretty(&report, allowance)?;
        }
    }
    session.finish(&report, report.passed)
}

fn execute(session: &mut Session, options: &Options, report: &mut Report) -> Result<()> {
    if !cfg!(unix) {
        report.outcome = Outcome::Unsupported;
        anyhow::bail!("Bounded ELF observation needs Unix process groups.");
    }
    let producer = producer_identity()?;
    report.producer = Some(producer.clone());
    for (name, source) in SOURCES {
        add_receipt(
            report,
            retain_bytes(session, &Path::new("sources").join(name), source.as_bytes())?,
        )?;
    }
    let previous = if let Some(path) = &options.replay {
        let report_path = if path.is_dir() {
            path.join("report.json")
        } else {
            path.clone()
        };
        let root = report_path
            .parent()
            .context("The replay report has no directory.")?
            .to_owned();
        let bytes = read_limited(&report_path, REPORT_LIMIT)?;
        let original: Report = serde_json::from_slice(&bytes).with_context(|| {
            format!(
                "The retained ELF report does not decode at {}",
                report_path.display()
            )
        })?;
        validate_previous(&root, &original, &producer)?;
        let artifact = retain_bytes(session, Path::new("prior-report.json"), &bytes)?;
        add_receipt(report, artifact.clone())?;
        report.prior_report = Some(artifact);
        Some((root, original))
    } else {
        None
    };
    let (mut request, base) = if let Some((root, previous)) = &previous {
        (
            previous
                .request
                .clone()
                .context("The retained inventory is absent.")?,
            root.clone(),
        )
    } else {
        let path = options
            .request
            .as_ref()
            .context("An ELF inventory or replay receipt is needed.")?;
        let bytes = read_limited(path, MANIFEST_LIMIT)?;
        add_receipt(
            report,
            retain_bytes(session, Path::new("original-inventory.json"), &bytes)?,
        )?;
        (
            serde_json::from_slice(&bytes).with_context(|| {
                format!(
                    "The ELF inventory does not decode at {}",
                    path.display()
                )
            })?,
            path.parent().unwrap_or(Path::new(".")).to_owned(),
        )
    };
    validate_request(&request).with_context(|| {
        options
            .request
            .as_deref()
            .map(|path| format!("The ELF inventory at {} fails validation", path.display()))
            .unwrap_or_else(|| "The retained ELF inventory fails validation".to_owned())
    })?;
    request
        .inputs
        .sort_by(|left, right| left.locator.cmp(&right.locator));
    request.queries.sort();
    report
        .runtime_bindings
        .requested
        .clone_from(&request.runtime_bindings);
    report.request = Some(request.clone());
    if request.runtime_bindings == "required" {
        report.outcome = Outcome::Unavailable;
        anyhow::bail!("The requested isolated runtime binding observation has no admitted runner.");
    }
    let mut total = 0_u64;
    for input in &mut request.inputs {
        let source = if input.path.is_absolute() {
            input.path.clone()
        } else {
            base.join(&input.path)
        };
        let bytes = read_limited(&source, request.limits.max_file_bytes)?;
        total = total
            .checked_add(bytes.len() as u64)
            .context("The input byte count overflows.")?;
        if total > request.limits.max_total_bytes {
            return Err(FactError::exhausted(
                "The explicit input inventory exceeds its total byte bound.",
            )
            .into());
        }
        let artifact = retain_bytes(
            session,
            &Path::new("inputs").join(format!("{}.elf", input.locator)),
            &bytes,
        )?;
        if let Some(expected) = &input.blake3 {
            ensure!(
                expected == &artifact.blake3,
                "The input digest differs for {}.",
                input.locator
            );
        }
        input.path.clone_from(&artifact.path);
        input.blake3 = Some(artifact.blake3.clone());
        add_receipt(report, artifact.clone())?;
        report.inputs.push(InputObservation {
            locator: input.locator.clone(),
            input: artifact,
            worker_request: None,
            raw_producer: None,
            producer_process: None,
            producer_archive: None,
            independent_output: None,
            independent_process: None,
            independent_archive: None,
            independent_facts: None,
            facts: None,
            complete: false,
            outcome: Outcome::Unverified,
            detail: "The input observation did not complete.".into(),
        });
    }
    report.inventory_complete = true;
    report.request = Some(request.clone());
    session.write("request.json", &request)?;
    add_receipt(
        report,
        record_file(session, Path::new("request.json"), MANIFEST_LIMIT)?,
    )?;
    let selected = options
        .readelf
        .as_deref()
        .map(PathBuf::from)
        .or_else(|| {
            previous.as_ref().and_then(|(_, previous)| {
                previous
                    .independent_tool
                    .as_ref()
                    .map(|tool| tool.executable.clone())
            })
        })
        .unwrap_or_else(|| PathBuf::from("readelf"));
    let readelf = find_tool(
        selected
            .to_str()
            .context("The independent parser path is not UTF-8.")?,
    )?
    .canonicalize()?;
    let readelf_blake3 = hash_file(&readelf)?;
    if let Some((_, previous)) = &previous {
        let original = previous
            .independent_tool
            .as_ref()
            .context("The original independent parser identity is absent.")?;
        ensure!(
            readelf_blake3 == original.executable_blake3,
            "The independent parser differs from the retained tool."
        );
    }
    let mut version_command =
        controlled_command(&readelf, &session.root, request.limits.max_output_bytes);
    version_command.arg("--version");
    let version_process = session.run("readelf-version", &mut version_command)?;
    let version_archive = capture_archives(session, report, "readelf-version")?;
    report.outcome = process_outcome(&version_process);
    complete_process(
        &version_process,
        version_process.stdout.len() as u64,
        request.limits.max_output_bytes,
    )?;
    let version = version_process.stdout.lines().next().unwrap_or("");
    let observed = if version.trim().is_empty() {
        "no version".to_owned()
    } else {
        format!("{version:?}")
    };
    ensure!(
        version == "GNU readelf (GNU Binutils) 2.46",
        "The independent parser needs GNU readelf 2.46, and this binary reports {observed}."
    );
    let tool = IndependentTool {
        executable: readelf,
        executable_blake3: readelf_blake3,
        version: version.into(),
        version_process,
        archive: version_archive,
    };
    if let Some((_, previous)) = &previous {
        let original = previous
            .independent_tool
            .as_ref()
            .context("The original independent parser identity is absent.")?;
        ensure!(
            tool.executable_blake3 == original.executable_blake3
                && tool.version == original.version,
            "The independent parser differs from the retained tool."
        );
    }
    report.binding_blake3 = Some(binding(&request, &producer, &tool)?);
    report.independent_tool = Some(tool);
    report.outcome = Outcome::Unverified;
    let mut remaining_work = request.limits.max_work;
    for index in 0..report.inputs.len() {
        if remaining_work == 0 {
            return Err(FactError::exhausted("The inventory work allowance is exhausted.").into());
        }
        observe_input(session, report, &request, index, remaining_work)
            .with_context(|| format!("The input {} stopped", report.inputs[index].locator))?;
        remaining_work = remaining_work
            .checked_sub(report.inputs[index].facts.as_ref().unwrap().work)
            .ok_or_else(|| FactError::exhausted("The inventory work allowance is exhausted."))?;
    }
    let named = report
        .inputs
        .iter()
        .map(|input| {
            Ok((
                input.locator.as_str(),
                input
                    .facts
                    .as_ref()
                    .context("An input lacks complete producer facts.")?,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    report.queries = queries::evaluate(&named, &request.queries, &request.limits)?;
    session.write("queries.json", &report.queries)?;
    add_receipt(
        report,
        record_file(
            session,
            Path::new("queries.json"),
            request.limits.max_output_bytes,
        )?,
    )?;
    if let Some((_, previous)) = previous {
        ensure!(
            previous.binding_blake3 == report.binding_blake3,
            "The replay producer, query, schema, or scope binding differs."
        );
        ensure!(
            previous.queries == report.queries,
            "The replay query facts differ from the retained observation."
        );
        for (before, after) in previous.inputs.iter().zip(&report.inputs) {
            ensure!(
                before.locator == after.locator && before.facts == after.facts,
                "The replay input facts differ from the retained observation."
            );
        }
        report.replay_identity = "pass".into();
    }
    ensure!(
        hash_file(&producer.executable)? == producer.executable_blake3,
        "The producer executable changed during the observation."
    );
    let tool = report.independent_tool.as_ref().unwrap();
    ensure!(
        hash_file(&tool.executable)? == tool.executable_blake3,
        "The independent parser changed during the observation."
    );
    report.complete = true;
    report.outcome = Outcome::Pass;
    report.detail = "The explicit inventory, supported ELF facts, independent header checks, and reviewed queries are complete. Runtime bindings remain unobserved.".into();
    Ok(())
}

fn observe_input(
    session: &mut Session,
    report: &mut Report,
    request: &Request,
    index: usize,
    remaining_work: u64,
) -> Result<()> {
    let locator = report.inputs[index].locator.clone();
    let directory = Path::new("workers").join(&locator);
    let worker_request = WorkerRequest {
        schema: SCHEMA,
        profile: PROFILE.into(),
        locator: locator.clone(),
        input: session.root.join(&report.inputs[index].input.path),
        input_blake3: report.inputs[index].input.blake3.clone(),
        producer_blake3: report.producer.as_ref().unwrap().executable_blake3.clone(),
        limits: Limits {
            max_work: remaining_work,
            ..request.limits.clone()
        },
    };
    let relative_request = directory.join("request.json");
    session.write(
        relative_request
            .to_str()
            .context("The worker request path is not UTF-8.")?,
        &worker_request,
    )?;
    let artifact = record_file(session, &relative_request, MANIFEST_LIMIT)?;
    add_receipt(report, artifact.clone())?;
    report.inputs[index].worker_request = Some(artifact);
    let mut command = controlled_command(
        &report.producer.as_ref().unwrap().executable,
        &session.root,
        request.limits.max_output_bytes,
    );
    command
        .arg("__elf-facts-worker")
        .arg("--request")
        .arg(session.root.join(&relative_request))
        .arg("--out")
        .arg(session.root.join(&directory));
    let label = format!("extract-{index}");
    let process = session.run(&label, &mut command)?;
    report.inputs[index].producer_archive = Some(capture_archives(session, report, &label)?);
    let relative_record = directory.join("producer.json");
    report.inputs[index].producer_process = Some(process.clone());
    report.inputs[index].outcome = process_outcome(&process);
    report.outcome = process_outcome(&process);
    let bytes = read_limited(
        &session.root.join(&relative_record),
        request.limits.max_output_bytes,
    )?;
    let artifact = record_file(session, &relative_record, request.limits.max_output_bytes)?;
    add_receipt(report, artifact.clone())?;
    report.inputs[index].raw_producer = Some(artifact);
    let worker = decode_worker(&bytes, &relative_record)?;
    ensure!(
        worker.schema == SCHEMA
            && worker.profile == PROFILE
            && worker.locator == locator
            && worker.input_blake3 == worker_request.input_blake3
            && worker.producer_blake3 == worker_request.producer_blake3,
        "The raw producer observation has a different subject or producer."
    );
    if !worker.complete || worker.outcome != Outcome::Pass {
        report.outcome = worker.outcome;
        report.inputs[index].outcome = worker.outcome;
        report.inputs[index].detail.clone_from(&worker.detail);
        if let Some(kind) = worker.failure_kind {
            return Err(FactError {
                kind,
                detail: worker.detail,
            }
            .into());
        }
        anyhow::bail!("{}", worker.detail);
    }
    complete_process(
        &process,
        bytes.len() as u64,
        request.limits.max_output_bytes,
    )?;
    let facts = worker
        .facts
        .context("The complete producer observation has no facts.")?;
    report.inputs[index].facts = Some(facts);
    let tool = report.independent_tool.as_ref().unwrap();
    let mut command = controlled_command(
        &tool.executable,
        &session.root,
        request.limits.max_output_bytes,
    );
    command
        .args(["--wide", "--file-header", "--dynamic"])
        .arg(&worker_request.input);
    let label = format!("readelf-{index}");
    let relative_output = directory.join("readelf.txt");
    let process =
        session.run_to_file(&label, &mut command, &session.root.join(&relative_output))?;
    report.inputs[index].independent_archive = Some(capture_archives(session, report, &label)?);
    report.inputs[index].independent_process = Some(process.clone());
    report.outcome = process_outcome(&process);
    report.inputs[index].outcome = process_outcome(&process);
    let bytes = read_limited(
        &session.root.join(&relative_output),
        request.limits.max_output_bytes,
    )?;
    let artifact = record_file(session, &relative_output, request.limits.max_output_bytes)?;
    add_receipt(report, artifact.clone())?;
    report.inputs[index].independent_output = Some(artifact);
    complete_process(
        &process,
        bytes.len() as u64,
        request.limits.max_output_bytes,
    )?;
    let text =
        std::str::from_utf8(&bytes).context("The independent parser output is not UTF-8.")?;
    let independent = independent::parse(text)?;
    independent::compare(report.inputs[index].facts.as_ref().unwrap(), &independent)?;
    report.inputs[index].independent_facts = Some(independent);
    report.inputs[index].complete = true;
    report.inputs[index].outcome = Outcome::Pass;
    report.inputs[index].detail =
        "Complete producer facts agree with independent ELF header and dependency observations."
            .into();
    report.outcome = Outcome::Unverified;
    Ok(())
}

fn validate_command(
    root: &Path,
    report: &Report,
    archive: &Path,
    process: &ProcessOutput,
    locale_digest: &str,
) -> Result<super::CommandEvidence> {
    safe_relative(archive)?;
    ensure!(
        archive.parent() == Some(Path::new("commands")),
        "The retained command archive has an invalid path."
    );
    let command = report
        .receipts
        .get(&archive.join("command.json"))
        .context("The retained command receipt is absent.")?;
    let command: super::CommandEvidence =
        serde_json::from_slice(&read_artifact(root, command, MANIFEST_LIMIT)?)?;
    let archived = report
        .receipts
        .get(&archive.join("process.json"))
        .context("The retained process receipt is absent.")?;
    let archived: ProcessOutput =
        serde_json::from_slice(&read_artifact(root, archived, REPORT_LIMIT)?)?;
    ensure!(
        &archived == process,
        "The archived process differs from its completion record."
    );
    complete_process(
        &archived,
        0,
        report.request.as_ref().unwrap().limits.max_output_bytes,
    )?;
    ensure!(
        command.environment_blake3.len() == 2
            && command
                .environment_blake3
                .get("LANG")
                .and_then(Option::as_deref)
                == Some(locale_digest)
            && command
                .environment_blake3
                .get("LC_ALL")
                .and_then(Option::as_deref)
                == Some(locale_digest),
        "The retained command locale differs from the bounded profile."
    );
    Ok(command)
}

/// Decode one raw producer record, naming the receipt when it does not decode.
fn decode_worker(bytes: &[u8], path: &Path) -> Result<WorkerRecord> {
    serde_json::from_slice(bytes).with_context(|| {
        format!(
            "The raw ELF producer observation does not decode at {}",
            path.display()
        )
    })
}

fn validate_previous(root: &Path, report: &Report, producer: &Producer) -> Result<()> {
    ensure!(
        report.schema == SCHEMA,
        "The retained ELF schema is {}, not {SCHEMA}",
        report.schema
    );
    ensure!(
        report.profile == PROFILE,
        "The retained ELF profile is {}, not {PROFILE}",
        report.profile
    );
    ensure!(
        report.scope == SCOPE,
        "The retained ELF scope is {}, not {SCOPE}",
        report.scope
    );
    let cause = if !report.complete {
        Some("the receipt is incomplete".to_owned())
    } else if !report.passed {
        Some("the receipt did not pass".to_owned())
    } else if !report.inventory_complete {
        Some("the receipt inventory is incomplete".to_owned())
    } else if report.outcome != Outcome::Pass {
        Some(format!("the receipt outcome is {}", report.outcome.label()))
    } else if report.runtime_closure_complete {
        Some("the runtime closure is complete, not open".to_owned())
    } else {
        None
    };
    ensure!(
        cause.is_none(),
        "The retained receipt is not complete diagnostic evidence: {}",
        cause.unwrap_or_default()
    );
    ensure!(
        report.runtime_bindings.requested == "not-requested"
            && !report.runtime_bindings.observed
            && report.runtime_bindings.outcome == Outcome::Unavailable,
        "The retained runtime binding scope differs."
    );
    let original = report
        .producer
        .as_ref()
        .context("The retained producer identity is absent.")?;
    ensure!(
        original.executable_blake3 == producer.executable_blake3
            && original.lab_version == producer.lab_version
            && original.parser == producer.parser
            && original.sources == producer.sources
            && original.dependency_lock_blake3 == producer.dependency_lock_blake3,
        "The producer or decoder differs from the retained profile."
    );
    let request = report
        .request
        .as_ref()
        .context("The retained inventory is absent.")?;
    validate_request(request)?;
    ensure!(
        request.runtime_bindings == "not-requested" && request.inputs.len() == report.inputs.len(),
        "The retained inventory or runtime policy differs."
    );
    ensure!(
        report.receipts.len() <= RECEIPT_LIMIT,
        "The retained receipt inventory exceeds its bound."
    );
    for (path, artifact) in &report.receipts {
        ensure!(
            path == &artifact.path,
            "A receipt index names a different path."
        );
        read_artifact(
            root,
            artifact,
            REPORT_LIMIT.max(request.limits.max_file_bytes),
        )?;
    }
    let request_receipt = report
        .receipts
        .get(Path::new("request.json"))
        .context("The retained request receipt is absent.")?;
    let original_request: Request =
        serde_json::from_slice(&read_artifact(root, request_receipt, MANIFEST_LIMIT)?)?;
    ensure!(
        &original_request == request,
        "The retained request differs from its receipt."
    );
    let tool = report
        .independent_tool
        .as_ref()
        .context("The retained independent parser is absent.")?;
    ensure!(
        process_passed(&tool.version_process) && tool.version == "GNU readelf (GNU Binutils) 2.46",
        "The retained independent parser did not complete its pinned identity check."
    );
    let locale_digest = digest(b"C");
    let version_command = validate_command(
        root,
        report,
        &tool.archive,
        &tool.version_process,
        &locale_digest,
    )?;
    ensure!(
        version_command.program == tool.executable
            && version_command
                .arguments
                .iter()
                .map(|value| value.as_os_str())
                .eq([OsStr::new("--version")]),
        "The retained independent parser identity command differs."
    );
    let directory = version_command
        .directory
        .as_deref()
        .filter(|directory| directory.is_absolute())
        .context("The retained command directory is absent or relative.")?;
    ensure!(
        report.binding_blake3.as_deref() == Some(binding(request, producer, tool)?.as_str()),
        "The retained input, query, tool, or scope binding differs."
    );
    let mut remaining_work = request.limits.max_work;
    for (input, observed) in request.inputs.iter().zip(&report.inputs) {
        ensure!(
            input.locator == observed.locator
                && input.path == observed.input.path
                && input.blake3.as_deref() == Some(observed.input.blake3.as_str())
                && observed.complete
                && observed.outcome == Outcome::Pass,
            "A retained input observation differs from its declared subject."
        );
        ensure!(
            report.receipts.get(&observed.input.path) == Some(&observed.input),
            "An input receipt is absent from the retained inventory."
        );
        let raw_request = observed
            .worker_request
            .as_ref()
            .context("The retained worker request is absent.")?;
        ensure!(
            report.receipts.get(&raw_request.path) == Some(raw_request),
            "The worker request receipt is absent from the inventory."
        );
        let worker_request: WorkerRequest =
            serde_json::from_slice(&read_artifact(root, raw_request, MANIFEST_LIMIT)?)?;
        ensure!(
            worker_request.schema == SCHEMA
                && worker_request.profile == PROFILE
                && worker_request.locator == input.locator
                && worker_request.input == directory.join(&input.path)
                && worker_request.input_blake3 == observed.input.blake3
                && worker_request.producer_blake3 == producer.executable_blake3
                && worker_request.limits
                    == Limits {
                        max_work: remaining_work,
                        ..request.limits.clone()
                    },
            "The retained worker request changes its subject, producer, or bounds."
        );
        let raw = observed
            .raw_producer
            .as_ref()
            .context("A raw producer observation is absent.")?;
        ensure!(
            report.receipts.get(&raw.path) == Some(raw),
            "The raw producer receipt is absent from the inventory."
        );
        let worker: WorkerRecord =
            serde_json::from_slice(&read_artifact(root, raw, request.limits.max_output_bytes)?)?;
        ensure!(
            worker.schema == SCHEMA
                && worker.profile == PROFILE
                && worker.locator == observed.locator
                && worker.input_blake3 == observed.input.blake3
                && worker.producer_blake3 == producer.executable_blake3
                && worker.complete
                && worker.outcome == Outcome::Pass
                && worker.facts == observed.facts
                && worker.failure_kind.is_none(),
            "The raw producer facts or identities differ from the retained record."
        );
        ensure!(
            observed
                .producer_process
                .as_ref()
                .is_some_and(process_passed)
                && observed
                    .independent_process
                    .as_ref()
                    .is_some_and(process_passed),
            "A retained input process did not complete."
        );
        let producer_archive = observed
            .producer_archive
            .as_ref()
            .context("The retained producer command archive is absent.")?;
        let producer_command = validate_command(
            root,
            report,
            producer_archive,
            observed.producer_process.as_ref().unwrap(),
            &locale_digest,
        )?;
        let worker_request_path = directory.join(&raw_request.path);
        let worker_directory = worker_request_path
            .parent()
            .context("The retained worker request has no directory.")?;
        ensure!(
            producer_command.program == original.executable
                && producer_command.directory.as_deref() == Some(directory)
                && producer_command
                    .arguments
                    .iter()
                    .map(|value| value.as_os_str())
                    .eq([
                        OsStr::new("__elf-facts-worker"),
                        OsStr::new("--request"),
                        worker_request_path.as_os_str(),
                        OsStr::new("--out"),
                        worker_directory.as_os_str(),
                    ]),
            "The retained producer command changes its tool or input."
        );
        let independent_archive = observed
            .independent_archive
            .as_ref()
            .context("The retained independent command archive is absent.")?;
        let independent_command = validate_command(
            root,
            report,
            independent_archive,
            observed.independent_process.as_ref().unwrap(),
            &locale_digest,
        )?;
        ensure!(
            independent_command.program == tool.executable
                && independent_command.directory.as_deref() == Some(directory)
                && independent_command
                    .arguments
                    .iter()
                    .map(|value| value.as_os_str())
                    .eq([
                        OsStr::new("--wide"),
                        OsStr::new("--file-header"),
                        OsStr::new("--dynamic"),
                        worker_request.input.as_os_str(),
                    ]),
            "The retained independent command changes its tool or input."
        );
        remaining_work = remaining_work
            .checked_sub(
                worker
                    .facts
                    .as_ref()
                    .context("The retained extractor facts are absent.")?
                    .work,
            )
            .ok_or_else(|| {
                FactError::exhausted("The retained inventory work allowance is exhausted.")
            })?;
        let raw = observed
            .independent_output
            .as_ref()
            .context("The independent raw output is absent.")?;
        ensure!(
            report.receipts.get(&raw.path) == Some(raw),
            "The independent output receipt is absent from the inventory."
        );
        let bytes = read_artifact(root, raw, request.limits.max_output_bytes)?;
        let decoded = independent::parse(std::str::from_utf8(&bytes)?)?;
        ensure!(
            observed.independent_facts.as_ref() == Some(&decoded),
            "The independent decoded facts differ from the raw observation."
        );
        independent::compare(
            observed
                .facts
                .as_ref()
                .context("The retained input facts are absent.")?,
            &decoded,
        )?;
    }
    let named = report
        .inputs
        .iter()
        .map(|input| {
            Ok((
                input.locator.as_str(),
                input
                    .facts
                    .as_ref()
                    .context("The retained facts are absent.")?,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let expected = queries::evaluate(&named, &request.queries, &request.limits)?;
    ensure!(
        expected == report.queries,
        "The retained query definition or result differs."
    );
    let raw = report
        .receipts
        .get(Path::new("queries.json"))
        .context("The query receipt is absent.")?;
    let original: Vec<QueryResult> =
        serde_json::from_slice(&read_artifact(root, raw, request.limits.max_output_bytes)?)?;
    ensure!(
        original == report.queries,
        "The retained query receipt differs from the report."
    );
    Ok(())
}

/// Parse one bounded retained input. The parent owns the output directory.
pub fn run_worker(request: &Path, out: &Path) -> Result<bool> {
    ensure!(
        out.is_dir() && !fs::symlink_metadata(out)?.file_type().is_symlink(),
        "The ELF worker needs an existing regular output directory."
    );
    let request: WorkerRequest = serde_json::from_slice(&read_limited(request, MANIFEST_LIMIT)?)?;
    let mut record = WorkerRecord {
        schema: SCHEMA,
        profile: PROFILE.into(),
        locator: request.locator.clone(),
        input_blake3: request.input_blake3.clone(),
        producer_blake3: request.producer_blake3.clone(),
        complete: false,
        outcome: Outcome::Unverified,
        failure_kind: None,
        facts: None,
        detail: "The ELF input observation did not complete.".into(),
    };
    let result = (|| -> Result<ArtifactFacts> {
        ensure!(
            request.schema == SCHEMA
                && request.profile == PROFILE
                && valid_locator(&request.locator),
            "The ELF worker request has an invalid identity."
        );
        request.limits.validate()?;
        ensure!(
            hash_file(&std::env::current_exe()?)? == request.producer_blake3,
            "The worker producer executable differs."
        );
        let bytes = read_limited(&request.input, request.limits.max_file_bytes)?;
        ensure!(
            digest(&bytes) == request.input_blake3,
            "The ELF input changed before producer observation."
        );
        Ok(extract::extract(&bytes, &request.limits)?)
    })();
    match result {
        Ok(facts) => {
            record.complete = true;
            record.outcome = Outcome::Pass;
            record.facts = Some(facts);
            record.detail = "The supported ELF fact observation is complete.".into();
        }
        Err(error) => {
            if let Some(failure) = error.downcast_ref::<FactError>() {
                record.outcome = failure_outcome(&failure.kind);
                record.failure_kind = Some(failure.kind.clone());
                record.detail.clone_from(&failure.detail);
            } else {
                record.outcome = Outcome::from_error(&error);
                record.detail = format!("{error:#}");
            }
        }
    }
    let mut bytes = serde_json::to_vec_pretty(&record)?;
    if bytes.len() as u64 > request.limits.max_output_bytes {
        record.complete = false;
        record.outcome = Outcome::Unverified;
        record.failure_kind = Some(FailureKind::Exhausted);
        record.facts = None;
        record.detail = "The producer result exceeds its output byte bound.".into();
        bytes = serde_json::to_vec_pretty(&record)?;
    }
    ensure!(
        bytes.len() as u64 <= request.limits.max_output_bytes,
        "The output allowance cannot hold the incomplete producer receipt."
    );
    let path = out.join("producer.json");
    ensure!(
        !path.exists(),
        "The raw producer observation already exists."
    );
    File::options()
        .write(true)
        .create_new(true)
        .open(path)?
        .write_all(&bytes)?;
    Ok(record.complete && record.outcome == Outcome::Pass)
}

/// A raw producer record that does not decode names its receipt.
#[cfg(test)]
mod decode_tests {
    use super::*;

    #[test]
    fn a_raw_observation_that_does_not_decode_names_its_path() {
        let error = decode_worker(b"{}", Path::new("workers/a/producer.json"))
            .expect_err("The record is invalid");
        let text = format!("{error:#}");
        assert!(
            text.starts_with(
                "The raw ELF producer observation does not decode at workers/a/producer.json"
            ),
            "{text}"
        );
    }
}
