//! MIR checks and optional, separate executable comparisons.
//! Flag reference: <https://rustc-dev-guide.rust-lang.org/mir/debugging.html>.

use super::regression::{
    FailureKind as RegressionFailureKind, SourceFailure, preserves_ice, save_source_failure,
};
use super::{
    Backend, CommonOptions, Compiler, CompilerOptions, Outcome, Session, Toolchain, hash_file,
    process_passed,
};
use crate::process::{ProcessOutput, ProcessStatus};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

#[derive(clap::Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    #[command(flatten)]
    pub compiler: CompilerOptions,
    /// Use one standalone source instead of the built-in set.
    #[arg(long)]
    pub source: Option<PathBuf>,
    /// Use this edition for the source and all probes.
    #[arg(long, default_value = "2024", value_parser = ["2015", "2018", "2021", "2024"])]
    pub edition: String,
    /// Retain pass dumps for this rustc filter, for example all or SimplifyCfg.
    #[arg(long)]
    pub dump_mir: Option<String>,
    /// Execute child binaries and compare MIR levels zero and four.
    #[arg(long)]
    pub compare_executables: bool,
    /// Repeat checks with a linked debug-assertion compiler toolchain.
    #[arg(long, requires = "debug_provenance")]
    pub debug_toolchain: Option<String>,
    /// Retain a build log or configuration for the supplied debug compiler.
    #[arg(long, requires = "debug_toolchain")]
    pub debug_provenance: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum CheckKind {
    Emit,
    Validate,
    Optimized,
}

impl CheckKind {
    fn name(self) -> &'static str {
        match self {
            Self::Emit => "emit",
            Self::Validate => "validate",
            Self::Optimized => "optimized",
        }
    }

    fn flags(self) -> Vec<String> {
        let mut flags = vec!["--emit=mir".into()];
        match self {
            Self::Emit => {}
            Self::Validate => flags.push("-Zvalidate-mir".into()),
            Self::Optimized => {
                flags.push("-Zvalidate-mir".into());
                flags.push("-Zmir-opt-level=4".into());
            }
        }
        flags
    }
}

const KINDS: [CheckKind; 3] = [CheckKind::Emit, CheckKind::Validate, CheckKind::Optimized];
const FIXTURES: [(&str, &str, &str); 3] = [
    (
        "control_flow",
        include_str!("mir_fixtures/control_flow.rs"),
        "control-flow:37\n",
    ),
    (
        "drop_order",
        include_str!("mir_fixtures/drop_order.rs"),
        "drop-order:213\n",
    ),
    (
        "iterators",
        include_str!("mir_fixtures/iterators.rs"),
        "iterators:93:1\n",
    ),
];

#[derive(Debug, Serialize)]
struct Source {
    name: String,
    origin: String,
    path: PathBuf,
    blake3: String,
    expected_stdout: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum FailureKind {
    CompilerRejection,
    Ice,
    Terminated,
    UnsupportedFlags,
    Resource,
    ToolUnavailable,
    Harness,
    MissingArtifact,
    IncompleteOutput,
    RuntimeFailure,
}

#[derive(Debug, Serialize)]
struct Observation {
    outcome: Outcome,
    failure: Option<FailureKind>,
    detail: String,
    process: Option<ProcessOutput>,
}

#[derive(Debug)]
struct InputStorageLimit;

impl std::fmt::Display for InputStorageLimit {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Input exceeds the storage limit")
    }
}

impl std::error::Error for InputStorageLimit {}

impl Observation {
    fn error(error: anyhow::Error) -> Self {
        let outcome = if error.downcast_ref::<InputStorageLimit>().is_some() {
            Outcome::StorageLimit
        } else {
            Outcome::from_error(&error)
        };
        let failure = match outcome {
            Outcome::Unavailable => FailureKind::ToolUnavailable,
            Outcome::StorageLimit | Outcome::Timeout => FailureKind::Resource,
            _ => FailureKind::Harness,
        };
        Self {
            outcome,
            failure: Some(failure),
            detail: format!("{error:#}"),
            process: None,
        }
    }

    fn absent(outcome: Outcome, detail: &str) -> Self {
        Self {
            outcome,
            failure: None,
            detail: super::sentence(detail.to_owned()),
            process: None,
        }
    }

    fn passed(&self) -> bool {
        self.outcome == Outcome::Pass
    }
}

#[derive(Debug, Serialize)]
struct Artifact {
    path: PathBuf,
    bytes: u64,
    blake3: String,
}

#[derive(Debug, Serialize)]
struct Capability {
    kind: CheckKind,
    arguments: Vec<String>,
    observation: Observation,
}

#[derive(Debug, Serialize)]
struct MirCheck {
    source: String,
    kind: CheckKind,
    arguments: Vec<String>,
    observation: Observation,
    mir: Option<Artifact>,
    dumps: Vec<Artifact>,
}

#[derive(Debug, Serialize)]
struct Execution {
    mir_level: u8,
    arguments: Vec<String>,
    compile: Observation,
    execution: Option<Observation>,
    stdout: Option<Artifact>,
}

#[derive(Debug, Serialize)]
struct SemanticCheck {
    source: String,
    outcome: Outcome,
    detail: String,
    executions: Vec<Execution>,
}

#[derive(Debug, Serialize)]
struct Configuration {
    role: String,
    requested_toolchain: String,
    backend: Backend,
    identity: Option<Toolchain>,
    resolution: Observation,
    build_provenance: Option<Artifact>,
    provenance_origin: Option<PathBuf>,
    assertion_activation_observed: bool,
    assertion_evidence_note: String,
    capabilities: Vec<Capability>,
    mir_checks: Vec<MirCheck>,
    semantic_checks: Vec<SemanticCheck>,
    passed: bool,
}

