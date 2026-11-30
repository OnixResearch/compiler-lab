use super::cache_protocol::{Artifact, Identity, Recordings, artifact};
use super::daemon::{DaemonKind, IsolatedDaemon, compiler_proof};
use super::{
    Backend, CommonOptions, Compiler, CompilerOptions, Outcome, Session, Toolchain, hash_file,
    process_passed, safe_relative,
};
use crate::process::{ProcessOutput, ProcessStatus};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

mod diagnostic;
mod observer;
use diagnostic::ExpectedDiagnostic;
pub use observer::Control as ObserverControl;

/// Revision reports carry this schema. `docs/validation.md` states the number.
const REPORT_SCHEMA: u32 = 2;

#[derive(clap::Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    #[command(flatten)]
    pub compiler: CompilerOptions,
    /// Read a schema 1 JSON sequence. Replay always starts with empty caches.
    #[arg(long)]
    pub sequence: Option<PathBuf>,
    /// Also compare each revision with these private persistent daemons.
    #[arg(long, value_enum)]
    pub daemon: Vec<DaemonKind>,
    #[arg(long, default_value = ".tools/bin")]
    pub daemon_tools: PathBuf,
    /// Run internal query assertions with an exact dated nightly toolchain.
    #[arg(long)]
    pub internal_toolchain: Option<String>,
    /// Repeat the source sequence with this compiler and the same retained cache.
    #[arg(long)]
    pub alternate_toolchain: Option<String>,
    /// Restart each selected daemon halfway through its source sequence.
    #[arg(long, requires = "daemon")]
    pub restart_daemons: bool,
    /// Compare controlled query work with the observer disabled and enabled.
    #[arg(long, value_enum, conflicts_with = "observer_replay")]
    pub observer_control: Option<ObserverControl>,
    /// Replay retained observer inputs with the same compiler and engine identities.
    #[arg(long, conflicts_with = "observer_control")]
    pub observer_replay: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sequence {
    pub schema: u32,
    /// Crates occur in dependency order. The final crate is the only binary.
    pub crates: Vec<CrateSpec>,
    pub revisions: Vec<Revision>,
    #[serde(default)]
    pub arguments: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrateSpec {
    pub name: String,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub binary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Revision {
    pub name: String,
    /// Each revision contains a complete source snapshot, not a patch.
    pub sources: BTreeMap<String, String>,
    pub expected: Expectation,
}

/// The execution variant retains the schema 1 wire format.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Expectation {
    Execution(Expected),
    Diagnostic(ExpectedDiagnostic),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expected {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

#[derive(Serialize)]
struct Observation {
    revision: usize,
    mode: String,
    outcome: Outcome,
    builds: Vec<ProcessOutput>,
    execution: Option<ProcessOutput>,
    executable_blake3: Option<String>,
    cache_files_before: usize,
    cache_files_after: usize,
    compiler_verified: bool,
    compiler_blake3: Option<String>,
    cache_protocol_valid: bool,
    detail: Option<String>,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    session.write("request.json", &serde_json::json!({
        "sequence": options.sequence, "daemon": options.daemon, "daemon_tools": options.daemon_tools,
        "toolchain": options.common.toolchain, "internal_toolchain": options.internal_toolchain,
        "alternate_toolchain": options.alternate_toolchain, "restart_daemons": options.restart_daemons,
        "backend": options.compiler.backend,
        "observer_control": options.observer_control, "observer_replay": options.observer_replay,
        "timeout_ms": options.common.timeout_ms, "max_storage_mib": options.common.max_storage_mib,
        "min_free_mib": options.common.min_free_mib,
    }))?;
    let mut observations = Vec::new();
    let mut recordings = Recordings::default();
    let mut compilers = Vec::new();
    let mut observer = observer::Report::new(
        options.observer_control.is_some() || options.observer_replay.is_some(),
    );
    let result = campaign(
        &mut session,
        &options,
        &mut observations,
        &mut recordings,
        &mut compilers,
        &mut observer,
    );
    if let Err(error) = &result
        && (options.observer_control.is_some() || options.observer_replay.is_some())
    {
        observer.interrupted(error);
    }
    let traces = recordings.save();
    let (mut passed, mut error, mut outcome) = match result {
        Ok(passed) => (
            passed,
            None,
            if passed { Outcome::Pass } else { Outcome::Fail },
        ),
        Err(error) => (
            false,
            Some(format!("{error:#}")),
            if error.is::<diagnostic::UnsupportedDaemon>() {
                Outcome::Unsupported
            } else {
                Outcome::from_error(&error)
            },
        ),
    };
    let cache_protocol = match traces {
        Ok(traces) => {
            if traces.iter().any(|trace| !trace.check.valid) {
                passed = false;
                if outcome == Outcome::Pass {
                    outcome = Outcome::Fail;
                }
            }
            traces
        }
        Err(trace_error) => {
            passed = false;
            outcome = Outcome::from_error(&trace_error);
            error = Some(format!(
                "{}Cache trace capture: {trace_error:#}",
                error.map(|error| format!("{error}. ")).unwrap_or_default()
            ));
            Vec::new()
        }
    };
    let detail = error
        .map(super::sentence)
        .or_else(|| passed.then(|| pass_detail(&observations)))
        .or_else(|| observer.failure_detail())
        .or_else(|| observation_failure(&observations));
    session.finish(&serde_json::json!({
        "schema": REPORT_SCHEMA, "kind": "revisions", "passed": passed, "outcome": outcome,
        "detail": detail, "observations": observations, "cache_protocol": cache_protocol,
        "observer": observer,
        "compilers": compilers, "history": "sequence.json", "reference": "non-incremental observations",
        "flags": base_flags(), "compiler_execution": "Direct builds invoke rustc in dependency order and stop at the first failed crate",
        "cache_reuse": "Internal cache hits remain unmeasured. Cache file counts show only cache state.",
        "cache_key_scope": "Declared Rust sources, transitive dependency sources and direct artifacts, manifests, compiler records, and command configuration",
        "protocol_sources": [
            "https://github.com/indexable-inc/ra-jit/blob/main/docs/cargo.md",
            "https://github.com/DioxusLabs/rustd/blob/main/docs/cargo.md",
            "https://github.com/indexable-inc/ra-jit/blob/main/docs/cache.md",
            "https://github.com/rust-lang/rust/blob/main/compiler/rustc_incremental/src/persist/clean.rs"
        ],
    }), passed)
}

/// The first revision that did not pass supplies the top-level cause.
fn observation_failure(observations: &[Observation]) -> Option<String> {
    observations.iter().find_map(|observation| {
        if observation.outcome == Outcome::Pass {
            return None;
        }
        let cause = observation
            .detail
            .clone()
            .unwrap_or_else(|| format!("The revision ended with {}.", observation.outcome.label()));
        Some(super::sentence(format!(
            "Revision {}: {cause}",
            observation.revision
        )))
    })
}

fn pass_detail(observations: &[Observation]) -> String {
    let executions = observations
        .iter()
        .filter(|row| row.execution.is_some())
        .count();
    let diagnostics = observations.len() - executions;
    format!(
        "{executions} program executions and {diagnostics} compiler diagnostics matched their expectations. The cache protocol check is valid."
    )
}

fn campaign(
    session: &mut Session,
    options: &Options,
    observations: &mut Vec<Observation>,
    recordings: &mut Recordings,
    compiler_records: &mut Vec<Artifact>,
    observer: &mut observer::Report,
) -> Result<bool> {
    let sequence = if let Some(path) = &options.sequence {
        let metadata = fs::symlink_metadata(path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                crate::process::AbsentInput {
                    subject: "The revision sequence".to_owned(),
                    path: path.display().to_string(),
                }
                .into()
            } else {
                anyhow::Error::new(error).context(format!(
                    "The revision sequence is unreadable at {}",
                    path.display()
                ))
            }
        })?;
        ensure!(
            metadata.is_file() && !metadata.file_type().is_symlink(),
            "The revision sequence is not a regular file at {}",
            path.display()
        );
        let bytes = fs::read(path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                crate::process::AbsentInput {
                    subject: "The revision sequence".to_owned(),
                    path: path.display().to_string(),
                }
                .into()
            } else {
                anyhow::Error::new(error).context(format!(
                    "The revision sequence is unreadable at {}",
                    path.display()
                ))
            }
        })?;
        session.write(
            "source-origin.json",
            &serde_json::json!({"path": path, "blake3": blake3::hash(&bytes).to_hex().to_string()}),
        )?;
        serde_json::from_slice(&bytes)
            .with_context(|| format!("Decode the revision sequence at {}", path.display()))?
    } else {
        builtin_sequence()
    };
    session.write("sequence.json", &sequence)?;
    validate_sequence(&sequence)?;
    if !options.daemon.is_empty()
        && sequence
            .revisions
            .iter()
            .any(|revision| matches!(revision.expected, Expectation::Diagnostic(_)))
    {
        return Err(diagnostic::UnsupportedDaemon.into());
    }
    ensure!(
        options.daemon.is_empty() || options.compiler.backend == Backend::Rustc,
        "Persistent daemons need the rustc backend"
    );
    let mut selected_compilers =
        Vec::with_capacity(1 + usize::from(options.alternate_toolchain.is_some()));
    for name in std::iter::once(&options.common.toolchain).chain(options.alternate_toolchain.iter())
    {
        ensure!(
            selected_compilers
                .iter()
                .all(|(compiler, _): &(Compiler, String)| compiler.toolchain.name != *name),
            "The alternate compiler must differ from the first compiler"
        );
        let compiler = Compiler::resolve(session, name, &options.compiler)?;
        let bytes = fs::read(session.root.join("compiler.json"))?;
        let identity = blake3::hash(&bytes).to_hex().to_string();
        let directory = session.root.join("compiler-identities");
        fs::create_dir_all(&directory)?;
        let path = directory.join(format!("{identity}.json"));
        fs::write(&path, bytes)?;
        compiler_records.push(artifact(&path)?);
        selected_compilers.push((compiler, identity));
    }
    let workspace = session.root.join("workspace");
    fs::create_dir(&workspace)?;
    write_manifests(&workspace, &sequence)?;
    let mut passed = true;
    let mut previous = BTreeMap::new();
    for (compiler_index, (compiler, identity)) in selected_compilers.iter().enumerate() {
        for (index, revision) in sequence.revisions.iter().enumerate() {
            if compiler_index == 0 {
                let history = session.root.join("history").join(format!("{index:04}"));
                fs::create_dir_all(&history)?;
                apply_snapshot(&history, &BTreeMap::new(), &revision.sources)?;
            }
            apply_snapshot(&workspace, &previous, &revision.sources)?;
            previous.clone_from(&revision.sources);
            for mode in ["non-incremental", "fresh-incremental", "reused-incremental"] {
                let target = session
                    .root
                    .join("targets")
                    .join(if mode == "reused-incremental" {
                        mode.to_owned()
                    } else {
                        format!("{compiler_index:02}-{index:04}-{mode}")
                    });
                let observation = compile_revision(
                    session, compiler, identity, recordings, &sequence, revision, index, mode,
                    &workspace, &target,
                )?;
                passed &= observation.outcome == Outcome::Pass;
                session.write(
                    &format!("results/{compiler_index:02}-{index:04}-{mode}.json"),
                    &observation,
                )?;
                observations.push(observation);
            }
        }
    }
    let toolchain = &selected_compilers[0].0.toolchain;
    let mut selected = BTreeSet::new();
    for &kind in &options.daemon {
        ensure!(
            selected.insert(kind.name()),
            "Daemon selection contains a duplicate"
        );
        let daemon = match IsolatedDaemon::create(session, kind, &options.daemon_tools) {
            Ok(daemon) => daemon,
            Err(error) => {
                observations.push(Observation {
                    revision: 0,
                    mode: kind.name().into(),
                    outcome: Outcome::Unavailable,
                    builds: Vec::new(),
                    execution: None,
                    executable_blake3: None,
                    cache_files_before: 0,
                    cache_files_after: 0,
                    compiler_verified: false,
                    compiler_blake3: None,
                    cache_protocol_valid: false,
                    detail: Some(format!("{error:#}")),
                });
                passed = false;
                continue;
            }
        };
        let bytes = serde_json::to_vec(&(toolchain, &daemon))?;
        let identity = blake3::hash(&bytes).to_hex().to_string();
        let path = session
            .root
            .join("compiler-identities")
            .join(format!("{identity}.json"));
        fs::write(&path, bytes)?;
        compiler_records.push(artifact(&path)?);
        let workspace = session.root.join(format!("{}-workspace", kind.name()));
        fs::create_dir(&workspace)?;
        write_manifests(&workspace, &sequence)?;
        let result = daemon_sequence(
            session,
            &daemon,
            toolchain,
            &identity,
            &sequence,
            &workspace,
            observations,
            recordings,
            options.restart_daemons,
        );
        // Shutdown runs after each error. It never addresses the user's daemon home.
        let shutdown = daemon.finish(session, toolchain, &workspace);
        match result {
            Ok(ok) => passed &= ok,
            Err(error) => {
                session.write(
                    &format!("{}-sequence-error.json", kind.name()),
                    &format!("{error:#}"),
                )?;
                passed = false;
            }
        }
        passed &= shutdown?;
    }
    if let Some(name) = &options.internal_toolchain {
        passed &= internal_assertions(session, name)?;
    }
    if options.observer_control.is_some() || options.observer_replay.is_some() {
        let (compiler, identity) = &selected_compilers[0];
        observer::run(session, options, compiler, identity, recordings, observer)?;
        passed &= observer.passed();
    }
    Ok(passed)
}

