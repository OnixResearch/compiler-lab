use super::{
    Backend, CommonOptions, Compiler, CompilerOptions, Outcome, Session, ast_grep, hash_file,
    process_passed, safe_relative,
};
use crate::process::{ProcessOutput, ProcessStatus};
use crate::rust_backend::UnavailableTool;
use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

#[derive(Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    #[command(flatten)]
    pub compiler: CompilerOptions,
    /// Use a JSON manifest instead of the built-in workspace.
    #[arg(long)]
    pub manifest: Option<PathBuf>,
    /// Allow HTTPS Git acquisition at exact commit identities.
    #[arg(long)]
    pub allow_git: bool,
    /// ast-grep executable for a source-feature profile.
    #[arg(long)]
    pub ast_grep: Option<PathBuf>,
    /// Select only projects that declare every named source feature.
    #[arg(long = "require-feature", value_delimiter = ',')]
    pub require_features: Vec<String>,
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u8).range(0..=3))]
    pub optimization: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub projects: Vec<Project>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub name: String,
    pub origin: String,
    pub source: Source,
    pub license: String,
    pub cargo_lock: PathBuf,
    pub cargo_lock_blake3: String,
    pub manifest: PathBuf,
    pub dependency_edit: Option<DependencyEdit>,
    #[serde(default)]
    pub feature_profile: Option<FeatureProfile>,
    pub expected_reference: ExpectedReference,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Source {
    Snapshot {
        path: PathBuf,
        blake3: String,
    },
    Git {
        url: String,
        revision: String,
        blake3: String,
    },
}

