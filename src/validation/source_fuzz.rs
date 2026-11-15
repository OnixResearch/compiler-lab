//! Compile-only campaigns use manifests and bounded child processes.
//! Imported source never enters the native JIT. These bounds are not an OS sandbox.
//! Dependencies must be prebuilt rlibs. The harness does not run Cargo or build scripts.
//! Replay needs the same compiler, arguments, environment, and dependency content.

use super::{
    Backend, CommonOptions, Compiler, CompilerOptions, Outcome, Session, Toolchain, safe_relative,
};
use crate::process::{ProcessOutput, ProcessStatus};
use anyhow::{Context, Result, bail, ensure};
use proc_macro2::{TokenStream, TokenTree};
use quote::ToTokens;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use syn::visit_mut::{self, VisitMut};

#[derive(clap::Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    #[command(flatten)]
    pub compiler: CompilerOptions,
    #[command(subcommand)]
    pub command: Action,
}

#[derive(clap::Subcommand, Debug, Clone)]
pub enum Action {
    /// Compile syntax-aware mutations. Programs do not execute.
    Campaign {
        /// A schema-1 JSON manifest. The default selects the built-in corpus.
        #[arg(long)]
        manifest: Option<PathBuf>,
        #[arg(long, default_value = crate::PINNED_RUST)]
        reference_toolchain: String,
        #[arg(long, default_value_t = 100)]
        trials: u32,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        #[arg(long)]
        include_internal: bool,
        #[arg(long, default_value_t = 262144)]
        max_source_bytes: usize,
        /// Maximum same-ICE reduction attempts for each failure.
        #[arg(long, default_value_t = 0)]
        reduce_steps: u32,
    },
    /// Compile an exact trial artifact with its original failure contract.
    Replay {
        #[arg(long)]
        bundle: PathBuf,
        #[arg(long, default_value_t = 0)]
        reduce_steps: u32,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    seeds: Vec<Seed>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Category {
    Ordinary,
    InternalFeature,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Dependency {
    name: String,
    path: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Seed {
    id: String,
    source: PathBuf,
    origin: String,
    revision: String,
    edition: String,
    #[serde(default = "default_crate_type")]
    crate_type: String,
    category: Category,
    dependencies: Vec<Dependency>,
    flags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DependencyIdentity {
    name: String,
    path: PathBuf,
    blake3: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Input {
    manifest: Seed,
    original_source: String,
    original_blake3: String,
    dependencies: Vec<DependencyIdentity>,
    category: Category,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Screen {
    seed: String,
    category: Category,
    eligible: bool,
    reason: String,
    process: Option<ProcessOutput>,
    failure: Option<Failure>,
    outcome: Outcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Failure {
    pub kind: String,
    pub fingerprint: String,
    pub evidence: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Trial {
    schema: u32,
    source: String,
    source_blake3: String,
    input: Input,
    campaign_seed: u64,
    trial: u32,
    mutations: Vec<String>,
    compiler: Toolchain,
    backend: Backend,
    backend_files: BTreeMap<PathBuf, String>,
    reference: Toolchain,
    flags: Vec<String>,
    environment: BTreeMap<String, Option<String>>,
    process: ProcessOutput,
    compilation: String,
    outcome: Outcome,
    failure: Option<Failure>,
}

#[derive(Debug, Serialize)]
struct Reduction {
    attempts: u32,
    accepted: u32,
    final_trial: PathBuf,
    outcome: Outcome,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    mode: String,
    request: serde_json::Value,
    compiler: Toolchain,
    backend: Backend,
    reference: Toolchain,
    screens: Vec<Screen>,
    trials: Vec<PathBuf>,
    reductions: Vec<Reduction>,
    outcome: Outcome,
    /// The first cause, so a reader of the top level sees it.
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    passed: bool,
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    let compiler = Compiler::resolve(&mut session, &options.common.toolchain, &options.compiler)?;
    match &options.command {
        Action::Campaign {
            manifest,
            reference_toolchain,
            trials,
            seed,
            include_internal,
            max_source_bytes,
            reduce_steps,
        } => {
            ensure!(*trials > 0, "A campaign needs at least one trial");
            ensure!(
                *max_source_bytes > 0,
                "The source size limit must exceed zero"
            );
            let reference = Toolchain::resolve(&mut session, reference_toolchain)?;
            let (manifest_data, base) = load_manifest(manifest.as_deref())?;
            session.write("manifest.json", &manifest_data)?;
            let request = serde_json::json!({"manifest": manifest, "trials": trials, "seed": seed,
                "include_internal": include_internal, "max_source_bytes": max_source_bytes,
                "reduce_steps": reduce_steps, "reference_toolchain": reference_toolchain,
                "isolation": "bounded child processes, not an OS sandbox", "execution": "compile only"});
            let mut report = Report {
                schema: 1,
                mode: "campaign".into(),
                request,
                compiler: compiler.toolchain.clone(),
                backend: compiler.backend,
                reference: reference.clone(),
                screens: Vec::new(),
                trials: Vec::new(),
                reductions: Vec::new(),
                outcome: Outcome::Pass,
                detail: None,
                passed: true,
            };
            let mut eligible = Vec::new();
            let mut ids = BTreeSet::new();
            for (index, entry) in manifest_data.seeds.into_iter().enumerate() {
                validate_seed(&entry)?;
                ensure!(
                    ids.insert(entry.id.clone()),
                    "Duplicate seed identity: {}",
                    entry.id
                );
                let directory = session.root.join(format!("seeds/{index:05}"));
                fs::create_dir_all(directory.join("dependencies"))?;
                fs::create_dir_all(directory.join("output"))?;
                fs::create_dir_all(directory.join("ice"))?;
                let source = load_source(&base, &entry.source, *max_source_bytes)?;
                let category = effective_category(&entry, &source);
                let dependencies = import_dependencies(&base, &entry.dependencies, &directory)?;
                let input = Input {
                    original_blake3: digest(&source),
                    original_source: source,
                    manifest: entry,
                    dependencies,
                    category,
                };
                fs::write(directory.join("original.rs"), &input.original_source)?;
                super::write_json(&directory.join("input.json"), &input)?;
                session.check_storage()?;
                let mut screen = Screen {
                    seed: input.manifest.id.clone(),
                    category,
                    eligible: false,
                    reason: String::new(),
                    process: None,
                    failure: None,
                    outcome: Outcome::Pass,
                };
                if let Some(reason) = exclusion(&input, *include_internal) {
                    screen.reason = reason;
                } else if let Some(reason) = source_exclusion(&input.original_source)? {
                    screen.reason = reason;
                } else {
                    fs::write(directory.join("source.rs"), &input.original_source)?;
                    let mut command = reference.rustc_command();
                    append_source_args(&mut command, &input);
                    command.current_dir(&directory);
                    set_compile_environment(&mut command);
                    let process = session.run(&format!("screen-{index:05}"), &mut command)?;
                    screen.failure = failure_from_process(&process);
                    screen.outcome = if screen.failure.is_some() {
                        Outcome::Fail
                    } else {
                        resource_outcome(&process)
                    };
                    screen.reason = if screen.failure.is_some() {
                        "reference_crash"
                    } else if process.status == ProcessStatus::Success {
                        "eligible"
                    } else if matches!(
                        process.status,
                        ProcessStatus::Timeout | ProcessStatus::StorageLimit
                    ) {
                        "reference_resource_failure"
                    } else {
                        "reference_rejected"
                    }
                    .into();
                    screen.eligible = process.status == ProcessStatus::Success;
                    if screen.eligible {
                        match mutation_sites(&input.original_source) {
                            Ok(0) => {
                                screen.eligible = false;
                                screen.reason = "no_supported_syntax_mutation".into();
                            }
                            Err(error) => {
                                screen.eligible = false;
                                screen.reason = format!("syntax_parse_rejected: {error}");
                            }
                            Ok(_) => {}
                        }
                    }
                    screen.process = Some(process);
                    if screen.outcome != Outcome::Pass {
                        report.passed = false;
                        report.outcome = screen.outcome;
                    }
                }
                if screen.eligible {
                    eligible.push((input, directory));
                }
                report.screens.push(screen);
            }
            session.write("screens.json", &report.screens)?;
            if eligible.is_empty() {
                report.passed = false;
                report.detail = Some(format!(
                    "No screen is eligible across {} seeds",
                    report.screens.len()
                ));
                if report.outcome == Outcome::Pass {
                    report.outcome = Outcome::Unverified;
                }
            } else {
                let mut rng = Random(*seed);
                for trial_index in 0..*trials {
                    let (input, original_directory) =
                        &eligible[trial_index as usize % eligible.len()];
                    let (source, mutations) = mutate(&input.original_source, &mut rng)?;
                    let relative = PathBuf::from(format!("trials/{trial_index:06}"));
                    let directory = session.root.join(&relative);
                    prepare_trial(&directory, input, original_directory, &source)?;
                    let trial = compile_trial(
                        &mut session,
                        &compiler,
                        &reference,
                        input,
                        *seed,
                        trial_index,
                        mutations,
                        &directory,
                        &source,
                        None,
                    )?;
                    if trial.failure.is_some() || trial.outcome != Outcome::Pass {
                        report.passed = false;
                        report.outcome = if trial.outcome == Outcome::Pass {
                            Outcome::Fail
                        } else {
                            trial.outcome
                        };
                        if report.detail.is_none() {
                            report.detail =
                                Some(format!("Trial {trial_index} {}", report.outcome.label()));
                        }
                    }
                    if trial
                        .failure
                        .as_ref()
                        .is_some_and(|failure| failure.kind == "ice")
                        && *reduce_steps > 0
                    {
                        let reduction =
                            reduce(&mut session, &compiler, &trial, &directory, *reduce_steps)?;
                        if reduction.outcome != Outcome::Pass {
                            report.outcome = reduction.outcome;
                        }
                        report.reductions.push(reduction);
                    }
                    report.trials.push(relative);
                    if matches!(trial.outcome, Outcome::Timeout | Outcome::StorageLimit) {
                        break;
                    }
                }
            }
            if report.passed {
                report.detail = Some(campaign_pass_detail(&report.trials, &report.screens));
            }
            session.finish(&report, report.passed)
        }
        Action::Replay {
            bundle,
            reduce_steps,
        } => replay(&mut session, &compiler, bundle, *reduce_steps),
    }
}

/// The pass sentence names the trials and the eligible screens.
fn campaign_pass_detail(trials: &[PathBuf], screens: &[Screen]) -> String {
    let eligible = screens.iter().filter(|screen| screen.eligible).count();
    if trials.len() == 1 {
        return format!(
            "The one mutation trial ran from {eligible} eligible screens, and it recorded no failure."
        );
    }
    format!(
        "Every one of the {} mutation trials ran from {eligible} eligible screens, and no trial recorded a failure.",
        trials.len()
    )
}

fn digest(source: &str) -> String {
    blake3::hash(source.as_bytes()).to_hex().to_string()
}

fn load_manifest(path: Option<&Path>) -> Result<(Manifest, PathBuf)> {
    let (text, base) = if let Some(path) = path {
        let metadata = fs::symlink_metadata(path).with_context(|| {
            format!("The source corpus manifest is absent at {}", path.display())
        })?;
        ensure!(
            !metadata.file_type().is_symlink(),
            "A manifest must not be a symbolic link. Replace the link at {} with the file",
            path.display()
        );
        ensure!(
            metadata.is_file(),
            "The source corpus manifest is not a file at {}",
            path.display()
        );
        (
            fs::read_to_string(path).with_context(|| {
                format!("Cannot read the source corpus manifest {}", path.display())
            })?,
            path.parent()
                .unwrap_or(Path::new("."))
                .canonicalize()
                .with_context(|| {
                    format!(
                        "Cannot resolve the manifest directory for {}",
                        path.display()
                    )
                })?,
        )
    } else {
        (
            include_str!("source_fuzz_fixtures/manifest.json").to_owned(),
            PathBuf::new(),
        )
    };
    let source = path.map_or_else(
        || "the built-in corpus".to_owned(),
        |path| path.display().to_string(),
    );
    let manifest: Manifest = serde_json::from_str(&text)
        .with_context(|| format!("Invalid source corpus manifest at {source}"))?;
    ensure!(manifest.schema == 1, "Unsupported source corpus schema");
    ensure!(!manifest.seeds.is_empty(), "The source corpus is empty");
    Ok((manifest, base))
}

fn contained_file(base: &Path, relative: &Path) -> Result<PathBuf> {
    safe_relative(relative)?;
    let mut path = base.to_path_buf();
    for component in relative.components() {
        path.push(component);
        ensure!(
            !fs::symlink_metadata(&path)?.file_type().is_symlink(),
            "Source paths must not contain symbolic links. Replace the link at {} with the saved file",
            path.display()
        );
    }
    ensure!(
        path.is_file(),
        "A source input is not a regular file at {}",
        path.display()
    );
    Ok(path)
}

fn load_source(base: &Path, relative: &Path, limit: usize) -> Result<String> {
    if base.as_os_str().is_empty() {
        let source = match relative.to_str() {
            Some("arithmetic.rs") => include_str!("source_fuzz_fixtures/arithmetic.rs"),
            Some("generics.rs") => include_str!("source_fuzz_fixtures/generics.rs"),
            Some("patterns.rs") => include_str!("source_fuzz_fixtures/patterns.rs"),
            Some("borrows.rs") => include_str!("source_fuzz_fixtures/borrows.rs"),
            Some("consts.rs") => include_str!("source_fuzz_fixtures/consts.rs"),
            Some("known_crash.rs") => include_str!("source_fuzz_fixtures/known_crash.rs"),
            Some("internal_feature.rs") => include_str!("source_fuzz_fixtures/internal_feature.rs"),
            _ => bail!("Unknown built-in source"),
        };
        ensure!(source.len() <= limit, "A source exceeds the byte limit");
        return Ok(source.to_owned());
    }
    let path = contained_file(base, relative)?;
    ensure!(
        fs::metadata(&path)?.len() <= limit as u64,
        "A source exceeds the byte limit"
    );
    Ok(fs::read_to_string(path)?)
}

fn validate_seed(seed: &Seed) -> Result<()> {
    ensure!(
        !seed.id.is_empty() && !seed.origin.is_empty() && !seed.revision.is_empty(),
        "Seed identity fields must not be empty"
    );
    safe_relative(&seed.source)?;
    ensure!(
        matches!(seed.edition.as_str(), "2015" | "2018" | "2021" | "2024"),
        "Unsupported Rust edition"
    );
    ensure!(
        matches!(seed.crate_type.as_str(), "bin" | "lib" | "rlib"),
        "Unsupported source crate type"
    );
    for flag in &seed.flags {
        let allowed = [
            "-Copt-level=",
            "-Coverflow-checks=",
            "-Cdebug-assertions=",
            "-Cpanic=",
            "-Ctarget-cpu=",
            "-Ctarget-feature=",
            "-Ccodegen-units=",
            "-Cdebuginfo=",
            "--cfg=",
            "--check-cfg=",
            "--cap-lints=",
            "-A",
            "-W",
            "-D",
            "-F",
        ];
        ensure!(
            allowed
                .iter()
                .any(|prefix| flag.starts_with(prefix) && flag.len() > prefix.len()),
            "Unsupported seed flag: {flag}. Use one attached semantic flag per argument"
        );
    }
    let mut names = BTreeSet::new();
    for dependency in &seed.dependencies {
        ensure!(
            !dependency.name.is_empty()
                && dependency
                    .name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_'),
            "Invalid dependency name"
        );
        ensure!(names.insert(&dependency.name), "Duplicate dependency name");
        safe_relative(&dependency.path)?;
        ensure!(
            dependency
                .path
                .extension()
                .is_some_and(|extension| extension == "rlib"),
            "Dependencies must be prebuilt rlibs"
        );
    }
    Ok(())
}

fn import_dependencies(
    base: &Path,
    dependencies: &[Dependency],
    directory: &Path,
) -> Result<Vec<DependencyIdentity>> {
    let mut identities = Vec::new();
    for dependency in dependencies {
        let source = contained_file(base, &dependency.path)?;
        let path = PathBuf::from(format!("dependencies/{}.rlib", dependency.name));
        fs::copy(&source, directory.join(&path))?;
        let blake3 = super::hash_file(&directory.join(&path))?;
        identities.push(DependencyIdentity {
            name: dependency.name.clone(),
            path,
            blake3,
        });
    }
    Ok(identities)
}

fn effective_category(seed: &Seed, source: &str) -> Category {
    let internal = syn::parse_file(source).ok().is_some_and(|file| {
        file.attrs.iter().any(|attribute| {
            attribute.path().is_ident("feature")
                && attribute
                    .meta
                    .to_token_stream()
                    .to_string()
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .any(|feature| {
                        feature.starts_with("rustc_")
                            || matches!(
                                feature,
                                "core_intrinsics"
                                    | "intrinsics"
                                    | "lang_items"
                                    | "no_core"
                                    | "staged_api"
                            )
                    })
        })
    });
    if internal {
        Category::InternalFeature
    } else {
        seed.category
    }
}

fn exclusion(input: &Input, include_internal: bool) -> Option<String> {
    for line in input.original_source.lines() {
        let line = line.trim();
        if (line.starts_with("//") || line.starts_with("/*"))
            && ["known-bug", "known-crash", "known-ice", "should-ice"]
                .iter()
                .any(|directive| line.contains(directive))
        {
            return Some("known_crash_directive".into());
        }
    }
    if input.category == Category::InternalFeature && !include_internal {
        return Some("internal_feature_category_disabled".into());
    }
    None
}

fn append_source_args(command: &mut Command, input: &Input) {
    command
        .args(&input.manifest.flags)
        .arg(format!("--edition={}", input.manifest.edition))
        .arg(format!("--crate-type={}", input.manifest.crate_type))
        .args([
            "--crate-name",
            "source_fuzz_trial",
            "--emit=obj",
            "--out-dir",
            "output",
            "--color=never",
        ]);
    for dependency in &input.dependencies {
        command
            .arg("--extern")
            .arg(format!("{}={}", dependency.name, dependency.path.display()));
    }
    command.arg("source.rs");
}

fn set_compile_environment(command: &mut Command) {
    let configured: Vec<_> = command
        .get_envs()
        .map(|(key, value)| (key.to_owned(), value.map(|value| value.to_owned())))
        .collect();
    command.env_clear();
    for (key, value) in configured {
        if let Some(value) = value {
            command.env(key, value);
        }
    }
    command
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("LANG", "C")
        .env("LC_ALL", "C")
        .env("RUST_BACKTRACE", "full")
        .env("RUSTC_ICE", "ice")
        .env_remove("RUSTC_BOOTSTRAP")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS");
}

fn prepare_trial(
    directory: &Path,
    input: &Input,
    dependency_root: &Path,
    source: &str,
) -> Result<()> {
    fs::create_dir_all(directory.join("dependencies"))?;
    fs::create_dir_all(directory.join("output"))?;
    fs::create_dir_all(directory.join("ice"))?;
    fs::write(directory.join("source.rs"), source)?;
    fs::write(directory.join("original.rs"), &input.original_source)?;
    for dependency in &input.dependencies {
        let from = contained_file(dependency_root, &dependency.path)?;
        ensure!(
            super::hash_file(&from)? == dependency.blake3,
            "Dependency content differs from its identity"
        );
        fs::copy(from, directory.join(&dependency.path))?;
    }
    Ok(())
}

fn backend_identities(command: &Command) -> Result<BTreeMap<PathBuf, String>> {
    let args: Vec<_> = command
        .get_args()
        .map(|value| value.to_string_lossy())
        .collect();
    let mut paths = BTreeSet::new();
    for (index, argument) in args.iter().enumerate() {
        if let Some(path) = argument.strip_prefix("-Zcodegen-backend=") {
            paths.insert(PathBuf::from(path));
        } else if argument == "-Zcodegen-backend"
            && let Some(path) = args.get(index + 1)
        {
            paths.insert(PathBuf::from(path.as_ref()));
        }
    }
    for (key, value) in command.get_envs() {
        if key == "CG_GCCJIT_LIBRARY_PATH"
            && let Some(path) = value
        {
            paths.insert(PathBuf::from(path));
        }
    }
    paths
        .into_iter()
        .map(|path| {
            let hash = super::hash_file(&path)?;
            Ok((path, hash))
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn compile_trial(
    session: &mut Session,
    compiler: &Compiler,
    reference: &Toolchain,
    input: &Input,
    seed: u64,
    index: u32,
    mutations: Vec<String>,
    directory: &Path,
    source: &str,
    exact: Option<&Trial>,
) -> Result<Trial> {
    session.check_storage()?;
    let mut command = compiler.command(0)?;
    set_compile_environment(&mut command);
    let backend_files = backend_identities(&command)?;
    if let Some(exact) = exact {
        let program = command.get_program().to_owned();
        command = Command::new(program);
        command.env_clear();
        command.args(&exact.flags);
        for (key, value) in &exact.environment {
            if let Some(value) = value {
                command.env(key, value);
            } else {
                command.env_remove(key);
            }
        }
    } else {
        append_source_args(&mut command, input);
    }
    command.current_dir(directory);
    let flags = command
        .get_args()
        .map(|arg| {
            arg.to_str()
                .context("Non-UTF-8 compiler argument")
                .map(str::to_owned)
        })
        .collect::<Result<Vec<_>>>()?;
    let environment = command
        .get_envs()
        .map(|(key, value)| {
            Ok((
                key.to_str()
                    .context("Non-UTF-8 environment key")?
                    .to_owned(),
                value
                    .map(|value| {
                        value
                            .to_str()
                            .context("Non-UTF-8 environment value")
                            .map(str::to_owned)
                    })
                    .transpose()?,
            ))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    let label = format!(
        "source-trial-{}",
        directory
            .strip_prefix(&session.root)?
            .display()
            .to_string()
            .replace('/', "-")
    );
    let process = session.run(&label, &mut command)?;
    fs::write(directory.join("stdout.txt"), &process.stdout)?;
    fs::write(directory.join("stderr.txt"), &process.stderr)?;
    let failure = failure_from_process(&process);
    let outcome = if failure.is_some() {
        Outcome::Fail
    } else {
        resource_outcome(&process)
    };
    let compilation = if let Some(failure) = &failure {
        failure.kind.clone()
    } else {
        match process.status {
            ProcessStatus::Success => "accepted",
            ProcessStatus::Failure => "expected_user_rejection",
            ProcessStatus::Timeout => "timeout",
            ProcessStatus::StorageLimit => "storage_limit",
        }
        .into()
    };
    let trial = Trial {
        schema: 1,
        source: "source.rs".into(),
        source_blake3: digest(source),
        input: input.clone(),
        campaign_seed: seed,
        trial: index,
        mutations,
        compiler: compiler.toolchain.clone(),
        backend: compiler.backend,
        backend_files,
        reference: reference.clone(),
        flags,
        environment,
        process,
        compilation,
        outcome,
        failure,
    };
    super::write_json(&directory.join("trial.json"), &trial)?;
    session.check_storage()?;
    Ok(trial)
}

fn resource_outcome(process: &ProcessOutput) -> Outcome {
    match process.status {
        ProcessStatus::Timeout => Outcome::Timeout,
        ProcessStatus::StorageLimit => Outcome::StorageLimit,
        _ => Outcome::Pass,
    }
}

/// Exit code 101 alone does not identify a compiler crash.
pub(crate) fn failure_from_process(process: &ProcessOutput) -> Option<Failure> {
    if matches!(
        process.status,
        ProcessStatus::Timeout | ProcessStatus::StorageLimit | ProcessStatus::Success
    ) {
        return None;
    }
    let lines: Vec<_> = process.stderr.lines().collect();
    let mut evidence = Vec::new();
    let mut query = false;
    let panic_header = lines
        .iter()
        .any(|line| line.starts_with("thread 'rustc") && line.contains("panicked at"));
    let panic_footer = lines
        .iter()
        .any(|line| line.starts_with("error: the compiler unexpectedly panicked"));
    let query_header = lines
        .iter()
        .any(|line| line.starts_with("query stack during panic:"));
    for (index, line) in lines.iter().enumerate() {
        if line.starts_with("error: internal compiler error:")
            && (panic_header || panic_footer || query_header)
        {
            let message = line
                .strip_prefix("error: internal compiler error:")
                .unwrap();
            evidence.push(format!(
                "internal compiler error:{}",
                normalize_locations(message)
            ));
        }
        if line.starts_with("thread 'rustc") && line.contains("panicked at") {
            let location = line
                .split_once("panicked at")
                .map(|(_, value)| value)
                .unwrap_or(line);
            evidence.push(format!(
                "rustc panicked at{}",
                normalize_locations(location)
            ));
            if let Some(message) = lines
                .get(index + 1)
                .filter(|message| !message.trim().is_empty())
            {
                evidence.push(normalize_locations(message));
            }
        }
        if line.starts_with("query stack during panic:") {
            query = true;
        } else if query && line.trim_start().starts_with('#') {
            let frame = line
                .trim()
                .split_once(' ')
                .map(|(_, value)| value)
                .unwrap_or(line);
            evidence.push(format!("query {}", normalize_locations(frame)));
        } else if query && line.contains("end of query stack") {
            query = false;
        }
    }
    let kind = if !evidence.is_empty() && (panic_header || panic_footer || query_header) {
        "ice"
    } else if process.exit_code.is_none() {
        evidence.clear();
        evidence.push(normalize_locations(&process.stderr));
        "compiler_signal"
    } else {
        return None;
    };
    let fingerprint = digest(&format!("{kind}\n{}", evidence.join("\n")));
    Some(Failure {
        kind: kind.into(),
        fingerprint,
        evidence,
    })
}

// Normalize source positions only. Keep diagnostic values and compiler paths exact.
fn normalize_locations(text: &str) -> String {
    text.split_whitespace()
        .map(|word| {
            if let Some((path, position)) = word.split_once(".rs:") {
                let position = position.trim_end_matches([',', ':', ')', '`', '\'']);
                if !position.is_empty()
                    && position
                        .chars()
                        .all(|character| character.is_ascii_digit() || character == ':')
                {
                    return format!("{path}.rs:<position>");
                }
            }
            word.to_owned()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

struct Random(u64);
impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
        value ^ (value >> 31)
    }
}

struct Mutator {
    target: usize,
    seen: usize,
    replacement: u64,
    change: Option<String>,
}
impl VisitMut for Mutator {
    fn visit_expr_mut(&mut self, expression: &mut syn::Expr) {
        let candidate = matches!(expression, syn::Expr::Lit(value) if matches!(value.lit, syn::Lit::Int(_) | syn::Lit::Bool(_)))
            || matches!(expression, syn::Expr::Binary(value) if matches!(value.op, syn::BinOp::Add(_) | syn::BinOp::Sub(_) | syn::BinOp::Mul(_) | syn::BinOp::BitXor(_) | syn::BinOp::BitOr(_) | syn::BinOp::BitAnd(_)));
        if candidate {
            let current = self.seen;
            self.seen += 1;
            if current == self.target {
                let before = expression.to_token_stream().to_string();
                match expression {
                    syn::Expr::Lit(literal) => match &mut literal.lit {
                        syn::Lit::Int(integer) => {
                            let number =
                                [0u64, 1, 2, 7, 31, 63, 127][self.replacement as usize % 7];
                            let number = if integer.base10_parse::<u64>().ok() == Some(number) {
                                number ^ 1
                            } else {
                                number
                            };
                            *integer = syn::LitInt::new(
                                &format!("{number}{}", integer.suffix()),
                                integer.span(),
                            );
                        }
                        syn::Lit::Bool(boolean) => boolean.value = !boolean.value,
                        _ => {}
                    },
                    syn::Expr::Binary(binary) => {
                        binary.op = match binary.op {
                            syn::BinOp::Add(_) => syn::parse_quote!(-),
                            syn::BinOp::Sub(_) => syn::parse_quote!(+),
                            syn::BinOp::Mul(_) => syn::parse_quote!(^),
                            syn::BinOp::BitXor(_) => syn::parse_quote!(|),
                            syn::BinOp::BitOr(_) => syn::parse_quote!(&),
                            _ => syn::parse_quote!(^),
                        };
                    }
                    _ => {}
                }
                self.change = Some(format!(
                    "expression[{current}]: {before} -> {}",
                    expression.to_token_stream()
                ));
            }
        }
        visit_mut::visit_expr_mut(self, expression);
    }
}

fn mutation_sites(source: &str) -> Result<usize> {
    let mut file = syn::parse_file(source)?;
    let mut counter = Mutator {
        target: usize::MAX,
        seen: 0,
        replacement: 0,
        change: None,
    };
    counter.visit_file_mut(&mut file);
    Ok(counter.seen)
}

fn mutate(source: &str, rng: &mut Random) -> Result<(String, Vec<String>)> {
    let mut file = syn::parse_file(source)?;
    let mut changes = Vec::new();
    for _ in 0..1 + rng.next() % 4 {
        let mut counter = Mutator {
            target: usize::MAX,
            seen: 0,
            replacement: 0,
            change: None,
        };
        counter.visit_file_mut(&mut file);
        ensure!(
            counter.seen > 0,
            "The seed has no supported syntax mutation"
        );
        let mut mutation = Mutator {
            target: (rng.next() % counter.seen as u64) as usize,
            seen: 0,
            replacement: rng.next(),
            change: None,
        };
        mutation.visit_file_mut(&mut file);
        if let Some(change) = mutation.change {
            changes.push(change);
        }
    }
    let source = file.to_token_stream().to_string();
    syn::parse_file(&source).context("A syntax mutation produced invalid Rust syntax")?;
    Ok((source, changes))
}

struct StatementRemoval {
    target: usize,
    seen: usize,
    removed: bool,
}
impl VisitMut for StatementRemoval {
    fn visit_block_mut(&mut self, block: &mut syn::Block) {
        let start = self.seen;
        self.seen += block.stmts.len();
        if self.target >= start && self.target < self.seen {
            block.stmts.remove(self.target - start);
            self.removed = true;
        }
        visit_mut::visit_block_mut(self, block);
    }
}

fn reduction_candidate(source: &str, index: usize) -> Result<Option<String>> {
    let mut file = syn::parse_file(source)?;
    if index < file.items.len() {
        file.items.remove(index);
    } else {
        let mut removal = StatementRemoval {
            target: index - file.items.len(),
            seen: 0,
            removed: false,
        };
        removal.visit_file_mut(&mut file);
        if !removal.removed {
            return Ok(None);
        }
    }
    let result = file.to_token_stream().to_string();
    syn::parse_file(&result)?;
    Ok(Some(result))
}

fn reduce(
    session: &mut Session,
    compiler: &Compiler,
    original: &Trial,
    directory: &Path,
    limit: u32,
) -> Result<Reduction> {
    let expected = original
        .failure
        .as_ref()
        .context("Reduction needs a failure contract")?;
    ensure!(
        expected.kind == "ice",
        "Source reduction needs a named ICE signature"
    );
    let mut source = fs::read_to_string(directory.join("source.rs"))?;
    let mut candidate_index = 0;
    let mut result = Reduction {
        attempts: 0,
        accepted: 0,
        final_trial: directory.strip_prefix(&session.root)?.to_path_buf(),
        outcome: Outcome::Pass,
    };
    for attempt in 0..limit {
        let Some(candidate) = reduction_candidate(&source, candidate_index)? else {
            break;
        };
        candidate_index += 1;
        if candidate.len() >= source.len() {
            continue;
        }
        let next = directory.join(format!("reduction/{attempt:05}"));
        prepare_trial(&next, &original.input, directory, &candidate)?;
        let trial = compile_trial(
            session,
            compiler,
            &original.reference,
            &original.input,
            original.campaign_seed,
            original.trial,
            vec![format!("remove syntax node {}", candidate_index - 1)],
            &next,
            &candidate,
            Some(original),
        )?;
        result.attempts += 1;
        if matches!(trial.outcome, Outcome::Timeout | Outcome::StorageLimit) {
            result.outcome = trial.outcome;
            break;
        }
        if trial.failure.as_ref() == Some(expected) {
            source = candidate;
            candidate_index = 0;
            result.accepted += 1;
            result.final_trial = next.strip_prefix(&session.root)?.to_path_buf();
        }
    }
    super::write_json(&directory.join("reduction.json"), &result)?;
    Ok(result)
}

/// The refusal names the record that holds no failure contract.
fn failure_contract_detail(record: &Path) -> String {
    format!(
        "Replay needs a saved failure contract, and {} holds none",
        record.display()
    )
}

fn replay(
    session: &mut Session,
    compiler: &Compiler,
    bundle: &Path,
    reduce_steps: u32,
) -> Result<bool> {
    let root = bundle.canonicalize().with_context(|| {
        format!(
            "The source-fuzz bundle does not exist at {}",
            bundle.display()
        )
    })?;
    let record = contained_file(&root, Path::new("trial.json"))?;
    let original: Trial = serde_json::from_slice(
        &fs::read(&record)
            .with_context(|| format!("Read the source trial at {}", record.display()))?,
    )
    .with_context(|| format!("Decode the source trial at {}", record.display()))?;
    ensure!(
        original.schema == 1 && original.source == "source.rs",
        "Unsupported source trial schema"
    );
    ensure!(original.failure.is_some(), failure_contract_detail(&record));
    ensure!(
        compiler.toolchain.rustc_blake3 == original.compiler.rustc_blake3
            && compiler.toolchain.version == original.compiler.version
            && compiler.toolchain.sysroot == original.compiler.sysroot
            && compiler.backend == original.backend,
        "Replay needs the original compiler and backend"
    );
    let source = fs::read_to_string(contained_file(&root, Path::new("source.rs"))?)?;
    ensure!(
        digest(&source) == original.source_blake3,
        "Replay source content differs from its identity"
    );
    validate_seed(&original.input.manifest)?;
    let mut expected_command = compiler.command(0)?;
    set_compile_environment(&mut expected_command);
    ensure!(
        backend_identities(&expected_command)? == original.backend_files,
        "Replay backend files differ from their identities"
    );
    append_source_args(&mut expected_command, &original.input);
    let expected_flags: Vec<_> = expected_command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    ensure!(
        expected_flags == original.flags,
        "Replay flags differ from the recorded compiler configuration"
    );
    let expected_environment: BTreeMap<_, _> = expected_command
        .get_envs()
        .map(|(key, value)| {
            (
                key.to_string_lossy().into_owned(),
                value.map(|value| value.to_string_lossy().into_owned()),
            )
        })
        .collect();
    ensure!(
        expected_environment == original.environment,
        "Replay environment differs from the recorded compiler configuration"
    );
    let directory = session.root.join("replay");
    prepare_trial(&directory, &original.input, &root, &source)?;
    let replay = compile_trial(
        session,
        compiler,
        &original.reference,
        &original.input,
        original.campaign_seed,
        original.trial,
        original.mutations.clone(),
        &directory,
        &source,
        Some(&original),
    )?;
    let passed = replay.outcome == Outcome::Fail && replay.failure == original.failure;
    let mut reductions = Vec::new();
    if passed
        && reduce_steps > 0
        && replay
            .failure
            .as_ref()
            .is_some_and(|failure| failure.kind == "ice")
    {
        reductions.push(reduce(
            session,
            compiler,
            &replay,
            &directory,
            reduce_steps,
        )?);
    }
    let passed = passed
        && reductions
            .iter()
            .all(|reduction| reduction.outcome == Outcome::Pass);
    let pass_detail = passed
        .then(|| replay_pass_detail(replay.trial, replay.campaign_seed, replay.failure.as_ref()));
    let report = Report {
        schema: 1,
        mode: "replay".into(),
        request: serde_json::json!({"bundle": bundle, "reduce_steps": reduce_steps}),
        compiler: compiler.toolchain.clone(),
        backend: compiler.backend,
        reference: original.reference,
        screens: Vec::new(),
        trials: vec![PathBuf::from("replay")],
        reductions,
        outcome: if passed {
            Outcome::Pass
        } else if replay.outcome == Outcome::Pass {
            Outcome::Fail
        } else {
            replay.outcome
        },
        detail: replay_cause(passed, replay.outcome).or(pass_detail),
        passed,
    };
    session.finish(&report, passed)
}

/// The pass sentence names the trial and the failure that it reproduced.
fn replay_pass_detail(trial: u32, campaign_seed: u64, failure: Option<&Failure>) -> String {
    match failure {
        Some(failure) => format!(
            "The replay reproduced trial {trial} of seed {campaign_seed} and its {} failure.",
            failure.kind
        ),
        None => format!("The replay reproduced trial {trial} of seed {campaign_seed}."),
    }
}

/// A failing replay names its outcome at the top level.
fn replay_cause(passed: bool, outcome: Outcome) -> Option<String> {
    (!passed).then(|| format!("The replay recorded {}", outcome.label()))
}

fn external_macro_name(name: &syn::Ident) -> bool {
    [
        "include",
        "include_str",
        "include_bytes",
        "r#include",
        "r#include_str",
        "r#include_bytes",
    ]
    .iter()
    .any(|candidate| name == candidate)
}

fn external_macro_tokens(tokens: TokenStream) -> bool {
    let mut tokens = tokens.into_iter().peekable();
    while let Some(token) = tokens.next() {
        match token {
            TokenTree::Ident(name) if external_macro_name(&name) => {
                if matches!(tokens.peek(), Some(TokenTree::Punct(punctuation)) if punctuation.as_char() == '!')
                {
                    let _ = tokens.next();
                    if matches!(tokens.peek(), Some(TokenTree::Group(_))) {
                        return true;
                    }
                }
            }
            TokenTree::Group(group) if external_macro_tokens(group.stream()) => return true,
            _ => {}
        }
    }
    false
}

fn source_exclusion(source: &str) -> Result<Option<String>> {
    struct ExternalInput {
        found: bool,
    }
    impl<'ast> syn::visit::Visit<'ast> for ExternalInput {
        fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
            if item.content.is_none() {
                self.found = true;
            }
            syn::visit::visit_item_mod(self, item);
        }
        fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
            if invocation
                .path
                .segments
                .last()
                .is_some_and(|segment| external_macro_name(&segment.ident))
                || external_macro_tokens(invocation.tokens.clone())
            {
                self.found = true;
            }
            syn::visit::visit_macro(self, invocation);
        }
    }
    let Ok(file) = syn::parse_file(source) else {
        return Ok(None);
    };
    let mut inputs = ExternalInput { found: false };
    syn::visit::Visit::visit_file(&mut inputs, &file);
    Ok(inputs
        .found
        .then(|| "external_source_input_not_in_manifest".into()))
}

fn default_crate_type() -> String {
    "bin".into()
}
#[cfg(test)]
mod tests {
    use super::*;

    /// A replay pass names the trial, the seed, and the failure kind.
    #[test]
    fn a_replay_pass_names_the_trial() {
        assert_eq!(
            replay_pass_detail(7, 3, None),
            "The replay reproduced trial 7 of seed 3."
        );
    }

    /// A campaign pass names the trials and the eligible screens.
    #[test]
    fn a_campaign_pass_names_its_trials() {
        assert_eq!(
            campaign_pass_detail(&[PathBuf::from("trials/000000")], &[]),
            "The one mutation trial ran from 0 eligible screens, and it recorded no failure."
        );
    }

    /// A failing replay names its outcome, and a passing replay keeps no cause.
    #[test]
    fn a_failing_replay_names_its_outcome() {
        assert_eq!(
            replay_cause(false, Outcome::Fail).as_deref(),
            Some("The replay recorded fail")
        );
        assert_eq!(replay_cause(true, Outcome::Pass), None);
    }

    fn input(source: &str) -> Input {
        let (manifest, _) = load_manifest(None).unwrap();
        let manifest = manifest.seeds[0].clone();
        Input {
            original_blake3: digest(source),
            original_source: source.into(),
            category: effective_category(&manifest, source),
            manifest,
            dependencies: Vec::new(),
        }
    }

    fn rejected(stderr: &str, exit_code: Option<i32>) -> ProcessOutput {
        ProcessOutput {
            status: ProcessStatus::Failure,
            exit_code,
            stdout: String::new(),
            stderr: stderr.into(),
            elapsed_ms: 1,
        }
    }

    #[test]
    fn seed_eligibility_preserves_exclusion_categories() {
        let known = input("//@ known-bug: #123\nfn main() { let _ = 1; }");
        assert_eq!(
            exclusion(&known, true).as_deref(),
            Some("known_crash_directive")
        );
        let internal = input("#![feature(rustc_attrs)]\nfn main() { let _ = 1; }");
        assert_eq!(internal.category, Category::InternalFeature);
        assert_eq!(
            exclusion(&internal, false).as_deref(),
            Some("internal_feature_category_disabled")
        );
        assert!(exclusion(&internal, true).is_none());
        assert!(exclusion(&input("fn main() { let _ = 1; }"), false).is_none());
    }

    #[test]
    fn deterministic_mutations_change_multiple_source_families() {
        let (manifest, base) = load_manifest(None).unwrap();
        let mut first = Random(7123);
        let mut second = Random(7123);
        for seed in manifest.seeds.iter().take(5) {
            let source = load_source(&base, &seed.source, 65536).unwrap();
            let a = mutate(&source, &mut first).unwrap();
            let b = mutate(&source, &mut second).unwrap();
            assert_eq!(a, b);
            assert!(!a.1.is_empty());
            syn::parse_file(&a.0).unwrap();
        }
    }

    #[test]
    fn expected_errors_and_exit_101_do_not_become_ices() {
        assert!(
            failure_from_process(&rejected("error[E0308]: mismatched types", Some(1))).is_none()
        );
        assert!(failure_from_process(&rejected("error: rejected source", Some(101))).is_none());
        assert!(
            failure_from_process(&rejected(
                "error: internal compiler error: user message",
                Some(1)
            ))
            .is_none()
        );
    }

    #[test]
    fn same_failure_contract_preserves_message_and_query_identity() {
        let a = rejected(
            "error: internal compiler error: invalid type 42\nquery stack during panic:\n#0 [type_of] item_a\nend of query stack",
            Some(101),
        );
        let b = rejected(
            "error: internal compiler error: invalid type 43\nquery stack during panic:\n#0 [type_of] item_a\nend of query stack",
            Some(101),
        );
        let c = rejected(
            "error: internal compiler error: invalid type 42\nquery stack during panic:\n#0 [type_of] item_b\nend of query stack",
            Some(101),
        );
        let failure = failure_from_process(&a).unwrap();
        assert_ne!(failure, failure_from_process(&b).unwrap());
        assert_ne!(failure, failure_from_process(&c).unwrap());
        let hexadecimal = rejected(
            "error: internal compiler error: invalid type 0x42\nquery stack during panic:\n#0 [type_of] item_a\nend of query stack",
            Some(101),
        );
        let different_hexadecimal = rejected(
            "error: internal compiler error: invalid type 0x43\nquery stack during panic:\n#0 [type_of] item_a\nend of query stack",
            Some(101),
        );
        assert_ne!(
            failure_from_process(&hexadecimal),
            failure_from_process(&different_hexadecimal)
        );
    }

    #[test]
    fn source_reduction_uses_syntax_nodes() {
        let source = "fn helper() { let text = \"} ; {\"; let _ = text; } fn main() { let _ = 3; }";
        let reduced = reduction_candidate(source, 0).unwrap().unwrap();
        let file = syn::parse_file(&reduced).unwrap();
        assert_eq!(file.items.len(), 1);
        assert!(matches!(&file.items[0], syn::Item::Fn(function) if function.sig.ident == "main"));
    }

    /// The refusal names the record that holds no failure contract.
    #[test]
    fn a_trial_without_a_failure_contract_names_its_record() {
        assert_eq!(
            failure_contract_detail(std::path::Path::new("/tmp/trials/000000/trial.json")),
            "Replay needs a saved failure contract, and /tmp/trials/000000/trial.json holds none"
        );
    }

    #[test]
    fn trial_preserves_exact_source_flags_and_dependencies() {
        let temporary = tempfile::tempdir().unwrap();
        let dependency_root = temporary.path().join("origin");
        fs::create_dir_all(dependency_root.join("dependencies")).unwrap();
        fs::write(
            dependency_root.join("dependencies/aux.rlib"),
            b"dependency identity",
        )
        .unwrap();
        let mut input = input("fn main() { let exact = 0x2a; }\n");
        input.manifest.flags = vec!["-Coverflow-checks=yes".into()];
        input.dependencies.push(DependencyIdentity {
            name: "aux".into(),
            path: PathBuf::from("dependencies/aux.rlib"),
            blake3: super::super::hash_file(&dependency_root.join("dependencies/aux.rlib"))
                .unwrap(),
        });
        let destination = temporary.path().join("trial");
        prepare_trial(
            &destination,
            &input,
            &dependency_root,
            &input.original_source,
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(destination.join("source.rs")).unwrap(),
            input.original_source
        );
        let mut command = Command::new("rustc");
        append_source_args(&mut command, &input);
        let flags: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(flags.contains(&"-Coverflow-checks=yes".into()));
        assert!(flags.contains(&"aux=dependencies/aux.rlib".into()));
        fs::write(
            dependency_root.join("dependencies/aux.rlib"),
            b"changed identity",
        )
        .unwrap();
        assert!(
            prepare_trial(
                &temporary.path().join("different"),
                &input,
                &dependency_root,
                &input.original_source
            )
            .is_err()
        );
    }

    #[test]
    fn macro_literals_do_not_create_external_inputs() {
        let source = r##"
            fn main() {
                let value = 1_u64;
                let _ = format!("include_str ! marker {}", value);
                let _ = format!(r#"include_bytes ! marker {}"#, value);
            }
        "##;
        assert!(source_exclusion(source).unwrap().is_none());
    }

    #[test]
    fn include_name_comparisons_are_not_macro_calls() {
        let source = r#"
            fn main() {
                let include_str = 1_u64;
                let _ = format!("{}", include_str != 0);
            }
        "#;
        assert!(source_exclusion(source).unwrap().is_none());
    }

    #[test]
    fn nested_external_macro_calls_stay_excluded() {
        for source in [
            r#"fn main() { let _ = format!("{}", std::include_str!("absent")); }"#,
            r#"macro_rules! data { () => {{ include_bytes!("absent") }}; } fn main() {}"#,
            r#"macro_rules! source { () => {{ include!("absent") }}; } fn main() {}"#,
            r#"fn main() { let _ = r#include_str!("absent"); }"#,
        ] {
            assert!(source_exclusion(source).unwrap().is_some(), "{source}");
        }
    }

    #[test]
    fn external_sources_need_explicit_self_contained_inputs() {
        assert!(
            source_exclusion("mod external; fn main() {}")
                .unwrap()
                .is_some()
        );
        assert!(
            source_exclusion("fn main() { let _ = include_str!(\"secret\"); }")
                .unwrap()
                .is_some()
        );
        assert!(
            source_exclusion("mod local { pub fn value() -> u8 { 1 } } fn main() {}")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn source_paths_reject_traversal_and_symbolic_links() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("source.rs"), "fn main() {}").unwrap();
        assert!(contained_file(root.path(), Path::new("../source.rs")).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.path().join("source.rs"), root.path().join("link.rs"))
                .unwrap();
            assert!(contained_file(root.path(), Path::new("link.rs")).is_err());
        }
    }
}