#[derive(Serialize)]
struct Report<'a> {
    schema: u32,
    module: &'static str,
    request: serde_json::Value,
    sources: &'a [Source],
    source_preparation: &'a Observation,
    configurations: &'a [Configuration],
    semantic_comparisons_requested: bool,
    semantic_scope: &'static str,
    outcome: Outcome,
    passed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

/// The pass sentence names the configurations and the checks that ran.
fn pass_detail(configurations: &[Configuration]) -> String {
    let checks = configurations
        .iter()
        .map(|configuration| configuration.mir_checks.len())
        .sum::<usize>();
    let noun = if configurations.len() == 1 {
        "configuration"
    } else {
        "configurations"
    };
    format!(
        "Every one of the {checks} MIR checks passed for {} {noun}, and executable equivalence stays out of scope.",
        configurations.len()
    )
}

/// The report outcome follows the source preparation, the passing flags, and the refused flags.
fn report_outcome(
    preparation: &Observation,
    passed: bool,
    configurations: &[Configuration],
) -> Outcome {
    if !preparation.passed() {
        return preparation.outcome;
    }
    if passed {
        return Outcome::Pass;
    }
    let refused = configurations
        .iter()
        .flat_map(|configuration| &configuration.capabilities)
        .any(|capability| capability.observation.outcome == Outcome::Unsupported);
    if refused {
        return Outcome::Unsupported;
    }
    configurations
        .iter()
        .map(|configuration| &configuration.resolution)
        .find(|resolution| resolution.outcome != Outcome::Pass)
        .map_or(Outcome::Fail, |resolution| resolution.outcome)
}

/// A preparation failure keeps its own outcome rather than a bare fail.
#[test]
fn a_preparation_failure_keeps_its_outcome() {
    let preparation = Observation::absent(Outcome::HarnessError, "Cannot open the MIR input");
    assert_eq!(
        report_outcome(&preparation, false, &[]),
        Outcome::HarnessError
    );
    let ready = Observation::absent(Outcome::Pass, "Sources retained");
    assert_eq!(report_outcome(&ready, false, &[]), Outcome::Fail);
}

/// The flags that the selected compiler refused.
fn unsupported_flags(configurations: &[Configuration]) -> Vec<String> {
    let mut flags: Vec<String> = configurations
        .iter()
        .flat_map(|configuration| &configuration.capabilities)
        .filter(|capability| capability.observation.outcome == Outcome::Unsupported)
        .flat_map(|capability| capability.arguments.iter())
        .filter(|argument| argument.starts_with("-Z"))
        .cloned()
        .collect();
    flags.sort();
    flags.dedup();
    flags
}

/// The flag probe names the flag that the compiler refused.
fn flag_probe_detail(flags: &[String], unsupported: usize) -> String {
    let noun = if unsupported == 1 { "check" } else { "checks" };
    if flags.is_empty() {
        return super::sentence(format!(
            "The selected compiler did not pass the flag probe for {unsupported} MIR {noun}"
        ));
    }
    super::sentence(format!(
        "The selected compiler does not support {}, so {unsupported} MIR {noun} stay unsupported",
        flags.join(" and ")
    ))
}

pub fn run(options: Options) -> Result<bool> {
    ensure!(
        options.debug_toolchain.is_some() == options.debug_provenance.is_some(),
        "Supply both debug compiler options"
    );
    ensure!(
        options
            .dump_mir
            .as_ref()
            .is_none_or(|filter| !filter.trim().is_empty()),
        "The MIR dump filter must not be empty"
    );
    if let Some(source) = &options.source {
        ensure!(
            source.is_file(),
            "The MIR source is not a file at {}",
            source.display()
        );
    }
    let mut session = options.common.session()?;
    let request = serde_json::json!({
        "out": options.common.out,
        "toolchain": options.common.toolchain,
        "backend": options.compiler.backend,
        "timeout_ms": options.common.timeout_ms,
        "max_storage_mib": options.common.max_storage_mib,
        "min_free_mib": options.common.min_free_mib,
        "source": options.source,
        "edition": options.edition,
        "dump_mir": options.dump_mir,
        "compare_executables": options.compare_executables,
        "debug_toolchain": options.debug_toolchain,
        "debug_provenance": options.debug_provenance,
    });
    session.write("request.json", &request)?;
    let (sources, preparation) = match prepare_sources(&mut session, &options) {
        Ok(sources) => (
            sources,
            Observation::absent(Outcome::Pass, "Sources retained"),
        ),
        Err(error) => (Vec::new(), Observation::error(error)),
    };
    let mut configurations = Vec::new();
    if preparation.passed() {
        configurations.push(check_configuration(
            &mut session,
            &options,
            &sources,
            "selected",
            &options.common.toolchain,
            None,
        ));
        if let Some(toolchain) = &options.debug_toolchain {
            configurations.push(check_configuration(
                &mut session,
                &options,
                &sources,
                "debug",
                toolchain,
                options.debug_provenance.as_deref(),
            ));
        }
    }
    let passed = preparation.passed()
        && !configurations.is_empty()
        && configurations
            .iter()
            .all(|configuration| configuration.passed);
    let unsupported = configurations
        .iter()
        .flat_map(|configuration| &configuration.mir_checks)
        .filter(|check| check.kind == CheckKind::Validate)
        .filter(|check| check.observation.outcome == Outcome::Unsupported)
        .count();
    let flags = unsupported_flags(&configurations);
    let detail = if !passed && unsupported > 0 {
        Some(flag_probe_detail(&flags, unsupported))
    } else if !passed {
        first_blocked_cause(&preparation, &configurations)
    } else {
        Some(pass_detail(&configurations))
    };
    let report = Report {
        schema: 1,
        module: "mir",
        request,
        sources: &sources,
        source_preparation: &preparation,
        configurations: &configurations,
        semantic_comparisons_requested: options.compare_executables,
        semantic_scope: "MIR success does not prove executable equivalence. Executable comparisons cover only these runs.",
        outcome: report_outcome(&preparation, passed, &configurations),
        passed,
        detail,
    };
    session.finish(&report, passed)
}

