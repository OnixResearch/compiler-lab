//! Attach rustc self-profiles to a generated benchmark case.
//!
//! The uninstrumented compile and run stay separate from the diagnostic compile.
//! The lane retains raw `.mm_profdata` files and the pinned reader summary.
//! The report labels exclusive query self time, not scored wall-clock time.

use super::{CommonOptions, Outcome, Session, Toolchain, hash_file, process_passed};
use crate::case::generate;
use crate::process::{ProcessOutput, ProcessStatus};
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

const SCHEMA: u32 = 1;
const PROFILE: &str = "rust-self-profile-v1";
const EVENTS: &str = "default";
const TRUST: &str = concat!(
    "A pinned nightly produced raw rustc self-profiles and a pinned Measureme reader summarized exclusive query self time. ",
    "The result is a diagnostic compilation-cost attachment. ",
    "It is not the scored benchmark time, a stable-codegen qualification, or a proof."
);

#[derive(Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Select the nightly toolchain that supports -Zself-profile.
    #[arg(long, default_value = crate::PINNED_NIGHTLY)]
    pub profiling_toolchain: String,
    /// Select the pinned Measureme summarize executable.
    #[arg(long)]
    pub reader: PathBuf,
    /// Name the pinned reader release in the report.
    #[arg(long, default_value = "measureme-12.0.3")]
    pub reader_pin: String,
    #[arg(long, default_value_t = 1)]
    pub seed: u64,
    #[arg(long, default_value_t = 24, value_parser = clap::value_parser!(u32).range(3..=256))]
    pub size: u32,
    #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u8).range(0..=3))]
    pub optimization: u8,
    /// Replay retained profiles and summaries from this directory.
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
struct TopEntry {
    label: String,
    self_ns: u64,
    invocations: u64,
}

#[derive(Debug, Clone, Serialize)]
struct SummaryReport {
    entries: usize,
    unique_labels: usize,
    total_self_ns: u64,
    cache_hits: u64,
    cache_misses: u64,
    top: Vec<TopEntry>,
}

#[derive(Debug, Clone, Serialize)]
struct CellRecord {
    name: &'static str,
    optimization: u8,
    emit: &'static str,
    uninstrumented_compile: CommandRecord,
    uninstrumented_execute: Option<CommandRecord>,
    profiled_compile: Option<CommandRecord>,
    profiled_execute: Option<CommandRecord>,
    profiles: Vec<Artifact>,
    summary_file: Option<Artifact>,
    summary: Option<SummaryReport>,
    output_match: Option<bool>,
    detail: String,
}

#[derive(Debug, Clone, Serialize)]
struct Comparison {
    baseline: &'static str,
    heavier: &'static str,
    comparable: bool,
    entries_delta: i64,
    self_ns_delta: i64,
    top_labels_added: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
struct ReplayCell {
    name: String,
    profiles: usize,
    summary_match: bool,
}

#[derive(Debug, Clone, Serialize)]
struct ReplayReport {
    source: String,
    identities_match: bool,
    reader_replayed: bool,
    original_outcome: Option<Outcome>,
    cells: Vec<ReplayCell>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Identity {
    schema: u32,
    profile: String,
    toolchain: Toolchain,
    reader: Artifact,
    case: Artifact,
    source: Artifact,
    cells: BTreeMap<String, CellIdentity>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CellIdentity {
    profiles: Vec<Artifact>,
    summary: Option<Artifact>,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    profile: &'static str,
    outcome: Outcome,
    passed: bool,
    trust: &'static str,
    detail: String,
    toolchain: Option<Toolchain>,
    reader: Option<Artifact>,
    case: Option<Artifact>,
    source: Option<Artifact>,
    cells: Vec<CellRecord>,
    comparison: Option<Comparison>,
    replay: Option<ReplayReport>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Emit {
    Metadata,
    Link,
}

impl Emit {
    fn name(self) -> &'static str {
        match self {
            Self::Metadata => "metadata",
            Self::Link => "link",
        }
    }

    fn flag(self) -> &'static str {
        match self {
            Self::Metadata => "--emit=metadata",
            Self::Link => "--emit=link",
        }
    }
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
            detail: super::sentence(format!("The self-profile check failed: {error:#}")),
            toolchain: None,
            reader: None,
            case: None,
            source: None,
            cells: Vec::new(),
            comparison: None,
            replay: None,
        },
    };
    session.finish(&report, report.passed)
}

