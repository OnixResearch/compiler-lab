//! Compile-only campaigns use manifests and bounded child processes.
//! Imported source never enters the native JIT. These bounds are not an OS sandbox.
//! Dependencies must be prebuilt rlibs. The harness does not run Cargo or build scripts.
//! Replay needs the same compiler, arguments, environment, and dependency content.

use super::{
    Backend, CommonOptions, Compiler, CompilerOptions, Outcome, Session, Toolchain, safe_relative,
};
use crate::process::{OUTPUT_LIMIT, ProcessOutput, ProcessStatus, TerminationState};
use anyhow::{Context, Result, bail, ensure};
use proc_macro2::{TokenStream, TokenTree};
use quote::ToTokens;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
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
        /// Maximum proposal attempts per failure, plus one bounded final replay.
        #[arg(long, default_value_t = 0)]
        reduce_steps: u32,
        /// Include shift and comparison operators in the mutation family.
        #[arg(long)]
        structural_operators: bool,
        /// ast-grep executable for the live structural provider.
        #[arg(
            long,
            requires = "ast_grep_rules",
            conflicts_with = "structural_operators"
        )]
        ast_grep: Option<PathBuf>,
        /// Directory of ast-grep rule files.
        #[arg(long, requires = "ast_grep")]
        ast_grep_rules: Option<PathBuf>,
        /// Directory of ast-grep expression-reduction rules.
        #[arg(long, requires = "ast_grep")]
        ast_grep_reduce: Option<PathBuf>,
    },
    /// Compile retained external candidates under a frozen seed and envelope.
    External {
        /// A schema-1 external candidate manifest.
        #[arg(long)]
        manifest: PathBuf,
        #[arg(long, default_value_t = 262144)]
        max_source_bytes: usize,
        #[arg(long, default_value = crate::PINNED_RUST)]
        reference_toolchain: String,
    },
    /// Compile an exact trial artifact with its original failure contract.
    Replay {
        #[arg(long)]
        bundle: PathBuf,
        /// Maximum proposal attempts, plus one bounded final replay.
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
#[serde(deny_unknown_fields)]
struct ExternalManifest {
    schema: u32,
    seed: Seed,
    envelope: Envelope,
    budget: Budget,
    candidates: Vec<Candidate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Budget {
    candidates: usize,
    compiles: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    regions: Vec<Region>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Region {
    start: usize,
    end: usize,
    original_blake3: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Candidate {
    id: String,
    source: PathBuf,
    source_blake3: String,
    edits: Vec<Edit>,
    #[serde(default)]
    producer: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    start: usize,
    end: usize,
    before: String,
    after: String,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub termination: Option<FailureTermination>,
}

/// Core policy does not change failure equivalence. The process retains that evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum FailureTermination {
    Exit {
        code: i32,
    },
    UnixSignal {
        signal: i32,
        os: Cow<'static, str>,
        arch: Cow<'static, str>,
    },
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    outcome: Outcome,
    failure: Option<Failure>,
}

#[derive(Debug, Serialize)]
struct Reduction {
    proposed: u32,
    skipped: u32,
    attempts: u32,
    accepted: u32,
    termination: String,
    steps: Vec<ReductionStep>,
    final_trial: PathBuf,
    final_replay: Option<PathBuf>,
    outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

#[derive(Debug, Serialize)]
struct ReductionStep {
    kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    rule: Option<String>,
    identity: String,
    before_blake3: String,
    after_blake3: String,
    bytes_before: usize,
    bytes_after: usize,
    accepted: bool,
    outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

#[derive(Debug, Clone)]
struct ReductionProposal {
    kind: &'static str,
    rule: Option<String>,
    identity: String,
    source: String,
}

#[derive(Clone, Copy)]
struct ExpressionReducer<'a> {
    exe: &'a Path,
    rules: &'a [(String, PathBuf)],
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
            structural_operators,
            ast_grep,
            ast_grep_rules,
            ast_grep_reduce,
        } => {
            ensure!(*trials > 0, "A campaign needs at least one trial");
            ensure!(
                *max_source_bytes > 0,
                "The source size limit must exceed zero"
            );
            ensure!(
                ast_grep.is_some() == ast_grep_rules.is_some(),
                "The ast-grep executable and rules need each other"
            );
            ensure!(
                ast_grep.is_none() || !*structural_operators,
                "The ast-grep and structural providers are exclusive"
            );
            ensure!(
                ast_grep_reduce.is_none() || *reduce_steps > 0,
                "Expression reduction needs at least one reduce step"
            );
            let ast_rules = if let Some(root) = ast_grep_rules {
                Some(load_ast_grep_rules(root)?)
            } else {
                None
            };
            let reduce_rules = if let Some(root) = ast_grep_reduce {
                ensure!(
                    ast_grep.is_some(),
                    "Expression reduction needs the ast-grep executable"
                );
                Some(load_ast_grep_rules(root)?)
            } else {
                None
            };
            let reference = Toolchain::resolve(&mut session, reference_toolchain)?;
            let (manifest_data, base) = load_manifest(manifest.as_deref())?;
            session.write("manifest.json", &manifest_data)?;
            let request = serde_json::json!({"manifest": manifest, "trials": trials, "seed": seed,
                "include_internal": include_internal, "max_source_bytes": max_source_bytes,
                "reduce_steps": reduce_steps, "reference_toolchain": reference_toolchain,
                "structural_operators": structural_operators,
                "ast_grep": ast_grep, "ast_grep_rules": ast_grep_rules,
                "ast_grep_reduce": ast_grep_reduce,
                "isolation": "bounded child processes, not an OS sandbox", "execution": "compile only"});
            let mut report = Report {
                schema: 2,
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
            let mut ast_candidates = BTreeMap::<String, Vec<AstGrepCandidate>>::new();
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
                    let input_error = source_identity_error(
                        &directory,
                        &input.original_blake3,
                        input.original_source.len(),
                        &process,
                    )
                    .or_else(|| {
                        dependency_identity_error(&directory, &input.dependencies, &process)
                    });
                    screen.failure = if input_error.is_none() {
                        failure_from_process(&process)
                    } else {
                        None
                    };
                    screen.outcome = if input_error.is_some() {
                        Outcome::HarnessError
                    } else if screen.failure.is_some() {
                        Outcome::Fail
                    } else {
                        resource_outcome(&process)
                    };
                    screen.eligible =
                        process.status == ProcessStatus::Success && screen.outcome == Outcome::Pass;
                    screen.reason = input_error.unwrap_or_else(|| {
                        if screen.outcome == Outcome::Unverified
                            && !compiler_output_complete(&process)
                        {
                            return capture_detail();
                        }
                        if screen.failure.is_some() {
                            "reference_crash"
                        } else if process.status == ProcessStatus::Success {
                            "eligible"
                        } else if matches!(
                            process.status,
                            ProcessStatus::Timeout | ProcessStatus::StorageLimit
                        ) {
                            "reference_resource_failure"
                        } else if screen.outcome == Outcome::Unverified {
                            "reference_unknown_termination"
                        } else {
                            "reference_rejected"
                        }
                        .into()
                    });
                    if screen.eligible {
                        if let (Some(exe), Some(rules)) = (ast_grep.as_deref(), ast_rules.as_ref())
                        {
                            match ast_grep_candidates(
                                &mut session,
                                exe,
                                rules,
                                &directory.join("source.rs"),
                                &input.original_source,
                            ) {
                                Ok(candidates) if !candidates.is_empty() => {
                                    ast_candidates
                                        .insert(input.original_blake3.clone(), candidates);
                                }
                                Ok(_) => {
                                    screen.eligible = false;
                                    screen.reason = "no_ast_grep_proposal".into();
                                }
                                Err(error) => {
                                    screen.eligible = false;
                                    screen.reason = format!("ast_grep_rejected: {error}");
                                }
                            }
                        } else {
                            match mutation_sites(&input.original_source, *structural_operators) {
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
                    }
                    screen.process = Some(process);
                    if screen.outcome != Outcome::Pass {
                        report.passed = false;
                        report.outcome = screen.outcome;
                        if report.detail.is_none()
                            && matches!(screen.outcome, Outcome::HarnessError | Outcome::Unverified)
                        {
                            report.detail = Some(screen.reason.clone());
                        }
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
                report.detail.get_or_insert_with(|| {
                    format!(
                        "No screen is eligible across {} seeds",
                        report.screens.len()
                    )
                });
                if report.outcome == Outcome::Pass {
                    report.outcome = Outcome::Unverified;
                }
            } else {
                let mut rng = Random(*seed);
                for trial_index in 0..*trials {
                    let (input, original_directory) =
                        &eligible[trial_index as usize % eligible.len()];
                    let (source, mutations) =
                        if let Some(candidates) = ast_candidates.get(&input.original_blake3) {
                            let candidate =
                                &candidates[(rng.next() % candidates.len() as u64) as usize];
                            let source = apply_ast_grep(&input.original_source, candidate)?;
                            (source, vec![ast_grep_description(candidate)])
                        } else {
                            mutate(&input.original_source, &mut rng, *structural_operators)?
                        };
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
                            report.detail = Some(trial.detail.clone().unwrap_or_else(|| {
                                format!("Trial {trial_index} {}", report.outcome.label())
                            }));
                        }
                    }
                    if trial
                        .failure
                        .as_ref()
                        .is_some_and(|failure| failure.kind == "ice")
                        && *reduce_steps > 0
                    {
                        let expression = ast_grep
                            .as_deref()
                            .zip(reduce_rules.as_deref())
                            .map(|(exe, rules)| ExpressionReducer { exe, rules });
                        let reduction = reduce(
                            &mut session,
                            &compiler,
                            &trial,
                            &directory,
                            *reduce_steps,
                            expression,
                        )?;
                        if reduction.outcome != Outcome::Pass {
                            report.outcome = reduction.outcome;
                            report.detail = Some(reduction_detail(&reduction));
                        }
                        report.reductions.push(reduction);
                    }
                    report.trials.push(relative);
                    if matches!(report.outcome, Outcome::Timeout | Outcome::StorageLimit) {
                        break;
                    }
                }
            }
            if report.passed {
                report.detail = Some(campaign_pass_detail(&report.trials, &report.screens));
            }
            session.finish(&report, report.passed)
        }
        Action::External {
            manifest,
            max_source_bytes,
            reference_toolchain,
        } => {
            // The external intake validates the frozen seed and the envelope,
            // admits each candidate or names the refusal, then compiles the
            // admitted candidates through the bounded trial path.
            let reference = Toolchain::resolve(&mut session, reference_toolchain)?;
            let manifest_path = manifest.clone();
            let manifest_bytes = fs::read(&manifest_path)?;
            let external: ExternalManifest = serde_json::from_slice(&manifest_bytes)?;
            session.write("external-manifest.json", &external)?;
            let base = manifest_path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf();
            let (input, admitted) = load_external(&base, &external, *max_source_bytes)?;
            let mut report = Report {
                schema: 3,
                mode: "external".into(),
                request: serde_json::json!({"manifest": manifest_path, "max_source_bytes": max_source_bytes,
                    "reference_toolchain": reference_toolchain,
                    "isolation": "bounded child processes, not an OS sandbox",
                    "execution": "compile only"}),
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
            let seed_directory = session.root.join("external");
            prepare_trial(&seed_directory, &input, &session.root, &input.original_source)?;
            let mut records = Vec::new();
            let mut compile_failures = 0;
            for (index, (id, producer, verdict)) in admitted.iter().enumerate() {
                let record = match verdict {
                    Ok(source) => {
                        let relative = PathBuf::from(format!("external/{index:06}"));
                        let trial_directory = session.root.join(&relative);
                        prepare_trial(&trial_directory, &input, &session.root, source)?;
                        let trial = compile_trial(
                            &mut session,
                            &compiler,
                            &reference,
                            &input,
                            0,
                            index as u32,
                            Vec::new(),
                            &trial_directory,
                            source,
                            None,
                        )?;
                        let failure = trial.failure.clone();
                        if failure.is_some() {
                            compile_failures += 1;
                        }
                        serde_json::json!({
                            "id": id, "producer": producer, "admitted": true,
                            "outcome": trial.outcome, "failure": failure,
                            "trial": relative,
                        })
                    }
                    Err(reason) => serde_json::json!({
                        "id": id, "producer": producer, "admitted": false,
                        "reason": reason,
                    }),
                };
                records.push(record);
            }
            let admitted_count = records.iter().filter(|record| record["admitted"] == serde_json::json!(true)).count();
            let rejected = records.len() - admitted_count;
            report.outcome = if admitted_count == 0 {
                Outcome::Unverified
            } else {
                Outcome::Pass
            };
            report.passed = admitted_count > 0;
            report.detail = Some(super::sentence(format!(
                "Admitted {admitted_count} external candidates and refused {rejected}"
            )));
            session.finish(
                &serde_json::json!({
                    "schema": 3, "request": report.request, "compiler": report.compiler,
                    "backend": report.backend, "reference": report.reference,
                    "admitted": admitted_count, "refused": rejected,
                    "refusals": records.iter().filter(|record| record["admitted"] == serde_json::json!(false)).collect::<Vec<_>>(),
                    "compiled_failures": compile_failures,
                    "records": records, "outcome": report.outcome,
                    "detail": report.detail, "passed": report.passed,
                }),
                report.passed,
            )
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
        let metadata = fs::symlink_metadata(path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                anyhow::anyhow!("The source corpus manifest is absent at {}", path.display())
            } else {
                anyhow::Error::new(error).context(format!(
                    "The source corpus manifest is unreadable at {}",
                    path.display()
                ))
            }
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
                format!(
                    "The source corpus manifest is unreadable at {}",
                    path.display()
                )
            })?,
            path.parent()
                .unwrap_or(Path::new("."))
                .canonicalize()
                .with_context(|| {
                    format!(
                        "The manifest directory is not usable at {}",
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
        .with_context(|| format!("The source corpus manifest does not decode at {source}"))?;
    ensure!(
        manifest.schema == 1,
        "The source corpus schema is {}, not 1",
        manifest.schema
    );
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
        ensure!(
            source.len() <= limit,
            "The built-in source {} holds {} bytes, more than the limit of {limit}",
            relative.display(),
            source.len()
        );
        return Ok(source.to_owned());
    }
    let path = contained_file(base, relative)?;
    let size = fs::metadata(&path)?.len();
    ensure!(
        size <= limit as u64,
        "The source {} holds {size} bytes, more than the limit of {limit}",
        path.display()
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
        let path = PathBuf::from(format!("dependencies/lib{}.rlib", dependency.name));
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

/// The largest bracket nesting the untrusted intake parses.
const MAX_NESTING: usize = 512;
const MAX_REDUCTION_PROPOSALS: usize = 256;

/// Count the deepest bracket nesting without recursion.
fn nesting_depth(source: &str) -> usize {
    let mut depth = 0usize;
    let mut deepest = 0usize;
    for byte in source.bytes() {
        match byte {
            b'(' | b'[' | b'{' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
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

/// Check one candidate against the frozen source and the envelope.
///
/// The edits must apply exactly to the frozen bytes, must stay inside the
/// declared regions, must not overlap, and must rebuild the claimed bytes.
fn admit_candidate(
    original: &str,
    envelope: &Envelope,
    candidate: &Candidate,
    bytes: &str,
) -> std::result::Result<(), String> {
    if digest(bytes) != candidate.source_blake3 {
        return Err("candidate_digest_mismatch".into());
    }
    let mut edits = candidate.edits.clone();
    edits.sort_by_key(|edit| (edit.start, edit.end));
    for pair in edits.windows(2) {
        if pair[0].end > pair[1].start {
            return Err("overlapping_edits".into());
        }
    }
    for edit in &edits {
        let inside = envelope
            .regions
            .iter()
            .any(|region| edit.start >= region.start && edit.end <= region.end);
        if !inside {
            return Err("edit_outside_envelope".into());
        }
        if !original
            .get(edit.start..edit.end)
            .is_some_and(|slice| slice == edit.before)
        {
            return Err("changed_preimage".into());
        }
    }
    let mut rebuilt = original.to_owned();
    for edit in edits.iter().rev() {
        rebuilt.replace_range(edit.start..edit.end, &edit.after);
    }
    if rebuilt != bytes {
        return Err("candidate_bytes_differ".into());
    }
    Ok(())
}

fn load_external(
    base: &Path,
    manifest: &ExternalManifest,
    max_source_bytes: usize,
) -> Result<(Input, Vec<(String, serde_json::Value, std::result::Result<String, String>)>)> {
    ensure!(manifest.schema == 1, "The external manifest names schema {}", manifest.schema);
    ensure!(
        manifest.candidates.len() <= manifest.budget.candidates,
        "The manifest holds {} candidates and declares a budget of {}",
        manifest.candidates.len(),
        manifest.budget.candidates
    );
    validate_seed(&manifest.seed)?;
    let original = load_source(base, &manifest.seed.source, max_source_bytes)?;
    ensure!(
        nesting_depth(&original) <= MAX_NESTING,
        "The seed source nests brackets deeper than {}",
        MAX_NESTING
    );
    for region in &manifest.envelope.regions {
        ensure!(
            region.end <= original.len() && region.start <= region.end,
            "The envelope region {}..{} exceeds the frozen source",
            region.start,
            region.end
        );
        ensure!(
            digest(original.get(region.start..region.end).unwrap_or_default())
                == region.original_blake3,
            "The envelope region {}..{} differs from its identity",
            region.start,
            region.end
        );
    }
    let category = effective_category(&manifest.seed, &original);
    // A repeated identity with different bytes makes every entry for that id unusable.
    let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
    let mut conflicted = BTreeSet::new();
    for candidate in &manifest.candidates {
        match seen.entry(&candidate.id) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(&candidate.source_blake3);
            }
            std::collections::btree_map::Entry::Occupied(entry) => {
                if *entry.get() != candidate.source_blake3 {
                    conflicted.insert(candidate.id.clone());
                }
            }
        }
    }
    let mut ids = BTreeSet::new();
    let mut admitted = Vec::new();
    for candidate in &manifest.candidates {
        let verdict = if !ids.insert(candidate.id.clone())
            || conflicted.contains(&candidate.id)
        {
            Err("duplicate_identity".into())
        } else {
            let path = base.join(&candidate.source);
            match fs::read_to_string(&path) {
                Ok(bytes) if bytes.len() <= max_source_bytes => {
                    if nesting_depth(&bytes) > MAX_NESTING {
                        Err("candidate_nesting".into())
                    } else {
                        admit_candidate(&original, &manifest.envelope, candidate, &bytes)
                            .map(|_| bytes)
                    }
                }
                Ok(_) => Err("candidate_too_large".into()),
                Err(_) => Err("candidate_unreadable".into()),
            }
        };
        admitted.push((candidate.id.clone(), candidate.producer.clone(), verdict));
    }
    ensure!(
        admitted
            .iter()
            .filter(|(_, _, verdict)| verdict.is_ok())
            .count()
            <= manifest.budget.compiles,
        "The admitted candidates exceed the declared compile budget of {}",
        manifest.budget.compiles
    );
    let input = Input {
        original_blake3: digest(&original),
        original_source: original,
        manifest: manifest.seed.clone(),
        dependencies: Vec::new(),
        category,
    };
    Ok((input, admitted))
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
    let source_blake3 = digest(source);
    let process = session.run(&label, &mut command)?;
    fs::write(directory.join("stdout.txt"), &process.stdout)?;
    fs::write(directory.join("stderr.txt"), &process.stderr)?;
    let source_error = source_identity_error(directory, &source_blake3, source.len(), &process);
    let identity_kind = if source_error.is_some() {
        "source_identity_error"
    } else {
        "dependency_identity_error"
    };
    let input_error = source_error
        .or_else(|| dependency_identity_error(directory, &input.dependencies, &process));
    let identity_failed = input_error.is_some();
    let detail = input_error.or_else(|| {
        (resource_outcome(&process) == Outcome::Unverified && !compiler_output_complete(&process))
            .then(capture_detail)
    });
    let failure = if detail.is_none() {
        failure_from_process(&process)
    } else {
        None
    };
    let outcome = if identity_failed {
        Outcome::HarnessError
    } else if failure.is_some() {
        Outcome::Fail
    } else {
        resource_outcome(&process)
    };
    let compilation = if identity_failed {
        identity_kind.into()
    } else if outcome == Outcome::Unverified && !compiler_output_complete(&process) {
        "output_incomplete".into()
    } else if let Some(failure) = &failure {
        failure.kind.clone()
    } else {
        match process.status {
            ProcessStatus::Success => "accepted",
            ProcessStatus::Failure
                if matches!(
                    process.termination.state(),
                    TerminationState::Unknown { .. }
                ) =>
            {
                "unknown_termination"
            }
            ProcessStatus::Failure => "expected_user_rejection",
            ProcessStatus::Timeout => "timeout",
            ProcessStatus::StorageLimit => "storage_limit",
        }
        .into()
    };
    let trial = Trial {
        schema: 2,
        source: "source.rs".into(),
        source_blake3,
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
        detail,
        outcome,
        failure,
    };
    super::write_json(&directory.join("trial.json"), &trial)?;
    if outcome != Outcome::StorageLimit {
        session.check_storage()?;
    }
    Ok(trial)
}

fn source_identity_error(
    directory: &Path,
    expected: &str,
    bytes: usize,
    process: &ProcessOutput,
) -> Option<String> {
    if matches!(
        process.status,
        ProcessStatus::Timeout | ProcessStatus::StorageLimit
    ) {
        return None;
    }
    let source = directory.join("source.rs");
    let result = (|| -> Result<()> {
        let metadata = fs::symlink_metadata(&source)
            .with_context(|| format!("Inspect the retained source at {}", source.display()))?;
        ensure!(
            metadata.is_file() && metadata.len() == bytes as u64,
            "The retained source must be a regular file with {bytes} bytes: {}",
            source.display()
        );
        let observed = super::hash_file(&source)
            .with_context(|| format!("Read the retained source at {}", source.display()))?;
        ensure!(
            observed == expected,
            "The retained source digest differs at {}: expected {expected}, observed {observed}",
            source.display()
        );
        Ok(())
    })();
    result.err().map(|error| {
        super::sentence(format!(
            "The frozen source failed its identity check: {error:#}"
        ))
    })
}

fn dependency_identity_error(
    directory: &Path,
    dependencies: &[DependencyIdentity],
    process: &ProcessOutput,
) -> Option<String> {
    if matches!(
        process.status,
        ProcessStatus::Timeout | ProcessStatus::StorageLimit
    ) {
        return None;
    }
    let result = (|| -> Result<()> {
        for dependency in dependencies {
            let path = contained_file(directory, &dependency.path).with_context(|| {
                format!(
                    "Inspect the retained dependency at {}",
                    directory.join(&dependency.path).display()
                )
            })?;
            let observed = super::hash_file(&path)
                .with_context(|| format!("Read the retained dependency at {}", path.display()))?;
            ensure!(
                observed == dependency.blake3,
                "The retained dependency digest differs at {}: expected {}, observed {observed}",
                path.display(),
                dependency.blake3
            );
        }
        Ok(())
    })();
    result.err().map(|error| {
        super::sentence(format!(
            "The frozen dependency failed its identity check: {error:#}"
        ))
    })
}

fn compiler_output_complete(process: &ProcessOutput) -> bool {
    process.stdout.len() <= OUTPUT_LIMIT && process.stderr.len() <= OUTPUT_LIMIT
}

fn capture_detail() -> String {
    format!("The compiler output exceeds the capture limit of {OUTPUT_LIMIT} bytes per pipe.")
}

fn resource_outcome(process: &ProcessOutput) -> Outcome {
    match process.status {
        ProcessStatus::Timeout => Outcome::Timeout,
        ProcessStatus::StorageLimit => Outcome::StorageLimit,
        _ if !compiler_output_complete(process) => Outcome::Unverified,
        ProcessStatus::Failure
            if matches!(
                process.termination.state(),
                TerminationState::Unknown { .. }
            ) =>
        {
            Outcome::Unverified
        }
        _ => Outcome::Pass,
    }
}

/// Exit code 101 alone does not identify a compiler crash.
pub(crate) fn failure_from_process(process: &ProcessOutput) -> Option<Failure> {
    if matches!(
        process.status,
        ProcessStatus::Timeout | ProcessStatus::StorageLimit | ProcessStatus::Success
    ) || !compiler_output_complete(process)
    {
        return None;
    }
    let termination = match process.termination.state() {
        TerminationState::Exit { code } => FailureTermination::Exit { code: *code },
        TerminationState::UnixSignal {
            signal, os, arch, ..
        } => FailureTermination::UnixSignal {
            signal: *signal,
            os: os.clone(),
            arch: arch.clone(),
        },
        TerminationState::Unknown { .. } => return None,
    };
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
            push_diagnostic_message(
                &mut evidence,
                "internal compiler error:",
                message.trim_start(),
                diagnostic_body(&lines[index + 1..]),
            );
        }
        if line.starts_with("thread 'rustc") && line.contains("panicked at") {
            let location = line
                .split_once("panicked at")
                .map(|(_, value)| value)
                .unwrap_or(line);
            evidence.push(format!(
                "rustc panicked at{}",
                normalize_panic_location(location)
            ));
            let mut message = diagnostic_body(&lines[index + 1..]);
            while message.first().is_some_and(|line| line.trim().is_empty()) {
                message = &message[1..];
            }
            if let Some((first, rest)) = message.split_first() {
                push_diagnostic_message(&mut evidence, "", first.trim_start(), rest);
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
            evidence.push(format!("query {}", frame.trim()));
        } else if query && line.contains("end of query stack") {
            query = false;
        }
    }
    let kind = if !evidence.is_empty() && (panic_header || panic_footer || query_header) {
        "ice"
    } else if matches!(termination, FailureTermination::UnixSignal { .. }) {
        evidence.clear();
        evidence.push(process.stderr.trim().to_owned());
        "compiler_signal"
    } else {
        return None;
    };
    let identity = serde_json::to_string(&(kind, &termination, &evidence))
        .expect("The failure identity contains only JSON values");
    let fingerprint = digest(&identity);
    Some(Failure {
        kind: kind.into(),
        fingerprint,
        evidence,
        termination: Some(termination),
    })
}

pub(crate) fn trial_compatibility(schema: u32) -> Result<Option<&'static str>> {
    match schema {
        1 => Ok(Some(
            "Schema-1 source trials do not support exact termination replay",
        )),
        2 => Ok(None),
        _ => bail!("The source trial schema is {schema}, not 1 or 2"),
    }
}

fn local_failure(failure: &Failure) -> bool {
    match &failure.termination {
        Some(FailureTermination::Exit { .. }) => true,
        Some(FailureTermination::UnixSignal { os, arch, .. }) => {
            cfg!(unix) && os == std::env::consts::OS && arch == std::env::consts::ARCH
        }
        None => false,
    }
}

pub(crate) fn validate_saved_failure(
    schema: u32,
    process: &ProcessOutput,
    outcome: Outcome,
    compilation: &str,
    failure: Option<&Failure>,
) -> Result<()> {
    if let Some(reason) = trial_compatibility(schema)? {
        bail!(reason);
    }
    ensure!(
        compiler_output_complete(process),
        "The source trial compiler output exceeds the capture limit of {OUTPUT_LIMIT} bytes per pipe."
    );
    let expected = failure.context("The source trial has no selected failure")?;
    ensure!(
        failure_from_process(process).as_ref() == Some(expected),
        "The trial failure identity differs from its process evidence"
    );
    ensure!(
        outcome == Outcome::Fail && compilation == expected.kind,
        "The trial outcome differs from its process evidence"
    );
    ensure!(
        local_failure(expected),
        "Exact replay needs termination evidence from the current operating system and architecture"
    );
    Ok(())
}

pub(crate) fn exact_failure_matches(expected: &Failure, process: &ProcessOutput) -> bool {
    local_failure(expected) && failure_from_process(process).as_ref() == Some(expected)
}

// Keep message continuations. Stop before separate diagnostic sections.
fn diagnostic_body<'a>(lines: &'a [&'a str]) -> &'a [&'a str] {
    let end = lines
        .iter()
        .position(|line| {
            line.starts_with("note: run with")
                || *line == "stack backtrace:"
                || line.starts_with("fatal runtime error:")
                || line.starts_with("query stack during panic:")
                || line.starts_with("error: the compiler unexpectedly panicked")
                || line.starts_with("error: internal compiler error:")
                || line.starts_with("thread 'rustc") && line.contains("panicked at")
        })
        .unwrap_or(lines.len());
    let mut message = &lines[..end];
    while message.last().is_some_and(|line| line.trim().is_empty()) {
        message = &message[..message.len() - 1];
    }
    message
}

// Keep each complete message in one evidence field.
fn push_diagnostic_message(evidence: &mut Vec<String>, prefix: &str, first: &str, rest: &[&str]) {
    let (first, last, middle) = if let Some((last, middle)) = rest.split_last() {
        (first, Some(last.trim_end()), middle)
    } else {
        (first.trim_end(), None, &[][..])
    };
    let capacity = prefix.len()
        + first.len()
        + middle.iter().map(|line| line.len()).sum::<usize>()
        + last.map_or(0, str::len)
        + rest.len();
    let mut message = String::with_capacity(capacity);
    message.push_str(prefix);
    message.push_str(first);
    for line in middle {
        message.push('\n');
        message.push_str(line);
    }
    if let Some(last) = last {
        message.push('\n');
        message.push_str(last);
    }
    evidence.push(message);
}

// Normalize source positions only in a rustc panic header.
fn normalize_panic_location(text: &str) -> String {
    let text = text.trim();
    let mut normalized = String::with_capacity(text.len());
    for fragment in text.split_inclusive(char::is_whitespace) {
        let word = fragment.trim_end_matches(char::is_whitespace);
        if let Some((path, position)) = word.split_once(".rs:") {
            let position = position.trim_end_matches([',', ':', ')', '`', '\'']);
            if !position.is_empty()
                && position
                    .chars()
                    .all(|character| character.is_ascii_digit() || character == ':')
            {
                normalized.push_str(path);
                normalized.push_str(".rs:<position>");
                normalized.push_str(&fragment[word.len()..]);
                continue;
            }
        }
        normalized.push_str(fragment);
    }
    normalized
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
    structural: bool,
    change: Option<String>,
}
impl VisitMut for Mutator {
    fn visit_expr_mut(&mut self, expression: &mut syn::Expr) {
        let mut candidate = matches!(expression, syn::Expr::Lit(value) if matches!(value.lit, syn::Lit::Int(_) | syn::Lit::Bool(_)))
            || matches!(expression, syn::Expr::Binary(value) if matches!(value.op, syn::BinOp::Add(_) | syn::BinOp::Sub(_) | syn::BinOp::Mul(_) | syn::BinOp::BitXor(_) | syn::BinOp::BitOr(_) | syn::BinOp::BitAnd(_)));
        if self.structural {
            candidate |= matches!(expression, syn::Expr::Binary(value) if matches!(value.op, syn::BinOp::Shl(_) | syn::BinOp::Shr(_) | syn::BinOp::Eq(_) | syn::BinOp::Ne(_) | syn::BinOp::Lt(_) | syn::BinOp::Le(_) | syn::BinOp::Gt(_) | syn::BinOp::Ge(_)));
        }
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
                            syn::BinOp::Shl(_) => syn::parse_quote!(>>),
                            syn::BinOp::Shr(_) => syn::parse_quote!(<<),
                            syn::BinOp::Eq(_) => syn::parse_quote!(!=),
                            syn::BinOp::Ne(_) => syn::parse_quote!(==),
                            syn::BinOp::Lt(_) => syn::parse_quote!(<=),
                            syn::BinOp::Le(_) => syn::parse_quote!(<),
                            syn::BinOp::Gt(_) => syn::parse_quote!(>=),
                            syn::BinOp::Ge(_) => syn::parse_quote!(>),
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

fn mutation_sites(source: &str, structural: bool) -> Result<usize> {
    let mut file = syn::parse_file(source)?;
    let mut counter = Mutator {
        target: usize::MAX,
        seen: 0,
        replacement: 0,
        structural,
        change: None,
    };
    counter.visit_file_mut(&mut file);
    Ok(counter.seen)
}

fn mutate(source: &str, rng: &mut Random, structural: bool) -> Result<(String, Vec<String>)> {
    let mut file = syn::parse_file(source)?;
    let mut changes = Vec::new();
    for _ in 0..1 + rng.next() % 4 {
        let mut counter = Mutator {
            target: usize::MAX,
            seen: 0,
            replacement: 0,
            structural,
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
            structural,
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

#[derive(Debug, Clone, Deserialize)]
struct AstGrepMatch {
    range: AstGrepRange,
    #[serde(default)]
    replacement: Option<String>,
    #[serde(default, rename = "replacementOffsets")]
    replacement_offsets: Option<AstGrepOffset>,
    #[serde(default, rename = "metaVariables")]
    meta_variables: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize)]
struct AstGrepRange {
    #[serde(rename = "byteOffset")]
    byte_offset: AstGrepOffset,
}

#[derive(Debug, Clone, Copy, Deserialize)]
struct AstGrepOffset {
    start: usize,
    end: usize,
}

#[derive(Debug, Clone)]
struct AstGrepCandidate {
    rule: String,
    start: usize,
    end: usize,
    matched_start: usize,
    matched_end: usize,
    replacement: String,
    captures: serde_json::Value,
}

fn load_ast_grep_rules(root: &Path) -> Result<Vec<(String, PathBuf)>> {
    ensure!(
        root.is_dir(),
        "The ast-grep rule directory is absent at {}",
        root.display()
    );
    let mut rules = Vec::new();
    for entry in fs::read_dir(root)
        .with_context(|| format!("Read the ast-grep rule directory at {}", root.display()))?
    {
        let path = entry?.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("yml") {
            continue;
        }
        let text = fs::read_to_string(&path)
            .with_context(|| format!("Read the ast-grep rule at {}", path.display()))?;
        let id = text
            .lines()
            .find_map(|line| line.strip_prefix("id:"))
            .map(|value| value.trim().trim_matches('"').to_owned())
            .with_context(|| format!("The ast-grep rule has no id: {}", path.display()))?;
        ensure!(!id.is_empty(), "An ast-grep rule id is empty");
        ensure!(
            !rules.iter().any(|(existing, _)| existing == &id),
            "The ast-grep rule id repeats: {id}"
        );
        rules.push((id, path));
    }
    rules.sort_by(|left, right| left.0.cmp(&right.0));
    ensure!(
        !rules.is_empty(),
        "No ast-grep rules exist under {}",
        root.display()
    );
    Ok(rules)
}

fn ast_grep_scan(
    session: &mut Session,
    exe: &Path,
    rule: &Path,
    source: &Path,
    label: &str,
) -> Result<Vec<AstGrepMatch>> {
    let mut command = Command::new(exe);
    command
        .args(["scan", "--rule"])
        .arg(rule)
        .args(["--json"])
        .arg(source);
    let output = session.run(&format!("ast-grep-{label}"), &mut command)?;
    if matches!(
        output.status,
        ProcessStatus::Timeout | ProcessStatus::StorageLimit
    ) {
        bail!(
            "The ast-grep scan exceeded its budget for {}",
            source.display()
        );
    }
    ensure!(
        matches!(
            output.status,
            ProcessStatus::Success | ProcessStatus::Failure
        ),
        "The ast-grep scan failed: {}",
        output.stderr.lines().next().unwrap_or("no output")
    );
    let text = output.stdout.trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(text)
        .with_context(|| format!("Decode ast-grep output for {}", source.display()))
}

fn ast_grep_candidates(
    session: &mut Session,
    exe: &Path,
    rules: &[(String, PathBuf)],
    source_path: &Path,
    source: &str,
) -> Result<Vec<AstGrepCandidate>> {
    let mut candidates = Vec::new();
    for (rule_id, rule_path) in rules {
        for item in ast_grep_scan(session, exe, rule_path, source_path, rule_id)? {
            let Some(replacement) = item.replacement else {
                continue;
            };
            let span = item.replacement_offsets.unwrap_or(item.range.byte_offset);
            ensure!(
                span.start <= span.end && span.end <= source.len(),
                "The ast-grep replacement range is outside the source"
            );
            ensure!(
                source.is_char_boundary(span.start) && source.is_char_boundary(span.end),
                "The ast-grep replacement range splits a UTF-8 character"
            );
            candidates.push(AstGrepCandidate {
                rule: rule_id.clone(),
                start: span.start,
                end: span.end,
                matched_start: item.range.byte_offset.start,
                matched_end: item.range.byte_offset.end,
                replacement,
                captures: item.meta_variables.unwrap_or(serde_json::Value::Null),
            });
        }
    }
    Ok(candidates)
}

fn apply_ast_grep(source: &str, candidate: &AstGrepCandidate) -> Result<String> {
    ensure!(
        candidate.start <= candidate.end && candidate.end <= source.len(),
        "The selected ast-grep range is outside the source"
    );
    ensure!(
        source.is_char_boundary(candidate.start) && source.is_char_boundary(candidate.end),
        "The selected ast-grep range splits a UTF-8 character"
    );
    let mut updated = String::with_capacity(source.len() + candidate.replacement.len());
    updated.push_str(&source[..candidate.start]);
    updated.push_str(&candidate.replacement);
    updated.push_str(&source[candidate.end..]);
    Ok(updated)
}

fn ast_grep_description(candidate: &AstGrepCandidate) -> String {
    let captures = serde_json::to_string(&candidate.captures).unwrap_or_default();
    let captures: String = captures.chars().take(200).collect();
    format!(
        "ast-grep[{}]: {}..{} -> {} captures={captures}",
        candidate.rule, candidate.matched_start, candidate.matched_end, candidate.replacement
    )
}

struct StatementCounter {
    seen: usize,
}
impl VisitMut for StatementCounter {
    fn visit_block_mut(&mut self, block: &mut syn::Block) {
        self.seen += block.stmts.len();
        visit_mut::visit_block_mut(self, block);
    }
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

#[derive(Clone, Copy)]
struct DeletionSites {
    items: usize,
    statements: usize,
}

fn deletion_sites(source: &str) -> Result<DeletionSites> {
    let mut file = syn::parse_file(source)?;
    let items = file.items.len();
    let mut counter = StatementCounter { seen: 0 };
    counter.visit_file_mut(&mut file);
    Ok(DeletionSites {
        items,
        statements: counter.seen,
    })
}

fn deletion_proposal(
    source: &str,
    sites: DeletionSites,
    index: usize,
) -> Result<Option<ReductionProposal>> {
    let Some(candidate) = reduction_candidate(source, index)? else {
        return Ok(None);
    };
    let (kind, identity) = if index < sites.items {
        ("remove-item", format!("remove item {index}"))
    } else {
        (
            "remove-statement",
            format!("remove statement {}", index - sites.items),
        )
    };
    Ok(Some(ReductionProposal {
        kind,
        rule: None,
        identity,
        source: candidate,
    }))
}

fn expression_proposals(
    session: &mut Session,
    reducer: ExpressionReducer<'_>,
    directory: &Path,
    source: &str,
) -> Result<Vec<ReductionProposal>> {
    let scratch = directory.join("reduction");
    fs::create_dir_all(&scratch)?;
    let path = scratch.join("source-current.rs");
    fs::write(&path, source)?;
    let mut candidates =
        ast_grep_candidates(session, reducer.exe, reducer.rules, &path, source)?;
    candidates.sort_by(|left, right| {
        (
            left.start,
            left.end,
            left.rule.as_str(),
            left.replacement.as_str(),
        )
            .cmp(&(
                right.start,
                right.end,
                right.rule.as_str(),
                right.replacement.as_str(),
            ))
    });
    let mut proposals = Vec::new();
    for candidate in candidates {
        let updated = apply_ast_grep(source, &candidate)?;
        if updated.len() >= source.len() {
            continue;
        }
        proposals.push(ReductionProposal {
            kind: "ast-grep",
            rule: Some(candidate.rule.clone()),
            identity: format!(
                "ast-grep[{}]: {}..{} -> {}",
                candidate.rule, candidate.matched_start, candidate.matched_end, candidate.replacement
            ),
            source: updated,
        });
        if proposals.len() == MAX_REDUCTION_PROPOSALS {
            break;
        }
    }
    Ok(proposals)
}

#[allow(clippy::too_many_arguments)]
fn attempt_reduction(
    session: &mut Session,
    compiler: &Compiler,
    original: &Trial,
    directory: &Path,
    source: &str,
    proposal: &ReductionProposal,
    expected: &Failure,
    attempt: u32,
) -> Result<(ReductionStep, Option<PathBuf>)> {
    let next = directory.join(format!("reduction/{attempt:05}"));
    prepare_trial(&next, &original.input, directory, &proposal.source)?;
    let trial = compile_trial(
        session,
        compiler,
        &original.reference,
        &original.input,
        original.campaign_seed,
        original.trial,
        vec![proposal.identity.clone()],
        &next,
        &proposal.source,
        Some(original),
    )?;
    let accepted = trial.failure.as_ref() == Some(expected);
    let accepted_path = if accepted {
        Some(next.strip_prefix(&session.root)?.to_path_buf())
    } else {
        None
    };
    Ok((
        ReductionStep {
            kind: proposal.kind.into(),
            rule: proposal.rule.clone(),
            identity: proposal.identity.clone(),
            before_blake3: digest(source),
            after_blake3: digest(&proposal.source),
            bytes_before: source.len(),
            bytes_after: proposal.source.len(),
            accepted,
            outcome: trial.outcome,
            detail: trial.detail,
        },
        accepted_path,
    ))
}

fn reduce(
    session: &mut Session,
    compiler: &Compiler,
    original: &Trial,
    directory: &Path,
    limit: u32,
    expression: Option<ExpressionReducer<'_>>,
) -> Result<Reduction> {
    let expected = original
        .failure
        .as_ref()
        .context("Reduction needs a failure contract")?;
    // A named ICE text and a compiler signal both carry a stable contract.
    // The full record equality pins the kind, the termination, and the evidence fingerprint.
    ensure!(
        matches!(expected.kind.as_str(), "ice" | "compiler_signal"),
        "Source reduction needs a named ICE or compiler-signal signature"
    );
    let mut source = fs::read_to_string(directory.join("source.rs"))?;
    let mut result = Reduction {
        proposed: 0,
        skipped: 0,
        attempts: 0,
        accepted: 0,
        termination: "limit".into(),
        steps: Vec::new(),
        final_trial: directory.strip_prefix(&session.root)?.to_path_buf(),
        final_replay: None,
        outcome: Outcome::Pass,
        detail: None,
    };
    let mut tried = BTreeSet::new();
    tried.insert(digest(&source));
    let mut sites: Option<DeletionSites> = None;
    let mut expressions: Option<Vec<ReductionProposal>> = None;
    let mut deletion_index = 0usize;
    let mut expression_index = 0usize;
    let mut attempt = 0u32;
    'reduce: while attempt < limit {
        if sites.is_none() {
            sites = Some(deletion_sites(&source)?);
            deletion_index = 0;
        }
        let current_sites = sites.unwrap();
        while deletion_index < current_sites.items + current_sites.statements {
            if attempt >= limit {
                break 'reduce;
            }
            let Some(proposal) = deletion_proposal(&source, current_sites, deletion_index)? else {
                deletion_index += 1;
                result.proposed += 1;
                result.skipped += 1;
                continue;
            };
            deletion_index += 1;
            result.proposed += 1;
            let after = digest(&proposal.source);
            if proposal.source.len() >= source.len() || !tried.insert(after) {
                result.skipped += 1;
                continue;
            }
            if syn::parse_file(&proposal.source).is_err() {
                result.skipped += 1;
                continue;
            }
            let (step, accepted_path) = attempt_reduction(
                session,
                compiler,
                original,
                directory,
                &source,
                &proposal,
                expected,
                attempt,
            )?;
            attempt += 1;
            result.attempts += 1;
            let stop = matches!(
                step.outcome,
                Outcome::Timeout
                    | Outcome::StorageLimit
                    | Outcome::HarnessError
                    | Outcome::Unverified
            );
            if stop {
                result.outcome = step.outcome;
                result.detail = step.detail.clone();
            }
            result.steps.push(step);
            if stop {
                result.termination = "resource".into();
                break 'reduce;
            }
            if let Some(path) = accepted_path {
                source = proposal.source;
                result.accepted += 1;
                result.final_trial = path;
                sites = None;
                expressions = None;
                deletion_index = 0;
                expression_index = 0;
                continue 'reduce;
            }
        }
        let Some(reducer) = expression else {
            result.termination = "exhausted".into();
            break;
        };
        if expressions.is_none() {
            match expression_proposals(session, reducer, directory, &source) {
                Ok(proposals) => {
                    expressions = Some(proposals);
                    expression_index = 0;
                }
                Err(error) => {
                    result.outcome = Outcome::Unverified;
                    result.detail = Some(format!(
                        "Expression reduction could not scan the source: {error}"
                    ));
                    result.termination = "ast_grep_error".into();
                    break;
                }
            }
        }
        if expression_index >= expressions.as_ref().unwrap().len() {
            result.termination = "exhausted".into();
            break;
        }
        while expression_index < expressions.as_ref().unwrap().len() {
            if attempt >= limit {
                break 'reduce;
            }
            let proposal = expressions.as_ref().unwrap()[expression_index].clone();
            expression_index += 1;
            result.proposed += 1;
            let after = digest(&proposal.source);
            if proposal.source.len() >= source.len() || !tried.insert(after) {
                result.skipped += 1;
                continue;
            }
            if syn::parse_file(&proposal.source).is_err() {
                result.skipped += 1;
                continue;
            }
            let (step, accepted_path) = attempt_reduction(
                session,
                compiler,
                original,
                directory,
                &source,
                &proposal,
                expected,
                attempt,
            )?;
            attempt += 1;
            result.attempts += 1;
            let stop = matches!(
                step.outcome,
                Outcome::Timeout
                    | Outcome::StorageLimit
                    | Outcome::HarnessError
                    | Outcome::Unverified
            );
            if stop {
                result.outcome = step.outcome;
                result.detail = step.detail.clone();
            }
            result.steps.push(step);
            if stop {
                result.termination = "resource".into();
                break 'reduce;
            }
            if let Some(path) = accepted_path {
                source = proposal.source;
                result.accepted += 1;
                result.final_trial = path;
                sites = None;
                expressions = None;
                deletion_index = 0;
                expression_index = 0;
                continue 'reduce;
            }
        }
        result.termination = "exhausted".into();
        break;
    }
    if result.outcome == Outcome::Pass {
        let next = directory.join("final-replay");
        prepare_trial(&next, &original.input, directory, &source)?;
        let trial = compile_trial(
            session,
            compiler,
            &original.reference,
            &original.input,
            original.campaign_seed,
            original.trial,
            vec![format!("final replay of {}", result.final_trial.display())],
            &next,
            &source,
            Some(original),
        )?;
        result.final_replay = Some(next.strip_prefix(&session.root)?.to_path_buf());
        result.outcome =
            if trial.outcome == Outcome::Fail && trial.failure.as_ref() == Some(expected) {
                Outcome::Pass
            } else if trial.outcome == Outcome::Pass {
                Outcome::Fail
            } else {
                trial.outcome
            };
        result.detail = trial.detail;
    }
    super::write_json(&directory.join("reduction.json"), &result)?;
    Ok(result)
}

fn reduction_detail(reduction: &Reduction) -> String {
    if let Some(detail) = &reduction.detail {
        return detail.clone();
    }
    if let Some(path) = &reduction.final_replay {
        format!(
            "The final reduction replay at {} did not reproduce the saved ICE: {}.",
            path.display(),
            reduction.outcome.label()
        )
    } else {
        format!(
            "Source reduction stopped by {} with {}.",
            reduction.termination,
            reduction.outcome.label()
        )
    }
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
    let root = bundle.canonicalize().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            anyhow::anyhow!(
                "The source-fuzz bundle is absent at {}",
                bundle.display()
            )
        } else {
            anyhow::Error::new(error).context(format!(
                "The source-fuzz bundle is unreadable at {}",
                bundle.display()
            ))
        }
    })?;
    let record = contained_file(&root, Path::new("trial.json")).with_context(|| {
        format!("Cannot read the source trial {}", root.join("trial.json").display())
    })?;
    let original: Trial = serde_json::from_slice(
        &fs::read(&record)
            .with_context(|| format!("Read the source trial at {}", record.display()))?,
    )
    .with_context(|| format!("Decode the source trial at {}", record.display()))?;
    ensure!(
        original.source == "source.rs",
        "Unsupported source trial path"
    );
    if let Some(reason) = trial_compatibility(original.schema)? {
        let report = Report {
            schema: 2,
            mode: "replay".into(),
            request: serde_json::json!({"bundle": bundle, "reduce_steps": reduce_steps}),
            compiler: compiler.toolchain.clone(),
            backend: compiler.backend,
            reference: original.reference,
            screens: Vec::new(),
            trials: Vec::new(),
            reductions: Vec::new(),
            outcome: Outcome::Unsupported,
            detail: Some(reason.into()),
            passed: false,
        };
        return session.finish(&report, false);
    }
    ensure!(original.failure.is_some(), failure_contract_detail(&record));
    validate_saved_failure(
        original.schema,
        &original.process,
        original.outcome,
        &original.compilation,
        original.failure.as_ref(),
    )?;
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
    let passed = replay.outcome == Outcome::Fail
        && original
            .failure
            .as_ref()
            .is_some_and(|expected| exact_failure_matches(expected, &replay.process));
    let mut reductions = Vec::new();
    if passed
        && reduce_steps > 0
        && replay
            .failure
            .as_ref()
            .is_some_and(|failure| matches!(failure.kind.as_str(), "ice" | "compiler_signal"))
    {
        reductions.push(reduce(
            session,
            compiler,
            &replay,
            &directory,
            reduce_steps,
            None,
        )?);
    }
    let failed_reduction = reductions
        .iter()
        .find(|reduction| reduction.outcome != Outcome::Pass);
    let passed = passed && failed_reduction.is_none();
    let outcome = if passed {
        Outcome::Pass
    } else if let Some(reduction) = failed_reduction {
        reduction.outcome
    } else if replay.outcome == Outcome::Pass {
        Outcome::Fail
    } else {
        replay.outcome
    };
    let detail = failed_reduction
        .map(reduction_detail)
        .or_else(|| replay.detail.clone())
        .or_else(|| replay_cause(passed, replay.outcome))
        .or_else(|| {
            passed.then(|| {
                replay_pass_detail(replay.trial, replay.campaign_seed, replay.failure.as_ref())
            })
        });
    let report = Report {
        schema: 2,
        mode: "replay".into(),
        request: serde_json::json!({"bundle": bundle, "reduce_steps": reduce_steps}),
        compiler: compiler.toolchain.clone(),
        backend: compiler.backend,
        reference: original.reference,
        screens: Vec::new(),
        trials: vec![PathBuf::from("replay")],
        reductions,
        outcome,
        detail,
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

    #[test]
    fn nesting_depth_counts_brackets_without_recursion() {
        assert_eq!(nesting_depth("fn main() {}"), 1);
        assert_eq!(nesting_depth("fn main() { let x = (1 + 2) * 3; }"), 2);
        let deep = format!("{}1{}", "(".repeat(20_000), ")".repeat(20_000));
        assert_eq!(nesting_depth(&deep), 20_000);
        assert!(nesting_depth(&deep) > MAX_NESTING);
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
        ProcessOutput{peak_group_rss_bytes: None, status: ProcessStatus::Failure,
        exit_code,
        termination: exit_code.map_or_else(
            || {
                crate::process::ProcessTermination::unknown(
                    crate::process::UnknownTermination::Unavailable,
                )
            },
            crate::process::ProcessTermination::exit,
        ),stdout_utf8:Some(true),stderr_utf8:Some(true),stdout_raw:None,stderr_raw:None,stdout:String::new(),stderr: stderr.into(),
        elapsed_ms: 1,}
    }

    #[cfg(unix)]
    fn child_command(action: &str, diagnostic: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args([
            "-c",
            "ulimit -c 0 || exit 125\nprintf '%s' \"$1\" >&2\ncase \"$2\" in ABRT|SEGV) kill -\"$2\" $$ ;; *) exit \"$2\" ;; esac",
            "source-fuzz-child",
            diagnostic,
            action,
        ]);
        command
    }

    #[cfg(unix)]
    fn child_result(action: &str, diagnostic: &str) -> ProcessOutput {
        crate::process::run_command(
            &mut child_command(action, diagnostic),
            std::time::Duration::from_secs(5),
        )
        .unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn real_signals_bind_empty_and_identical_diagnostics() {
        for diagnostic in ["", "the same compiler diagnostic\n"] {
            let abort = child_result("ABRT", diagnostic);
            let segfault = child_result("SEGV", diagnostic);
            let repeated = child_result("ABRT", diagnostic);
            for (process, expected_signal) in [
                (&abort, libc::SIGABRT),
                (&segfault, libc::SIGSEGV),
                (&repeated, libc::SIGABRT),
            ] {
                assert_eq!(process.status, ProcessStatus::Failure);
                assert_eq!(process.stderr, diagnostic);
                assert!(matches!(
                    process.termination.state(),
                    TerminationState::UnixSignal { signal, os, arch, .. }
                        if *signal == expected_signal
                            && os == std::env::consts::OS
                            && arch == std::env::consts::ARCH
                ));
            }
            let expected = failure_from_process(&abort).unwrap();
            assert_ne!(expected, failure_from_process(&segfault).unwrap());
            assert_eq!(expected, failure_from_process(&repeated).unwrap());
            assert!(exact_failure_matches(&expected, &repeated));
            assert!(!exact_failure_matches(&expected, &segfault));
            let different = child_result("ABRT", "a different compiler diagnostic\n");
            assert!(!exact_failure_matches(&expected, &different));
        }
    }

    #[cfg(unix)]
    #[test]
    fn saved_failure_metadata_must_match_real_process_evidence() {
        let process = child_result("SEGV", "selected diagnostic");
        let expected = failure_from_process(&process).unwrap();
        let validate = |failure: &Failure| {
            validate_saved_failure(2, &process, Outcome::Fail, "compiler_signal", Some(failure))
        };
        assert!(validate(&expected).is_ok());
        let mut wrong = expected.clone();
        wrong.fingerprint = digest("another failure");
        assert!(validate(&wrong).is_err());
        let mut wrong = expected.clone();
        wrong.evidence = vec!["another diagnostic".into()];
        assert!(validate(&wrong).is_err());
        let mut wrong = expected.clone();
        wrong.termination = Some(FailureTermination::Exit { code: 101 });
        assert!(validate(&wrong).is_err());
        let mut wrong = expected.clone();
        wrong.kind = "ice".into();
        assert!(validate(&wrong).is_err());
        assert!(
            validate_saved_failure(
                2,
                &process,
                Outcome::Pass,
                "compiler_signal",
                Some(&expected)
            )
            .is_err()
        );
        assert!(
            validate_saved_failure(2, &process, Outcome::Fail, "ice", Some(&expected)).is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn core_policy_does_not_change_exact_failure_equivalence() {
        let process = child_result("ABRT", "selected diagnostic");
        let expected = failure_from_process(&process).unwrap();
        let mut record = serde_json::to_value(&process).unwrap();
        let core_dumped = record["termination"]["state"]["core_dumped"]
            .as_bool()
            .unwrap();
        record["termination"]["state"]["core_dumped"] = serde_json::json!(!core_dumped);
        let other_policy: ProcessOutput = serde_json::from_value(record).unwrap();
        assert!(exact_failure_matches(&expected, &other_policy));
        assert!(
            validate_saved_failure(
                2,
                &other_policy,
                Outcome::Fail,
                "compiler_signal",
                Some(&expected),
            )
            .is_ok()
        );
    }

    #[cfg(unix)]
    #[test]
    fn legacy_unknown_and_foreign_records_cannot_pass_exact_replay() {
        let process = child_result("SEGV", "");
        let expected = failure_from_process(&process).unwrap();
        assert!(trial_compatibility(1).unwrap().is_some());
        assert!(
            validate_saved_failure(
                1,
                &process,
                Outcome::Fail,
                "compiler_signal",
                Some(&expected)
            )
            .is_err()
        );
        assert!(trial_compatibility(3).is_err());
        let mut record = serde_json::to_value(&process).unwrap();
        record.as_object_mut().unwrap().remove("termination");
        let legacy: ProcessOutput = serde_json::from_value(record).unwrap();
        assert!(failure_from_process(&legacy).is_none());
        assert!(!exact_failure_matches(&expected, &legacy));
        for reason in [
            crate::process::UnknownTermination::Legacy,
            crate::process::UnknownTermination::Unavailable,
            crate::process::UnknownTermination::NotStarted,
        ] {
            let mut unknown = process.clone();
            unknown.termination = crate::process::ProcessTermination::unknown(reason);
            assert!(failure_from_process(&unknown).is_none());
            assert!(!exact_failure_matches(&expected, &unknown));
        }
        for field in ["os", "arch"] {
            let mut record = serde_json::to_value(&process).unwrap();
            record["termination"]["state"][field] = serde_json::json!("foreign_cohort");
            let foreign: ProcessOutput = serde_json::from_value(record).unwrap();
            let foreign_failure = failure_from_process(&foreign).unwrap();
            assert!(!exact_failure_matches(&expected, &foreign));
            assert!(!exact_failure_matches(&foreign_failure, &foreign));
            assert!(
                validate_saved_failure(
                    2,
                    &foreign,
                    Outcome::Fail,
                    "compiler_signal",
                    Some(&foreign_failure),
                )
                .is_err()
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn schema_one_trials_remain_readable_but_replay_is_unsupported() {
        let directory = tempfile::tempdir().unwrap();
        let bundle = directory.path().join("legacy");
        fs::create_dir(&bundle).unwrap();
        let compiler = Compiler {
            toolchain: Toolchain {
                name: "unused".into(),
                rustc: PathBuf::from("/absent-legacy-compiler"),
                cargo: PathBuf::from("/absent-legacy-cargo"),
                sysroot: PathBuf::from("/absent-legacy-sysroot"),
                host: "legacy-host".into(),
                version: "legacy-version".into(),
                rustc_blake3: "legacy-compiler".into(),
                cargo_blake3: "legacy-cargo".into(),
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
        let process = child_result("ABRT", "");
        let source = "fn main() {}";
        let trial = Trial {
            schema: 1,
            source: "source.rs".into(),
            source_blake3: digest(source),
            input: input(source),
            campaign_seed: 1,
            trial: 0,
            mutations: Vec::new(),
            compiler: compiler.toolchain.clone(),
            backend: compiler.backend,
            backend_files: BTreeMap::new(),
            reference: compiler.toolchain.clone(),
            flags: Vec::new(),
            environment: BTreeMap::new(),
            process,
            compilation: "compiler_signal".into(),
            detail: None,
            outcome: Outcome::Fail,
            failure: Some(Failure {
                kind: "compiler_signal".into(),
                fingerprint: digest("compiler_signal\n"),
                evidence: vec![String::new()],
                termination: None,
            }),
        };
        let mut record = serde_json::to_value(trial).unwrap();
        record["process"]
            .as_object_mut()
            .unwrap()
            .remove("termination");
        let legacy: Trial = serde_json::from_value(record.clone()).unwrap();
        assert!(failure_from_process(&legacy.process).is_none());
        super::super::write_json(&bundle.join("trial.json"), &record).unwrap();
        let mut session = CommonOptions {
            out: directory.path().join("result"),
            toolchain: "unused".into(),
            timeout_ms: 1000,
            max_storage_mib: 8,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()
        .unwrap();
        assert!(!replay(&mut session, &compiler, &bundle, 0).unwrap());
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(session.root.join("report.json")).unwrap()).unwrap();
        assert_eq!(report["outcome"], "unsupported");
        assert_eq!(report["passed"], false);
        assert!(!session.root.join("replay").exists());
    }

    #[cfg(unix)]
    #[test]
    fn real_exits_signals_and_resource_stops_remain_distinct() {
        let diagnostic = "error: internal compiler error: selected defect\nquery stack during panic:\n#0 [type_of] selected\nend of query stack\n";
        let rejection = child_result("1", "error[E0308]: mismatched types");
        let exit_101 = child_result("101", "error: rejected source");
        assert!(failure_from_process(&rejection).is_none());
        assert!(failure_from_process(&exit_101).is_none());
        let ice = child_result("101", diagnostic);
        let other_exit = child_result("1", diagnostic);
        let signal = child_result("ABRT", diagnostic);
        let expected = failure_from_process(&ice).unwrap();
        assert_eq!(expected.kind, "ice");
        let signaled_ice = failure_from_process(&signal).unwrap();
        assert_eq!(signaled_ice.kind, "ice");
        assert!(exact_failure_matches(
            &signaled_ice,
            &child_result("ABRT", diagnostic)
        ));
        assert!(!exact_failure_matches(
            &signaled_ice,
            &child_result("SEGV", diagnostic)
        ));
        assert!(!exact_failure_matches(&expected, &other_exit));
        assert!(!exact_failure_matches(&expected, &signal));
        assert!(matches!(
            ice.termination.state(),
            TerminationState::Exit { code: 101 }
        ));
        let mut timeout_command = Command::new("/bin/sh");
        timeout_command.args([
            "-c",
            "ulimit -c 0 || exit 125\nprintf '%s' \"$1\" >&2\nsleep 30",
            "source-fuzz-timeout",
            diagnostic,
        ]);
        let timeout =
            crate::process::run_command(&mut timeout_command, std::time::Duration::from_millis(50))
                .unwrap();
        assert_eq!(resource_outcome(&timeout), Outcome::Timeout);
        assert!(failure_from_process(&timeout).is_none());
        assert!(!exact_failure_matches(&expected, &timeout));
        let directory = tempfile::tempdir().unwrap();
        let budget = crate::storage::StorageBudget::new(
            directory.path(),
            crate::storage::StorageLimits {
                max_bytes: 1024,
                min_free_bytes: 0,
            },
        )
        .unwrap();
        let mut storage_command = Command::new("/bin/sh");
        storage_command
            .args([
                "-c",
                "ulimit -c 0 || exit 125\nprintf '%s' \"$1\" >&2\ndd if=/dev/zero of=\"$2\" bs=8192 count=1 2>/dev/null\nsleep 30",
                "source-fuzz-storage",
                diagnostic,
            ])
            .arg(directory.path().join("large"));
        let storage = crate::process::run_command_with_budget(
            &mut storage_command,
            std::time::Duration::from_secs(5),
            &budget,
        )
        .unwrap();
        assert_eq!(resource_outcome(&storage), Outcome::StorageLimit);
        assert!(failure_from_process(&storage).is_none());
        assert!(!exact_failure_matches(&expected, &storage));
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
    fn structural_operators_add_shift_and_comparison_sites() {
        let source = "fn f(x: u64, y: u64) -> bool { (x << y) == x && x < y }";
        assert_eq!(mutation_sites(source, false).unwrap(), 0);
        assert_eq!(mutation_sites(source, true).unwrap(), 3);
        let mut rng = Random(1);
        let (mutated, changes) = mutate(source, &mut rng, true).unwrap();
        assert!(!changes.is_empty());
        assert_ne!(mutated, source);
        syn::parse_file(&mutated).unwrap();
    }

    #[test]
    fn structural_operators_ignore_strings_comments_and_generic_arguments() {
        let source = "// x << y\nfn f<T: Ord>(x: T, y: T) -> bool { let _ = \"a == b\"; x < y }";
        assert_eq!(mutation_sites(source, true).unwrap(), 1);
    }

    #[test]
    fn structural_mutations_are_deterministic() {
        let source = "fn f(x: u64, y: u64) -> bool { (x << y) == x }";
        let mut first = Random(9);
        let mut second = Random(9);
        assert_eq!(
            mutate(source, &mut first, true).unwrap(),
            mutate(source, &mut second, true).unwrap()
        );
    }

    #[test]
    fn deterministic_mutations_change_multiple_source_families() {
        let (manifest, base) = load_manifest(None).unwrap();
        let mut first = Random(7123);
        let mut second = Random(7123);
        for seed in manifest.seeds.iter().take(5) {
            let source = load_source(&base, &seed.source, 65536).unwrap();
            let a = mutate(&source, &mut first, false).unwrap();
            let b = mutate(&source, &mut second, false).unwrap();
            assert_eq!(a, b);
            assert!(!a.1.is_empty());
            syn::parse_file(&a.0).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn bounded_compiler_output_preserves_only_complete_failures() {
        let diagnostic = "error: internal compiler error: bounded capture control\nquery stack during panic:\n#0 [type_of] capture_control\nend of query stack\n";
        for stream in ["stdout", "stderr"] {
            for clipped in [false, true] {
                let padding = crate::process::OUTPUT_LIMIT + usize::from(clipped)
                    - if stream == "stderr" {
                        diagnostic.len()
                    } else {
                        0
                    };
                let redirect = if stream == "stderr" { "1>&2" } else { "" };
                let mut command = Command::new("/bin/sh");
                command.arg("-c").arg(format!(
                    "printf '%s' '{diagnostic}' >&2\ndd if=/dev/zero bs={padding} count=1 {redirect} 2>/dev/null\nexit 101\n"
                ));
                let process =
                    crate::process::run_command(&mut command, std::time::Duration::from_secs(10))
                        .unwrap();
                assert_eq!(process.status, ProcessStatus::Failure);
                assert_eq!(process.exit_code, Some(101));
                if clipped {
                    assert!(
                        failure_from_process(&process).is_none(),
                        "{stream}: incomplete capture"
                    );
                    assert_eq!(resource_outcome(&process), Outcome::Unverified);
                } else {
                    assert_eq!(failure_from_process(&process).unwrap().kind, "ice");
                }
            }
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
    fn diagnostic_whitespace_is_part_of_failure_identity() {
        for whitespace in ["  ", "\t", "\u{00a0}"] {
            for in_query in [false, true] {
                let observe = |value: &str| {
                    let message = if in_query { "value" } else { value };
                    let query = if in_query { value } else { "item" };
                    rejected(
                        &format!(
                            "error: internal compiler error: {message}\nquery stack during panic:\n#0 [type_of] {query}\nend of query stack"
                        ),
                        Some(101),
                    )
                };
                let original = observe(&format!("\"a{whitespace}b\""));
                let expected = failure_from_process(&original).unwrap();
                assert!(
                    !exact_failure_matches(&expected, &observe("\"a b\"")),
                    "{whitespace:?}, query: {in_query}"
                );
            }
        }
    }

    #[test]
    fn location_text_in_diagnostic_values_is_exact() {
        for (original, changed) in [
            ("value.rs:11:2", "value.rs:99:8"),
            ("'value.rs:11:2'", "'value.rs:99:8'"),
            ("`value.rs:11:2`", "`value.rs:99:8`"),
            ("\"value.rs:11:2\"", "\"value.rs:99:8\""),
        ] {
            for field in ["ice", "panic", "query"] {
                let observe = |value: &str| {
                    let diagnostic = match field {
                        "ice" => format!(
                            "error: internal compiler error: {value}\nquery stack during panic:\n#0 [type_of] item\nend of query stack"
                        ),
                        "panic" => format!(
                            "thread 'rustc' panicked at compiler/failure.rs:11:2:\n{value}\nquery stack during panic:\n#0 [type_of] item\nend of query stack"
                        ),
                        _ => format!(
                            "error: internal compiler error: value\nquery stack during panic:\n#0 [type_of] {value}\nend of query stack"
                        ),
                    };
                    rejected(&diagnostic, Some(101))
                };
                let expected = failure_from_process(&observe(original)).unwrap();
                assert!(
                    !exact_failure_matches(&expected, &observe(changed)),
                    "{field}: {original}"
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn location_text_in_signal_diagnostics_is_exact() {
        let original = child_result("ABRT", "signal value `value.rs:11:2`\n");
        let changed = child_result("ABRT", "signal value `value.rs:99:8`\n");
        let expected = failure_from_process(&original).unwrap();
        assert!(!exact_failure_matches(&expected, &changed));
    }

    #[test]
    fn multiline_ice_values_are_exact() {
        let observe = |message: &str| {
            rejected(
                &format!(
                    "error: internal compiler error:{message}\nquery stack during panic:\n#0 [type_of] item\nend of query stack"
                ),
                Some(101),
            )
        };
        for (original, changed) in [
            (
                "assertion failed\n  left: 11\n right: 22",
                "assertion failed\n  left: 99\n right: 22",
            ),
            (
                "assertion failed\n  left: 11\n right: 22",
                "assertion failed\n  left: 11\n right: 88",
            ),
            (
                "assertion failed\n  value: \"a  b\"",
                "assertion failed\n  value: \"a b\"",
            ),
            (
                "assertion failed\n  left: 11",
                "assertion failed\n   left: 11",
            ),
            (
                "assertion failed\n  left: 11\n right: 22",
                "assertion failed\n  left: 11\n\n right: 22",
            ),
            ("\n  left: 11", "\n\n  left: 11"),
        ] {
            let expected = failure_from_process(&observe(original)).unwrap();
            assert!(
                !exact_failure_matches(&expected, &observe(changed)),
                "{changed}"
            );
        }
    }

    #[test]
    fn ice_message_boundaries_preserve_query_identity() {
        let observe = |noise: &str, query: &str| {
            rejected(
                &format!(
                    "error: internal compiler error:assertion failed\n  left: 11\n right: 22\n{noise}\nquery stack during panic:\n#0 [type_of] {query}\nend of query stack"
                ),
                Some(101),
            )
        };
        for (first, second) in [
            (
                "stack backtrace:\n  0: 0x1111 frame",
                "stack backtrace:\n  0: 0x9999 frame",
            ),
            (
                "note: run with `RUST_BACKTRACE=1` to display a backtrace",
                "note: run with `RUST_BACKTRACE=full` to display a backtrace",
            ),
        ] {
            let expected = failure_from_process(&observe(first, "item_a")).unwrap();
            assert!(exact_failure_matches(&expected, &observe(second, "item_a")));
            assert!(!exact_failure_matches(
                &expected,
                &observe(second, "item_b")
            ));
        }
        let original = rejected(
            "error: the compiler unexpectedly panicked.\nerror: internal compiler error:assertion failed\n  left: 11",
            Some(101),
        );
        let changed = rejected(
            "error: the compiler unexpectedly panicked.\nerror: internal compiler error:assertion failed\n  left: 99",
            Some(101),
        );
        let expected = failure_from_process(&original).unwrap();
        assert!(!exact_failure_matches(&expected, &changed));
        let original = observe(
            "error: internal compiler error:second failure\n  value: 11",
            "item",
        );
        let changed = observe(
            "error: internal compiler error:second failure\n  value: 99",
            "item",
        );
        let expected = failure_from_process(&original).unwrap();
        assert!(!exact_failure_matches(&expected, &changed));
        let message = observe("query [type_of] item_a", "item_b");
        let query = rejected(
            "error: internal compiler error:assertion failed\n  left: 11\n right: 22\nquery stack during panic:\n#0 [type_of] item_a\n#1 [type_of] item_b\nend of query stack",
            Some(101),
        );
        let expected = failure_from_process(&message).unwrap();
        assert!(!exact_failure_matches(&expected, &query));
    }

    #[test]
    fn multiline_panic_values_are_exact() {
        let observe = |message: &str| {
            rejected(
                &format!(
                    "thread 'rustc' panicked at compiler/failure.rs:11:2:\n{message}\nquery stack during panic:\n#0 [type_of] item\nend of query stack"
                ),
                Some(101),
            )
        };
        for (original, changed) in [
            (
                "assertion failed\n  left: 11\n right: 22",
                "assertion failed\n  left: 99\n right: 22",
            ),
            (
                "assertion failed\n  left: 11\n right: 22",
                "assertion failed\n  left: 11\n right: 88",
            ),
            (
                "assertion failed\n  left: 11\n right: 22",
                "assertion failed\n   left: 11\n right: 22",
            ),
            (
                "assertion failed\n  left: 11\n right: 22",
                "assertion failed\n  left: 11\n\n right: 22",
            ),
            (
                "assertion failed\n  left: \"a  b\"",
                "assertion failed\n  left: \"a b\"",
            ),
            (
                "assertion failed\nnote: value 11",
                "assertion failed\nnote: value 99",
            ),
        ] {
            let expected = failure_from_process(&observe(original)).unwrap();
            assert!(
                !exact_failure_matches(&expected, &observe(changed)),
                "{changed}"
            );
        }
        let original = rejected(
            "thread 'rustc' panicked at compiler/failure.rs:11:2:\nassertion failed\n  left: 11",
            Some(101),
        );
        let changed = rejected(
            "thread 'rustc' panicked at compiler/failure.rs:11:2:\nassertion failed\n  left: 99",
            Some(101),
        );
        let expected = failure_from_process(&original).unwrap();
        assert!(!exact_failure_matches(&expected, &changed));
    }

    #[test]
    fn panic_message_boundaries_preserve_query_identity() {
        let observe = |noise: &str, query: &str| {
            rejected(
                &format!(
                    "thread 'rustc' panicked at compiler/failure.rs:11:2:\nassertion failed\n  left: 11\n right: 22\n{noise}\nquery stack during panic:\n#0 [type_of] {query}\nend of query stack"
                ),
                Some(101),
            )
        };
        for (first, second) in [
            (
                "stack backtrace:\n  0: 0x1111 frame",
                "stack backtrace:\n  0: 0x9999 frame",
            ),
            (
                "note: run with `RUST_BACKTRACE=1` to display a backtrace",
                "note: run with `RUST_BACKTRACE=full` to display a backtrace",
            ),
            (
                "error: the compiler unexpectedly panicked. First report.",
                "error: the compiler unexpectedly panicked. Second report.",
            ),
        ] {
            let expected = failure_from_process(&observe(first, "item_a")).unwrap();
            assert!(exact_failure_matches(&expected, &observe(second, "item_a")));
            assert!(!exact_failure_matches(
                &expected,
                &observe(second, "item_b")
            ));
        }
        let message = rejected(
            "thread 'rustc' panicked at compiler/failure.rs:11:2:\nassertion failed\nquery [type_of] item_a\nquery stack during panic:\n#0 [type_of] item_b\nend of query stack",
            Some(101),
        );
        let query = rejected(
            "thread 'rustc' panicked at compiler/failure.rs:11:2:\nassertion failed\nquery stack during panic:\n#0 [type_of] item_a\n#1 [type_of] item_b\nend of query stack",
            Some(101),
        );
        let expected = failure_from_process(&message).unwrap();
        assert!(!exact_failure_matches(&expected, &query));
    }

    #[test]
    fn source_positions_do_not_change_failure_identity() {
        let observe = |line, column| {
            rejected(
                &format!(
                    "thread 'rustc' panicked at compiler/failure.rs:{line}:{column}:\nvalue \"a  b\"\nquery stack during panic:\n#0 [type_of] item\nend of query stack"
                ),
                Some(101),
            )
        };
        let expected = failure_from_process(&observe(11, 2)).unwrap();
        assert!(exact_failure_matches(&expected, &observe(99, 8)));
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

    #[cfg(unix)]
    #[test]
    fn compiler_input_changes_cannot_establish_a_failure() {
        use std::os::unix::fs::PermissionsExt;

        let temporary = tempfile::tempdir().unwrap();
        let mut session = CommonOptions {
            out: temporary.path().join("run"),
            toolchain: crate::PINNED_RUST.into(),
            timeout_ms: 30_000,
            max_storage_mib: 64,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()
        .unwrap();
        let mut compiler = Compiler::resolve(
            &mut session,
            crate::PINNED_RUST,
            &CompilerOptions {
                backend: Backend::Rustc,
                gcc_backend: None,
                gcc_sysroot: None,
                gcc_library: None,
            },
        )
        .unwrap();
        let reference = compiler.toolchain.clone();
        let real = reference.rustc.to_string_lossy().replace('\'', "'\\''");
        let dependency = PathBuf::from("dependencies/libaux.rlib");
        fs::create_dir_all(temporary.path().join("dependencies")).unwrap();
        fs::write(
            temporary.path().join("aux.rs"),
            "pub fn value() -> u64 { 17 }\n",
        )
        .unwrap();
        let mut build = reference.rustc_command();
        build
            .current_dir(temporary.path())
            .args([
                "--crate-name",
                "aux",
                "--crate-type",
                "rlib",
                "--edition",
                "2024",
                "aux.rs",
                "-o",
            ])
            .arg(&dependency);
        let built = session.run("build-dependency", &mut build).unwrap();
        assert_eq!(built.status, ProcessStatus::Success, "{}", built.stderr);
        let source = "pub fn original_marker() -> u64 { aux::value() + 5 }\n";
        let changed = source.replace("original_marker", "modified_marker");
        let mut input = input(source);
        input.manifest.crate_type = "lib".into();
        input.dependencies.push(DependencyIdentity {
            name: "aux".into(),
            path: dependency.clone(),
            blake3: super::super::hash_file(&temporary.path().join(&dependency)).unwrap(),
        });
        for (name, action) in [
            ("source", format!("printf '%s' '{changed}' > source.rs")),
            (
                "dependency",
                "printf '%s' 'changed dependency control' >> dependencies/libaux.rlib".into(),
            ),
        ] {
            let control = temporary.path().join(format!("compiler-control-{name}"));
            fs::write(
                &control,
                format!(
                    "#!/bin/sh\n'{real}' \"$@\" || exit \"$?\"\n{action}\nprintf '%s\\n' 'error: internal compiler error: labeled input identity control' 'query stack during panic:' '#0 [type_of] input_identity_control' 'end of query stack' >&2\nexit 101\n"
                ),
            )
            .unwrap();
            fs::set_permissions(&control, fs::Permissions::from_mode(0o755)).unwrap();
            compiler.toolchain.rustc_blake3 = super::super::hash_file(&control).unwrap();
            compiler.toolchain.rustc = control;
            let directory = session.root.join(name);
            prepare_trial(&directory, &input, temporary.path(), source).unwrap();
            let trial = compile_trial(
                &mut session,
                &compiler,
                &reference,
                &input,
                7,
                0,
                Vec::new(),
                &directory,
                source,
                None,
            )
            .unwrap();
            assert_eq!(trial.outcome, Outcome::HarnessError, "{name}");
            assert!(trial.failure.is_none(), "{name}");
            assert_eq!(trial.process.status, ProcessStatus::Failure);
            assert_eq!(trial.process.exit_code, Some(101));
            let (path, expected) = if name == "source" {
                (directory.join("source.rs"), &input.original_blake3)
            } else {
                (directory.join(&dependency), &input.dependencies[0].blake3)
            };
            assert_ne!(super::super::hash_file(&path).unwrap(), *expected, "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn reduction_needs_a_fresh_final_failure() {
        use std::os::unix::fs::PermissionsExt;

        let temporary = tempfile::tempdir().unwrap();
        let mut session = CommonOptions {
            out: temporary.path().join("run"),
            toolchain: crate::PINNED_RUST.into(),
            timeout_ms: 30_000,
            max_storage_mib: 64,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()
        .unwrap();
        let mut compiler = Compiler::resolve(
            &mut session,
            crate::PINNED_RUST,
            &CompilerOptions {
                backend: Backend::Rustc,
                gcc_backend: None,
                gcc_sysroot: None,
                gcc_library: None,
            },
        )
        .unwrap();
        let reference = compiler.toolchain.clone();
        let real = compiler
            .toolchain
            .rustc
            .to_string_lossy()
            .replace('\'', "'\\''");
        let control = temporary.path().join("compiler-control");
        fs::write(
            &control,
            format!(
                "#!/bin/sh\n'{real}' \"$@\" || exit \"$?\"\ncase \" $* \" in *\" --emit=obj \"*) ;; *) exit 0 ;; esac\ncase \"$PWD\" in */final-replay) exit 0 ;; esac\nprintf '%s\\n' 'error: internal compiler error: labeled reduction control' 'query stack during panic:' '#0 [type_of] final_replay_control' 'end of query stack' >&2\nexit 101\n"
            ),
        )
        .unwrap();
        fs::set_permissions(&control, fs::Permissions::from_mode(0o755)).unwrap();
        compiler.toolchain.rustc_blake3 = super::super::hash_file(&control).unwrap();
        compiler.toolchain.rustc = control;
        let source = "pub fn original_marker() -> u64 { 1 }\npub fn spare() -> u64 { 2 }\n";
        let mut input = input(source);
        input.manifest.crate_type = "lib".into();
        let directory = session.root.join("original");
        prepare_trial(&directory, &input, temporary.path(), source).unwrap();
        let original = compile_trial(
            &mut session,
            &compiler,
            &reference,
            &input,
            7,
            0,
            Vec::new(),
            &directory,
            source,
            None,
        )
        .unwrap();
        assert_eq!(original.failure.as_ref().unwrap().kind, "ice");
        let reduction = reduce(&mut session, &compiler, &original, &directory, 2, None).unwrap();
        assert_eq!(reduction.outcome, Outcome::Fail);
    }

    #[cfg(unix)]
    #[test]
    fn expression_reduction_continues_after_deletion_stalls() {
        use std::os::unix::fs::PermissionsExt;

        let temporary = tempfile::tempdir().unwrap();
        let mut session = CommonOptions {
            out: temporary.path().join("run"),
            toolchain: crate::PINNED_RUST.into(),
            timeout_ms: 30_000,
            max_storage_mib: 64,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()
        .unwrap();
        let mut compiler = Compiler::resolve(
            &mut session,
            crate::PINNED_RUST,
            &CompilerOptions {
                backend: Backend::Rustc,
                gcc_backend: None,
                gcc_sysroot: None,
                gcc_library: None,
            },
        )
        .unwrap();
        let reference = compiler.toolchain.clone();
        let real = compiler
            .toolchain
            .rustc
            .to_string_lossy()
            .replace('\'', "'\\''");
        let control = temporary.path().join("compiler-control");
        fs::write(
            &control,
            format!(
                "#!/bin/sh\n'{real}' \"$@\" >/dev/null 2>&1\ncase \" $* \" in *\" --emit=obj \"*) ;; *) exit 0 ;; esac\nif grep -q '0x2a' source.rs; then\nprintf '%s\\n' 'error: internal compiler error: labeled expression reduction control' 'query stack during panic:' '#0 [type_of] expression_reduction_control' 'end of query stack' >&2\nexit 101\nfi\nexit 0\n"
            ),
        )
        .unwrap();
        fs::set_permissions(&control, fs::Permissions::from_mode(0o755)).unwrap();
        compiler.toolchain.rustc_blake3 = super::super::hash_file(&control).unwrap();
        compiler.toolchain.rustc = control;
        let source = "pub fn keep() -> u64 { let value = (0x2a + 0) * 1; value }\npub fn spare() -> u64 { 2 }\n";
        let mut input = input(source);
        input.manifest.crate_type = "lib".into();
        let directory = session.root.join("original");
        prepare_trial(&directory, &input, temporary.path(), source).unwrap();
        let original = compile_trial(
            &mut session,
            &compiler,
            &reference,
            &input,
            7,
            0,
            Vec::new(),
            &directory,
            source,
            None,
        )
        .unwrap();
        assert_eq!(original.failure.as_ref().unwrap().kind, "ice");
        let fake = temporary.path().join("fake-ast-grep.sh");
        fs::write(
            &fake,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo fake; exit 0; fi\nsrc=\"$5\"\noffset=$(grep -boF '(0x2a + 0) * 1' \"$src\" | head -1 | cut -d: -f1)\nif [ -z \"$offset\" ]; then printf '[]'; exit 0; fi\nend=$((offset + 14))\nprintf '[{\"range\":{\"byteOffset\":{\"start\":%s,\"end\":%s}},\"replacement\":\"0x2a\",\"replacementOffsets\":{\"start\":%s,\"end\":%s},\"metaVariables\":{}}]' \"$offset\" \"$end\" \"$offset\" \"$end\"\n",
        )
        .unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
        let rules = load_ast_grep_rules(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("validation/source_fuzz/reduction_rules"),
        )
        .unwrap();
        let reduction = reduce(
            &mut session,
            &compiler,
            &original,
            &directory,
            32,
            Some(ExpressionReducer {
                exe: &fake,
                rules: &rules,
            }),
        )
        .unwrap();
        assert_eq!(reduction.outcome, Outcome::Pass, "{reduction:?}");
        assert!(
            reduction
                .steps
                .iter()
                .any(|step| step.kind == "ast-grep" && step.accepted),
            "{reduction:?}"
        );
        assert!(
            reduction.steps.iter().any(|step| step.kind == "remove-item"),
            "{reduction:?}"
        );
        assert_eq!(reduction.termination, "exhausted");
        let final_source = fs::read_to_string(
            session.root.join(&reduction.final_trial).join("source.rs"),
        )
        .unwrap();
        assert!(!final_source.contains("0x2a + 0"), "{final_source}");
        assert!(final_source.contains("0x2a"), "{final_source}");
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "needs ast-grep 0.51.3 at .tools/bin/ast-grep"]
    fn live_reduction_rules_propose_smaller_expressions() {
        let exe = Path::new(env!("CARGO_MANIFEST_DIR")).join(".tools/bin/ast-grep");
        assert!(exe.is_file(), "install ast-grep at {}", exe.display());
        let temporary = tempfile::tempdir().unwrap();
        let mut session = CommonOptions {
            out: temporary.path().join("run"),
            toolchain: crate::PINNED_RUST.into(),
            timeout_ms: 30_000,
            max_storage_mib: 64,
            min_free_mib: 0,
            check_lifecycle: false,
        }
        .session()
        .unwrap();
        let rules = load_ast_grep_rules(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("validation/source_fuzz/reduction_rules"),
        )
        .unwrap();
        let source = "pub fn reduce(a: u64, flag: bool) -> u64 {\n    let x = (a | 0) ^ 0;\n    let y = 0 * x;\n    let z = true && flag;\n    let w = x << 0;\n    y + w + u64::from(z)\n}\n";
        let proposals = expression_proposals(
            &mut session,
            ExpressionReducer {
                exe: &exe,
                rules: &rules,
            },
            temporary.path(),
            source,
        )
        .unwrap();
        assert!(
            proposals
                .iter()
                .any(|proposal| proposal.rule.as_deref() == Some("reduce-mul-zero")),
            "{proposals:?}"
        );
        for proposal in &proposals {
            assert!(proposal.source.len() < source.len(), "{proposal:?}");
            syn::parse_file(&proposal.source).unwrap();
        }
    }

    #[test]
    fn source_reduction_uses_syntax_nodes() {
        let source = "fn helper() { let text = \"} ; {\"; let _ = text; } fn main() { let _ = 3; }";
        let reduced = reduction_candidate(source, 0).unwrap().unwrap();
        let file = syn::parse_file(&reduced).unwrap();
        assert_eq!(file.items.len(), 1);
        assert!(matches!(&file.items[0], syn::Item::Fn(function) if function.sig.ident == "main"));
    }

    #[test]
    fn prebuilt_dependencies_reach_reference_and_trial_compilation() {
        let temporary = tempfile::tempdir().unwrap();
        let common = CommonOptions {
            out: temporary.path().join("setup"),
            toolchain: crate::PINNED_RUST.into(),
            timeout_ms: 30_000,
            max_storage_mib: 64,
            min_free_mib: 0,
            check_lifecycle: false,
        };
        let mut setup = common.session().unwrap();
        let toolchain = Toolchain::resolve(&mut setup, crate::PINNED_RUST).unwrap();
        fs::write(
            temporary.path().join("aux.rs"),
            "pub fn value() -> u64 { 17 }\n",
        )
        .unwrap();
        let mut command = toolchain.rustc_command();
        command.current_dir(temporary.path()).args([
            "--crate-name",
            "aux",
            "--crate-type",
            "rlib",
            "--edition",
            "2024",
            "aux.rs",
            "-o",
            "libaux.rlib",
        ]);
        let built = setup.run("build-dependency", &mut command).unwrap();
        assert_eq!(built.status, ProcessStatus::Success, "{}", built.stderr);
        fs::write(
            temporary.path().join("source.rs"),
            "pub fn selected() -> u64 { aux::value() + 5 }\n",
        )
        .unwrap();
        let manifest = temporary.path().join("manifest.json");
        super::super::write_json(
            &manifest,
            &Manifest {
                schema: 1,
                seeds: vec![Seed {
                    id: "prebuilt-dependency".into(),
                    source: PathBuf::from("source.rs"),
                    origin: "builtin:test".into(),
                    revision: "1".into(),
                    edition: "2024".into(),
                    crate_type: "lib".into(),
                    category: Category::Ordinary,
                    dependencies: vec![Dependency {
                        name: "aux".into(),
                        path: PathBuf::from("libaux.rlib"),
                    }],
                    flags: Vec::new(),
                }],
            },
        )
        .unwrap();
        let destination = temporary.path().join("campaign");
        assert!(
            run(Options {
                common: CommonOptions {
                    out: destination.clone(),
                    ..common
                },
                compiler: CompilerOptions {
                    backend: Backend::Rustc,
                    gcc_backend: None,
                    gcc_sysroot: None,
                    gcc_library: None,
                },
                command: Action::Campaign {
                    manifest: Some(manifest),
                    reference_toolchain: crate::PINNED_RUST.into(),
                    trials: 1,
                    seed: 7,
                    include_internal: false,
                    max_source_bytes: 1024,
                    reduce_steps: 0,
                    structural_operators: false,
                    ast_grep: None,
                    ast_grep_rules: None,
                    ast_grep_reduce: None,
                },
            })
            .unwrap()
        );
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(destination.join("report.json")).unwrap()).unwrap();
        assert_eq!(report["screens"][0]["eligible"], true);
        let trial: Trial = serde_json::from_slice(
            &fs::read(destination.join("trials/000000/trial.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            trial.process.status,
            ProcessStatus::Success,
            "{}",
            trial.process.stderr
        );
        assert!(trial.failure.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn live_ast_grep_provider_compiles_a_rule_edit() {
        let temporary = tempfile::tempdir().unwrap();
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("validation/source_fuzz/ast_grep_live");
        let common = CommonOptions {
            out: temporary.path().join("setup"),
            toolchain: crate::PINNED_RUST.into(),
            timeout_ms: 30_000,
            max_storage_mib: 64,
            min_free_mib: 0,
            check_lifecycle: false,
        };
        let destination = temporary.path().join("campaign");
        assert!(
            run(Options {
                common: CommonOptions {
                    out: destination.clone(),
                    ..common
                },
                compiler: CompilerOptions {
                    backend: Backend::Rustc,
                    gcc_backend: None,
                    gcc_sysroot: None,
                    gcc_library: None,
                },
                command: Action::Campaign {
                    manifest: Some(root.join("manifest.json")),
                    reference_toolchain: crate::PINNED_RUST.into(),
                    trials: 1,
                    seed: 1,
                    include_internal: false,
                    max_source_bytes: 65_536,
                    reduce_steps: 0,
                    structural_operators: false,
                    ast_grep: Some(root.join("fake-ast-grep.sh")),
                    ast_grep_rules: Some(root.join("rules")),
                    ast_grep_reduce: None,
                },
            })
            .unwrap()
        );
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(destination.join("report.json")).unwrap()).unwrap();
        assert_eq!(report["screens"][0]["eligible"], true);
        let trial: Trial = serde_json::from_slice(
            &fs::read(destination.join("trials/000000/trial.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(trial.outcome, Outcome::Pass, "{}", trial.process.stderr);
        assert!(
            trial.mutations[0].contains("ast-grep[shift-left-to-right]"),
            "{:?}",
            trial.mutations
        );
    }

    #[test]
    fn changed_dependency_contents_cannot_enter_a_trial() {
        let temporary = tempfile::tempdir().unwrap();
        let dependency_root = temporary.path().join("origin");
        fs::create_dir_all(dependency_root.join("dependencies")).unwrap();
        fs::write(
            dependency_root.join("dependencies/libaux.rlib"),
            b"dependency identity",
        )
        .unwrap();
        let mut input = input("fn main() { let exact = 0x2a; }\n");
        input.dependencies.push(DependencyIdentity {
            name: "aux".into(),
            path: PathBuf::from("dependencies/libaux.rlib"),
            blake3: super::super::hash_file(&dependency_root.join("dependencies/libaux.rlib"))
                .unwrap(),
        });
        fs::write(
            dependency_root.join("dependencies/libaux.rlib"),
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