/// The first cause that a blocked run recorded.
fn first_blocked_cause(
    preparation: &Observation,
    configurations: &[Configuration],
) -> Option<String> {
    std::iter::once(preparation)
        .chain(configurations.iter().map(|item| &item.resolution))
        .chain(
            configurations
                .iter()
                .flat_map(|item| item.capabilities.iter())
                .map(|item| &item.observation),
        )
        .find(|item| item.outcome != Outcome::Pass && !item.detail.is_empty())
        .map(|item| item.detail.clone())
}

fn prepare_sources(session: &mut Session, options: &Options) -> Result<Vec<Source>> {
    fs::create_dir(session.root.join("sources"))?;
    let mut sources = Vec::new();
    if let Some(path) = &options.source {
        let destination = session.root.join("sources/supplied.rs");
        copy_input(session, path, &destination, options.common.max_storage_mib)?;
        sources.push(Source {
            name: "supplied".into(),
            origin: path.display().to_string(),
            blake3: hash_file(&destination)?,
            path: destination,
            expected_stdout: None,
        });
    } else {
        for (name, text, expected) in FIXTURES {
            session.check_storage()?;
            let path = session.root.join(format!("sources/{name}.rs"));
            fs::write(&path, text)?;
            session.check_storage()?;
            sources.push(Source {
                name: name.into(),
                origin: format!("builtin:mir/{name}.rs"),
                path,
                blake3: blake3::hash(text.as_bytes()).to_hex().to_string(),
                expected_stdout: Some(expected.into()),
            });
        }
    }
    Ok(sources)
}

fn input_file(path: &Path) -> Result<fs::File> {
    ensure!(
        !path
            .components()
            .any(|part| matches!(part, Component::ParentDir)),
        "Input paths must not contain parent components"
    );
    let absolute = std::path::absolute(path)?;
    let file = open_input(&absolute)
        .with_context(|| format!("Cannot open the MIR input {}", path.display()))?;
    ensure!(file.metadata()?.is_file(), "Input must be a regular file");
    Ok(file)
}

#[cfg(unix)]
fn open_input(path: &Path) -> Result<fs::File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    let mut directory = fs::File::open("/")?;
    let mut components = path.components().peekable();
    while let Some(component) = components.next() {
        let Component::Normal(name) = component else {
            ensure!(
                matches!(component, Component::RootDir | Component::CurDir),
                "Input paths must not contain parent components"
            );
            continue;
        };
        let name = std::ffi::CString::new(name.as_bytes())?;
        let mut flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC;
        if components.peek().is_some() {
            flags |= libc::O_DIRECTORY;
        }
        // Each descriptor anchors the next component. Symbolic links cannot escape the source path.
        let descriptor = unsafe { libc::openat(directory.as_raw_fd(), name.as_ptr(), flags) };
        if descriptor < 0 {
            let error = std::io::Error::last_os_error();
            if matches!(error.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP)) {
                return Err(anyhow::Error::new(error).context(format!(
                    "The input path {} reaches a symbolic link at {name:?}. Resolve the link first",
                    path.display()
                )));
            }
            return Err(error.into());
        }
        // The successful open returns a new descriptor with one owner.
        directory = unsafe { fs::File::from_raw_fd(descriptor) };
    }
    Ok(directory)
}

#[cfg(not(unix))]
fn open_input(path: &Path) -> Result<fs::File> {
    let mut ancestor = PathBuf::new();
    for part in path.components() {
        ancestor.push(part.as_os_str());
        ensure!(
            !fs::symlink_metadata(&ancestor)?.file_type().is_symlink(),
            "Input paths must not use symbolic links"
        );
    }
    Ok(fs::File::open(path)?)
}

fn copy_input(session: &Session, source: &Path, destination: &Path, limit_mib: u64) -> Result<()> {
    let input = input_file(source)?;
    let limit = limit_mib.saturating_mul(1024 * 1024);
    if input.metadata()?.len() > limit {
        return Err(InputStorageLimit.into());
    }
    session.check_storage()?;
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    let mut input = input.take(limit.saturating_add(1));
    let mut buffer = [0_u8; 64 * 1024];
    let mut total = 0_u64;
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        total += count as u64;
        if total > limit {
            return Err(InputStorageLimit.into());
        }
        output.write_all(&buffer[..count])?;
        session.check_storage()?;
    }
    Ok(())
}