fn fresh(session: &mut Session, options: &Options) -> Result<Report> {
    let toolchain = Toolchain::resolve(session, &options.profiling_toolchain)?;
    if !supports_profiling(&toolchain.name, &toolchain.version) {
        return Ok(Report {
            schema: SCHEMA,
            profile: PROFILE,
            outcome: Outcome::Unsupported,
            passed: false,
            trust: TRUST,
            detail: super::sentence(format!(
                "The toolchain {} does not support -Zself-profile",
                toolchain.name
            )),
            toolchain: Some(toolchain),
            reader: None,
            case: None,
            source: None,
            cells: Vec::new(),
            comparison: None,
            replay: None,
        });
    }
    let reader_path = match fs::canonicalize(&options.reader) {
        Ok(path) if path.is_file() => path,
        Ok(path) => {
            return Ok(unsupported_report(
                &toolchain,
                super::sentence(format!(
                    "The pinned reader is not a file at {}",
                    path.display()
                )),
            ));
        }
        Err(_) => {
            return Ok(unsupported_report(
                &toolchain,
                super::sentence(format!(
                    "The pinned reader is absent at {}",
                    options.reader.display()
                )),
            ));
        }
    };
    let reader = artifact(session, &reader_path)?;
    let case = generate(options.seed, options.size as usize);
    ensure!(
        case.seed == options.seed,
        "The generated case seed differs from the request"
    );
    session.write("case.json", &case)?;
    let sources = session.root.join("sources");
    fs::create_dir_all(&sources)?;
    let source_path = sources.join("case.rs");
    fs::write(&source_path, case.to_rust())?;
    session.check_storage()?;
    let case_artifact = artifact(session, &session.root.join("case.json"))?;
    let source_artifact = artifact(session, &source_path)?;
    let mut cells = Vec::new();
    for emit in [Emit::Metadata, Emit::Link] {
        cells.push(run_cell(
            session,
            options,
            &toolchain,
            &reader_path,
            &source_path,
            emit,
        )?);
    }
    let comparison = comparison(&cells);
    let passed = cells.iter().all(cell_passed)
        && comparison
            .as_ref()
            .is_some_and(|comparison| comparison.comparable);
    let outcome = if passed {
        Outcome::Pass
    } else if cells
        .iter()
        .any(|cell| cell.has_status(ProcessStatus::Timeout))
    {
        Outcome::Timeout
    } else if cells
        .iter()
        .any(|cell| cell.has_status(ProcessStatus::StorageLimit))
    {
        Outcome::StorageLimit
    } else {
        Outcome::Fail
    };
    let detail = if passed {
        "The uninstrumented and profiled builds retained complete raw profiles and nonempty exclusive-time summaries.".to_owned()
    } else {
        cells
            .iter()
            .find(|cell| !cell_passed(cell))
            .map(|cell| cell.detail.clone())
            .unwrap_or_else(|| "The profile attachment is incomplete.".to_owned())
    };
    let identity = Identity {
        schema: SCHEMA,
        profile: PROFILE.to_owned(),
        toolchain: toolchain.clone(),
        reader,
        case: case_artifact.clone(),
        source: source_artifact.clone(),
        cells: cells
            .iter()
            .map(|cell| {
                (
                    cell.name.to_owned(),
                    CellIdentity {
                        profiles: cell.profiles.clone(),
                        summary: cell.summary_file.clone(),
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
        toolchain: Some(toolchain),
        reader: Some(identity.reader),
        case: Some(case_artifact),
        source: Some(source_artifact),
        cells,
        comparison,
        replay: None,
    })
}

fn run_cell(
    session: &mut Session,
    options: &Options,
    toolchain: &Toolchain,
    reader: &Path,
    source: &Path,
    emit: Emit,
) -> Result<CellRecord> {
    let uninstrumented_dir = session.root.join("uninstrumented").join(emit.name());
    let profiled_dir = session.root.join("profiled").join(emit.name());
    fs::create_dir_all(&uninstrumented_dir)?;
    fs::create_dir_all(&profiled_dir)?;
    let uninstrumented_compile = compile(
        session,
        toolchain,
        source,
        options.optimization,
        emit,
        &uninstrumented_dir,
        &format!("uninstrumented-{}", emit.name()),
        false,
    )?;
    let uninstrumented_execute =
        if emit == Emit::Link && process_passed(&uninstrumented_compile.process) {
            Some(execute(
                session,
                &uninstrumented_dir.join("fixture"),
                &format!("uninstrumented-{}-execute", emit.name()),
            )?)
        } else {
            None
        };
    let profiled_compile = compile(
        session,
        toolchain,
        source,
        options.optimization,
        emit,
        &profiled_dir,
        &format!("profiled-{}", emit.name()),
        true,
    )?;
    let profiled_execute = if emit == Emit::Link && process_passed(&profiled_compile.process) {
        Some(execute(
            session,
            &profiled_dir.join("fixture"),
            &format!("profiled-{}-execute", emit.name()),
        )?)
    } else {
        None
    };
    let mut profiles = Vec::new();
    let mut summary_file = None;
    let mut summary = None;
    let mut detail = String::new();
    if process_passed(&profiled_compile.process) {
        let files = profile_files(&profiled_dir)?;
        ensure!(
            !files.is_empty(),
            "The profiled build wrote no .mm_profdata file in {}",
            profiled_dir.display()
        );
        ensure!(
            files.len() == 1,
            "The profiled build wrote {} profile files, and this profile supports one",
            files.len()
        );
        let profile = &files[0];
        profiles.push(artifact(session, profile)?);
        let before = json_files(&profiled_dir)?;
        let name = profile
            .file_name()
            .context("The profile file has no name")?
            .to_string_lossy()
            .into_owned();
        let mut command = std::process::Command::new(reader);
        command
            .arg("summarize")
            .arg("--json")
            .arg(&name)
            .current_dir(&profiled_dir);
        let reader_record = run_command(session, &format!("reader-{}", emit.name()), &mut command)?;
        let after = json_files(&profiled_dir)?;
        let new: Vec<&PathBuf> = after.difference(&before).collect();
        ensure!(
            new.len() == 1,
            "The reader wrote {} new JSON files in {}",
            new.len(),
            profiled_dir.display()
        );
        let summary_path = new[0];
        let bytes = fs::read(summary_path)
            .with_context(|| format!("Read the summary at {}", summary_path.display()))?;
        summary = Some(parse_summary(&bytes)?);
        summary_file = Some(artifact(session, summary_path)?);
        if !process_passed(&reader_record.process) {
            detail = super::sentence(format!("The pinned reader failed at {}", emit.name()));
            summary = None;
        }
    } else {
        detail = super::sentence(format!("The profiled {} compile failed", emit.name()));
    }
    let output_match = match (&uninstrumented_execute, &profiled_execute) {
        (Some(left), Some(right)) => Some(
            left.process.status == ProcessStatus::Success
                && right.process.status == ProcessStatus::Success
                && left.process.stdout == right.process.stdout
                && left.process.exit_code == right.process.exit_code,
        ),
        _ => None,
    };
    if emit == Emit::Link && output_match == Some(false) && detail.is_empty() {
        detail = "The profiled build changed the program output.".to_owned();
    }
    if summary.is_none() && detail.is_empty() {
        detail = "The profile summary is absent.".to_owned();
    }
    Ok(CellRecord {
        name: emit.name(),
        optimization: options.optimization,
        emit: emit.name(),
        uninstrumented_compile,
        uninstrumented_execute,
        profiled_compile: Some(profiled_compile),
        profiled_execute,
        profiles,
        summary_file,
        summary,
        output_match,
        detail,
    })
}

#[allow(clippy::too_many_arguments)]
fn compile(
    session: &mut Session,
    toolchain: &Toolchain,
    source: &Path,
    optimization: u8,
    emit: Emit,
    directory: &Path,
    label: &str,
    profile: bool,
) -> Result<CommandRecord> {
    let mut command = toolchain.rustc_command();
    command
        .arg("--edition=2021")
        .arg(format!("-Copt-level={optimization}"))
        .arg(emit.flag());
    if profile {
        command
            .arg("-Zself-profile")
            .arg(format!("-Zself-profile-events={EVENTS}"));
    }
    if emit == Emit::Link {
        command.arg("-o").arg(directory.join("fixture"));
    } else {
        command.arg("--out-dir").arg(directory);
    }
    command.arg(source).current_dir(directory);
    run_command(session, label, &mut command)
}

fn execute(session: &mut Session, binary: &Path, label: &str) -> Result<CommandRecord> {
    let mut command = std::process::Command::new(binary);
    run_command(session, label, &mut command)
}

fn run_command(
    session: &mut Session,
    label: &str,
    command: &mut std::process::Command,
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

fn cell_passed(cell: &CellRecord) -> bool {
    process_passed(&cell.uninstrumented_compile.process)
        && cell
            .profiled_compile
            .as_ref()
            .is_some_and(|record| process_passed(&record.process))
        && !cell.profiles.is_empty()
        && cell.summary.is_some()
        && (cell.emit == Emit::Metadata.name() || cell.output_match == Some(true))
}

impl CellRecord {
    fn has_status(&self, status: ProcessStatus) -> bool {
        self.uninstrumented_compile.process.status == status
            || self
                .uninstrumented_execute
                .as_ref()
                .is_some_and(|record| record.process.status == status)
            || self
                .profiled_compile
                .as_ref()
                .is_some_and(|record| record.process.status == status)
            || self
                .profiled_execute
                .as_ref()
                .is_some_and(|record| record.process.status == status)
    }
}

fn comparison(cells: &[CellRecord]) -> Option<Comparison> {
    let metadata = cells
        .iter()
        .find(|cell| cell.name == Emit::Metadata.name())?;
    let link = cells.iter().find(|cell| cell.name == Emit::Link.name())?;
    let left = metadata.summary.as_ref()?;
    let right = link.summary.as_ref()?;
    let left_labels: BTreeSet<&str> = left.top.iter().map(|entry| entry.label.as_str()).collect();
    let right_labels: BTreeSet<&str> = right.top.iter().map(|entry| entry.label.as_str()).collect();
    let top_labels_added = right_labels
        .difference(&left_labels)
        .map(|label| (*label).to_owned())
        .collect();
    let self_ns_delta = i128::from(right.total_self_ns) - i128::from(left.total_self_ns);
    Some(Comparison {
        baseline: Emit::Metadata.name(),
        heavier: Emit::Link.name(),
        comparable: metadata.optimization == link.optimization,
        entries_delta: right.entries as i64 - left.entries as i64,
        self_ns_delta: self_ns_delta.clamp(i64::MIN as i128, i64::MAX as i128) as i64,
        top_labels_added,
    })
}

fn supports_profiling(name: &str, version: &str) -> bool {
    name.starts_with("nightly") || version.contains("-nightly") || version.contains("-dev")
}

fn unsupported_report(toolchain: &Toolchain, detail: String) -> Report {
    Report {
        schema: SCHEMA,
        profile: PROFILE,
        outcome: Outcome::Unsupported,
        passed: false,
        trust: TRUST,
        detail,
        toolchain: Some(toolchain.clone()),
        reader: None,
        case: None,
        source: None,
        cells: Vec::new(),
        comparison: None,
        replay: None,
    }
}

fn profile_files(directory: &Path) -> Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = fs::read_dir(directory)?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "mm_profdata")
        })
        .collect();
    files.sort();
    Ok(files)
}