fn base_flags() -> [&'static str; 5] {
    [
        "--edition=2021",
        "-Copt-level=0",
        "-Cdebuginfo=0",
        "-Ccodegen-units=1",
        "-Cpanic=abort",
    ]
}

#[allow(clippy::too_many_arguments)]
fn compile_revision(
    session: &mut Session,
    compiler: &Compiler,
    compiler_identity: &str,
    recordings: &mut Recordings,
    sequence: &Sequence,
    revision: &Revision,
    index: usize,
    mode: &str,
    workspace: &Path,
    target: &Path,
) -> Result<Observation> {
    fs::create_dir_all(target)?;
    let incremental = mode != "non-incremental";
    let cache = target.join("incremental");
    let before = count_files(&cache)?;
    let mut builds = Vec::new();
    let mut outcome = Outcome::Pass;
    let mut execution = None;
    let mut executable_blake3 = None;
    let mut protocol_valid = true;
    let mut detail = None;
    let mut matched_diagnostic = false;
    let epoch = blake3::hash(b"direct rustc without a persistent server")
        .to_hex()
        .to_string();
    for krate in &sequence.crates {
        let output_path = if krate.binary {
            target.join(&krate.name)
        } else {
            target.join(format!("lib{}.rlib", krate.name))
        };
        let diagnostic = match &revision.expected {
            Expectation::Diagnostic(expected) if expected.crate_name == krate.name => {
                Some(expected)
            }
            _ => None,
        };
        let mut command = compiler.command(0)?;
        command
            .current_dir(workspace)
            .args(base_flags())
            .arg("--crate-name")
            .arg(&krate.name)
            .arg("--crate-type")
            .arg(if krate.binary { "bin" } else { "rlib" })
            .arg(crate_source(krate))
            .arg("-o")
            .arg(&output_path)
            .arg("-L")
            .arg(format!("dependency={}", target.display()));
        if diagnostic.is_some() {
            command.arg("--error-format=json");
        }
        if incremental {
            command.arg(format!(
                "-Cincremental={}",
                cache.join(&krate.name).display()
            ));
        }
        for dependency in &krate.dependencies {
            command.arg("--extern").arg(format!(
                "{dependency}={}",
                target.join(format!("lib{dependency}.rlib")).display()
            ));
        }
        let (sources, dependencies) =
            declared_inputs(sequence, revision, krate, workspace, Some(target));
        let inputs = Identity::capture(&sources, &dependencies, compiler_identity, &command)?;
        let (recorder, snapshot) =
            recordings.request(session, &output_path, krate.binary, &epoch, inputs)?;
        // A successful fresh invocation must produce its own output artifact.
        if output_path.exists() {
            fs::remove_file(&output_path)?;
        }
        let archive = session.command_archive(
            &format!("revision-{index:04}-{mode}-{}", krate.name),
            &command,
        )?;
        let build = session.capture(&mut command, &archive, None)?;
        let ok = process_passed(&build);
        matched_diagnostic = diagnostic.is_some_and(|expected| expected.matches(&build))
            && !output_path.try_exists()?;
        recorder.build(&build, ok || matched_diagnostic, &archive)?;
        if let Some(expected) = diagnostic {
            if matched_diagnostic {
                detail = Some(format!(
                    "Crate {} emitted {}. No program ran.",
                    krate.name, expected.code
                ));
            } else {
                outcome = execution_outcome(&build);
                detail = Some(format!(
                    "Expected error {} from crate {} without an output artifact",
                    expected.code, krate.name
                ));
            }
        } else if !ok {
            outcome = Outcome::from_process(&build);
            detail = Some(format!(
                "Unexpected compiler failure in crate {}",
                krate.name
            ));
        } else if !output_path.is_file() {
            outcome = Outcome::Fail;
            detail = Some("The successful compiler invocation has no output artifact".into());
        } else {
            let inputs = Identity::capture(&sources, &dependencies, compiler_identity, &command)?;
            recorder.bind(inputs, &epoch, &output_path, &snapshot)?;
            if krate.binary {
                let Expectation::Execution(expected) = &revision.expected else {
                    anyhow::bail!("A diagnostic revision cannot execute a binary");
                };
                executable_blake3 = Some(hash_file(&output_path)?);
                let mut execute = Command::new(&output_path);
                execute.current_dir(workspace).args(&sequence.arguments);
                let archive = session
                    .command_archive(&format!("revision-{index:04}-{mode}-execute"), &execute)?;
                let output = session.capture(&mut execute, &archive, None)?;
                recorder.execute(
                    &output,
                    &expected.stdout,
                    &expected.stderr,
                    expected.exit_code,
                    &archive,
                )?;
                if !matches_expected(&output, expected) {
                    outcome = execution_outcome(&output);
                }
                execution = Some(output);
            }
        }
        // Protocol success means a published artifact, not an expected rejection.
        let checked = recorder.finish_request(ok && outcome == Outcome::Pass)?;
        if !checked.valid {
            protocol_valid = false;
            outcome = Outcome::Fail;
            detail = checked.detail;
        }
        builds.push(build);
        if !ok || outcome != Outcome::Pass {
            break;
        }
    }
    let after = count_files(&cache)?;
    let verified = matched_diagnostic
        || (builds.len() == sequence.crates.len() && builds.iter().all(process_passed));
    // A rejected build need not produce cache files. Record the actual counts.
    let cache_state_observed = !incremental
        || ((matched_diagnostic || after > 0)
            && (mode != "reused-incremental"
                || before > 0
                || sequence.revisions[..index]
                    .iter()
                    .all(|r| matches!(r.expected, Expectation::Diagnostic(_)))));
    if !cache_state_observed && outcome == Outcome::Pass {
        outcome = Outcome::Unverified;
        detail = Some("Incremental cache state lacks evidence".into());
    }
    Ok(Observation {
        revision: index,
        mode: mode.into(),
        outcome,
        builds,
        execution,
        executable_blake3,
        cache_files_before: before,
        cache_files_after: after,
        compiler_verified: verified,
        compiler_blake3: Some(compiler_identity.into()),
        cache_protocol_valid: protocol_valid,
        detail,
    })
}