fn check_configuration(
    session: &mut Session,
    options: &Options,
    sources: &[Source],
    role: &str,
    name: &str,
    provenance: Option<&Path>,
) -> Configuration {
    let mut configuration = Configuration {
        role: role.into(), requested_toolchain: name.into(),
        backend: options.compiler.backend,
        identity: None,
        resolution: Observation::absent(Outcome::Unverified, "Compiler resolution did not run"),
        build_provenance: None, provenance_origin: provenance.map(Path::to_path_buf),
        assertion_activation_observed: false,
        assertion_evidence_note: "Build provenance is a supplied record. It does not prove compiler assertion activation.".into(),
        capabilities: Vec::new(), mir_checks: Vec::new(), semantic_checks: Vec::new(), passed: false,
    };
    let root = session.root.join(role);
    let preparation = (|| -> Result<Compiler> {
        fs::create_dir(&root)?;
        if let Some(provenance) = provenance {
            let retained = root.join("debug-build-provenance");
            copy_input(
                session,
                provenance,
                &retained,
                options.common.max_storage_mib,
            )?;
            configuration.build_provenance = Some(artifact(&retained)?);
        }
        let compiler = Compiler::resolve(session, name, &options.compiler)?;
        session.write(&format!("{role}/compiler.json"), &compiler.toolchain)?;
        session.write(
            &format!("{role}/backend.json"),
            &serde_json::json!({"backend": options.compiler.backend}),
        )?;
        Ok(compiler)
    })();
    let compiler = match preparation {
        Ok(compiler) => compiler,
        Err(error) => {
            configuration.resolution = Observation::error(error);
            record_blocked_checks(&mut configuration, options, sources);
            return configuration;
        }
    };
    let toolchain = compiler.toolchain.clone();
    configuration.resolution = Observation::absent(Outcome::Pass, "Selected compiler resolved");
    let probe = root.join("capability.rs");
    if let Err(error) = fs::write(&probe, "fn main() { std::hint::black_box(1_u32); }\n")
        .map_err(anyhow::Error::from)
        .and_then(|()| session.check_storage())
    {
        configuration.resolution = Observation::error(error);
        configuration.identity = Some(toolchain);
        record_blocked_checks(&mut configuration, options, sources);
        return configuration;
    }
    for kind in KINDS {
        let probe_root = root.join(format!("probe-{}", kind.name()));
        let capability = probe_capability(
            session,
            options,
            &toolchain,
            &probe,
            &probe_root,
            role,
            kind,
        );
        for source in sources {
            let check = if capability.observation.passed() {
                compile_mir(session, options, &toolchain, source, &root, role, kind)
            } else {
                MirCheck {
                    source: source.name.clone(),
                    kind,
                    arguments: requested_flags(options, kind),
                    observation: Observation::absent(
                        capability.observation.outcome,
                        "The selected compiler did not pass the flag probe",
                    ),
                    mir: None,
                    dumps: Vec::new(),
                }
            };
            configuration.mir_checks.push(check);
        }
        configuration.capabilities.push(capability);
    }
    if options.compare_executables {
        let supported = configuration
            .capabilities
            .iter()
            .all(|probe| probe.observation.passed());
        for source in sources {
            configuration.semantic_checks.push(if supported {
                compare_executables(session, options, &compiler, source, &root, role)
            } else {
                let outcome = configuration
                    .capabilities
                    .iter()
                    .find(|probe| !probe.observation.passed())
                    .map_or(Outcome::Unverified, |probe| probe.observation.outcome);
                SemanticCheck {
                    source: source.name.clone(),
                    outcome,
                    detail: "Executable comparisons need successful flag probes".into(),
                    executions: Vec::new(),
                }
            });
        }
    }
    configuration.passed = configuration
        .capabilities
        .iter()
        .all(|probe| probe.observation.passed())
        && configuration
            .mir_checks
            .iter()
            .all(|check| check.observation.passed())
        && configuration
            .semantic_checks
            .iter()
            .all(|check| check.outcome == Outcome::Pass);
    configuration.identity = Some(toolchain);
    configuration
}

fn requested_flags(options: &Options, kind: CheckKind) -> Vec<String> {
    let mut arguments = vec![format!("--edition={}", options.edition)];
    arguments.extend(kind.flags());
    if kind == CheckKind::Optimized
        && let Some(filter) = &options.dump_mir
    {
        arguments.push(format!("-Zdump-mir={filter}"));
    }
    arguments
}

fn record_blocked_checks(configuration: &mut Configuration, options: &Options, sources: &[Source]) {
    let outcome = configuration.resolution.outcome;
    let cause = format!(
        "The compiler prerequisite did not pass: {}",
        configuration.resolution.detail
    );
    for kind in KINDS {
        configuration.capabilities.push(Capability {
            kind,
            arguments: requested_flags(options, kind),
            observation: Observation::absent(outcome, &cause),
        });
        for source in sources {
            configuration.mir_checks.push(MirCheck {
                source: source.name.clone(),
                kind,
                arguments: requested_flags(options, kind),
                observation: Observation::absent(outcome, &cause),
                mir: None,
                dumps: Vec::new(),
            });
        }
    }
    if options.compare_executables {
        for source in sources {
            configuration.semantic_checks.push(SemanticCheck {
                source: source.name.clone(),
                outcome,
                detail: cause.clone(),
                executions: Vec::new(),
            });
        }
    }
}

fn compiler_command(toolchain: &Toolchain, edition: &str) -> Command {
    let mut command = toolchain.rustc_command();
    configure_command(&mut command, edition);
    command
}

fn backend_command(compiler: &Compiler, edition: &str) -> Result<Command> {
    let mut command = compiler.command(0)?;
    configure_command(&mut command, edition);
    Ok(command)
}

fn configure_command(command: &mut Command, edition: &str) {
    command
        .env_remove("RUSTC_BOOTSTRAP")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("RUSTC_ICE")
        .env_remove("RUSTC_FORCE_RUSTC_VERSION")
        .env_remove("RUSTC_OVERRIDE_VERSION_STRING");
    command
        .arg(format!("--edition={edition}"))
        .arg("--crate-name=mir_case")
        .arg("--color=never");
}