impl Source {
    fn identity(&self) -> &str {
        match self {
            Self::Snapshot { blake3, .. } | Self::Git { blake3, .. } => blake3,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DependencyEdit {
    pub path: PathBuf,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeatureProfile {
    pub name: String,
    pub rules: PathBuf,
    pub requires: Vec<String>,
    #[serde(default = "default_max_files")]
    pub max_files: usize,
    #[serde(default = "default_max_matches")]
    pub max_matches: usize,
    pub edit: Option<StructuralEdit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StructuralEdit {
    pub rule: String,
    #[serde(default)]
    pub path: Option<PathBuf>,
}

fn default_max_files() -> usize {
    2048
}

fn default_max_matches() -> usize {
    4096
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExpectedReference {
    Success,
    Failure,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum FailureKind {
    CompilerOrProject,
    MissingNativeDependency,
    UnsupportedFeature,
    ResourceOrHarness,
}

#[derive(Debug, Serialize)]
struct Stage {
    phase: String,
    compiler: String,
    stage: String,
    outcome: Outcome,
    failure_kind: Option<FailureKind>,
    process: Option<ProcessOutput>,
    error: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Verdict {
    Pass,
    ReferenceInvalid,
    CandidateRegression,
    MissingNativeDependency,
    UnsupportedFeature,
    ResourceOrHarness,
}

#[derive(Serialize)]
struct ProjectReport {
    project: Project,
    snapshots: Vec<SnapshotIdentity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    features: Option<FeatureRecord>,
    stages: Vec<Stage>,
    verdict: Verdict,
    outcome: Outcome,
    error: Option<String>,
}

#[derive(Serialize)]
struct SnapshotIdentity {
    phase: String,
    path: PathBuf,
    blake3: String,
    cargo_lock_blake3: String,
    files: Vec<FileIdentity>,
}

#[derive(Serialize)]
struct FileIdentity {
    path: String,
    bytes: u64,
    executable: bool,
    blake3: String,
}

#[derive(Serialize)]
struct FeatureRecord {
    profile: String,
    source_blake3: String,
    engine: EngineIdentity,
    rules: Vec<RuleRecord>,
    requirements: Vec<RequirementRecord>,
    matched_files: usize,
    total_matches: usize,
    max_files: usize,
    max_matches: usize,
    truncated: bool,
    matches: Vec<FeatureMatch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    edit: Option<StructuralEditRecord>,
    outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

#[derive(Serialize)]
struct EngineIdentity {
    path: PathBuf,
    version: String,
    blake3: String,
}

#[derive(Serialize)]
struct RuleRecord {
    id: String,
    language: String,
    path: PathBuf,
    blake3: String,
}

#[derive(Serialize)]
struct RequirementRecord {
    rule: String,
    matches: usize,
    status: String,
}

#[derive(Clone, Serialize)]
struct FeatureMatch {
    rule: String,
    path: String,
    start: usize,
    end: usize,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    replacement: Option<String>,
}

#[derive(Serialize)]
struct StructuralEditRecord {
    rule: String,
    path: String,
    start: usize,
    end: usize,
    before: String,
    after: String,
    before_blake3: String,
    after_blake3: String,
}

struct FeatureScan {
    record: FeatureRecord,
    edit: Option<StructuralCandidate>,
}

#[derive(Debug)]
struct StructuralCandidate {
    rule: String,
    path: PathBuf,
    start: usize,
    end: usize,
    before: String,
    after: String,
}

pub fn run(options: Options) -> Result<bool> {
    let captured = resolve_manifest_argument(options.manifest.as_deref())?;
    if !options.allow_git
        && let Some(captured) = &captured
        && let Some(project) = captured
            .manifest
            .projects
            .iter()
            .find(|project| matches!(&project.source, Source::Git { .. }))
    {
        anyhow::bail!(
            "The corpus project {} needs --allow-git for its git source",
            project.name
        );
    }
    let mut requested = BTreeSet::new();
    for feature in &options.require_features {
        ensure!(
            !feature.trim().is_empty(),
            "A required feature name is empty"
        );
        ensure!(
            requested.insert(feature),
            "The required feature {feature} repeats"
        );
    }
    let mut session = options.common.session()?;
    let mut reports = Vec::new();
    let result = execute(&options, captured, &mut session, &mut reports);
    let result_error = result.as_ref().err();
    let error = result_error.map(|error| format!("{error:#}"));
    let passed = result.is_ok()
        && !reports.is_empty()
        && reports.iter().all(|report| report.outcome == Outcome::Pass);
    let outcome = if passed {
        Outcome::Pass
    } else if let Some(error) = result_error {
        Outcome::from_error(error)
    } else {
        reports
            .iter()
            .map(|report| report.outcome)
            .find(|outcome| *outcome != Outcome::Pass)
            .unwrap_or(Outcome::Unverified)
    };
    let detail = error
        .or_else(|| failing_project_detail(&reports))
        .or_else(|| passing_detail(&reports))
        .or_else(|| {
            reports.is_empty().then(|| {
                super::sentence(format!(
                    "No corpus project declares every requested feature: {}.",
                    requested
                        .iter()
                        .map(|feature| feature.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            })
        });
    session.finish(&serde_json::json!({
        "schema": 1,
        "request": {
            "manifest": options.manifest,
            "allow_git": options.allow_git,
            "ast_grep": options.ast_grep,
            "require_features": options.require_features,
            "toolchain": options.common.toolchain,
            "compiler": options.compiler,
            "optimization": options.optimization,
            "timeout_ms": options.common.timeout_ms,
            "max_storage_mib": options.common.max_storage_mib,
            "min_free_mib": options.common.min_free_mib,
        },
        "identity_scheme": "BLAKE3 corpus tree v1. Exclude root .git and target. Sort UTF-8 file paths. Hash domain, path length, path, executable bit, length, and raw BLAKE3 file hash. Integers use little-endian u64.",
        "test_scope": "Cargo workspace and all targets. No integer-model oracle. No doctests.",
        "projects": reports,
        "outcome": outcome,
        "detail": detail,
        "setup_outcome": result.as_ref().err().map(Outcome::from_error),
    }), passed)
}

/// Name the project count that passed, so a pass is not bare.
fn passing_detail(reports: &[ProjectReport]) -> Option<String> {
    let Some(first) = reports.first() else {
        return None;
    };
    if reports.len() == 1 {
        return Some(format!("The corpus project {} passed.", first.project.name));
    }
    Some(format!(
        "Every one of the {} corpus projects passed.",
        reports.len()
    ))
}

/// Name the first project that did not pass, so a refusal is not bare.
fn failing_project_detail(reports: &[ProjectReport]) -> Option<String> {
    let report = reports
        .iter()
        .find(|report| report.outcome != Outcome::Pass)?;
    Some(super::sentence(match &report.error {
        Some(error) => format!(
            "Project {} reported {}: {error}",
            report.project.name,
            report.outcome.label()
        ),
        None => format!(
            "Project {} reported {}",
            report.project.name,
            report.outcome.label()
        ),
    }))
}

#[derive(Debug)]
struct CapturedManifest {
    bytes: Vec<u8>,
    manifest: Manifest,
    base: PathBuf,
}

/// An absent or unreadable manifest is an invalid input, not an unavailable tool.
fn resolve_manifest_argument(
    manifest: Option<&std::path::Path>,
) -> Result<Option<CapturedManifest>> {
    let Some(requested) = manifest else {
        return Ok(None);
    };
    let path = fs::canonicalize(requested).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            anyhow::anyhow!("The corpus manifest is absent at {}", requested.display())
        } else {
            anyhow::Error::new(error).context(format!(
                "The corpus manifest is unreadable at {}",
                requested.display()
            ))
        }
    })?;
    let bytes = fs::read(&path).with_context(|| {
        format!(
            "The corpus manifest is unreadable at {}",
            requested.display()
        )
    })?;
    let manifest: Manifest = serde_json::from_slice(&bytes).with_context(|| {
        format!(
            "The corpus manifest does not decode at {}",
            requested.display()
        )
    })?;
    validate_manifest(&manifest).with_context(|| {
        format!(
            "The corpus manifest at {} fails validation",
            requested.display()
        )
    })?;
    let base = path
        .parent()
        .context("The manifest has no parent")?
        .to_path_buf();
    Ok(Some(CapturedManifest {
        bytes,
        manifest,
        base,
    }))
}

/// An empty request selects every project. Otherwise the profile must declare all names.
fn declares_features(project: &Project, requested: &[String]) -> bool {
    requested.is_empty()
        || project.feature_profile.as_ref().is_some_and(|profile| {
            requested
                .iter()
                .all(|feature| profile.requires.contains(feature))
        })
}

fn execute(
    options: &Options,
    captured: Option<CapturedManifest>,
    session: &mut Session,
    reports: &mut Vec<ProjectReport>,
) -> Result<()> {
    let (manifest, base) = load_manifest(captured, session)?;
    validate_manifest(&manifest)?;
    session.write("corpus-manifest.json", &manifest)?;
    for project in manifest.projects {
        if !declares_features(&project, &options.require_features) {
            continue;
        }
        let mut report = ProjectReport {
            project,
            snapshots: Vec::new(),
            features: None,
            stages: Vec::new(),
            verdict: Verdict::ResourceOrHarness,
            outcome: Outcome::Unverified,
            error: None,
        };
        if let Err(error) = prepare_project(options, session, &base, &mut report) {
            report.outcome = Outcome::from_error(&error);
            report.error = Some(format!("{error:#}"));
        }
        session.write(
            &format!("projects/{}/result.json", report.project.name),
            &report,
        )?;
        reports.push(report);
    }
    let reference_options = CompilerOptions {
        backend: Backend::Rustc,
        gcc_backend: None,
        gcc_sysroot: None,
        gcc_library: None,
    };
    let reference = Compiler::resolve(session, &options.common.toolchain, &reference_options)?;
    // Preserve this identity before candidate resolution writes compiler.json.
    preserve_compiler(session, &reference, options.optimization, "reference")?;
    let candidate = Compiler::resolve(session, &options.common.toolchain, &options.compiler)?;
    preserve_compiler(session, &candidate, options.optimization, "candidate")?;
    for report in reports.iter_mut().filter(|report| report.error.is_none()) {
        if let Err(error) = execute_project(options, session, &reference, &candidate, report) {
            report.outcome = Outcome::from_error(&error);
            report.error = Some(format!("{error:#}"));
        }
        session.write(
            &format!("projects/{}/result.json", report.project.name),
            report,
        )?;
    }
    Ok(())
}

fn load_manifest(
    captured: Option<CapturedManifest>,
    session: &Session,
) -> Result<(Manifest, PathBuf)> {
    if let Some(CapturedManifest {
        bytes,
        manifest,
        base,
    }) = captured
    {
        fs::write(session.root.join("input-manifest.json"), bytes)?;
        Ok((manifest, base))
    } else {
        built_in_manifest(session)
    }
}

fn built_in_manifest(session: &Session) -> Result<(Manifest, PathBuf)> {
    let base = session.root.join("built-in-input");
    let files = [
        (
            "Cargo.toml",
            include_str!("corpus_fixtures/workspace/Cargo.toml"),
        ),
        (
            "Cargo.lock",
            include_str!("corpus_fixtures/workspace/Cargo.lock"),
        ),
        (
            "answer/Cargo.toml",
            include_str!("corpus_fixtures/workspace/answer/Cargo.toml"),
        ),
        (
            "answer/src/lib.rs",
            include_str!("corpus_fixtures/workspace/answer/src/lib.rs"),
        ),
        (
            "consumer/Cargo.toml",
            include_str!("corpus_fixtures/workspace/consumer/Cargo.toml"),
        ),
        (
            "consumer/src/main.rs",
            include_str!("corpus_fixtures/workspace/consumer/src/main.rs"),
        ),
    ];
    for (name, contents) in files {
        let path = base.join("workspace").join(name);
        fs::create_dir_all(path.parent().context("The fixture has no parent")?)?;
        fs::write(path, contents)?;
    }
    Ok((
        serde_json::from_str(include_str!("corpus_fixtures/manifest.json"))?,
        base,
    ))
}

fn validate_manifest(manifest: &Manifest) -> Result<()> {
    ensure!(
        manifest.schema == 1,
        "The corpus manifest holds schema {}, not 1",
        manifest.schema
    );
    ensure!(!manifest.projects.is_empty(), "The corpus has no projects");
    let mut names = BTreeSet::new();
    for project in &manifest.projects {
        ensure!(
            !project.name.is_empty()
                && project
                    .name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'),
            "The project name {} is invalid",
            project.name
        );
        ensure!(
            names.insert(&project.name),
            "The project name {} repeats",
            project.name
        );
        ensure!(
            !project.origin.trim().is_empty(),
            "The project {} has an empty source origin",
            project.name
        );
        ensure!(
            !project.license.trim().is_empty(),
            "The project {} has an empty license",
            project.name
        );
        require_digest(project.source.identity())?;
        require_digest(&project.cargo_lock_blake3)?;
        safe_relative(&project.manifest)?;
        safe_relative(&project.cargo_lock)?;
        ensure!(
            project
                .manifest
                .file_name()
                .is_some_and(|name| name == "Cargo.toml"),
            "The project manifest {} must be Cargo.toml",
            project.manifest.display()
        );
        ensure!(
            project
                .cargo_lock
                .file_name()
                .is_some_and(|name| name == "Cargo.lock"),
            "The lock identity {} must name Cargo.lock",
            project.cargo_lock.display()
        );
        match &project.source {
            Source::Snapshot { path, .. } => {
                ensure!(
                    !path.as_os_str().is_empty(),
                    "The project {} has an empty snapshot path",
                    project.name
                );
                ensure!(
                    !path
                        .components()
                        .any(|part| matches!(part, Component::ParentDir)),
                    "The project {} has a snapshot path {} with parent traversal",
                    project.name,
                    path.display()
                );
            }
            Source::Git { url, revision, .. } => {
                ensure!(
                    url.starts_with("https://") && !url.chars().any(char::is_control),
                    "The git URL {url} is not an HTTPS URL"
                );
                ensure!(
                    matches!(revision.len(), 40 | 64)
                        && revision.bytes().all(|byte| byte.is_ascii_hexdigit()),
                    "The git revision {revision} is not a full commit identity"
                );
            }
        }
        if let Some(edit) = &project.dependency_edit {
            safe_relative(&edit.path)?;
            ensure!(
                !edit.before.is_empty() && edit.before != edit.after,
                "The dependency edit {} has no change",
                edit.path.display()
            );
            ensure!(
                edit.path != project.cargo_lock && edit.path != project.manifest,
                "The dependency edit {} cannot change the root manifest or lock",
                edit.path.display()
            );
        }
        if let Some(profile) = &project.feature_profile {
            ensure!(
                !profile.name.trim().is_empty(),
                "The project {} has an empty feature profile name",
                project.name
            );
            safe_relative(&profile.rules)?;
            ensure!(
                !profile.rules.as_os_str().is_empty(),
                "The project {} has an empty feature rule path",
                project.name
            );
            ensure!(
                !profile.requires.is_empty(),
                "The project {} has no required feature",
                project.name
            );
            let mut required = BTreeSet::new();
            for rule in &profile.requires {
                ensure!(
                    !rule.trim().is_empty(),
                    "The project {} has an empty required feature",
                    project.name
                );
                ensure!(
                    required.insert(rule),
                    "The project {} repeats the required feature {rule}",
                    project.name
                );
            }
            ensure!(
                (1..=65_536).contains(&profile.max_files),
                "The project {} feature file budget is outside 1..=65536",
                project.name
            );
            ensure!(
                (1..=1_000_000).contains(&profile.max_matches),
                "The project {} feature match budget is outside 1..=1000000",
                project.name
            );
            ensure!(
                project.dependency_edit.is_none(),
                "The project {} has a literal and a structural dependency edit",
                project.name
            );
            if let Some(edit) = &profile.edit {
                ensure!(
                    !edit.rule.trim().is_empty(),
                    "The project {} has an empty structural edit rule",
                    project.name
                );
                if let Some(path) = &edit.path {
                    safe_relative(path)?;
                    ensure!(
                        path.extension().and_then(|value| value.to_str()) == Some("rs"),
                        "The structural edit {} must name a Rust source file",
                        path.display()
                    );
                    ensure!(
                        path != &project.cargo_lock && path != &project.manifest,
                        "The structural edit {} cannot change the root manifest or lock",
                        path.display()
                    );
                }
            }
        }
    }
    Ok(())
}

fn require_digest(value: &str) -> Result<()> {
    ensure!(
        value.len() == 64
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "The BLAKE3 identity {value} does not hold 64 lower-case hexadecimal digits"
    );
    Ok(())
}

fn prepare_project(
    options: &Options,
    session: &mut Session,
    base: &Path,
    report: &mut ProjectReport,
) -> Result<()> {
    let root = session.root.join("projects").join(&report.project.name);
    fs::create_dir_all(&root)?;
    let source = match &report.project.source {
        Source::Snapshot { path, .. } => base.join(path),
        Source::Git { url, revision, .. } => {
            ensure!(
                options.allow_git,
                "The git source for {} needs --allow-git",
                report.project.name
            );
            acquire_git(
                session,
                &root.join("acquired"),
                url,
                revision,
                &report.project.name,
            )?
        }
    };
    reject_symlink_ancestors(&source)?;
    let original = root.join("snapshots/original");
    copy_snapshot(session, &source, &original)?;
    let identity = inspect_snapshot(&original, &report.project, "original")?;
    let identity_matches = identity.blake3 == report.project.source.identity();
    let lock_matches = identity.cargo_lock_blake3 == report.project.cargo_lock_blake3;
    let stored_source = identity.blake3.clone();
    let stored_lock = identity.cargo_lock_blake3.clone();
    report.snapshots.push(identity);
    ensure!(
        identity_matches,
        "The source content holds {stored_source}, not {}",
        report.project.source.identity()
    );
    ensure!(
        lock_matches,
        "The Cargo.lock content holds {stored_lock}, not {}",
        report.project.cargo_lock_blake3
    );
    validate_cargo_paths(&original)?;
    let mut feature_scan = None;
    if report.project.feature_profile.is_some() {
        let scan = scan_features(
            options,
            session,
            base,
            &original,
            &stored_source,
            &report.project,
        )?;
        if scan.record.outcome != Outcome::Pass {
            report.outcome = scan.record.outcome;
            report.error = scan.record.detail.clone();
            report.features = Some(scan.record);
            return Ok(());
        }
        feature_scan = Some(scan);
    }
    if let Some(edit) = &report.project.dependency_edit {
        let edited = root.join("snapshots/dependency-edit");
        copy_snapshot(session, &original, &edited)?;
        apply_edit(&edited, edit)?;
        validate_cargo_paths(&edited)?;
        let identity = inspect_snapshot(&edited, &report.project, "dependency-edit")?;
        ensure!(
            identity.cargo_lock_blake3 == report.project.cargo_lock_blake3,
            "The dependency edit changed Cargo.lock"
        );
        report.snapshots.push(identity);
    }
    if let Some(scan) = feature_scan {
        let candidate = scan.edit;
        report.features = Some(scan.record);
        if let Some(candidate) = candidate {
            let (identity, edit) = materialize_structural_edit(
                session,
                &original,
                &report.project,
                &stored_source,
                candidate,
            )?;
            if let Some(features) = report.features.as_mut() {
                features.edit = Some(edit);
            }
            report.snapshots.push(identity);
        }
    }
    Ok(())
}

fn execute_project(
    options: &Options,
    session: &mut Session,
    reference: &Compiler,
    candidate: &Compiler,
    report: &mut ProjectReport,
) -> Result<()> {
    let root = session.root.join("projects").join(&report.project.name);
    for snapshot in &report.snapshots {
        let phase = &snapshot.phase;
        let snapshot = &snapshot.path;
        for (name, compiler) in [("reference", reference), ("candidate", candidate)] {
            let work = root.join("work").join(name).join(phase);
            // Reuse each compiler's target directory after the dependency edit.
            copy_snapshot(session, snapshot, &work)?;
            verify_workspace(session, compiler, &work, &report.project, phase, name)?;
            for stage in ["check", "build", "test"] {
                let label = format!("{}-{phase}-{name}-{stage}", report.project.name);
                let result = (|| -> Result<ProcessOutput> {
                    let mut command = cargo_command(compiler, options.optimization)?;
                    command
                        .current_dir(&work)
                        .arg(stage)
                        .args([
                            "--locked",
                            "--workspace",
                            "--all-targets",
                            "--manifest-path",
                        ])
                        .arg(work.join(&report.project.manifest))
                        .arg("--target")
                        .arg(&compiler.toolchain.host)
                        .arg("--target-dir")
                        .arg(root.join("targets").join(name))
                        .env("CARGO_HOME", session.root.join("cargo-home"))
                        .env("CARGO_BUILD_JOBS", "1")
                        .env("RUSTC_WRAPPER", "")
                        .env("RUSTC_WORKSPACE_WRAPPER", "")
                        .env("CARGO_BUILD_RUSTC_WRAPPER", "")
                        .env("CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER", "");
                    session.run(&label, &mut command)
                })();
                report.stages.push(stage_result(phase, name, stage, result));
            }
        }
    }
    let structural_edit = report
        .features
        .as_ref()
        .is_some_and(|features| features.edit.is_some());
    report.verdict = classify(
        report.project.expected_reference,
        report.project.dependency_edit.is_some() || structural_edit,
        &report.stages,
    );
    report.outcome = match report.verdict {
        Verdict::Pass => Outcome::Pass,
        Verdict::MissingNativeDependency => Outcome::Unavailable,
        Verdict::UnsupportedFeature => Outcome::Unsupported,
        Verdict::ResourceOrHarness => report
            .stages
            .iter()
            .find(|stage| {
                matches!(
                    stage.outcome,
                    Outcome::Timeout
                        | Outcome::StorageLimit
                        | Outcome::HarnessError
                        | Outcome::Unavailable
                )
            })
            .map_or(Outcome::HarnessError, |stage| stage.outcome),
        Verdict::ReferenceInvalid => report
            .stages
            .iter()
            .find(|stage| stage.compiler == "reference" && stage.outcome != Outcome::Pass)
            .map_or(Outcome::Unverified, |stage| match stage.failure_kind {
                Some(FailureKind::MissingNativeDependency) => Outcome::Unavailable,
                Some(FailureKind::UnsupportedFeature) => Outcome::Unsupported,
                _ => stage.outcome,
            }),
        Verdict::CandidateRegression => Outcome::Fail,
    };
    Ok(())
}

fn verify_workspace(
    session: &mut Session,
    compiler: &Compiler,
    work: &Path,
    project: &Project,
    phase: &str,
    name: &str,
) -> Result<()> {
    let mut command = compiler.toolchain.cargo_command();
    command
        .current_dir(work)
        .args([
            "metadata",
            "--locked",
            "--no-deps",
            "--format-version",
            "1",
            "--manifest-path",
        ])
        .arg(work.join(&project.manifest))
        .env("CARGO_HOME", session.root.join("cargo-home"))
        .env("RUSTC_WRAPPER", "")
        .env("RUSTC_WORKSPACE_WRAPPER", "");
    let output = session.run(
        &format!("{}-{phase}-{name}-metadata", project.name),
        &mut command,
    )?;
    ensure!(
        process_passed(&output),
        "Cargo metadata cannot verify the project workspace"
    );
    ensure!(
        output.stdout_utf8 == Some(true),
        "Cargo metadata stdout has no valid UTF-8 evidence"
    );
    let value: serde_json::Value = serde_json::from_str(&output.stdout)?;
    let workspace = Path::new(
        value["workspace_root"]
            .as_str()
            .context("Cargo metadata has no workspace root")?,
    );
    ensure!(
        workspace.starts_with(work),
        "The Cargo workspace leaves the source snapshot"
    );
    ensure!(
        fs::canonicalize(workspace.join("Cargo.lock"))?
            == fs::canonicalize(work.join(&project.cargo_lock))?,
        "Cargo uses a different lock file"
    );
    let packages = value["packages"]
        .as_array()
        .context("Cargo metadata has no packages")?;
    for package in packages {
        let manifest = Path::new(
            package["manifest_path"]
                .as_str()
                .context("A Cargo package has no manifest path")?,
        );
        ensure!(
            manifest.starts_with(work),
            "A Cargo package leaves the source snapshot"
        );
    }
    ensure!(
        hash_file(&work.join(&project.cargo_lock))? == project.cargo_lock_blake3,
        "Cargo changed the pinned lock file"
    );
    Ok(())
}

fn cargo_command(compiler: &Compiler, optimization: u8) -> Result<Command> {
    let mut command = compiler.cargo_command(optimization)?;
    if !compiler.panic_unwind() {
        let mut flags = command
            .get_envs()
            .find(|(key, _)| *key == "CARGO_ENCODED_RUSTFLAGS")
            .and_then(|(_, value)| value)
            .context("The selected compiler has no encoded flags")?
            .to_os_string();
        flags.push("\x1f-Zpanic-abort-tests");
        command.env("CARGO_ENCODED_RUSTFLAGS", flags);
    }
    Ok(command)
}

fn preserve_compiler(
    session: &Session,
    compiler: &Compiler,
    optimization: u8,
    name: &str,
) -> Result<()> {
    let mut identity: serde_json::Value = serde_json::from_slice(
        &fs::read(session.root.join("compiler.json")).with_context(|| {
            format!(
                "Read the compiler identity at {}",
                session.root.join("compiler.json").display()
            )
        })?,
    )
    .context("Decode the compiler identity")?;
    let command = cargo_command(compiler, optimization)?;
    let flags = command
        .get_envs()
        .find(|(key, _)| *key == "CARGO_ENCODED_RUSTFLAGS")
        .and_then(|(_, value)| value)
        .context("The selected compiler has no encoded flags")?
        .to_str()
        .context("Compiler flags are not UTF-8")?;
    identity["cargo_rustflags"] = serde_json::to_value(flags.split('\x1f').collect::<Vec<_>>())?;
    identity["panic_abort_tests"] = serde_json::Value::Bool(!compiler.panic_unwind());
    session.write(&format!("{name}-compiler.json"), &identity)?;
    session.write("compiler.json", &identity)
}

fn stage_result(phase: &str, compiler: &str, stage: &str, result: Result<ProcessOutput>) -> Stage {
    let (outcome, failure_kind, process, error) = match result {
        Ok(process) => {
            let outcome = Outcome::from_process(&process);
            let kind = if process_passed(&process) {
                None
            } else {
                Some(failure_kind(&process))
            };
            (outcome, kind, Some(process), None)
        }
        Err(error) => (
            Outcome::from_error(&error),
            Some(FailureKind::ResourceOrHarness),
            None,
            Some(format!("{error:#}")),
        ),
    };
    Stage {
        phase: phase.into(),
        compiler: compiler.into(),
        stage: stage.into(),
        outcome,
        failure_kind,
        process,
        error,
    }
}

fn failure_kind(process: &ProcessOutput) -> FailureKind {
    if matches!(
        process.status,
        ProcessStatus::Timeout | ProcessStatus::StorageLimit
    ) {
        return FailureKind::ResourceOrHarness;
    }
    let diagnostic = format!("{}\n{}", process.stdout, process.stderr).to_ascii_lowercase();
    if [
        "cannot find -l",
        "library not found for -l",
        "could not find system library",
        "the system library",
        "pkg-config exited with status code",
        "linker `cc` not found",
        "linker `clang` not found",
    ]
    .iter()
    .any(|text| diagnostic.contains(text))
    {
        FailureKind::MissingNativeDependency
    } else if [
        "not yet supported",
        "not supported by this backend",
        "unsupported inline asm",
        "error[e0658]",
        "requires a nightly compiler",
        "is not supported for this target",
        "unknown unstable option",
        "the option `z` is only accepted on the nightly compiler",
    ]
    .iter()
    .any(|text| diagnostic.contains(text))
    {
        FailureKind::UnsupportedFeature
    } else {
        FailureKind::CompilerOrProject
    }
}

fn classify(expected: ExpectedReference, edited: bool, stages: &[Stage]) -> Verdict {
    let phases: &[&str] = if edited {
        &["original", "dependency-edit"]
    } else {
        &["original"]
    };
    let complete = |compiler: &str| {
        stages
            .iter()
            .filter(|stage| stage.compiler == compiler)
            .count()
            == phases.len() * 3
            && phases.iter().all(|phase| {
                ["check", "build", "test"].iter().all(|name| {
                    stages
                        .iter()
                        .filter(|stage| {
                            stage.compiler == compiler
                                && stage.phase == *phase
                                && stage.stage == *name
                        })
                        .count()
                        == 1
                })
            })
    };
    // Reference failure has precedence over every candidate observation.
    if expected != ExpectedReference::Success
        || !complete("reference")
        || stages
            .iter()
            .any(|stage| stage.compiler == "reference" && stage.outcome != Outcome::Pass)
    {
        return Verdict::ReferenceInvalid;
    }
    if !complete("candidate") {
        return Verdict::ResourceOrHarness;
    }
    let any_candidate = |predicate: fn(&Stage) -> bool| {
        stages
            .iter()
            .any(|stage| stage.compiler == "candidate" && predicate(stage))
    };
    if any_candidate(|stage| stage.failure_kind == Some(FailureKind::ResourceOrHarness)) {
        Verdict::ResourceOrHarness
    } else if any_candidate(|stage| {
        stage.failure_kind == Some(FailureKind::MissingNativeDependency)
    }) {
        Verdict::MissingNativeDependency
    } else if any_candidate(|stage| stage.failure_kind == Some(FailureKind::UnsupportedFeature)) {
        Verdict::UnsupportedFeature
    } else if any_candidate(|stage| stage.outcome != Outcome::Pass) {
        Verdict::CandidateRegression
    } else {
        Verdict::Pass
    }
}

fn acquire_git(
    session: &mut Session,
    destination: &Path,
    url: &str,
    revision: &str,
    name: &str,
) -> Result<PathBuf> {
    fs::create_dir_all(destination)?;
    let git = super::find_tool("git")?;
    let commands: Vec<Vec<&str>> = vec![
        vec!["init", "."],
        vec!["remote", "add", "origin", url],
        vec![
            "-c",
            "protocol.file.allow=never",
            "fetch",
            "--depth=1",
            "origin",
            revision,
        ],
        vec![
            "-c",
            "core.hooksPath=/dev/null",
            "checkout",
            "--detach",
            "FETCH_HEAD",
        ],
        vec!["rev-parse", "HEAD"],
    ];
    for (index, args) in commands.iter().enumerate() {
        let output = session.run(
            &format!("{name}-git-{index}"),
            Command::new(&git).current_dir(destination).args(args),
        )?;
        ensure!(
            process_passed(&output),
            "Git acquisition failed at stage {index}"
        );
        if index == 4 {
            ensure!(
                output.stdout.trim().eq_ignore_ascii_case(revision),
                "Git returned a different commit identity"
            );
        }
    }
    Ok(destination.to_path_buf())
}

fn reject_symlink_ancestors(path: &Path) -> Result<()> {
    let absolute = std::path::absolute(path)?;
    let mut current = PathBuf::new();
    for component in absolute.components() {
        current.push(component.as_os_str());
        ensure!(
            !fs::symlink_metadata(&current)?.file_type().is_symlink(),
            "A source path contains a symbolic link: {}",
            current.display()
        );
    }
    Ok(())
}

fn source_files(root: &Path) -> Result<Vec<PathBuf>> {
    fn visit(root: &Path, relative: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
        for entry in fs::read_dir(root.join(relative))? {
            let entry = entry?;
            let name = entry.file_name();
            if relative.as_os_str().is_empty() && (name == ".git" || name == "target") {
                continue;
            }
            let path = relative.join(name);
            let kind = entry.file_type()?;
            ensure!(
                !kind.is_symlink(),
                "A source snapshot contains a symbolic link: {}",
                path.display()
            );
            ensure!(path.to_str().is_some(), "A source path is not UTF-8");
            if kind.is_dir() {
                visit(root, &path, files)?;
            } else {
                ensure!(
                    kind.is_file(),
                    "A snapshot contains a special file: {}",
                    path.display()
                );
                files.push(path);
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    visit(root, Path::new(""), &mut files)?;
    files.sort();
    Ok(files)
}

fn copy_snapshot(session: &Session, source: &Path, destination: &Path) -> Result<()> {
    let source = fs::canonicalize(source)?;
    let destination_absolute = std::path::absolute(destination)?;
    ensure!(
        !destination_absolute.starts_with(&source),
        "The source snapshot contains the output directory"
    );
    fs::create_dir_all(destination)?;
    for relative in source_files(&source)? {
        session.check_storage()?;
        let target = destination.join(&relative);
        fs::create_dir_all(target.parent().context("The source file has no parent")?)?;
        let mut input = File::open(source.join(&relative))?;
        let mut output = File::create(&target)?;
        let mut buffer = [0_u8; 65536];
        loop {
            let count = input.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            output.write_all(&buffer[..count])?;
            session.check_storage()?;
        }
        let mut permissions = input.metadata()?.permissions();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            permissions.set_mode(permissions.mode() | 0o200);
        }
        #[cfg(not(unix))]
        permissions.set_readonly(false);
        fs::set_permissions(&target, permissions)?;
    }
    Ok(())
}

fn inspect_snapshot(root: &Path, project: &Project, phase: &str) -> Result<SnapshotIdentity> {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"compiler-lab-corpus-v1\0");
    let mut files = Vec::new();
    for relative in source_files(root)? {
        let path = relative
            .to_str()
            .context("The file path is not UTF-8")?
            .replace('\\', "/");
        let full = root.join(&relative);
        let metadata = fs::metadata(&full)?;
        #[cfg(unix)]
        let executable = {
            use std::os::unix::fs::PermissionsExt;
            metadata.permissions().mode() & 0o111 != 0
        };
        #[cfg(not(unix))]
        let executable = false;
        let digest = hash_file(&full)?;
        let hash = blake3::Hash::from_hex(&digest)?;
        hasher.update(&(path.len() as u64).to_le_bytes());
        hasher.update(path.as_bytes());
        hasher.update(&[u8::from(executable)]);
        hasher.update(&metadata.len().to_le_bytes());
        hasher.update(hash.as_bytes());
        files.push(FileIdentity {
            path,
            bytes: metadata.len(),
            executable,
            blake3: digest,
        });
    }
    ensure!(
        root.join(&project.manifest).is_file(),
        "The pinned Cargo manifest is absent"
    );
    Ok(SnapshotIdentity {
        phase: phase.into(),
        path: root.to_path_buf(),
        blake3: hasher.finalize().to_hex().to_string(),
        cargo_lock_blake3: hash_file(&root.join(&project.cargo_lock))?,
        files,
    })
}

fn apply_edit(root: &Path, edit: &DependencyEdit) -> Result<()> {
    let path = root.join(&edit.path);
    let text = fs::read_to_string(&path)
        .with_context(|| format!("Read the dependency edit input at {}", path.display()))?;
    let count = text.matches(&edit.before).count();
    ensure!(
        count == 1,
        "The dependency edit {} matches {count} times, not once",
        edit.path.display()
    );
    fs::write(path, text.replacen(&edit.before, &edit.after, 1))?;
    Ok(())
}

fn scan_features(
    options: &Options,
    session: &mut Session,
    base: &Path,
    original: &Path,
    source_blake3: &str,
    project: &Project,
) -> Result<FeatureScan> {
    let profile = project
        .feature_profile
        .as_ref()
        .context("A feature scan needs a profile")?;
    let exe = options.ast_grep.as_deref().ok_or_else(|| {
        anyhow::Error::new(UnavailableTool {
            tool: "ast-grep".into(),
            detail: format!(
                "The project {} has a feature profile. Pass --ast-grep with a pinned executable.",
                project.name
            ),
        })
    })?;
    let exe = fs::canonicalize(exe)?;
    let mut version = Command::new(&exe);
    version.arg("--version");
    let version = session.run("ast-grep-version", &mut version)?;
    ensure!(
        process_passed(&version),
        "The ast-grep version command failed"
    );
    ensure!(
        version.stdout_utf8 == Some(true),
        "The ast-grep version output has no valid UTF-8 evidence"
    );
    let engine = EngineIdentity {
        path: exe.clone(),
        version: version.stdout.trim().to_owned(),
        blake3: hash_file(&exe)?,
    };
    let rules_root = base.join(&profile.rules);
    ensure!(
        rules_root.is_dir(),
        "The feature rule directory is absent at {}",
        rules_root.display()
    );
    reject_symlink_ancestors(&rules_root)?;
    let rules = ast_grep::load_rules(&rules_root)?;
    let rule_records = rules
        .iter()
        .map(|rule| RuleRecord {
            id: rule.id.clone(),
            language: rule.language.clone(),
            path: rule
                .path
                .strip_prefix(base)
                .unwrap_or(&rule.path)
                .to_path_buf(),
            blake3: rule.blake3.clone(),
        })
        .collect();
    let root = fs::canonicalize(original)?;
    let rust_files: Vec<_> = source_files(&root)?
        .into_iter()
        .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("rs"))
        .collect();
    let mut record = FeatureRecord {
        profile: profile.name.clone(),
        source_blake3: source_blake3.into(),
        engine,
        rules: rule_records,
        requirements: Vec::new(),
        matched_files: 0,
        total_matches: 0,
        max_files: profile.max_files,
        max_matches: profile.max_matches,
        truncated: false,
        matches: Vec::new(),
        edit: None,
        outcome: Outcome::Pass,
        detail: None,
    };
    if rust_files.len() > profile.max_files {
        record.outcome = Outcome::Unverified;
        record.detail = Some(format!(
            "The profile found {} Rust files and the budget is {}.",
            rust_files.len(),
            profile.max_files
        ));
        return Ok(FeatureScan { record, edit: None });
    }
    if let Some(rule) = rules.iter().find(|rule| rule.language != "Rust") {
        record.outcome = Outcome::Unsupported;
        record.detail = Some(format!(
            "The rule {} declares the unsupported language {}.",
            rule.id, rule.language
        ));
        return Ok(FeatureScan { record, edit: None });
    }
    for rule in &rules {
        let matches = ast_grep::scan(
            session,
            &exe,
            &rule.path,
            &root,
            &format!("{}-{}", project.name, rule.id),
        )?;
        for item in matches {
            if record.matches.len() >= profile.max_matches {
                record.truncated = true;
                record.outcome = Outcome::Unverified;
                record.detail = Some(format!(
                    "The profile reached the match budget of {}.",
                    profile.max_matches
                ));
                break;
            }
            let Some(file) = item.file.as_deref() else {
                bail!("The ast-grep match for {} has no file identity", rule.id);
            };
            let relative = relative_match_path(&root, file)?;
            let path = relative.to_string_lossy().replace('\\', "/");
            let text = fs::read_to_string(root.join(&relative))?;
            let span = item.range.byte_offset;
            ensure!(
                span.start <= span.end && span.end <= text.len(),
                "The ast-grep match {}..{} is outside {}",
                span.start,
                span.end,
                path
            );
            ensure!(
                text.is_char_boundary(span.start) && text.is_char_boundary(span.end),
                "The ast-grep match splits a UTF-8 character in {path}"
            );
            let matched = &text[span.start..span.end];
            if !item.text.is_empty() {
                ensure!(
                    item.text == matched,
                    "The ast-grep text for {path} differs from its source bytes"
                );
            }
            record.matches.push(FeatureMatch {
                rule: rule.id.clone(),
                path,
                start: span.start,
                end: span.end,
                text: matched.to_owned(),
                replacement: item.replacement,
            });
        }
        if record.truncated {
            break;
        }
    }
    record.matches.sort_by(|left, right| {
        (left.path.as_str(), left.start, left.end, left.rule.as_str()).cmp(&(
            right.path.as_str(),
            right.start,
            right.end,
            right.rule.as_str(),
        ))
    });
    record.matched_files = record
        .matches
        .iter()
        .map(|item| item.path.as_str())
        .collect::<BTreeSet<_>>()
        .len();
    record.total_matches = record.matches.len();
    for required in &profile.requires {
        ensure!(
            rules.iter().any(|rule| &rule.id == required),
            "The profile requires the unknown rule {required}"
        );
        let matches = record
            .matches
            .iter()
            .filter(|item| &item.rule == required)
            .count();
        record.requirements.push(RequirementRecord {
            rule: required.clone(),
            matches,
            status: if matches == 0 { "missing" } else { "matched" }.into(),
        });
    }
    record
        .requirements
        .sort_by(|left, right| left.rule.cmp(&right.rule));
    if record.outcome == Outcome::Pass
        && let Some(missing) = record
            .requirements
            .iter()
            .find(|requirement| requirement.matches == 0)
    {
        record.outcome = Outcome::Unverified;
        record.detail = Some(format!(
            "The required feature {} has no match.",
            missing.rule
        ));
    }
    let mut edit = None;
    if record.outcome == Outcome::Pass
        && let Some(selected) = &profile.edit
    {
        ensure!(
            rules.iter().any(|rule| rule.id == selected.rule),
            "The structural edit names the unknown rule {}",
            selected.rule
        );
        match structural_candidate(selected, &record.matches) {
            Ok(candidate) => edit = Some(candidate),
            Err(detail) => {
                record.outcome = Outcome::Unverified;
                record.detail = Some(detail);
            }
        }
    }
    Ok(FeatureScan { record, edit })
}

/// Select the one match a structural edit names, and keep its exact bytes.
fn structural_candidate(
    edit: &StructuralEdit,
    matches: &[FeatureMatch],
) -> std::result::Result<StructuralCandidate, String> {
    let candidates: Vec<_> = matches
        .iter()
        .filter(|item| item.rule == edit.rule)
        .filter(|item| {
            edit.path
                .as_ref()
                .is_none_or(|path| path.to_string_lossy().replace('\\', "/") == item.path)
        })
        .collect();
    if candidates.len() != 1 {
        return Err(format!(
            "The structural edit {} matches {} times, not once.",
            edit.rule,
            candidates.len()
        ));
    }
    let Some(replacement) = candidates[0].replacement.as_deref() else {
        return Err(format!(
            "The structural edit rule {} has no replacement bytes.",
            edit.rule
        ));
    };
    if replacement == candidates[0].text {
        return Err(format!(
            "The structural edit {} does not change the matched bytes.",
            edit.rule
        ));
    }
    Ok(StructuralCandidate {
        rule: edit.rule.clone(),
        path: PathBuf::from(candidates[0].path.clone()),
        start: candidates[0].start,
        end: candidates[0].end,
        before: candidates[0].text.clone(),
        after: replacement.to_owned(),
    })
}

fn relative_match_path(root: &Path, file: &Path) -> Result<PathBuf> {
    let mut candidates = Vec::new();
    if file.is_absolute() {
        candidates.push(file.to_path_buf());
    } else {
        candidates.push(root.join(file));
        if let Ok(current) = std::env::current_dir() {
            candidates.push(current.join(file));
        }
    }
    for candidate in candidates {
        if let Ok(canonical) = fs::canonicalize(&candidate)
            && let Ok(relative) = canonical.strip_prefix(root)
            && !relative.as_os_str().is_empty()
        {
            return Ok(relative.to_path_buf());
        }
    }
    bail!(
        "The ast-grep match {} leaves the source snapshot",
        file.display()
    )
}

fn materialize_structural_edit(
    session: &mut Session,
    original: &Path,
    project: &Project,
    original_blake3: &str,
    candidate: StructuralCandidate,
) -> Result<(SnapshotIdentity, StructuralEditRecord)> {
    let edited = original
        .parent()
        .context("The original snapshot has no parent")?
        .join("dependency-edit");
    copy_snapshot(session, original, &edited)?;
    let path = edited.join(&candidate.path);
    let text = fs::read_to_string(&path)
        .with_context(|| format!("Read the structural edit input at {}", path.display()))?;
    ensure!(
        text.get(candidate.start..candidate.end) == Some(candidate.before.as_str()),
        "The structural edit preimage differs from the retained match"
    );
    let updated = ast_grep::apply(&text, candidate.start, candidate.end, &candidate.after)?;
    fs::write(&path, updated)?;
    validate_cargo_paths(&edited)?;
    let identity = inspect_snapshot(&edited, project, "dependency-edit")?;
    ensure!(
        identity.cargo_lock_blake3 == project.cargo_lock_blake3,
        "The structural edit changed Cargo.lock"
    );
    ensure!(
        identity.blake3 != original_blake3,
        "The structural edit did not change the snapshot"
    );
    let before_blake3 = hash_file(&original.join(&candidate.path))?;
    let after_blake3 = hash_file(&path)?;
    Ok((
        identity,
        StructuralEditRecord {
            rule: candidate.rule,
            path: candidate.path.to_string_lossy().replace('\\', "/"),
            start: candidate.start,
            end: candidate.end,
            before: candidate.before,
            after: candidate.after,
            before_blake3,
            after_blake3,
        },
    ))
}

fn validate_cargo_paths(root: &Path) -> Result<()> {
    fn check_path(root: &Path, base: &Path, value: &str) -> Result<()> {
        let path = Path::new(value);
        ensure!(
            !path.is_absolute(),
            "A Cargo source path is absolute: {value}"
        );
        let mut resolved = base.to_path_buf();
        for component in path.components() {
            match component {
                Component::Normal(name) => resolved.push(name),
                Component::CurDir => {}
                Component::ParentDir => {
                    ensure!(
                        resolved != root && resolved.pop(),
                        "A Cargo source path leaves the snapshot: {value}"
                    );
                }
                _ => bail!("Invalid Cargo source path: {value}"),
            }
        }
        ensure!(
            resolved.starts_with(root),
            "A Cargo source path leaves the snapshot: {value}"
        );
        Ok(())
    }
    fn visit(root: &Path, base: &Path, value: &toml::Value) -> Result<()> {
        if let Some(table) = value.as_table() {
            for (key, value) in table {
                if matches!(
                    key.as_str(),
                    "path"
                        | "build"
                        | "readme"
                        | "license-file"
                        | "workspace"
                        | "directory"
                        | "local-registry"
                ) && let Some(path) = value.as_str()
                {
                    check_path(root, base, path)?;
                }
                if matches!(
                    key.as_str(),
                    "members" | "default-members" | "exclude" | "paths"
                ) && let Some(paths) = value.as_array()
                {
                    for path in paths.iter().filter_map(toml::Value::as_str) {
                        check_path(root, base, path)?;
                    }
                }
                visit(root, base, value)?;
            }
        } else if let Some(values) = value.as_array() {
            for value in values {
                visit(root, base, value)?;
            }
        }
        Ok(())
    }
    for relative in source_files(root)? {
        if relative
            .file_name()
            .is_some_and(|name| name == "Cargo.toml")
        {
            let path = root.join(relative);
            let value: toml::Value = toml::from_str(&fs::read_to_string(&path)?)?;
            visit(
                root,
                path.parent().context("The Cargo manifest has no parent")?,
                &value,
            )?;
        } else if relative == Path::new(".cargo/config")
            || relative == Path::new(".cargo/config.toml")
        {
            let value: toml::Value = toml::from_str(&fs::read_to_string(root.join(&relative))?)?;
            visit(root, root, &value)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An absent manifest is an invalid input, and the error names the path.
    #[test]
    fn an_absent_manifest_names_its_path() {
        let absent = std::path::Path::new("/definitely/absent-manifest.json");
        let error = resolve_manifest_argument(Some(absent)).unwrap_err();
        assert!(format!("{error:#}").contains(&absent.display().to_string()));
        assert!(resolve_manifest_argument(None).unwrap().is_none());
        let work = tempfile::tempdir().expect("The work area opens");
        let malformed = work.path().join("malformed.json");
        std::fs::write(&malformed, b"{\"schema\": 1, \"projects\": \"not-a-list\"}").unwrap();
        let error = resolve_manifest_argument(Some(&malformed)).unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains(&malformed.display().to_string()));
    }

    /// A wrong schema is an invalid input, and the error names the path.
    #[test]
    fn a_wrong_schema_is_an_invalid_input() {
        let work = tempfile::tempdir().expect("The work area opens");
        let path = work.path().join("schema-two.json");
        std::fs::write(&path, br#"{"schema":2,"projects":[]}"#).unwrap();
        let error = resolve_manifest_argument(Some(&path)).unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains(&path.display().to_string()), "{text}");
        assert!(text.contains("holds schema 2, not 1"), "{text}");
    }

    fn feature_match(
        rule: &str,
        path: &str,
        text: &str,
        replacement: Option<&str>,
    ) -> FeatureMatch {
        FeatureMatch {
            rule: rule.into(),
            path: path.into(),
            start: 0,
            end: text.len(),
            text: text.into(),
            replacement: replacement.map(Into::into),
        }
    }

    #[test]
    fn a_structural_edit_requires_one_changed_match() {
        let edit = StructuralEdit {
            rule: "remove-parens".into(),
            path: None,
        };
        let one = feature_match("remove-parens", "src/lib.rs", "(a)", Some("a"));
        assert_eq!(
            structural_candidate(&edit, std::slice::from_ref(&one))
                .unwrap()
                .after,
            "a"
        );
        let error = structural_candidate(&edit, &[]).unwrap_err();
        assert!(error.contains("matches 0 times, not once"), "{error}");
        let two = [
            one.clone(),
            feature_match("remove-parens", "src/other.rs", "(b)", Some("b")),
        ];
        let error = structural_candidate(&edit, &two).unwrap_err();
        assert!(error.contains("matches 2 times, not once"), "{error}");
        let unchanged = feature_match("remove-parens", "src/lib.rs", "(a)", Some("(a)"));
        let error = structural_candidate(&edit, std::slice::from_ref(&unchanged)).unwrap_err();
        assert!(
            error.contains("does not change the matched bytes"),
            "{error}"
        );
        let missing = feature_match("remove-parens", "src/lib.rs", "(a)", None);
        let error = structural_candidate(&edit, std::slice::from_ref(&missing)).unwrap_err();
        assert!(error.contains("has no replacement bytes"), "{error}");
    }

    #[test]
    fn a_structural_edit_path_filters_the_unique_match() {
        let edit = StructuralEdit {
            rule: "remove-parens".into(),
            path: Some(PathBuf::from("src/other.rs")),
        };
        let matches = [
            feature_match("remove-parens", "src/lib.rs", "(a)", Some("a")),
            feature_match("remove-parens", "src/other.rs", "(b)", Some("b")),
        ];
        let candidate = structural_candidate(&edit, &matches).unwrap();
        assert_eq!(candidate.path, PathBuf::from("src/other.rs"));
        assert_eq!(candidate.before, "(b)");
    }

    #[test]
    fn declared_features_select_a_project() {
        let mut manifest: Manifest =
            serde_json::from_str(include_str!("corpus_fixtures/manifest.json")).unwrap();
        let project = &mut manifest.projects[0];
        project.feature_profile = Some(FeatureProfile {
            name: "profile".into(),
            rules: PathBuf::from("rules"),
            requires: vec!["feature-cast".into(), "feature-shift".into()],
            max_files: 8,
            max_matches: 8,
            edit: None,
        });
        assert!(declares_features(project, &[]));
        assert!(declares_features(project, &["feature-cast".into()]));
        assert!(declares_features(
            project,
            &["feature-cast".into(), "feature-shift".into()]
        ));
        assert!(!declares_features(project, &["feature-loop".into()]));
        project.feature_profile = None;
        assert!(!declares_features(project, &["feature-cast".into()]));
    }

    #[test]
    fn a_literal_and_a_structural_edit_cannot_share_a_project() {
        let mut manifest: Manifest =
            serde_json::from_str(include_str!("corpus_fixtures/manifest.json")).unwrap();
        let project = &mut manifest.projects[0];
        project.dependency_edit = Some(DependencyEdit {
            path: PathBuf::from("consumer/src/main.rs"),
            before: "42".into(),
            after: "43".into(),
        });
        project.feature_profile = Some(FeatureProfile {
            name: "profile".into(),
            rules: PathBuf::from("rules"),
            requires: vec!["feature-generic-function".into()],
            max_files: 8,
            max_matches: 8,
            edit: Some(StructuralEdit {
                rule: "remove-parens".into(),
                path: None,
            }),
        });
        let error = validate_manifest(&manifest).unwrap_err();
        assert!(
            format!("{error:#}").contains("literal and a structural dependency edit"),
            "{error:#}"
        );
    }

    #[test]
    fn tracked_structural_manifest_matches_its_snapshot() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("validation/corpus_structural");
        let input: Manifest = serde_json::from_slice(&fs::read(root.join("manifest.json"))?)?;
        validate_manifest(&input)?;
        for project in &input.projects {
            let Source::Snapshot { path, .. } = &project.source else {
                bail!("The tracked structural project is not a snapshot");
            };
            let identity = inspect_snapshot(&root.join(path), project, "tracked")?;
            ensure!(
                identity.blake3 == project.source.identity(),
                "The tracked structural tree differs from its manifest"
            );
            ensure!(
                identity.cargo_lock_blake3 == project.cargo_lock_blake3,
                "The tracked structural lock differs from its manifest"
            );
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "needs ast-grep 0.51.3 at .tools/bin/ast-grep"]
    fn the_structural_profile_scans_and_selects_one_edit() -> Result<()> {
        let exe = Path::new(env!("CARGO_MANIFEST_DIR")).join(".tools/bin/ast-grep");
        assert!(exe.is_file(), "install ast-grep at {}", exe.display());
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("validation/corpus_structural");
        let manifest: Manifest =
            serde_json::from_str(&fs::read_to_string(base.join("manifest.json"))?)?;
        let project = &manifest.projects[0];
        let directory = tempfile::tempdir()?;
        let mut session = CommonOptions {
            out: directory.path().join("run"),
            toolchain: crate::PINNED_RUST.into(),
            timeout_ms: 30_000,
            max_storage_mib: 64,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()?;
        let original = directory.path().join("snapshots/original");
        copy_snapshot(&session, &base.join("project"), &original)?;
        let options = Options {
            common: CommonOptions {
                out: session.root.clone(),
                toolchain: crate::PINNED_RUST.into(),
                timeout_ms: 30_000,
                max_storage_mib: 64,
                min_free_mib: 0,
                check_lifecycle: false,
            },
            compiler: CompilerOptions {
                backend: Backend::Rustc,
                gcc_backend: None,
                gcc_sysroot: None,
                gcc_library: None,
            },
            manifest: None,
            allow_git: false,
            ast_grep: Some(exe),
            require_features: Vec::new(),
            optimization: 0,
        };
        let scan = scan_features(
            &options,
            &mut session,
            &base,
            &original,
            project.source.identity(),
            project,
        )?;
        assert_eq!(
            scan.record.outcome,
            Outcome::Pass,
            "{:?}",
            scan.record.detail
        );
        assert_eq!(scan.record.total_matches, 7);
        assert_eq!(scan.record.matched_files, 1);
        assert_eq!(
            scan.record
                .requirements
                .iter()
                .map(|requirement| requirement.matches)
                .sum::<usize>(),
            6
        );
        let replayed = scan_features(
            &options,
            &mut session,
            &base,
            &original,
            project.source.identity(),
            project,
        )?;
        assert_eq!(
            serde_json::to_value(&scan.record)?,
            serde_json::to_value(&replayed.record)?
        );
        let edit = scan.edit.expect("the profile selects one structural edit");
        let replayed_edit = replayed
            .edit
            .expect("the replay selects one structural edit");
        assert_eq!(edit.path, PathBuf::from("src/lib.rs"));
        assert_eq!(edit.before, "(seed as u64)");
        assert_eq!(edit.path, replayed_edit.path);
        assert_eq!(edit.start, replayed_edit.start);
        assert_eq!(edit.end, replayed_edit.end);
        assert_eq!(edit.before, replayed_edit.before);
        assert_eq!(edit.after, replayed_edit.after);
        let (identity, edit) = materialize_structural_edit(
            &mut session,
            &original,
            project,
            project.source.identity(),
            edit,
        )?;
        assert_ne!(edit.before_blake3, edit.after_blake3);
        assert_eq!(identity.cargo_lock_blake3, project.cargo_lock_blake3);
        Ok(())
    }

    #[test]
    fn manifest_replacement_cannot_drop_the_validated_revision() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("manifest.json");
        let original = include_bytes!("corpus_fixtures/manifest.json");
        fs::write(&path, original)?;
        let options = Options {
            common: CommonOptions {
                out: directory.path().join("out"),
                toolchain: crate::PINNED_RUST.into(),
                timeout_ms: 30000,
                max_storage_mib: 16,
                min_free_mib: 0,
                check_lifecycle: false,
            },
            compiler: CompilerOptions {
                backend: Backend::Rustc,
                gcc_backend: None,
                gcc_sysroot: None,
                gcc_library: None,
            },
            manifest: Some(path.clone()),
            allow_git: false,
            ast_grep: None,
            require_features: Vec::new(),
            optimization: 0,
        };
        let captured = resolve_manifest_argument(Some(&path))?;
        let mut replacement: Manifest = serde_json::from_slice(original)?;
        replacement.projects[0].dependency_edit = None;
        fs::write(&path, serde_json::to_vec(&replacement)?)?;
        let session = options.common.session()?;
        let (manifest, _) = load_manifest(captured, &session)?;
        assert!(
            manifest.projects[0].dependency_edit.is_some(),
            "Admission must preserve the validated dependency revision"
        );
        assert_eq!(
            fs::read(session.root.join("input-manifest.json"))?,
            original
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn cargo_metadata_paths_need_utf8_evidence() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir()?;
        let mut session = CommonOptions {
            out: directory.path().join("session-\u{fffd}"),
            toolchain: "metadata-control".into(),
            timeout_ms: 5000,
            max_storage_mib: 16,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()?;
        let (input, base) = built_in_manifest(&session)?;
        let project = &input.projects[0];
        let work = base.join("workspace");
        let cargo = directory.path().join("cargo");
        fs::write(&cargo, "#!/bin/sh\ncat \"$0.stdout\"\n")?;
        fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755))?;
        let compiler = Compiler {
            toolchain: super::super::Toolchain {
                name: "metadata-control".into(),
                rustc: cargo.clone(),
                cargo: cargo.clone(),
                sysroot: directory.path().to_owned(),
                host: "metadata-control".into(),
                version: "metadata-control".into(),
                rustc_blake3: hash_file(&cargo)?,
                cargo_blake3: hash_file(&cargo)?,
                cc: std::path::PathBuf::from("/usr/bin/cc"),
                linker: std::path::PathBuf::from("/usr/bin/cc"),
                tool_paths: vec![
                    std::path::PathBuf::from("/usr/bin"),
                    std::path::PathBuf::from("/bin"),
                ],
            },
            backend: Backend::Rustc,
            selection: None,
        };
        let metadata = serde_json::to_vec(&serde_json::json!({
            "workspace_root": work,
            "packages": [{"manifest_path": work.join(&project.manifest)}],
        }))?;
        for invalid in [true, false] {
            let mut bytes = metadata.clone();
            if invalid {
                let offset = bytes
                    .windows(3)
                    .position(|value| value == "\u{fffd}".as_bytes())
                    .context("The control path has no replacement character")?;
                bytes.splice(offset..offset + 3, [0xff]);
            }
            fs::write(directory.path().join("cargo.stdout"), bytes)?;
            let result = verify_workspace(
                &mut session,
                &compiler,
                &work,
                project,
                "original",
                "reference",
            );
            if invalid {
                assert!(
                    result.is_err(),
                    "Invalid native bytes cannot verify workspace paths"
                );
            } else {
                result?;
            }
        }
        Ok(())
    }

    fn manifest() -> Manifest {
        serde_json::from_str(include_str!("corpus_fixtures/manifest.json")).unwrap()
    }

    fn stages(compiler: &str, outcome: Outcome) -> Vec<Stage> {
        ["check", "build", "test"]
            .into_iter()
            .map(|stage| Stage {
                phase: "original".into(),
                compiler: compiler.into(),
                stage: stage.into(),
                outcome,
                failure_kind: (outcome != Outcome::Pass).then_some(FailureKind::CompilerOrProject),
                process: None,
                error: None,
            })
            .collect()
    }

    #[test]
    fn tracked_independent_manifest_matches_its_snapshot() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("validation/corpus");
        let bytes = fs::read(root.join("manifest.json"))?;
        let input: Manifest = serde_json::from_slice(&bytes)?;
        validate_manifest(&input)?;
        for project in &input.projects {
            let Source::Snapshot { path, .. } = &project.source else {
                bail!("The tracked corpus project is not a snapshot");
            };
            let identity = inspect_snapshot(&root.join(path), project, "tracked")?;
            ensure!(
                identity.blake3 == project.source.identity(),
                "The tracked corpus tree differs from its manifest"
            );
            ensure!(
                identity.cargo_lock_blake3 == project.cargo_lock_blake3,
                "The tracked corpus lock differs from its manifest"
            );
        }
        Ok(())
    }

    #[test]
    fn tracked_corpus_receipt_matches_its_manifest() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("validation/corpus");
        let manifest: Manifest = serde_json::from_slice(&fs::read(root.join("manifest.json"))?)?;
        let receipt: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("receipt.json"))?)?;
        let projects = receipt["projects"]
            .as_array()
            .context("The receipt has no projects")?;
        let names: Vec<_> = projects
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect();
        ensure!(
            names.len() == manifest.projects.len()
                && manifest
                    .projects
                    .iter()
                    .all(|project| names.contains(&project.name.as_str())),
            "The receipt projects differ from the manifest"
        );
        let stages = 6 * manifest.projects.len() as u64;
        for profile in ["default_profile", "optimized_profile"] {
            ensure!(
                receipt[profile]["projects"].as_u64() == Some(manifest.projects.len() as u64)
                    && receipt[profile]["stages"].as_u64() == Some(stages)
                    && receipt[profile]["outcome"] == "pass",
                "The receipt profile differs from the manifest"
            );
        }
        ensure!(
            receipt["build_system"]["direct_controls"] == "pass"
                && receipt["build_system"]["outcome"] == "unavailable",
            "The receipt build-system decision differs"
        );
        ensure!(
            receipt["git_source"]["outcome"] == "unavailable"
                && receipt["git_source"]["decision"] == "pending",
            "The receipt Git-source decision differs"
        );
        Ok(())
    }

    #[test]
    fn absolute_cargo_paths_are_rejected() -> Result<()> {
        let work = tempfile::tempdir()?;
        fs::write(
            work.path().join("Cargo.toml"),
            "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nexclude = [\"/README.md\"]\n",
        )?;
        let error = validate_cargo_paths(work.path()).unwrap_err();
        assert!(
            format!("{error:#}").contains("A Cargo source path is absolute: /README.md"),
            "The absolute exclude path was not named"
        );
        Ok(())
    }

    #[test]
    fn manifest_rejects_unpinned_and_unsafe_projects() {
        let mut input = manifest();
        validate_manifest(&input).unwrap();
        input.projects[0].cargo_lock_blake3 = "unlocked".into();
        assert!(validate_manifest(&input).is_err());
        input = manifest();
        input.projects[0].manifest = "../Cargo.toml".into();
        assert!(validate_manifest(&input).is_err());
        input = manifest();
        input.projects.push(input.projects[0].clone());
        assert!(validate_manifest(&input).is_err());
        input = manifest();
        input.projects[0].source = Source::Git {
            url: "https://example.com/source.git".into(),
            revision: "main".into(),
            blake3: "a".repeat(64),
        };
        assert!(validate_manifest(&input).is_err());
    }

    #[test]
    fn failed_reference_cannot_authorize_candidate_success_or_regression() {
        for candidate in [
            Outcome::Pass,
            Outcome::Fail,
            Outcome::Unsupported,
            Outcome::Timeout,
        ] {
            let observations = stages("reference", Outcome::Fail)
                .into_iter()
                .chain(stages("candidate", candidate))
                .collect::<Vec<_>>();
            assert_eq!(
                classify(ExpectedReference::Success, false, &observations),
                Verdict::ReferenceInvalid
            );
        }
        let observations = stages("reference", Outcome::Pass)
            .into_iter()
            .chain(stages("candidate", Outcome::Pass))
            .collect::<Vec<_>>();
        assert_eq!(
            classify(ExpectedReference::Failure, false, &observations),
            Verdict::ReferenceInvalid
        );
        assert_eq!(
            classify(ExpectedReference::Success, false, &observations),
            Verdict::Pass
        );
        let observations = stages("reference", Outcome::Pass)
            .into_iter()
            .chain(stages("candidate", Outcome::Fail))
            .collect::<Vec<_>>();
        assert_eq!(
            classify(ExpectedReference::Success, false, &observations),
            Verdict::CandidateRegression
        );
    }

    #[test]
    fn native_dependencies_and_unsupported_features_do_not_authorize_regressions() {
        for (diagnostic, expected) in [
            ("ld: cannot find -lssl", Verdict::MissingNativeDependency),
            (
                "error: unknown unstable option: `panic-abort-tests`",
                Verdict::UnsupportedFeature,
            ),
            (
                "error[E0658]: an unstable feature",
                Verdict::UnsupportedFeature,
            ),
        ] {
            let mut observations = stages("reference", Outcome::Pass);
            let mut candidate = stages("candidate", Outcome::Pass);
            candidate[2] = stage_result(
                "original",
                "candidate",
                "test",
                Ok(ProcessOutput {
                    peak_group_rss_bytes: None,
                    termination: crate::process::ProcessTermination::unknown(
                        crate::process::UnknownTermination::Unavailable,
                    ),
                    status: ProcessStatus::Failure,
                    exit_code: Some(101),
                    stdout_utf8: Some(true),
                    stderr_utf8: Some(true),
                    stdout_raw: None,
                    stderr_raw: None,
                    stdout: String::new(),
                    stderr: diagnostic.into(),
                    elapsed_ms: 1,
                }),
            );
            observations.extend(candidate);
            assert_eq!(
                classify(ExpectedReference::Success, false, &observations),
                expected
            );
        }
    }

    #[test]
    fn missing_candidate_stage_cannot_pass() {
        let mut observations = stages("reference", Outcome::Pass);
        observations.extend(stages("candidate", Outcome::Pass));
        observations.pop();
        assert_eq!(
            classify(ExpectedReference::Success, false, &observations),
            Verdict::ResourceOrHarness
        );
        observations.remove(0);
        assert_eq!(
            classify(ExpectedReference::Success, false, &observations),
            Verdict::ReferenceInvalid
        );
    }

    #[test]
    fn original_stages_cannot_authorize_an_unobserved_dependency_edit() {
        let observations = stages("reference", Outcome::Pass)
            .into_iter()
            .chain(stages("candidate", Outcome::Pass))
            .collect::<Vec<_>>();
        assert_eq!(
            classify(ExpectedReference::Success, true, &observations),
            Verdict::ReferenceInvalid
        );
    }

    #[test]
    fn read_only_snapshot_edits_preserve_original_inputs() {
        let directory = tempfile::tempdir().unwrap();
        let session = CommonOptions {
            out: directory.path().join("session"),
            toolchain: "unused".into(),
            timeout_ms: 1000,
            max_storage_mib: 16,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()
        .unwrap();
        let (input, base) = built_in_manifest(&session).unwrap();
        let project = &input.projects[0];
        let edit = project.dependency_edit.as_ref().unwrap();
        let source = base.join("workspace");
        #[cfg(unix)]
        for relative in source_files(&source).unwrap() {
            use std::os::unix::fs::PermissionsExt;
            let path = source.join(&relative);
            let mut permissions = fs::metadata(&path).unwrap().permissions();
            let mode = permissions.mode() & !0o222;
            permissions.set_mode(if relative == edit.path {
                mode | 0o111
            } else {
                mode
            });
            fs::set_permissions(path, permissions).unwrap();
        }
        let frozen = inspect_snapshot(&source, project, "frozen").unwrap();
        let target = session.root.join("edited");
        copy_snapshot(&session, &source, &target).unwrap();
        let copied = inspect_snapshot(&target, project, "copy").unwrap();
        assert_eq!(frozen.blake3, copied.blake3);
        apply_edit(&target, edit).unwrap();
        let edited = inspect_snapshot(&target, project, "dependency-edit").unwrap();
        assert_ne!(frozen.blake3, edited.blake3);
        assert_eq!(frozen.cargo_lock_blake3, edited.cargo_lock_blake3);
        assert_eq!(frozen.files.len(), edited.files.len());
        assert!(
            frozen
                .files
                .iter()
                .zip(&edited.files)
                .all(|(before, after)| before.executable == after.executable)
        );
        assert_eq!(
            frozen.blake3,
            inspect_snapshot(&source, project, "after-edit")
                .unwrap()
                .blake3
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(source.join(&edit.path))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o222,
                0
            );
        }
        assert_eq!(
            frozen
                .files
                .iter()
                .zip(&edited.files)
                .filter(|(before, after)| before.blake3 != after.blake3)
                .count(),
            1
        );
    }

    #[test]
    fn dependency_edit_requires_one_exact_match() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("lib.rs");
        let edit = DependencyEdit {
            path: "lib.rs".into(),
            before: "6 * 7".into(),
            after: "40 + 2".into(),
        };
        fs::write(&path, "fn answer() -> u32 { 6 * 7 }").unwrap();
        apply_edit(directory.path(), &edit).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "fn answer() -> u32 { 40 + 2 }"
        );
        assert!(apply_edit(directory.path(), &edit).is_err());
        fs::write(&path, "6 * 7 + 6 * 7").unwrap();
        assert!(apply_edit(directory.path(), &edit).is_err());
    }

    #[test]
    fn cargo_dependency_paths_cannot_leave_the_snapshot() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("Cargo.toml"), "[package]\nname='test'\nversion='0.1.0'\n[dependencies]\nexternal={path='../outside'}\n").unwrap();
        assert!(validate_cargo_paths(directory.path()).is_err());
        fs::create_dir(directory.path().join("consumer")).unwrap();
        fs::write(
            directory.path().join("Cargo.toml"),
            "[workspace]\nmembers=['consumer']\n",
        )
        .unwrap();
        fs::write(
            directory.path().join("consumer/Cargo.toml"),
            "[dependencies]\nanswer={path='../answer'}\n",
        )
        .unwrap();
        validate_cargo_paths(directory.path()).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn snapshot_rejects_symbolic_link_escapes() {
        let directory = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("/etc/passwd", directory.path().join("input.rs")).unwrap();
        assert!(source_files(directory.path()).is_err());
    }
}