fn declared_inputs(
    sequence: &Sequence,
    revision: &Revision,
    krate: &CrateSpec,
    workspace: &Path,
    target: Option<&Path>,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut names: BTreeSet<_> = krate.dependencies.iter().map(String::as_str).collect();
    for dependency in sequence.crates.iter().rev() {
        if names.contains(dependency.name.as_str()) {
            names.extend(dependency.dependencies.iter().map(String::as_str));
        }
    }
    let mut sources = Vec::new();
    let mut dependencies = vec![
        workspace.join("Cargo.toml"),
        workspace.join(&krate.name).join("Cargo.toml"),
    ];
    for path in revision.sources.keys() {
        let owner = path.split('/').next().unwrap_or_default();
        if owner == krate.name {
            sources.push(workspace.join(path));
        } else if names.contains(owner) {
            dependencies.push(workspace.join(path));
        }
    }
    for dependency in &names {
        dependencies.push(workspace.join(dependency).join("Cargo.toml"));
    }
    if let Some(target) = target {
        for dependency in &krate.dependencies {
            dependencies.push(target.join(format!("lib{dependency}.rlib")));
        }
    }
    if workspace.join("Cargo.lock").is_file() {
        dependencies.push(workspace.join("Cargo.lock"));
    }
    (sources, dependencies)
}