fn command_arguments(command: &Command) -> Vec<String> {
    command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

fn add_dump_flags(command: &mut Command, filter: &str, directory: &Path) {
    command.arg(format!("-Zdump-mir={filter}"));
    let mut argument = std::ffi::OsString::from("-Zdump-mir-dir=");
    argument.push(directory);
    command.arg(argument);
}

fn probe_capability(
    session: &mut Session,
    options: &Options,
    toolchain: &Toolchain,
    source: &Path,
    root: &Path,
    role: &str,
    kind: CheckKind,
) -> Capability {
    let mut command = compiler_command(toolchain, &options.edition);
    command
        .args(kind.flags())
        .arg(source)
        .arg("-o")
        .arg(root.join("probe.mir"));
    if kind == CheckKind::Optimized
        && let Some(filter) = &options.dump_mir
    {
        add_dump_flags(&mut command, filter, &root.join("dumps"));
    }
    command.current_dir(root);
    let arguments = command_arguments(&command);
    let result = (|| -> Result<Observation> {
        fs::create_dir(root)?;
        let process = session.run(&format!("mir-{role}-probe-{}", kind.name()), &mut command)?;
        let mut observation = compiler_observation(process, true, &arguments);
        export_ice(
            session,
            options,
            toolchain,
            source,
            "builtin:mir/capability.rs",
            &command,
            &observation,
        )?;
        if observation.passed() && !root.join("probe.mir").is_file() {
            observation.outcome = Outcome::Unverified;
            observation.failure = Some(FailureKind::MissingArtifact);
            observation.detail = "The flag probe did not produce MIR.".into();
        }
        Ok(observation)
    })();
    Capability {
        kind,
        arguments,
        observation: result.unwrap_or_else(Observation::error),
    }
}

fn compile_mir(
    session: &mut Session,
    options: &Options,
    toolchain: &Toolchain,
    source: &Source,
    root: &Path,
    role: &str,
    kind: CheckKind,
) -> MirCheck {
    let directory = root.join(format!("{}-{}", source.name, kind.name()));
    let mir_path = directory.join("output.mir");
    let dump_path = directory.join("dumps");
    let mut command = compiler_command(toolchain, &options.edition);
    command
        .args(kind.flags())
        .arg(&source.path)
        .arg("-o")
        .arg(&mir_path)
        .current_dir(&directory);
    let dump_requested = kind == CheckKind::Optimized && options.dump_mir.is_some();
    if let Some(filter) = options.dump_mir.as_deref().filter(|_| dump_requested) {
        add_dump_flags(&mut command, filter, &dump_path);
    }
    let mut check = MirCheck {
        source: source.name.clone(),
        kind,
        arguments: command_arguments(&command),
        observation: Observation::absent(Outcome::Unverified, "The MIR check did not run"),
        mir: None,
        dumps: Vec::new(),
    };
    let result = (|| -> Result<()> {
        fs::create_dir(&directory)?;
        let process = session.run(
            &format!("mir-{role}-{}-{}", source.name, kind.name()),
            &mut command,
        )?;
        check.observation = compiler_observation(process, false, &check.arguments);
        export_ice(
            session,
            options,
            toolchain,
            &source.path,
            &source.origin,
            &command,
            &check.observation,
        )?;
        if mir_path.is_file() {
            check.mir = Some(artifact(&mir_path)?);
        }
        if dump_path.is_dir() {
            collect_artifacts(&dump_path, &mut check.dumps)?;
        }
        if check.observation.passed() && check.mir.as_ref().is_none_or(|mir| mir.bytes == 0) {
            check.observation.outcome = Outcome::Unverified;
            check.observation.failure = Some(FailureKind::MissingArtifact);
            check.observation.detail =
                super::sentence("The compiler did not preserve nonempty MIR".to_owned());
        }
        if check.observation.passed() && dump_requested && check.dumps.is_empty() {
            check.observation.outcome = Outcome::Unverified;
            check.observation.failure = Some(FailureKind::MissingArtifact);
            check.observation.detail =
                super::sentence("The requested MIR filter produced no pass dumps".to_owned());
        }
        session.check_storage()
    })();
    if let Err(error) = result {
        check.observation = Observation::error(error);
    }
    check
}

fn artifact(path: &Path) -> Result<Artifact> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(metadata.is_file(), "Artifacts must be regular files");
    Ok(Artifact {
        path: path.into(),
        bytes: metadata.len(),
        blake3: hash_file(path)?,
    })
}

fn collect_artifacts(root: &Path, artifacts: &mut Vec<Artifact>) -> Result<()> {
    let mut entries = fs::read_dir(root)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let kind = entry.file_type()?;
        ensure!(
            !kind.is_symlink(),
            "MIR dumps must not contain symbolic links"
        );
        if kind.is_dir() {
            collect_artifacts(&entry.path(), artifacts)?;
        } else if kind.is_file() {
            artifacts.push(artifact(&entry.path())?);
        }
    }
    Ok(())
}

/// The unsupported refusal names the flags that the compiler refused.
fn refused_flags_detail(arguments: &[String]) -> String {
    let mut flags: Vec<&str> = arguments
        .iter()
        .map(String::as_str)
        .filter(|argument| argument.starts_with("-Z"))
        .collect();
    flags.sort();
    flags.dedup();
    if flags.is_empty() {
        return "The selected compiler did not pass the flag probe".to_owned();
    }
    format!(
        "The selected compiler does not support {}",
        flags.join(" and ")
    )
}