fn json_files(directory: &Path) -> Result<BTreeSet<PathBuf>> {
    Ok(fs::read_dir(directory)?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect())
}

#[derive(Debug, Deserialize)]
struct ReaderSummary {
    query_data: Vec<ReaderQuery>,
}

#[derive(Debug, Deserialize)]
struct ReaderQuery {
    label: String,
    self_time: ReaderTime,
    #[serde(default)]
    invocation_count: u64,
    #[serde(default)]
    number_of_cache_hits: u64,
    #[serde(default)]
    number_of_cache_misses: u64,
}

#[derive(Debug, Deserialize)]
struct ReaderTime {
    secs: u64,
    nanos: u32,
}

fn parse_summary(bytes: &[u8]) -> Result<SummaryReport> {
    let summary: ReaderSummary =
        serde_json::from_slice(bytes).context("The reader summary does not decode")?;
    ensure!(
        !summary.query_data.is_empty(),
        "The reader summary has no query data"
    );
    let entries = summary.query_data.len();
    let mut total_self_ns = 0u64;
    let mut cache_hits = 0u64;
    let mut cache_misses = 0u64;
    let mut labels = BTreeSet::new();
    let mut top = Vec::new();
    for query in summary.query_data {
        ensure!(
            query.self_time.nanos < 1_000_000_000,
            "The reader summary has an invalid nanosecond field"
        );
        let self_ns = query
            .self_time
            .secs
            .checked_mul(1_000_000_000)
            .and_then(|value| value.checked_add(query.self_time.nanos as u64))
            .context("The reader self time is too large")?;
        total_self_ns = total_self_ns.saturating_add(self_ns);
        cache_hits = cache_hits.saturating_add(query.number_of_cache_hits);
        cache_misses = cache_misses.saturating_add(query.number_of_cache_misses);
        labels.insert(query.label.clone());
        top.push(TopEntry {
            label: query.label,
            self_ns,
            invocations: query.invocation_count,
        });
    }
    top.sort_by(|left, right| {
        right
            .self_ns
            .cmp(&left.self_ns)
            .then_with(|| left.label.cmp(&right.label))
    });
    top.truncate(5);
    Ok(SummaryReport {
        entries,
        unique_labels: labels.len(),
        total_self_ns,
        cache_hits,
        cache_misses,
        top,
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

fn replay(session: &mut Session, options: &Options, source: &Path) -> Result<Report> {
    let identity_path = source.join("identity.json");
    let identity: Identity =
        serde_json::from_slice(&fs::read(&identity_path).with_context(|| {
            format!("Read the retained identity at {}", identity_path.display())
        })?)
        .context("The retained identity does not decode")?;
    ensure!(
        identity.schema == SCHEMA && identity.profile == PROFILE,
        "The retained identity is not a {PROFILE} schema {SCHEMA} identity"
    );
    let toolchain = Toolchain::resolve(session, &options.profiling_toolchain)?;
    ensure!(
        toolchain.rustc_blake3 == identity.toolchain.rustc_blake3
            && toolchain.name == identity.toolchain.name,
        "The replay toolchain differs from the retained toolchain"
    );
    let reader_path = fs::canonicalize(&options.reader).with_context(|| {
        format!(
            "The pinned reader is absent at {}",
            options.reader.display()
        )
    })?;
    let reader = artifact(session, &reader_path)?;
    ensure!(
        reader.blake3 == identity.reader.blake3,
        "The replay reader differs from the retained reader"
    );
    let mut cells = Vec::new();
    let mut all_match = matches(source, &identity.case) && matches(source, &identity.source);
    for (name, cell) in &identity.cells {
        let mut summary_match = true;
        for profile in &cell.profiles {
            if !matches(source, profile) {
                summary_match = false;
                all_match = false;
                continue;
            }
            let path = source.join(&profile.path);
            let copy = session.root.join("replay").join(name);
            fs::create_dir_all(&copy)?;
            let target = copy.join(path.file_name().context("The profile has no file name")?);
            fs::copy(&path, &target)?;
            let mut command = std::process::Command::new(&reader_path);
            command
                .arg("summarize")
                .arg("--json")
                .arg(target.file_name().context("The profile has no name")?)
                .current_dir(&copy);
            let result = session.run(&format!("replay-reader-{name}"), &mut command)?;
            if !process_passed(&result) {
                summary_match = false;
                all_match = false;
                continue;
            }
            let summary_path = target.with_extension("json");
            let observed_summary = fs::read(&summary_path).ok();
            let retained_summary = cell
                .summary
                .as_ref()
                .and_then(|artifact| fs::read(source.join(&artifact.path)).ok());
            if observed_summary != retained_summary {
                summary_match = false;
                all_match = false;
            }
        }
        if let Some(summary) = &cell.summary
            && !matches(source, summary)
        {
            summary_match = false;
            all_match = false;
        }
        cells.push(ReplayCell {
            name: name.clone(),
            profiles: cell.profiles.len(),
            summary_match,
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
    let passed = all_match && original_passed && !identity.cells.is_empty();
    let detail = if passed {
        "The retained profiles, summaries, reader, and toolchain match the replay.".to_owned()
    } else if !all_match {
        "A retained profile or summary differs from the replay.".to_owned()
    } else {
        "The retained report did not pass, so the replay does not pass.".to_owned()
    };
    Ok(Report {
        schema: SCHEMA,
        profile: PROFILE,
        outcome: if passed { Outcome::Pass } else { Outcome::Fail },
        passed,
        trust: TRUST,
        detail,
        toolchain: Some(toolchain),
        reader: Some(reader),
        case: Some(identity.case),
        source: Some(identity.source),
        cells: Vec::new(),
        comparison: None,
        replay: Some(ReplayReport {
            source: source.display().to_string(),
            identities_match: all_match,
            reader_replayed: true,
            original_outcome,
            cells,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nightly_name_supports_profiling() {
        assert!(supports_profiling("nightly-2026-10-19", "1.101.0-nightly"));
        assert!(!supports_profiling("1.99.0", "1.99.0"));
    }

    #[test]
    fn the_reader_summary_uses_exclusive_self_time() {
        let text = br#"{
            "query_data": [
                {"label": "a", "self_time": {"secs": 1, "nanos": 2}, "invocation_count": 3, "number_of_cache_hits": 4, "number_of_cache_misses": 5},
                {"label": "b", "self_time": {"secs": 0, "nanos": 7}, "invocation_count": 1, "number_of_cache_hits": 0, "number_of_cache_misses": 1}
            ],
            "total_time": {"secs": 9, "nanos": 9}
        }"#;
        let summary = parse_summary(text).expect("The summary decodes");
        assert_eq!(summary.unique_labels, 2);
        assert_eq!(summary.total_self_ns, 1_000_000_009);
        assert_eq!(summary.top[0].label, "a");
        assert_eq!(summary.cache_hits, 4);
        assert_eq!(summary.cache_misses, 6);
    }

    #[test]
    fn an_empty_reader_summary_is_rejected() {
        assert!(parse_summary(br#"{"query_data": []}"#).is_err());
    }

    #[test]
    fn profile_discovery_ignores_other_files() {
        let root = std::env::temp_dir().join(format!("self-profile-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("The test directory exists");
        fs::write(root.join("case.mm_profdata"), b"profile").expect("The profile writes");
        fs::write(root.join("case.json"), b"summary").expect("The summary writes");
        assert_eq!(profile_files(&root).expect("The directory reads").len(), 1);
        fs::remove_dir_all(&root).ok();
    }
}