fn execution_outcome(output: &ProcessOutput) -> Outcome {
    match output.status {
        ProcessStatus::Timeout | ProcessStatus::StorageLimit => Outcome::from_process(output),
        _ => Outcome::Fail,
    }
}

fn matches_expected(output: &ProcessOutput, expected: &Expected) -> bool {
    matches!(
        output.status,
        ProcessStatus::Success | ProcessStatus::Failure
    ) && output.exit_code == Some(expected.exit_code)
        && output.stdout_matches(&expected.stdout)
        && output.stderr_matches(&expected.stderr)
}

fn count_files(root: &Path) -> Result<usize> {
    if !root.exists() {
        return Ok(0);
    }
    let mut count = 0;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            count += count_files(&entry.path())?;
        } else if kind.is_file() {
            count += 1;
        }
    }
    Ok(count)
}

fn crate_source(krate: &CrateSpec) -> String {
    format!(
        "{}/src/{}.rs",
        krate.name,
        if krate.binary { "main" } else { "lib" }
    )
}

fn validate_sequence(sequence: &Sequence) -> Result<()> {
    ensure!(
        sequence.schema == 1,
        "The revision sequence holds schema {}, not 1",
        sequence.schema
    );
    ensure!(
        !sequence.crates.is_empty() && !sequence.revisions.is_empty(),
        "Sequence must contain crates and revisions"
    );
    let mut names = BTreeSet::new();
    for (index, krate) in sequence.crates.iter().enumerate() {
        ensure!(
            !krate.name.is_empty()
                && krate
                    .name
                    .bytes()
                    .enumerate()
                    .all(|(i, byte)| byte.is_ascii_alphabetic()
                        || byte == b'_'
                        || (i > 0 && byte.is_ascii_digit())),
            "Invalid crate name"
        );
        ensure!(
            krate.binary == (index + 1 == sequence.crates.len()),
            "The final crate must be the only binary"
        );
        ensure!(
            krate.dependencies.iter().all(|name| names.contains(name)),
            "Dependencies must precede their users"
        );
        ensure!(names.insert(krate.name.clone()), "Duplicate crate name");
    }
    let mut revisions = BTreeSet::new();
    for revision in &sequence.revisions {
        ensure!(
            !revision.name.is_empty() && revisions.insert(&revision.name),
            "Revision names must be nonempty and unique"
        );
        if let Expectation::Diagnostic(expected) = &revision.expected {
            expected.validate(&names, &revision.sources)?;
        }
        for path in revision.sources.keys() {
            let path = Path::new(path);
            safe_relative(path)?;
            ensure!(
                path.extension().is_some_and(|ext| ext == "rs"),
                "Snapshots contain Rust source files only"
            );
            let first = path
                .components()
                .next()
                .context("Empty source path")?
                .as_os_str();
            ensure!(
                sequence
                    .crates
                    .iter()
                    .any(|krate| first == std::ffi::OsStr::new(&krate.name)),
                "Source lies outside declared crates"
            );
        }
        for krate in &sequence.crates {
            ensure!(
                revision.sources.contains_key(&crate_source(krate)),
                "Revision omits a crate root"
            );
        }
    }
    Ok(())
}