fn compiler_observation(process: ProcessOutput, probe: bool, arguments: &[String]) -> Observation {
    let mut outcome = Outcome::from_process(&process);
    let mut failure = None;
    let detail: String;
    if matches!(
        process.status,
        ProcessStatus::Timeout | ProcessStatus::StorageLimit
    ) {
        failure = Some(FailureKind::Resource);
        detail = "Compiler resource limit reached".to_owned();
    } else if process_passed(&process) {
        detail = "Compiler check succeeded".to_owned();
    } else if ice_diagnostic(&process.stderr) {
        failure = Some(FailureKind::Ice);
        outcome = Outcome::Fail;
        detail = "Compiler reported an internal error".to_owned();
    } else if unsupported_diagnostic(&process.stderr) {
        failure = Some(FailureKind::UnsupportedFlags);
        outcome = Outcome::Unsupported;
        detail = refused_flags_detail(arguments);
    } else if process.exit_code.is_none() {
        failure = Some(FailureKind::Terminated);
        detail = "Compiler terminated without an exit code".to_owned();
    } else {
        failure = Some(FailureKind::CompilerRejection);
        detail = if probe {
            "Compiler rejected the capability probe".to_owned()
        } else {
            "Compiler rejected the source".to_owned()
        };
    }
    Observation {
        outcome,
        failure,
        detail: super::sentence(detail),
        process: Some(process),
    }
}

fn export_ice(
    session: &Session,
    options: &Options,
    toolchain: &Toolchain,
    source: &Path,
    origin: &str,
    command: &Command,
    observation: &Observation,
) -> Result<()> {
    if observation.failure != Some(FailureKind::Ice) {
        return Ok(());
    }
    let Some(process) = &observation.process else {
        return Ok(());
    };
    if !preserves_ice(process, &process.stderr, process.exit_code) {
        return Ok(());
    }
    session.check_storage()?;
    let directory = command
        .get_current_dir()
        .context("The ICE command has no evidence directory")?;
    let relative = directory.strip_prefix(&session.root)?;
    let retained = directory.join("source.rs");
    copy_input(session, source, &retained, options.common.max_storage_mib)?;
    let mut rustc_args = Vec::new();
    let mut arguments = command.get_args();
    while let Some(argument) = arguments.next() {
        if argument == source.as_os_str() {
            continue;
        }
        if argument == "-o" {
            arguments
                .next()
                .context("The compiler output argument is absent")?;
            continue;
        }
        let argument = argument.to_str().context("Compiler flags must use UTF-8")?;
        if argument.starts_with("-Zdump-mir-dir=") {
            continue;
        }
        rustc_args.push(argument.to_owned());
    }
    let failure = SourceFailure {
        schema: 1,
        source: PathBuf::from("source.rs"),
        source_blake3: hash_file(&retained)?,
        rustc_args,
        kind: RegressionFailureKind::Ice,
        diagnostic: process.stderr.clone(),
        expected_exit: process.exit_code,
        toolchain: toolchain.name.clone(),
        compiler_identity: serde_json::to_value(toolchain)?,
        commands: serde_json::json!({
            "program": command.get_program(),
            "arguments": command_arguments(command),
            "directory": directory,
        }),
        source_origin: serde_json::json!({ "module": "mir", "origin": origin, "snapshot": source }),
        fuzzer_origin: serde_json::Value::Null,
        eligibility: Outcome::Pass,
        reference_outcome: None,
        build: process.clone(),
        execution: None,
    };
    save_source_failure(session, relative, &failure)?;
    session.check_storage()
}

fn ice_diagnostic(stderr: &str) -> bool {
    stderr.contains("internal compiler error:")
        || stderr.contains("the compiler unexpectedly panicked")
        || (stderr.contains("thread 'rustc'") && stderr.contains("panicked at"))
        || (stderr.contains("thread 'rustc") && stderr.contains("panicked at"))
}

pub(super) fn unsupported_diagnostic(stderr: &str) -> bool {
    stderr.contains("only accepted on the nightly compiler")
        || stderr.contains("unknown unstable option:")
        || stderr.contains("Unrecognized option:")
        || stderr.contains("unknown emission type:")
}

fn compare_executables(
    session: &mut Session,
    options: &Options,
    compiler: &Compiler,
    source: &Source,
    root: &Path,
    role: &str,
) -> SemanticCheck {
    let mut executions = Vec::new();
    for level in [0, 4] {
        executions.push(execute_level(
            session, options, compiler, source, root, role, level,
        ));
    }
    let (outcome, detail) = semantic_outcome(&executions, source.expected_stdout.as_deref());
    SemanticCheck {
        source: source.name.clone(),
        outcome,
        detail,
        executions,
    }
}