fn apply_snapshot(
    root: &Path,
    previous: &BTreeMap<String, String>,
    next: &BTreeMap<String, String>,
) -> Result<()> {
    for path in previous.keys().filter(|path| !next.contains_key(*path)) {
        safe_relative(Path::new(path))?;
        let target = root.join(path);
        reject_links(root, &target)?;
        fs::remove_file(target)?;
    }
    for (path, source) in next {
        safe_relative(Path::new(path))?;
        let target = root.join(path);
        reject_links(root, &target)?;
        if previous.get(path) == Some(source) {
            continue;
        }
        fs::create_dir_all(target.parent().context("Source has no directory")?)?;
        fs::write(target, source)?;
    }
    Ok(())
}

fn reject_links(root: &Path, target: &Path) -> Result<()> {
    let relative = target.strip_prefix(root)?;
    let mut current = root.to_owned();
    for part in relative.components() {
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(metadata) => ensure!(
                !metadata.file_type().is_symlink(),
                "Source path contains a symbolic link"
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn write_manifests(root: &Path, sequence: &Sequence) -> Result<()> {
    let members: Vec<_> = sequence
        .crates
        .iter()
        .map(|krate| krate.name.as_str())
        .collect();
    fs::write(
        root.join("Cargo.toml"),
        format!(
            "[workspace]\nresolver = \"2\"\nmembers = {}\n[profile.dev]\nopt-level = 0\ndebug = 0\ncodegen-units = 1\npanic = \"abort\"\n",
            serde_json::to_string(&members)?
        ),
    )?;
    for krate in &sequence.crates {
        let directory = root.join(&krate.name);
        fs::create_dir_all(&directory)?;
        let mut manifest = format!(
            "[package]\nname = {:?}\nversion = \"0.0.0\"\nedition = \"2021\"\n[dependencies]\n",
            krate.name
        );
        for dependency in &krate.dependencies {
            manifest.push_str(&format!(
                "{dependency} = {{ path = \"../{dependency}\" }}\n"
            ));
        }
        fs::write(directory.join("Cargo.toml"), manifest)?;
    }
    Ok(())
}

fn daemon_build(
    daemon: &IsolatedDaemon,
    toolchain: &Toolchain,
    workspace: &Path,
) -> Result<Command> {
    let mut command = daemon.command(toolchain, workspace)?;
    command
        .args(["build", "--offline"])
        .env("CARGO_ENCODED_RUSTFLAGS", base_flags()[1..].join("\x1f"));
    Ok(command)
}

#[allow(clippy::too_many_arguments)]
fn daemon_sequence(
    session: &mut Session,
    daemon: &IsolatedDaemon,
    toolchain: &Toolchain,
    compiler_identity: &str,
    sequence: &Sequence,
    workspace: &Path,
    observations: &mut Vec<Observation>,
    recordings: &mut Recordings,
    restart: bool,
) -> Result<bool> {
    let mut previous = BTreeMap::new();
    let mut passed = true;
    let binary = sequence.crates.last().context("No binary crate")?;
    let executable = workspace.join("target/debug").join(&binary.name);
    for (index, revision) in sequence.revisions.iter().enumerate() {
        let Expectation::Execution(expected) = &revision.expected else {
            return Err(diagnostic::UnsupportedDaemon.into());
        };
        let previous_epoch = if restart && index > 0 && index == sequence.revisions.len() / 2 {
            let epoch = daemon.epoch(session)?;
            ensure!(
                daemon.stop(session, toolchain, workspace, "restart")?,
                "The private daemon did not stop before its restart"
            );
            Some(epoch)
        } else {
            None
        };
        apply_snapshot(workspace, &previous, &revision.sources)?;
        previous.clone_from(&revision.sources);
        if index == 0 || previous_epoch.is_some() {
            prepare_daemon(session, daemon, toolchain, workspace, index)?;
        }
        let epoch = daemon.epoch(session)?;
        if let Some(previous_epoch) = previous_epoch {
            ensure!(
                epoch != previous_epoch,
                "The daemon restart did not change its socket epoch"
            );
        }
        let before = count_files(&daemon.root)?;
        let (sources, dependencies) = declared_inputs(sequence, revision, binary, workspace, None);
        let mut command = daemon_build(daemon, toolchain, workspace)?;
        let inputs = Identity::capture(&sources, &dependencies, compiler_identity, &command)?;
        let (recorder, snapshot) =
            recordings.request(session, &executable, true, &epoch, inputs)?;
        // An earlier output cannot count as a fresh daemon result.
        if executable.exists() {
            fs::remove_file(&executable)?;
        }
        let archive = session.command_archive(
            &format!("revision-{index:04}-{}-build", daemon.kind.name()),
            &command,
        )?;
        let build = session.capture(&mut command, &archive, None)?;
        let verified = compiler_proof(&build, daemon.kind);
        recorder.build(&build, verified, &archive)?;
        let mut outcome = if !process_passed(&build) {
            Outcome::from_process(&build)
        } else if !verified {
            Outcome::Unverified
        } else {
            Outcome::Pass
        };
        let mut detail =
            (!verified).then(|| "No daemon compiler marker proves this revision".into());
        let mut execution = None;
        let mut digest = None;
        if verified && executable.is_file() {
            let inputs = Identity::capture(&sources, &dependencies, compiler_identity, &command)?;
            let epoch = daemon.epoch(session)?;
            recorder.bind(inputs, &epoch, &executable, &snapshot)?;
            digest = Some(hash_file(&executable)?);
            let mut execute = Command::new(&executable);
            execute.current_dir(workspace).args(&sequence.arguments);
            let archive = session.command_archive(
                &format!("revision-{index:04}-{}-execute", daemon.kind.name()),
                &execute,
            )?;
            let output = session.capture(&mut execute, &archive, None)?;
            recorder.execute(
                &output,
                &expected.stdout,
                &expected.stderr,
                expected.exit_code,
                &archive,
            )?;
            if !matches_expected(&output, expected) {
                outcome = execution_outcome(&output);
            }
            execution = Some(output);
        } else if verified {
            outcome = Outcome::Fail;
            detail = Some("The successful daemon invocation has no output artifact".into());
        }
        let status = daemon.status(
            session,
            toolchain,
            workspace,
            &format!("revision-{index:04}-{}-status", daemon.kind.name()),
        )?;
        if !process_passed(&status) {
            outcome = Outcome::from_process(&status);
        }
        let final_epoch = daemon.epoch(session)?;
        if final_epoch != epoch {
            recorder.restart(&final_epoch)?;
        }
        let checked = recorder.finish_request(outcome == Outcome::Pass)?;
        if !checked.valid {
            outcome = Outcome::Fail;
            detail = checked.detail;
        }
        let observation = Observation {
            revision: index,
            mode: daemon.kind.name().into(),
            outcome,
            builds: vec![build],
            execution,
            executable_blake3: digest,
            cache_files_before: before,
            cache_files_after: count_files(&daemon.root)?,
            compiler_verified: verified,
            compiler_blake3: Some(compiler_identity.into()),
            cache_protocol_valid: checked.valid,
            detail,
        };
        passed &= observation.outcome == Outcome::Pass;
        session.write(
            &format!("results/{index:04}-{}.json", daemon.kind.name()),
            &observation,
        )?;
        observations.push(observation);
    }
    Ok(passed)
}

fn prepare_daemon(
    session: &mut Session,
    daemon: &IsolatedDaemon,
    toolchain: &Toolchain,
    workspace: &Path,
    index: usize,
) -> Result<()> {
    let preparation = session.run(
        &format!("{}-prepare-{index:04}", daemon.kind.name()),
        &mut daemon_build(daemon, toolchain, workspace)?,
    )?;
    ensure!(process_passed(&preparation), "Daemon preparation failed");
    let started = Instant::now();
    let mut ready = false;
    let mut attempt = 0;
    while started.elapsed() < session.timeout {
        let status = daemon.status(
            session,
            toolchain,
            workspace,
            &format!("{}-ready-{index:04}-{attempt:04}", daemon.kind.name()),
        )?;
        let marker = format!("{}: ready", workspace.display());
        ready = process_passed(&status)
            && status
                .stdout
                .lines()
                .chain(status.stderr.lines())
                .any(|line| line.trim() == marker);
        if ready || !process_passed(&status) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        attempt += 1;
    }
    ensure!(
        ready,
        "Daemon workspace did not become ready before the deadline"
    );
    daemon.verify_private_state()
}

pub fn builtin_sequence() -> Sequence {
    let crates = vec![
        CrateSpec {
            name: "value".into(),
            dependencies: vec![],
            binary: false,
        },
        CrateSpec {
            name: "logic".into(),
            dependencies: vec!["value".into()],
            binary: false,
        },
        CrateSpec {
            name: "probe".into(),
            dependencies: vec!["logic".into()],
            binary: true,
        },
    ];
    let base: BTreeMap<String, String> = [
        (
            "value/src/lib.rs".into(),
            "pub fn value() -> i64 { 7 }\n".into(),
        ),
        (
            "logic/src/lib.rs".into(),
            "pub fn result() -> i64 { value::value() * 3 }\n".into(),
        ),
        (
            "probe/src/main.rs".into(),
            "fn main() { println!(\"{}\", logic::result()); }\n".into(),
        ),
    ]
    .into();
    let mut edited = base.clone();
    edited.insert(
        "logic/src/lib.rs".into(),
        "pub fn result() -> i64 { value::value() * 3 + 1 }\n".into(),
    );
    let mut inserted = edited.clone();
    inserted.insert(
        "logic/src/lib.rs".into(),
        "pub fn unrelated() -> i64 { 99 }\npub fn result() -> i64 { value::value() * 3 + 1 }\n"
            .into(),
    );
    let mut dependency = edited.clone();
    dependency.insert(
        "value/src/lib.rs".into(),
        "pub fn value() -> i64 { 11 }\n".into(),
    );
    let revisions = [
        ("initial", base.clone(), 21),
        ("unchanged", base.clone(), 21),
        ("function-edit", edited.clone(), 22),
        ("unrelated-item-insertion", inserted, 22),
        ("unrelated-item-removal", edited, 22),
        ("dependency-edit", dependency, 34),
        ("revert", base, 21),
    ]
    .into_iter()
    .map(|(name, sources, output)| Revision {
        name: name.into(),
        sources,
        expected: Expectation::Execution(Expected {
            stdout: format!("{output}\n"),
            stderr: String::new(),
            exit_code: 0,
        }),
    })
    .collect();
    Sequence {
        schema: 1,
        crates,
        revisions,
        arguments: vec![],
    }
}

fn internal_assertions(session: &mut Session, name: &str) -> Result<bool> {
    ensure!(
        name == crate::PINNED_NIGHTLY,
        "Internal assertions need an exact dated nightly"
    );
    let toolchain = Toolchain::resolve(session, name)?;
    session.write("internal-compiler.json", &toolchain)?;
    let root = session.root.join("internal");
    fs::create_dir(&root)?;
    let source = include_str!("revision_fixtures/query_load.rs");
    fs::write(root.join("fixture.rs"), source)?;
    let mut outputs = Vec::new();
    let mut supported = true;
    for revision in ["bpass1", "bpass2"] {
        let mut command = toolchain.rustc_command();
        command
            .current_dir(&root)
            .args([
                "fixture.rs",
                "--crate-name",
                "struct_point",
                "--crate-type",
                "rlib",
                "--edition=2021",
                "-Zquery-dep-graph",
                "-Zincremental-verify-ich",
                "-Zhuman-readable-cgu-names",
                "-Ccodegen-units=16",
                "--cfg",
                revision,
            ])
            .arg(format!("-Cincremental={}", root.join("cache").display()))
            .arg("-o")
            .arg(root.join("fixture.rlib"));
        let output = session.run(&format!("internal-{revision}"), &mut command)?;
        supported &= process_passed(&output);
        outputs.push(output);
        if !supported {
            break;
        }
    }
    let mut negative = None;
    let mut negative_preparation = None;
    if supported {
        // The control must reject a false dirty assertion on unchanged source.
        let control = source.replace(
            "loaded_from_disk = \"typeck_root\"",
            "except = \"typeck_root\"",
        );
        fs::write(root.join("negative-control.rs"), &control)?;
        for revision in ["bpass1", "bpass2"] {
            let mut command = toolchain.rustc_command();
            command
                .current_dir(&root)
                .args([
                    "negative-control.rs",
                    "--crate-name",
                    "struct_point",
                    "--crate-type",
                    "rlib",
                    "--edition=2021",
                    "-Zquery-dep-graph",
                    "-Zincremental-verify-ich",
                    "-Zhuman-readable-cgu-names",
                    "-Ccodegen-units=16",
                    "--cfg",
                    revision,
                ])
                .arg(format!(
                    "-Cincremental={}",
                    root.join("control-cache").display()
                ))
                .arg("-o")
                .arg(root.join("control.rlib"));
            let output = session.run(&format!("internal-control-{revision}"), &mut command)?;
            if revision == "bpass1" {
                let ok = process_passed(&output);
                negative_preparation = Some(output);
                if !ok {
                    break;
                }
            } else {
                negative = Some(output);
            }
        }
    }
    let control_proved = negative.as_ref().is_some_and(|output| {
        output.status == ProcessStatus::Failure
            && output.stderr.contains("should be dirty but is not")
            && !output.stderr.contains("internal compiler error")
    });
    let passed = supported && control_proved;
    let outcome = if passed {
        Outcome::Pass
    } else if let Some(output) = outputs.iter().find(|output| !process_passed(output)) {
        if output.stderr.contains("unknown unstable option")
            || output.stderr.contains("unknown feature")
            || output.stderr.contains("unrecognized attribute")
        {
            Outcome::Unsupported
        } else {
            Outcome::from_process(output)
        }
    } else {
        Outcome::Unverified
    };
    session.write("internal-assertions.json", &serde_json::json!({"toolchain": toolchain, "outputs": outputs,
        "negative_control": negative, "negative_preparation": negative_preparation, "passed": passed,
        "outcome": outcome,
        "assertions": ["rustc_clean", "loaded_from_disk=typeck_root", "rustc_partition_reused", "rustc_partition_codegened"], "source": source,
    }))?;
    Ok(passed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn native_output_matches_exact_expected_bytes() -> Result<()> {
        let shell = super::super::find_tool("sh")?;
        for (script, stdout, stderr, exit_code, expected_match) in [
            ("printf '\\357\\277\\275'", "\u{fffd}", "", 0, true),
            ("printf '\\377'", "\u{fffd}", "", 0, false),
            ("printf '\\357\\277\\275' >&2", "", "\u{fffd}", 0, true),
            ("printf '\\377' >&2", "", "\u{fffd}", 0, false),
            (
                "printf '\\357\\277\\275'; printf '\\357\\277\\275' >&2; exit 23",
                "\u{fffd}",
                "\u{fffd}",
                23,
                true,
            ),
        ] {
            let output = crate::process::run_command(
                Command::new(&shell).args(["-c", script]),
                Duration::from_secs(5),
            )?;
            let decoded: ProcessOutput = serde_json::from_slice(&serde_json::to_vec(&output)?)?;
            let expected = Expected {
                stdout: stdout.into(),
                stderr: stderr.into(),
                exit_code,
            };
            assert_eq!(
                matches_expected(&decoded, &expected),
                expected_match,
                "{script}"
            );
        }
        Ok(())
    }

    #[test]
    fn snapshots_preserve_unchanged_remove_and_revert_states() {
        let sequence = builtin_sequence();
        validate_sequence(&sequence).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let mut previous = BTreeMap::new();
        for revision in &sequence.revisions {
            apply_snapshot(temp.path(), &previous, &revision.sources).unwrap();
            for (path, source) in &revision.sources {
                assert_eq!(fs::read_to_string(temp.path().join(path)).unwrap(), *source);
            }
            previous = revision.sources.clone();
        }
        assert_eq!(
            sequence.revisions.first().unwrap().sources,
            sequence.revisions.last().unwrap().sources
        );
        let initial = &sequence.revisions[0].sources;
        assert_eq!(*initial, sequence.revisions[1].sources);
        assert_ne!(*initial, sequence.revisions[2].sources);
    }

    #[test]
    fn removed_source_does_not_survive_replay() {
        let temp = tempfile::tempdir().unwrap();
        let initial = BTreeMap::from([
            ("a.rs".into(), "fn a() {}".into()),
            ("b.rs".into(), "fn b() {}".into()),
        ]);
        let next = BTreeMap::from([("a.rs".into(), "fn a() {}".into())]);
        apply_snapshot(temp.path(), &BTreeMap::new(), &initial).unwrap();
        apply_snapshot(temp.path(), &initial, &next).unwrap();
        assert!(!temp.path().join("b.rs").exists());
        apply_snapshot(temp.path(), &next, &initial).unwrap();
        assert!(temp.path().join("b.rs").is_file());
    }

    #[test]
    fn forward_dependencies_and_source_escape_are_rejected() {
        let mut sequence = builtin_sequence();
        sequence.crates[0].dependencies.push("logic".into());
        assert!(validate_sequence(&sequence).is_err());
        let mut sequence = builtin_sequence();
        sequence.revisions[0]
            .sources
            .insert("../escape.rs".into(), String::new());
        assert!(validate_sequence(&sequence).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symbolic_link_cannot_redirect_a_snapshot() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();
        symlink(external.path(), temp.path().join("crate")).unwrap();
        let sources = BTreeMap::from([("crate/lib.rs".into(), "pub fn value() {}".into())]);
        assert!(apply_snapshot(temp.path(), &BTreeMap::new(), &sources).is_err());
        assert!(!external.path().join("lib.rs").exists());
    }
}