fn execute_level(
    session: &mut Session,
    options: &Options,
    compiler: &Compiler,
    source: &Source,
    root: &Path,
    role: &str,
    level: u8,
) -> Execution {
    let directory = root.join(format!("{}-execute-{level}", source.name));
    let binary = directory.join("program");
    let stdout_path = directory.join("stdout.bin");
    let mut execution = Execution {
        mir_level: level,
        arguments: Vec::new(),
        compile: Observation::absent(Outcome::Unverified, "Executable compilation did not run"),
        execution: None,
        stdout: None,
    };
    let mut command = match backend_command(compiler, &options.edition) {
        Ok(command) => command,
        Err(error) => {
            execution.compile = Observation::error(error);
            return execution;
        }
    };
    command
        .args(["--emit=link", "-Zvalidate-mir", "-Cdebug-assertions=yes"])
        .arg(format!("-Zmir-opt-level={level}"))
        .arg(&source.path)
        .arg("-o")
        .arg(&binary)
        .current_dir(&directory);
    execution.arguments = command_arguments(&command);
    let result = (|| -> Result<()> {
        fs::create_dir(&directory)?;
        let process = session.run(
            &format!("mir-{role}-{}-compile-{level}", source.name),
            &mut command,
        )?;
        execution.compile = compiler_observation(process, false, &execution.arguments);
        export_ice(
            session,
            options,
            &compiler.toolchain,
            &source.path,
            &source.origin,
            &command,
            &execution.compile,
        )?;
        if !execution.compile.passed() {
            return Ok(());
        }
        let mut command = Command::new(&binary);
        command.current_dir(&directory);
        let process = session.run_to_file(
            &format!("mir-{role}-{}-execute-{level}", source.name),
            &mut command,
            &stdout_path,
        )?;
        let observation = runtime_observation(process);
        execution.execution = Some(observation);
        if stdout_path.is_file() {
            execution.stdout = Some(artifact(&stdout_path)?);
        }
        session.check_storage()
    })();
    if let Err(error) = result {
        if execution.compile.passed() {
            execution.execution = Some(Observation::error(error));
        } else {
            execution.compile = Observation::error(error);
        }
    }
    execution
}

fn runtime_observation(process: ProcessOutput) -> Observation {
    let mut outcome = Outcome::from_process(&process);
    let mut failure = if matches!(
        process.status,
        ProcessStatus::Timeout | ProcessStatus::StorageLimit
    ) {
        Some(FailureKind::Resource)
    } else if process_passed(&process) {
        None
    } else {
        Some(FailureKind::RuntimeFailure)
    };
    if process_passed(&process) && process.stderr.len() > crate::process::OUTPUT_LIMIT {
        outcome = Outcome::Unverified;
        failure = Some(FailureKind::IncompleteOutput);
    }
    Observation {
        outcome,
        failure,
        detail: "Bounded executable observation".into(),
        process: Some(process),
    }
}

fn semantic_outcome(executions: &[Execution], expected: Option<&str>) -> (Outcome, String) {
    for execution in executions {
        if !execution.compile.passed() {
            return (
                execution.compile.outcome,
                "Executable compilation did not pass".into(),
            );
        }
        match &execution.execution {
            Some(observation) if observation.passed() => {}
            Some(observation) => {
                return (
                    observation.outcome,
                    "Executable execution did not pass".into(),
                );
            }
            None => return (Outcome::Unverified, "Executable execution is absent".into()),
        }
    }
    if executions.len() != 2 {
        return (Outcome::Unverified, "Both MIR levels must execute".into());
    }
    let (Some(first), Some(second)) = (&executions[0].stdout, &executions[1].stdout) else {
        return (
            Outcome::Unverified,
            "Complete executable output is absent".into(),
        );
    };
    let stderr = |index: usize| {
        executions[index]
            .execution
            .as_ref()
            .and_then(|observation| observation.process.as_ref())
            .map(|process| process.stderr.as_str())
    };
    if first.bytes != second.bytes || first.blake3 != second.blake3 || stderr(0) != stderr(1) {
        return (
            Outcome::Fail,
            "Executable outputs differ between MIR levels".into(),
        );
    }
    if let Some(expected) = expected
        && (first.bytes != expected.len() as u64
            || first.blake3 != blake3::hash(expected.as_bytes()).to_hex().as_str()
            || stderr(0) != Some(""))
    {
        return (
            Outcome::Fail,
            "Executable output does not match the built-in oracle".into(),
        );
    }
    (
        Outcome::Pass,
        "Executable observations match for these inputs".into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn an_input_through_a_symbolic_link_names_the_link() {
        let work = tempfile::tempdir().unwrap();
        let record = work.path().join("record.json");
        fs::write(&record, b"{}").unwrap();
        let link = work.path().join("link.json");
        std::os::unix::fs::symlink(&record, &link).unwrap();
        let error = format!("{:#}", input_file(&link).unwrap_err());
        assert!(
            error.contains("reaches a symbolic link"),
            "The error names the link: {error}"
        );
    }

    fn process(status: ProcessStatus, code: Option<i32>, stderr: &str) -> ProcessOutput {
        ProcessOutput {
            peak_group_rss_bytes: None,
            termination: crate::process::ProcessTermination::unknown(
                crate::process::UnknownTermination::Unavailable,
            ),
            status,
            exit_code: code,
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
            stdout: String::new(),
            stderr: stderr.into(),
            elapsed_ms: 0,
        }
    }

    #[test]
    fn exit_101_is_not_ice_evidence() {
        let observation = compiler_observation(
            process(ProcessStatus::Failure, Some(101), "error: invalid source"),
            false,
            &[],
        );
        assert_eq!(observation.failure, Some(FailureKind::CompilerRejection));
        assert_eq!(observation.outcome, Outcome::Fail);
        let observation = compiler_observation(
            process(
                ProcessStatus::Failure,
                Some(101),
                "error: internal compiler error: broken MIR",
            ),
            false,
            &[],
        );
        assert_eq!(observation.failure, Some(FailureKind::Ice));
    }

    #[test]
    fn resource_status_precedes_partial_diagnostics() {
        let observation = compiler_observation(
            process(
                ProcessStatus::Timeout,
                None,
                "error: internal compiler error: incomplete",
            ),
            false,
            &[],
        );
        assert_eq!(observation.outcome, Outcome::Timeout);
        assert_eq!(observation.failure, Some(FailureKind::Resource));
        let observation =
            compiler_observation(process(ProcessStatus::StorageLimit, None, ""), false, &[]);
        assert_eq!(observation.outcome, Outcome::StorageLimit);
    }

    /// The flag probe detail names the refused flags.
    #[test]
    fn a_flag_probe_detail_names_the_refused_flags() {
        assert_eq!(
            flag_probe_detail(&["-Zvalidate-mir".to_owned()], 3),
            "The selected compiler does not support -Zvalidate-mir, so 3 MIR checks stay unsupported."
        );
        assert_eq!(
            flag_probe_detail(
                &["-Zmir-opt-level=4".to_owned(), "-Zvalidate-mir".to_owned()],
                3
            ),
            "The selected compiler does not support -Zmir-opt-level=4 and -Zvalidate-mir, so 3 MIR checks stay unsupported."
        );
        assert_eq!(
            flag_probe_detail(&[], 1),
            "The selected compiler did not pass the flag probe for 1 MIR check."
        );
    }

    /// The dump probe carries the filter that the caller set.
    #[test]
    fn the_dump_probe_carries_the_caller_filter() {
        let mut command = Command::new("rustc");
        add_dump_flags(&mut command, "[", Path::new("/tmp/dumps"));
        let arguments = command_arguments(&command);
        assert_eq!(arguments, vec!["-Zdump-mir=[", "-Zdump-mir-dir=/tmp/dumps"]);
    }

    #[test]
    fn stable_flag_rejection_is_not_a_source_failure() {
        let observation = compiler_observation(
            process(
                ProcessStatus::Failure,
                Some(1),
                "error: the option `Z` is only accepted on the nightly compiler",
            ),
            true,
            &["-Zvalidate-mir".to_owned()],
        );
        assert_eq!(
            observation.detail,
            "The selected compiler does not support -Zvalidate-mir."
        );
        assert_eq!(observation.outcome, Outcome::Unsupported);
        assert_eq!(observation.failure, Some(FailureKind::UnsupportedFlags));
    }

    fn execution(level: u8, stdout: &str, stderr: &str, status: ProcessStatus) -> Execution {
        Execution {
            mir_level: level,
            arguments: Vec::new(),
            compile: Observation::absent(Outcome::Pass, "Compilation succeeded"),
            execution: Some(runtime_observation(process(status, Some(0), stderr))),
            stdout: Some(Artifact {
                path: PathBuf::from("stdout.bin"),
                bytes: stdout.len() as u64,
                blake3: blake3::hash(stdout.as_bytes()).to_hex().to_string(),
            }),
        }
    }

    #[test]
    fn equal_failed_executions_cannot_prove_semantics() {
        let executions = [
            execution(0, "", "", ProcessStatus::Timeout),
            execution(4, "", "", ProcessStatus::Timeout),
        ];
        assert_eq!(semantic_outcome(&executions, None).0, Outcome::Timeout);
        assert_eq!(semantic_outcome(&[], None).0, Outcome::Unverified);
    }

    #[test]
    fn semantic_oracle_and_stderr_are_independent_boundaries() {
        let executions = [
            execution(0, "wrong\n", "", ProcessStatus::Success),
            execution(4, "wrong\n", "", ProcessStatus::Success),
        ];
        assert_eq!(semantic_outcome(&executions, None).0, Outcome::Pass);
        assert_eq!(
            semantic_outcome(&executions, Some("right\n")).0,
            Outcome::Fail
        );
        let executions = [
            execution(0, "same", "first", ProcessStatus::Success),
            execution(4, "same", "second", ProcessStatus::Success),
        ];
        assert_eq!(semantic_outcome(&executions, None).0, Outcome::Fail);
    }

    #[test]
    fn divergent_or_absent_output_cannot_pass_semantics() {
        let mut executions = [
            execution(0, "first", "", ProcessStatus::Success),
            execution(4, "second", "", ProcessStatus::Success),
        ];
        assert_eq!(semantic_outcome(&executions, None).0, Outcome::Fail);
        executions[1].stdout = None;
        assert_eq!(semantic_outcome(&executions, None).0, Outcome::Unverified);
        executions[1].execution = None;
        assert_eq!(semantic_outcome(&executions, None).0, Outcome::Unverified);
    }

    #[test]
    fn truncated_stderr_cannot_count_as_equal_output() {
        let stderr = "x".repeat(crate::process::OUTPUT_LIMIT + 1);
        let executions = [
            execution(0, "same", &stderr, ProcessStatus::Success),
            execution(4, "same", &stderr, ProcessStatus::Success),
        ];
        assert_eq!(semantic_outcome(&executions, None).0, Outcome::Unverified);
    }

    #[test]
    fn input_rejects_parent_paths() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("child/../source.rs");
        assert!(input_file(&path).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn input_rejects_symbolic_link_escapes() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        fs::write(root.join("source.rs"), "fn main() {}\n").unwrap();
        std::os::unix::fs::symlink(root.join("source.rs"), root.join("link.rs")).unwrap();
        assert!(input_file(&root.join("source.rs")).is_ok());
        assert!(input_file(&root.join("link.rs")).is_err());
        fs::create_dir(root.join("child")).unwrap();
        fs::write(root.join("child/source.rs"), "fn main() {}\n").unwrap();
        std::os::unix::fs::symlink(root.join("child"), root.join("child-link")).unwrap();
        assert!(input_file(&root.join("child-link/source.rs")).is_err());
    }
}
