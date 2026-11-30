use super::{
    Backend, CommonOptions, Compiler, CompilerOptions, Outcome, Session, clean_environment,
    find_tool, hash_file, process_passed, safe_relative,
};
use crate::process::ProcessOutput;
use anyhow::{Context, Result, ensure};
use clap::{Args, ValueEnum};
use serde::Serialize;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

mod switch_ctfe;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    Builtin,
    Compiletest,
    Daemon,
    /// Compare the fixed switch corpus with its model at O0 and O3.
    SwitchCtfe,
}

#[derive(Debug, Clone, Args)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    #[command(flatten)]
    pub compiler: CompilerOptions,
    #[arg(long, value_enum, default_value_t = Mode::Builtin)]
    pub mode: Mode,
    /// Select fixed semantic fixtures. The default selects all fixtures.
    #[arg(long, value_enum)]
    pub fixture: Vec<Fixture>,
    /// Run the opt-in Rust 1.100 release corpus in builtin mode.
    #[arg(long, conflicts_with = "fixture")]
    pub release: bool,
    /// Use a clean Rust checkout for the upstream bootstrap harness.
    #[arg(long)]
    pub rust_checkout: Option<PathBuf>,
    /// Use this full 40-character Git commit identity.
    #[arg(long)]
    pub rust_revision: Option<String>,
    /// Select a specific path beneath tests/ui, tests/incremental, or tests/run-make.
    #[arg(long)]
    pub suite_filter: Vec<PathBuf>,
    /// Exclude a specific test path through bootstrap --skip.
    #[arg(long)]
    pub exclude: Vec<PathBuf>,
    /// Select the Python that runs the upstream bootstrap harness.
    #[arg(long)]
    pub python: Option<PathBuf>,
    /// Compare the per-revision results with this solver manifest.
    #[arg(long)]
    pub solver_expect: Option<PathBuf>,
    /// Replay a retained solver comparison and require the same relation.
    #[arg(long)]
    pub solver_replay: Option<PathBuf>,
    /// Replay a retained compiletest bundle and require the same outcomes.
    #[arg(long)]
    pub compiletest_replay: Option<PathBuf>,
    /// Add one compiler flag to every comparison cell. Used for controls.
    #[arg(long)]
    pub solver_flag: Vec<String>,
    /// Select an external FileCheck executable for bootstrap.
    #[arg(long)]
    pub llvm_filecheck: Option<PathBuf>,
    /// Select external LLVM for bootstrap prerequisites.
    #[arg(long)]
    pub llvm_config: Option<PathBuf>,
    /// Select the external debugger executable for the debuginfo suite.
    #[arg(long)]
    pub debugger: Option<PathBuf>,
    /// Run each declared control corpus file once and expect its failure.
    #[arg(long)]
    pub compiletest_control: Vec<PathBuf>,
    #[arg(long, value_enum, default_value_t = DaemonSelection::RaJit)]
    pub daemon: DaemonSelection,
    #[arg(long, default_value = ".tools/bin")]
    pub daemon_tools: PathBuf,
    #[arg(long, value_enum, default_value_t = DaemonCodegen::Cranelift)]
    pub daemon_codegen: DaemonCodegen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DaemonSelection {
    RaJit,
    Rustd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DaemonCodegen {
    Cranelift,
    Llvm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Fixture {
    Aggregates,
    Enums,
    Generics,
    TraitObjects,
    Closures,
    FunctionPointers,
    PartialMovesDrop,
    ConstantsStaticsCtfe,
    CrossCrateGenerics,
    DropUnwind,
    #[value(name = "never-type-2021")]
    #[serde(rename = "never-type-2021")]
    NeverType2021,
    #[value(name = "never-type-2018")]
    #[serde(rename = "never-type-2018")]
    NeverType2018,
    #[value(name = "never-type-2024")]
    #[serde(rename = "never-type-2024")]
    NeverType2024,
    #[value(name = "never-type-compile-fail")]
    #[serde(rename = "never-type-compile-fail")]
    NeverTypeCompileFail,
    #[value(name = "never-type-fallback")]
    #[serde(rename = "never-type-fallback")]
    NeverTypeFallback,
    #[value(name = "never-type-annotation")]
    #[serde(rename = "never-type-annotation")]
    NeverTypeAnnotation,
    #[value(name = "allocator-api")]
    #[serde(rename = "allocator-api")]
    AllocatorApi,
    #[value(name = "drop-guard")]
    #[serde(rename = "drop-guard")]
    DropGuard,
    #[value(name = "drop-guard-unwind")]
    #[serde(rename = "drop-guard-unwind")]
    DropGuardUnwind,
}

impl Fixture {
    const ALL: [Self; 10] = [
        Self::Aggregates,
        Self::Enums,
        Self::Generics,
        Self::TraitObjects,
        Self::Closures,
        Self::FunctionPointers,
        Self::PartialMovesDrop,
        Self::ConstantsStaticsCtfe,
        Self::CrossCrateGenerics,
        Self::DropUnwind,
    ];

    /// The opt-in Rust 1.100 corpus. It does not join the default run.
    const RELEASE: [Self; 9] = [
        Self::NeverType2021,
        Self::NeverType2018,
        Self::NeverType2024,
        Self::NeverTypeCompileFail,
        Self::NeverTypeFallback,
        Self::NeverTypeAnnotation,
        Self::AllocatorApi,
        Self::DropGuard,
        Self::DropGuardUnwind,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Aggregates => "aggregates",
            Self::Enums => "enums",
            Self::Generics => "generics",
            Self::TraitObjects => "trait_objects",
            Self::Closures => "closures",
            Self::FunctionPointers => "function_pointers",
            Self::PartialMovesDrop => "partial_moves_drop",
            Self::ConstantsStaticsCtfe => "constants_statics_ctfe",
            Self::CrossCrateGenerics => "cross_crate_generics",
            Self::DropUnwind => "drop_unwind",
            Self::NeverType2021 => "never_type_2021",
            Self::NeverType2018 => "never_type_2018",
            Self::NeverType2024 => "never_type_2024",
            Self::NeverTypeCompileFail => "never_type_compile_fail",
            Self::NeverTypeFallback => "never_type_fallback",
            Self::NeverTypeAnnotation => "never_type_annotation",
            Self::AllocatorApi => "allocator_api",
            Self::DropGuard => "drop_guard",
            Self::DropGuardUnwind => "drop_guard_unwind",
        }
    }

    fn source(self) -> &'static str {
        match self {
            Self::Aggregates => include_str!("conformance_fixtures/aggregates.rs"),
            Self::Enums => include_str!("conformance_fixtures/enums.rs"),
            Self::Generics => include_str!("conformance_fixtures/generics.rs"),
            Self::TraitObjects => include_str!("conformance_fixtures/trait_objects.rs"),
            Self::Closures => include_str!("conformance_fixtures/closures.rs"),
            Self::FunctionPointers => include_str!("conformance_fixtures/function_pointers.rs"),
            Self::PartialMovesDrop => include_str!("conformance_fixtures/partial_moves_drop.rs"),
            Self::ConstantsStaticsCtfe => {
                include_str!("conformance_fixtures/constants_statics_ctfe.rs")
            }
            Self::CrossCrateGenerics => {
                include_str!("conformance_fixtures/cross_crate_generics.rs")
            }
            Self::DropUnwind => include_str!("conformance_fixtures/drop_unwind.rs"),
            Self::NeverType2021 => include_str!("conformance_fixtures/never_type_2021.rs"),
            Self::NeverType2018 => include_str!("conformance_fixtures/never_type_2018.rs"),
            Self::NeverType2024 => include_str!("conformance_fixtures/never_type_2024.rs"),
            Self::NeverTypeCompileFail => {
                include_str!("conformance_fixtures/never_type_compile_fail.rs")
            }
            Self::NeverTypeFallback => {
                include_str!("conformance_fixtures/never_type_fallback.rs")
            }
            Self::NeverTypeAnnotation => {
                include_str!("conformance_fixtures/never_type_annotation.rs")
            }
            Self::AllocatorApi => include_str!("conformance_fixtures/allocator_api.rs"),
            Self::DropGuard => include_str!("conformance_fixtures/drop_guard.rs"),
            Self::DropGuardUnwind => include_str!("conformance_fixtures/drop_guard_unwind.rs"),
        }
    }

    fn expected_stdout(self) -> &'static str {
        match self {
            Self::Aggregates => "aggregate:7:65:12:2.5\n",
            Self::Enums => "enums:3:12:34:41\n",
            Self::Generics => "generics:40:14:5\n",
            Self::TraitObjects => "trait-objects:20:56:11\n",
            Self::Closures => "closures:8:12:closure:16\n",
            Self::FunctionPointers => "function-pointers:13:42:1:1\n",
            Self::PartialMovesDrop => "partial-moves-drop:first,last,second\n",
            Self::ConstantsStaticsCtfe => "constants-statics-ctfe:9:36:61:static\n",
            Self::CrossCrateGenerics => "cross-crate-generics:40:14:11:3\n",
            Self::DropUnwind => "drop-unwind:inner,outer\n",
            Self::NeverType2021 => "never-type-2021:7:seven\n",
            Self::NeverType2018 => "never-type-2018:11\n",
            Self::NeverType2024 => "never-type-2024:13\n",
            Self::NeverTypeCompileFail => "",
            Self::NeverTypeFallback => "",
            Self::NeverTypeAnnotation => "annotation:ok\n",
            Self::AllocatorApi => {
                "allocator:len=4:aligned=true:zero=true:mid_ok=true:grow_ok=true:shrink_ok=true:refused=true\n\
                 allocator:balanced=true:positive=true:live_zero=true:peak_positive=true\n"
            }
            Self::DropGuard => {
                "drop-guard:cleanups=2:taken=21:dismissed=7:early=5:captured=1:1:2\n"
            }
            Self::DropGuardUnwind => "drop-guard-unwind:caught=true:cleanups=9\n",
        }
    }

    fn requires_unwind(self) -> bool {
        matches!(self, Self::DropUnwind | Self::DropGuardUnwind)
    }

    fn edition(self) -> u16 {
        match self {
            Self::NeverType2018 => 2018,
            Self::NeverType2024 | Self::NeverTypeAnnotation => 2024,
            _ => 2021,
        }
    }

    fn minimum_release(self) -> Option<&'static str> {
        match self {
            Self::NeverType2021
            | Self::NeverType2018
            | Self::NeverType2024
            | Self::NeverTypeCompileFail
            | Self::NeverTypeFallback
            | Self::NeverTypeAnnotation
            | Self::AllocatorApi
            | Self::DropGuard
            | Self::DropGuardUnwind => Some("1.100.0"),
            _ => None,
        }
    }

    fn expectation(self) -> Expectation {
        match self {
            Self::NeverTypeCompileFail => Expectation::CompileFail { code: "E0308" },
            Self::NeverTypeFallback => Expectation::CompileFail { code: "E0599" },
            _ => Expectation::Run,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expectation {
    Run,
    CompileFail { code: &'static str },
}

#[derive(Debug, Serialize)]
struct Execution {
    outcome: Outcome,
    auxiliary_compile: Option<ProcessOutput>,
    compile: Option<ProcessOutput>,
    execute: Option<ProcessOutput>,
    error: Option<String>,
}
impl Execution {
    fn empty(outcome: Outcome) -> Self {
        Self {
            outcome,
            auxiliary_compile: None,
            compile: None,
            execute: None,
            error: None,
        }
    }
}

#[derive(Serialize)]
struct SemanticResult {
    fixture: Fixture,
    optimization: u8,
    source: PathBuf,
    source_origin: String,
    source_blake3: String,
    auxiliary_source_blake3: Option<String>,
    requires_unwind: bool,
    edition: u16,
    expectation: &'static str,
    diagnostic_code: Option<&'static str>,
    minimum_release: Option<&'static str>,
    reference_release: Option<String>,
    candidate_release: Option<String>,
    expected_stdout: &'static str,
    expected_stderr: &'static str,
    reference: Execution,
    candidate: Execution,
    exact_match: bool,
    passed: bool,
}

pub fn run(options: Options) -> Result<bool> {
    validate_options(&options)?;
    let mut session = options.common.session()?;
    let request = json!({
        "mode": options.mode, "toolchain": options.common.toolchain,
        "backend": options.compiler.backend, "gcc_backend": options.compiler.gcc_backend,
        "gcc_sysroot": options.compiler.gcc_sysroot, "gcc_library": options.compiler.gcc_library,
        "fixtures": options.fixture, "rust_checkout": options.rust_checkout,
        "release": options.release,
        "rust_revision": options.rust_revision, "suite_filters": options.suite_filter,
        "exclusions": options.exclude, "python": options.python,
        "llvm_filecheck": options.llvm_filecheck, "llvm_config": options.llvm_config,
        "daemon": options.daemon, "daemon_tools": options.daemon_tools,
        "daemon_codegen": options.daemon_codegen,
        "compiletest_control": options.compiletest_control,
        "debugger": options.debugger,
        "optimizations": if options.mode == Mode::SwitchCtfe { switch_ctfe::LEVELS } else { [0, 2] },
        "timeout_ms": options.common.timeout_ms,
        "solver_expect": options.solver_expect,
        "max_storage_mib": options.common.max_storage_mib, "min_free_mib": options.common.min_free_mib,
    });
    session.write("request.json", &request)?;
    match options.mode {
        Mode::Builtin => run_builtin(&options, &mut session, request),
        Mode::Compiletest => run_compiletest(&options, &mut session, request),
        Mode::Daemon => run_daemon(&options, &mut session, request),
        Mode::SwitchCtfe => switch_ctfe::run(&options, &mut session, request),
    }
}

fn validate_options(options: &Options) -> Result<()> {
    if let Some(name) = repeated_fixture(&options.fixture) {
        anyhow::bail!("A fixed fixture name repeats: {name}");
    }
    ensure!(
        !options.release || options.mode == Mode::Builtin,
        "The release corpus needs --mode builtin"
    );
    ensure!(
        options.mode == Mode::Daemon || options.daemon_codegen == DaemonCodegen::Cranelift,
        "The daemon codegen needs --mode daemon, and the mode is {}",
        format!("{:?}", options.mode).to_lowercase()
    );
    match options.mode {
        Mode::Builtin | Mode::Daemon | Mode::SwitchCtfe => {
            ensure!(
                options.mode != Mode::SwitchCtfe || options.fixture.is_empty(),
                "The switch CTFE mode selects its own corpus"
            );
            let compiletest_only = [
                ("rust checkout", options.rust_checkout.is_some()),
                ("rust revision", options.rust_revision.is_some()),
                ("suite filter", !options.suite_filter.is_empty()),
                ("exclude list", !options.exclude.is_empty()),
                ("LLVM config", options.llvm_config.is_some()),
                ("FileCheck binary", options.llvm_filecheck.is_some()),
                ("Debugger binary", options.debugger.is_some()),
                ("Control corpus", !options.compiletest_control.is_empty()),
                ("Python interpreter", options.python.is_some()),
            ];
            let named: Vec<&str> = compiletest_only
                .iter()
                .filter(|(_, set)| *set)
                .map(|(name, _)| *name)
                .collect();
            let (plural, verb) = if named.len() == 1 {
                ("", "needs")
            } else {
                ("s", "need")
            };
            ensure!(
                named.is_empty(),
                "The {} setting{plural} {verb} --mode compiletest, and the mode is {}",
                named.join(" and "),
                format!("{:?}", options.mode).to_lowercase()
            );
            if options.mode == Mode::Daemon {
                ensure!(
                    options.common.toolchain == crate::PINNED_RUST,
                    "Daemon conformance needs the pinned Rust release"
                );
                ensure!(
                    options.compiler.backend == Backend::Rustc
                        && options.compiler.gcc_backend.is_none()
                        && options.compiler.gcc_sysroot.is_none()
                        && options.compiler.gcc_library.is_none(),
                    "Daemon conformance uses its own compiler selection"
                );
            }
        }
        Mode::Compiletest => {
            ensure!(
                options.fixture.is_empty(),
                "Fixed fixtures need --mode builtin or daemon"
            );
            ensure!(
                options.rust_checkout.is_some()
                    || options.solver_replay.is_some()
                    || options.compiletest_replay.is_some(),
                "The compiletest mode needs --rust-checkout or a replay path"
            );
            if options.rust_revision.is_some() {
                validate_revision(
                    options
                        .rust_revision
                        .as_deref()
                        .context("The compiletest mode needs --rust-revision")?,
                )?;
            }
            ensure!(
                !options.suite_filter.is_empty()
                    || options.solver_replay.is_some()
                    || options.compiletest_replay.is_some(),
                "The compiletest mode needs at least one --suite-filter"
            );
            for path in options.suite_filter.iter().chain(&options.exclude) {
                validate_filter(path)?;
            }
            for path in &options.compiletest_control {
                safe_relative(path)
                    .with_context(|| format!("Validate the control path {}", path.display()))?;
                let parts: Vec<_> = path.components().collect();
                ensure!(
                    parts.len() >= 3 && parts[0].as_os_str() == "validation",
                    "The control path {} must live under validation",
                    path.display()
                );
            }
        }
    }
    Ok(())
}

fn run_builtin(options: &Options, session: &mut Session, request: Value) -> Result<bool> {
    let candidate = Compiler::resolve(session, &options.common.toolchain, &options.compiler)?;
    let candidate_identity: Value = serde_json::from_slice(
        &fs::read(session.root.join("compiler.json")).with_context(|| {
            format!(
                "Read the compiler identity at {}",
                session.root.join("compiler.json").display()
            )
        })?,
    )
    .context("Decode the compiler identity")?;
    session.write("candidate-compiler.json", &candidate_identity)?;
    let reference = llvm_reference(options, session)?;
    let reference_identity: Value = serde_json::from_slice(
        &fs::read(session.root.join("compiler.json")).with_context(|| {
            format!(
                "Read the compiler identity at {}",
                session.root.join("compiler.json").display()
            )
        })?,
    )
    .context("Decode the compiler identity")?;
    session.write("reference-compiler.json", &reference_identity)?;
    ensure!(
        candidate.toolchain.rustc_blake3 == reference.toolchain.rustc_blake3
            && candidate.toolchain.host == reference.toolchain.host,
        "The LLVM reference must match the candidate compiler"
    );
    session.write(
        "matched-toolchains.json",
        &json!({
            "candidate": candidate.toolchain, "reference": reference.toolchain,
            "oracle": "Executable assertions and exact stdout/stderr. No LLVM IR snapshots.",
        }),
    )?;
    let fixtures = selected_fixtures(options);
    let sources = materialize_sources(session, &fixtures)?;
    let reference_release = release(&reference.toolchain.version);
    let candidate_release = release(&candidate.toolchain.version);
    let mut results = Vec::new();
    let mut exports = Vec::new();
    for fixture in fixtures {
        let source = sources.join(format!("{}.rs", fixture.name()));
        for optimization in [0, 2] {
            let reference_run = execute_fixture(
                session,
                &reference,
                fixture,
                &source,
                optimization,
                "reference",
            );
            let candidate_run = execute_fixture(
                session,
                &candidate,
                fixture,
                &source,
                optimization,
                "candidate",
            );
            if let Some(export) = export_fixture_failure(
                session,
                &reference,
                &reference_identity,
                fixture,
                optimization,
                "reference",
                &reference_run,
                None,
            )? {
                exports.push(export);
            }
            if reference_run.outcome == Outcome::Pass
                && let Some(export) = export_fixture_failure(
                    session,
                    &candidate,
                    &candidate_identity,
                    fixture,
                    optimization,
                    "candidate",
                    &candidate_run,
                    Some(Outcome::Pass),
                )?
            {
                exports.push(export);
            }
            results.push(semantic_result(
                fixture,
                optimization,
                source.clone(),
                reference_run,
                candidate_run,
                reference_release.clone(),
                candidate_release.clone(),
            ));
        }
    }
    let passed = !results.is_empty() && results.iter().all(|result| result.passed);
    let unsupported = !results.is_empty()
        && results.iter().all(|result| {
            result.reference.outcome == Outcome::Unsupported
                && result.candidate.outcome == Outcome::Unsupported
        });
    let outcome = if passed {
        Outcome::Pass
    } else if unsupported {
        Outcome::Unsupported
    } else {
        Outcome::Fail
    };
    session.finish(
        &json!({ "schema": 1, "request": request, "results": results,
        "source_failures": exports, "outcome": outcome,
        "detail": fixture_detail(&results, passed, "builtin"), "passed": passed }),
        passed,
    )
}

/// The builtin detail names the fixtures that ran or the first fixture that failed.
fn fixture_detail(results: &[SemanticResult], passed: bool, label: &str) -> String {
    if passed {
        let mut fixtures: Vec<&str> = Vec::new();
        for result in results {
            let name = result.fixture.name();
            if !fixtures.contains(&name) {
                fixtures.push(name);
            }
        }
        return format!(
            "Every one of the {} {} fixture runs from {} met its expected result.",
            results.len(),
            label,
            super::tools::name_list(
                &fixtures
                    .iter()
                    .map(|fixture| fixture.replace('_', "-"))
                    .collect::<Vec<_>>()
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
            )
        );
    }
    if !results.is_empty()
        && results.iter().all(|result| {
            result.reference.outcome == Outcome::Unsupported
                && result.candidate.outcome == Outcome::Unsupported
        })
    {
        return format!(
            "Every one of the {} {label} fixture runs needs a newer compiler.",
            results.len()
        );
    }
    let failed = results
        .iter()
        .find(|result| !result.passed)
        .map(|result| {
            format!(
                "{} at O{}",
                result.fixture.name().replace('_', "-"),
                result.optimization
            )
        })
        .unwrap_or_else(|| "no fixture ran".to_owned());
    format!("The first failing {label} fixture is {failed}.")
}

/// A daemon detail names a real failure first, then the documented skips.
fn daemon_detail(results: &[SemanticResult], failed: usize, unsupported: usize) -> String {
    if let Some(result) = results
        .iter()
        .find(|result| !result.passed && result.candidate.outcome != Outcome::Unsupported)
    {
        let base = format!(
            "The daemon fixture {} at O{} ended with {}",
            result.fixture.name().replace('_', "-"),
            result.optimization,
            result.candidate.outcome.label()
        );
        let error = result
            .candidate
            .error
            .as_deref()
            .map(str::trim)
            .filter(|error| !error.is_empty());
        let note = match error {
            Some(error) => Some(error.trim_end_matches('.').to_owned()),
            None if result.candidate.compile.is_none() && result.candidate.execute.is_none() => {
                Some("the daemon produced no compiler process".to_owned())
            }
            None => None,
        };
        return super::sentence(match note {
            Some(note) => format!("{base}: {note}"),
            None => base,
        });
    }
    if failed > 0 && unsupported == failed {
        return super::sentence(format!(
            "The daemon mode does not support {unsupported} of {} runs, because a Cranelift daemon has no O2 or unwind contract",
            results.len()
        ));
    }
    fixture_detail(results, failed == 0, "daemon")
}

fn llvm_reference(options: &Options, session: &mut Session) -> Result<Compiler> {
    Compiler::resolve(
        session,
        &options.common.toolchain,
        &CompilerOptions {
            backend: Backend::Rustc,
            gcc_backend: None,
            gcc_sysroot: None,
            gcc_library: None,
        },
    )
}

/// One run per fixture, so a repeated request runs nothing twice.
fn selected_fixtures(options: &Options) -> Vec<Fixture> {
    let mut fixtures = if !options.fixture.is_empty() {
        options.fixture.clone()
    } else if options.release {
        Fixture::RELEASE.to_vec()
    } else {
        Fixture::ALL.to_vec()
    };
    let mut seen = std::collections::BTreeSet::new();
    fixtures.retain(|fixture| seen.insert(fixture.name()));
    fixtures
}

/// A repeated fixture name would run one fixture twice.
pub(super) fn repeated_fixture(fixtures: &[Fixture]) -> Option<&'static str> {
    let mut seen = std::collections::BTreeSet::new();
    fixtures
        .iter()
        .map(|fixture| fixture.name())
        .find(|name| !seen.insert(*name))
}

fn materialize_sources(session: &Session, fixtures: &[Fixture]) -> Result<PathBuf> {
    let sources = session.root.join("sources");
    fs::create_dir(&sources)?;
    fs::write(
        sources.join("generic_aux.rs"),
        include_str!("conformance_fixtures/generic_aux.rs"),
    )?;
    for fixture in fixtures {
        fs::write(
            sources.join(format!("{}.rs", fixture.name())),
            fixture.source(),
        )?;
    }
    session.check_storage()?;
    Ok(sources)
}

fn semantic_result(
    fixture: Fixture,
    optimization: u8,
    source: PathBuf,
    reference: Execution,
    candidate: Execution,
    reference_release: Option<String>,
    candidate_release: Option<String>,
) -> SemanticResult {
    let exact_match = exact_execution_match(&reference, &candidate);
    let passed =
        reference.outcome == Outcome::Pass && candidate.outcome == Outcome::Pass && exact_match;
    let (expectation, diagnostic_code) = match fixture.expectation() {
        Expectation::Run => ("run", None),
        Expectation::CompileFail { code } => ("compile-fail", Some(code)),
    };
    SemanticResult {
        fixture,
        optimization,
        source,
        source_origin: format!(
            "compiler-lab:src/validation/conformance_fixtures/{}.rs",
            fixture.name()
        ),
        source_blake3: blake3::hash(fixture.source().as_bytes())
            .to_hex()
            .to_string(),
        auxiliary_source_blake3: (fixture == Fixture::CrossCrateGenerics).then(|| {
            blake3::hash(include_bytes!("conformance_fixtures/generic_aux.rs"))
                .to_hex()
                .to_string()
        }),
        requires_unwind: fixture.requires_unwind(),
        edition: fixture.edition(),
        expectation,
        diagnostic_code,
        minimum_release: fixture.minimum_release(),
        reference_release,
        candidate_release,
        expected_stdout: fixture.expected_stdout(),
        expected_stderr: "",
        reference,
        candidate,
        exact_match,
        passed,
    }
}

fn execute_fixture(
    session: &mut Session,
    compiler: &Compiler,
    fixture: Fixture,
    source: &Path,
    optimization: u8,
    role: &str,
) -> Execution {
    if let Some(minimum) = fixture.minimum_release() {
        let observed = release(&compiler.toolchain.version);
        let supported = observed
            .as_deref()
            .is_some_and(|observed| release_at_least(observed, minimum));
        if !supported {
            let mut result = Execution::empty(Outcome::Unsupported);
            result.error = Some(match observed {
                Some(observed) => format!(
                    "The fixture needs rustc {minimum} or newer, and the selected compiler is {observed}."
                ),
                None => format!(
                    "The fixture needs rustc {minimum} or newer, and the compiler release does not decode."
                ),
            });
            return result;
        }
    }
    if fixture.requires_unwind() && !compiler.panic_unwind() {
        let mut result = Execution::empty(Outcome::Unsupported);
        result.error = Some("This backend does not support the necessary unwind behavior".into());
        return result;
    }
    let mut result = Execution::empty(Outcome::HarnessError);
    let attempt = (|| -> Result<()> {
        let label = format!("{}-{role}-O{optimization}", fixture.name());
        let directory = session.root.join("artifacts").join(&label);
        fs::create_dir_all(&directory)?;
        let panic = if fixture.requires_unwind() {
            "-Cpanic=unwind"
        } else {
            "-Cpanic=abort"
        };
        let mut command = compiler.command(optimization)?;
        command
            .arg(format!("--edition={}", fixture.edition()))
            .arg(panic);
        if fixture == Fixture::CrossCrateGenerics {
            let library = directory.join("libgeneric_aux.rlib");
            let mut auxiliary = compiler.command(optimization)?;
            auxiliary
                .arg(format!("--edition={}", fixture.edition()))
                .arg(panic)
                .arg("--crate-type=rlib")
                .arg("--crate-name=generic_aux")
                .arg(source.with_file_name("generic_aux.rs"))
                .arg("-o")
                .arg(&library);
            let output = session.run(&format!("{label}-auxiliary"), &mut auxiliary)?;
            result.outcome = Outcome::from_process(&output);
            let success = process_passed(&output);
            result.auxiliary_compile = Some(output);
            if !success {
                return Ok(());
            }
            command
                .arg("--extern")
                .arg(format!("generic_aux={}", library.display()));
        }
        let binary = directory.join("fixture");
        command.arg(source).arg("-o").arg(&binary);
        let output = session.run(&format!("{label}-compile"), &mut command)?;
        let compiled = process_passed(&output);
        let stderr = output.stderr.clone();
        let process_outcome = Outcome::from_process(&output);
        result.compile = Some(output);
        match fixture.expectation() {
            Expectation::Run => {
                result.outcome = process_outcome;
                if !compiled {
                    return Ok(());
                }
            }
            Expectation::CompileFail { code } => {
                let matched = !compiled && stderr.contains(&format!("error[{code}]"));
                result.outcome = if matched {
                    Outcome::Pass
                } else {
                    Outcome::Fail
                };
                return Ok(());
            }
        }
        let output = session.run(&format!("{label}-execute"), &mut Command::new(&binary))?;
        result.outcome = semantic_outcome(&output, fixture.expected_stdout());
        result.execute = Some(output);
        Ok(())
    })();
    if let Err(error) = attempt {
        result.outcome = Outcome::from_error(&error);
        result.error = Some(format!("{error:#}"));
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn export_fixture_failure(
    session: &Session,
    compiler: &Compiler,
    compiler_identity: &Value,
    fixture: Fixture,
    optimization: u8,
    role: &str,
    execution: &Execution,
    reference_outcome: Option<Outcome>,
) -> Result<Option<PathBuf>> {
    use super::regression::{FailureKind, SourceFailure, preserves_ice, save_source_failure};
    if execution.outcome != Outcome::Fail {
        return Ok(None);
    }
    if reference_outcome.is_some_and(|outcome| outcome != Outcome::Pass) {
        return Ok(None);
    }
    let auxiliary_ice = execution
        .auxiliary_compile
        .as_ref()
        .filter(|process| preserves_ice(process, &process.stderr, process.exit_code));
    let primary_ice = execution
        .compile
        .as_ref()
        .filter(|process| preserves_ice(process, &process.stderr, process.exit_code));
    let (kind, build, diagnostic, expected_exit, auxiliary) = if let Some(build) = auxiliary_ice {
        (
            FailureKind::Ice,
            build,
            build.stderr.clone(),
            build.exit_code,
            true,
        )
    } else if let Some(build) = primary_ice {
        (
            FailureKind::Ice,
            build,
            build.stderr.clone(),
            build.exit_code,
            false,
        )
    } else {
        if role != "candidate" || reference_outcome != Some(Outcome::Pass) {
            return Ok(None);
        }
        let Some(build) = execution
            .compile
            .as_ref()
            .filter(|process| process_passed(process))
        else {
            return Ok(None);
        };
        let Some(process) = execution.execute.as_ref() else {
            return Ok(None);
        };
        let Some(diagnostic) = assertion_diagnostic(process) else {
            return Ok(None);
        };
        (
            FailureKind::Assertion,
            build,
            diagnostic,
            process.exit_code,
            false,
        )
    };
    let kind_name = match kind {
        FailureKind::Ice => "ice",
        FailureKind::Assertion => "assertion",
    };
    let label = format!("{}-{role}-O{optimization}", fixture.name());
    let directory = PathBuf::from("failures").join(format!("{label}-{kind_name}"));
    let root = session.root.join(&directory);
    fs::create_dir_all(&root)?;
    let filename = if auxiliary {
        "generic_aux.rs".to_owned()
    } else {
        format!("{}.rs", fixture.name())
    };
    let source_text = if auxiliary {
        include_str!("conformance_fixtures/generic_aux.rs")
    } else {
        fixture.source()
    };
    fs::write(root.join(&filename), source_text)?;
    let command = compiler.command(optimization)?;
    let mut rustc_args: Vec<String> = command
        .get_args()
        .map(|argument| {
            argument
                .to_str()
                .context("Failure export compiler arguments must use UTF-8")
                .map(str::to_owned)
        })
        .collect::<Result<_>>()?;
    rustc_args.push(format!("--edition={}", fixture.edition()));
    rustc_args.push(
        if fixture.requires_unwind() {
            "-Cpanic=unwind"
        } else {
            "-Cpanic=abort"
        }
        .into(),
    );
    let artifact_directory = session.root.join("artifacts").join(&label);
    if auxiliary {
        rustc_args.extend([
            "--crate-type=rlib".into(),
            "--crate-name=generic_aux".into(),
        ]);
    } else if fixture == Fixture::CrossCrateGenerics {
        fs::copy(
            artifact_directory.join("libgeneric_aux.rlib"),
            root.join("libgeneric_aux.rlib"),
        )?;
        fs::write(
            root.join("generic_aux.rs"),
            include_str!("conformance_fixtures/generic_aux.rs"),
        )?;
        rustc_args.extend(["--extern".into(), "generic_aux=libgeneric_aux.rlib".into()]);
    }
    let environment: Vec<_> = command
        .get_envs()
        .map(|(name, value)| {
            (
                name.to_string_lossy().into_owned(),
                value.map(|value| value.to_string_lossy().into_owned()),
            )
        })
        .collect();
    let failure = SourceFailure {
        schema: 1,
        source: PathBuf::from(&filename),
        source_blake3: blake3::hash(source_text.as_bytes()).to_hex().to_string(),
        rustc_args,
        kind,
        diagnostic,
        expected_exit,
        toolchain: compiler.toolchain.name.clone(),
        compiler_identity: compiler_identity.clone(),
        commands: json!({ "archive": session.root.join("commands"), "label": label,
            "program": command.get_program().to_string_lossy(), "environment": environment,
            "original_source": session.root.join("sources").join(&filename),
            "original_artifacts": artifact_directory }),
        source_origin: json!({ "module": "conformance", "fixture": fixture,
            "embedded_source": format!("src/validation/conformance_fixtures/{filename}"),
            "optimization": optimization, "role": role,
            "cross_crate_library": (fixture == Fixture::CrossCrateGenerics && !auxiliary)
                .then_some("The saved rlib needs the original compiler metadata format"),
            "signal_identity": "The process schema does not record the exact signal" }),
        fuzzer_origin: Value::Null,
        eligibility: Outcome::Pass,
        reference_outcome,
        build: build.clone(),
        execution: if kind == FailureKind::Assertion {
            execution.execute.clone()
        } else {
            None
        },
    };
    save_source_failure(session, &directory, &failure)?;
    session.check_storage()?;
    Ok(Some(directory))
}

fn assertion_diagnostic(process: &ProcessOutput) -> Option<String> {
    if process.status != crate::process::ProcessStatus::Failure {
        return None;
    }
    super::regression::assertion_diagnostic(&process.stderr).filter(|diagnostic| {
        diagnostic
            .lines()
            .next()
            .is_some_and(|line| line.starts_with("assertion ") && line.contains("failed"))
    })
}

fn semantic_outcome(output: &ProcessOutput, expected: &str) -> Outcome {
    let outcome = Outcome::from_process(output);
    if outcome == Outcome::Pass && (output.stdout != expected || !output.stderr.is_empty()) {
        Outcome::Fail
    } else {
        outcome
    }
}

fn exact_execution_match(reference: &Execution, candidate: &Execution) -> bool {
    match (&reference.execute, &candidate.execute) {
        (Some(reference), Some(candidate)) => {
            process_passed(reference)
                && process_passed(candidate)
                && reference.stdout == candidate.stdout
                && reference.stderr == candidate.stderr
        }
        (None, None) => reference.outcome == Outcome::Pass && candidate.outcome == Outcome::Pass,
        _ => false,
    }
}

/// Read the release line from `rustc -vV`.
fn release(version: &str) -> Option<String> {
    version
        .lines()
        .find_map(|line| line.strip_prefix("release: "))
        .map(str::to_owned)
}

/// Compare a release line with a minimum semantic version.
fn release_at_least(observed: &str, minimum: &str) -> bool {
    match (release_parts(observed), release_parts(minimum)) {
        (Some(observed), Some(minimum)) => observed >= minimum,
        _ => false,
    }
}

fn release_parts(value: &str) -> Option<(u64, u64, u64)> {
    let mut parts = value.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.split('-').next()?.parse().ok()?;
    Some((major, minor, patch))
}

fn validate_revision(revision: &str) -> Result<()> {
    ensure!(
        revision.len() == 40 && revision.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "The Rust commit identity holds {}, and a pass needs 40 hexadecimal characters",
        if revision.len() == 40 {
            "a non-hexadecimal character".to_owned()
        } else {
            format!("{} characters", revision.len())
        }
    );
    Ok(())
}

fn validate_filter(path: &Path) -> Result<()> {
    safe_relative(path).with_context(|| format!("Validate the filter path {}", path.display()))?;
    let components: Vec<_> = path.components().collect();
    ensure!(
        components.len() >= 3
            && components[0].as_os_str() == "tests"
            && matches!(
                components[1].as_os_str().to_str(),
                Some(
                    "ui" | "incremental"
                        | "run-make"
                        | "mir-opt"
                        | "codegen-llvm"
                        | "assembly-llvm"
                        | "codegen-units"
                        | "debuginfo"
                        | "coverage"
                )
            ),
        "Use a specific path beneath one admitted tests suite: {}",
        path.display()
    );
    ensure!(
        !path
            .as_os_str()
            .to_string_lossy()
            .chars()
            .any(char::is_whitespace),
        "Bootstrap filters cannot contain whitespace: {}",
        path.display()
    );
    Ok(())
}

/// One admitted suite family with its evidence kind and prerequisite tools.
///
/// The suite directory names come from the pinned checkout, not from the guide.
/// The tuple order is suite, evidence, FileCheck, LLVM config, debugger, profiler.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct SuiteProfile {
    suite: String,
    evidence: &'static str,
    filecheck: bool,
    llvm_config: bool,
    debugger: bool,
    profiler: bool,
}

const SUITE_PROFILES: &[(&str, &str, bool, bool, bool, bool)] = &[
    ("mir-opt", "mir-snapshot", false, false, false, false),
    ("codegen-llvm", "filecheck", true, true, false, false),
    ("assembly-llvm", "filecheck", true, false, false, false),
    (
        "codegen-units",
        "unit-partition",
        false,
        false,
        false,
        false,
    ),
    ("debuginfo", "debugger", false, false, true, false),
    ("coverage", "coverage", false, true, false, true),
];

fn owned_profile(
    suite: &str,
    evidence: &'static str,
    filecheck: bool,
    llvm_config: bool,
    debugger: bool,
    profiler: bool,
) -> SuiteProfile {
    SuiteProfile {
        suite: suite.to_owned(),
        evidence,
        filecheck,
        llvm_config,
        debugger,
        profiler,
    }
}

fn suite_profile(filter: &Path) -> SuiteProfile {
    let components: Vec<_> = filter.components().collect();
    let suite = components
        .get(1)
        .and_then(|part| part.as_os_str().to_str())
        .unwrap_or_default();
    let (evidence, filecheck, llvm_config, debugger, profiler) = SUITE_PROFILES
        .iter()
        .find(|(name, ..)| *name == suite)
        .map_or(
            (
                match suite {
                    "ui" => "compile-fail",
                    "incremental" => "incremental",
                    _ => "run-make",
                },
                false,
                false,
                false,
                false,
            ),
            |(_, evidence, filecheck, llvm_config, debugger, profiler)| {
                (*evidence, *filecheck, *llvm_config, *debugger, *profiler)
            },
        );
    owned_profile(suite, evidence, filecheck, llvm_config, debugger, profiler)
}

#[derive(Debug, Default, Serialize)]
struct HarnessSummary {
    passed: u64,
    failed: u64,
    ignored: u64,
    filtered_out: u64,
}

fn harness_summary(line: &str) -> Option<HarnessSummary> {
    let summary = line.trim().strip_prefix("test result: ")?;
    let (_, counts) = summary.split_once(". ")?;
    let mut result = HarnessSummary::default();
    let mut saw_passed = false;
    let mut saw_failed = false;
    for field in counts.split(';') {
        let mut words = field.split_whitespace();
        let Some(number) = words.next().and_then(|value| value.parse::<u64>().ok()) else {
            continue;
        };
        match words.next().map(|word| word.trim_end_matches('.')) {
            Some("passed") => {
                result.passed = number;
                saw_passed = true;
            }
            Some("failed") => {
                result.failed = number;
                saw_failed = true;
            }
            Some("ignored") => result.ignored = number,
            Some("filtered") => result.filtered_out = number,
            _ => {}
        }
    }
    (saw_passed && saw_failed).then_some(result)
}

#[cfg(test)]
fn harness_summaries(stdout: &str) -> Vec<HarnessSummary> {
    stdout.lines().filter_map(harness_summary).collect()
}

fn read_harness_summaries(path: &Path) -> Result<Vec<HarnessSummary>> {
    use std::io::BufRead;
    let mut reader = std::io::BufReader::new(fs::File::open(path)?);
    let mut line = String::new();
    let mut summaries = Vec::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        if let Some(summary) = harness_summary(&line) {
            summaries.push(summary);
        }
    }
    Ok(summaries)
}

/// Read the per-test verdicts from one harness stdout. A missing or
/// truncated line yields no record for that test.
fn revision_verdicts(stdout_text: &str) -> Vec<Value> {
    let mut records = Vec::new();
    for line in stdout_text.lines() {
        if !line.starts_with("test [") {
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.len() < 4 {
            continue;
        }
        let test_name = words[2];
        let (base, suffix) = test_name
            .split_once('#')
            .map(|(base, suffix)| (base, Some(suffix)))
            .unwrap_or((test_name, None));
        records.push(json!({
            "test": base,
            "revision": suffix.unwrap_or("default"),
            "result": *words.last().unwrap_or(&""),
        }));
    }
    records
}

/// Read the explicit compiler flags for one revision from a fixture.
fn revision_flags(source: &str, revision: &str) -> Vec<String> {
    let mut flags = Vec::new();
    for line in source.lines() {
        let Some(directive) = line.trim_start().strip_prefix("//@") else {
            continue;
        };
        let mut directive = directive.trim_start();
        if let Some(after) = directive.strip_prefix('[') {
            let Some((name, tail)) = after.split_once(']') else {
                continue;
            };
            if name != revision {
                continue;
            }
            directive = tail.trim_start();
        }
        let Some(rest) = directive.strip_prefix("compile-flags:") else {
            continue;
        };
        flags.extend(rest.split_whitespace().map(str::to_owned));
    }
    flags
}

#[test]
fn a_truncated_harness_line_leaves_no_record() {
    let stdout = "test [ui] tests/ui/x.rs#nll ... ok\n";
    assert_eq!(revision_verdicts(stdout).len(), 1);
    assert_eq!(revision_verdicts("").len(), 0);
    assert_eq!(revision_verdicts("test [ui] tests/ui/x.rs#nll").len(), 0);
    let record = &revision_verdicts(stdout)[0];
    assert_eq!(record["revision"], "nll");
    assert_eq!(record["result"], "ok");
}

#[test]
fn a_revision_flag_reads_only_its_own_directives() {
    let source = "//@ revisions: nll polonius\n//@ [nll] compile-flags: -Z polonius=off\n//@ [polonius] compile-flags: -Z polonius=next\n";
    assert_eq!(revision_flags(source, "nll"), vec!["-Z", "polonius=off"]);
    assert_eq!(
        revision_flags(source, "polonius"),
        vec!["-Z", "polonius=next"]
    );
    assert_eq!(revision_flags(source, "legacy"), Vec::<String>::new());
}

fn compiletest_outcome(outcomes: &[Outcome]) -> Outcome {
    if outcomes.is_empty() {
        return Outcome::Unverified;
    }
    for candidate in [
        Outcome::Fail,
        Outcome::HarnessError,
        Outcome::Timeout,
        Outcome::StorageLimit,
        Outcome::Unavailable,
        Outcome::Unsupported,
        Outcome::Unverified,
    ] {
        if outcomes.contains(&candidate) {
            return candidate;
        }
    }
    Outcome::Pass
}

fn harness_outcome(process: &ProcessOutput, summaries: &[HarnessSummary]) -> Outcome {
    let outcome = Outcome::from_process(process);
    if outcome != Outcome::Pass {
        return outcome;
    }
    if summaries.is_empty() || summaries.iter().all(|summary| summary.passed == 0) {
        return Outcome::Unverified;
    }
    if summaries.iter().any(|summary| summary.failed != 0) {
        return Outcome::Fail;
    }
    if summaries.iter().any(|summary| summary.ignored != 0) {
        return Outcome::Unsupported;
    }
    Outcome::Pass
}

/// A compiletest report names its worst outcome.
#[test]
fn a_compiletest_report_names_its_worst_outcome() {
    assert_eq!(compiletest_outcome(&[]), Outcome::Unverified);
    assert_eq!(compiletest_outcome(&[Outcome::Pass]), Outcome::Pass);
    assert_eq!(
        compiletest_outcome(&[Outcome::Pass, Outcome::Timeout]),
        Outcome::Timeout
    );
    assert_eq!(
        compiletest_outcome(&[Outcome::Timeout, Outcome::Fail]),
        Outcome::Fail
    );
    assert_eq!(
        compiletest_outcome(&[Outcome::Unsupported, Outcome::Unverified]),
        Outcome::Unsupported
    );
}

/// A dirty checkout names its first porcelain line.
#[test]
fn a_dirty_checkout_names_its_first_change() {
    let dirty = ProcessOutput {
        peak_group_rss_bytes: None,
        termination: crate::process::ProcessTermination::unknown(
            crate::process::UnknownTermination::Unavailable,
        ),
        status: super::ProcessStatus::Success,
        exit_code: Some(0),
        stdout_utf8: Some(true),
        stderr_utf8: Some(true),
        stdout_raw: None,
        stderr_raw: None,
        stdout: "?? untracked.txt\n M src/lib.rs\n".into(),
        stderr: String::new(),
        elapsed_ms: 1,
    };
    assert_eq!(
        dirty_checkout_detail(&dirty),
        "The pinned Rust checkout must be clean: ?? untracked.txt"
    );
    let quiet = ProcessOutput {
        peak_group_rss_bytes: None,
        termination: crate::process::ProcessTermination::unknown(
            crate::process::UnknownTermination::Unavailable,
        ),
        status: super::ProcessStatus::Success,
        exit_code: Some(0),
        stdout_utf8: Some(true),
        stderr_utf8: Some(true),
        stdout_raw: None,
        stderr_raw: None,
        stdout: String::new(),
        stderr: String::new(),
        elapsed_ms: 1,
    };
    assert_eq!(
        dirty_checkout_detail(&quiet),
        "The pinned Rust checkout must be clean"
    );
}

/// A mismatch names both revisions.
#[test]
fn a_mismatch_names_both_revisions() {
    assert_eq!(
        revision_mismatch("6d5c28a", "1111111"),
        "The Rust checkout revision 6d5c28a does not match the pin 1111111"
    );
}

/// A failed identity command names its own error line.
#[test]
fn a_failed_identity_command_names_its_error_line() {
    let failed = ProcessOutput {
        peak_group_rss_bytes: None,
        termination: crate::process::ProcessTermination::unknown(
            crate::process::UnknownTermination::Unavailable,
        ),
        status: super::ProcessStatus::Failure,
        exit_code: Some(128),
        stdout_utf8: Some(true),
        stderr_utf8: Some(true),
        stdout_raw: None,
        stderr_raw: None,
        stdout: String::new(),
        stderr: "fatal: not a git repository (or any of the parent directories): .git\n".into(),
        elapsed_ms: 1,
    };
    assert_eq!(
        identity_error(&failed),
        "The checkout identity command failed: fatal: not a git repository (or any of the parent directories): .git"
    );
    let quiet = ProcessOutput {
        peak_group_rss_bytes: None,
        termination: crate::process::ProcessTermination::unknown(
            crate::process::UnknownTermination::Unavailable,
        ),
        status: super::ProcessStatus::Failure,
        exit_code: Some(1),
        stdout_utf8: Some(true),
        stderr_utf8: Some(true),
        stdout_raw: None,
        stderr_raw: None,
        stdout: String::new(),
        stderr: String::new(),
        elapsed_ms: 1,
    };
    assert_eq!(
        identity_error(&quiet),
        "The checkout identity command failed"
    );
}

/// An absent checkout path names the path.
#[test]
fn an_absent_checkout_path_names_the_path() {
    let error = checked_checkout_path(Path::new("/tmp/no-checkout"), Path::new("tests/ui/x.rs"))
        .unwrap_err();
    let text = format!("{error:#}");
    assert!(text.contains("tests/ui/x.rs"), "{text}");
    assert!(text.contains("/tmp/no-checkout"), "{text}");
}

fn checked_checkout_path(checkout: &Path, relative: &Path) -> Result<PathBuf> {
    safe_relative(relative)?;
    let mut current = checkout.to_owned();
    for component in relative.components() {
        current.push(component);
        let present = fs::symlink_metadata(&current).with_context(|| {
            format!(
                "The checkout source path {} is absent beneath {}",
                relative.display(),
                checkout.display()
            )
        })?;
        ensure!(
            !present.file_type().is_symlink(),
            "The checkout source path must not contain symbolic links"
        );
    }
    let canonical = current.canonicalize()?;
    ensure!(
        canonical.starts_with(checkout),
        "The source path escapes the Rust checkout"
    );
    Ok(canonical)
}

fn reject_source_symlinks(directory: &Path) -> Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        ensure!(
            !kind.is_symlink(),
            "The selected source tree contains a symbolic link"
        );
        if kind.is_dir() {
            reject_source_symlinks(&entry.path())?;
        }
    }
    Ok(())
}

fn copy_source_tree(
    session: &mut Session,
    source: &Path,
    destination: &Path,
    index: usize,
) -> Result<()> {
    if destination.exists() {
        return Ok(());
    }
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    let copy = find_tool("cp")?;
    let mut command = Command::new(copy);
    command.args(["-R", "-P"]).arg(source).arg(destination);
    let output = session.run(
        &format!("compiletest-source-snapshot-{index}"),
        &mut command,
    )?;
    ensure!(
        process_passed(&output),
        "The bounded source snapshot command failed"
    );
    Ok(())
}

/// A dirty checkout names its first porcelain line.
fn dirty_checkout_detail(status: &ProcessOutput) -> String {
    let first = status.stdout.lines().next().unwrap_or_default().trim();
    if first.is_empty() {
        "The pinned Rust checkout must be clean".to_owned()
    } else {
        format!("The pinned Rust checkout must be clean: {first}")
    }
}

/// A mismatch names both revisions.
fn revision_mismatch(actual: &str, pin: &str) -> String {
    format!("The Rust checkout revision {actual} does not match the pin {pin}")
}

/// A failed checkout identity command names its own error line.
fn identity_error(identity: &ProcessOutput) -> String {
    let first = identity.stderr.lines().next().unwrap_or_default().trim();
    if first.is_empty() {
        "The checkout identity command failed".to_owned()
    } else {
        format!("The checkout identity command failed: {first}")
    }
}

fn run_compiletest(options: &Options, session: &mut Session, request: Value) -> Result<bool> {
    let requested = options
        .rust_checkout
        .as_ref()
        .context("Missing Rust checkout")?;
    let checkout = requested.canonicalize().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            anyhow::anyhow!("The Rust checkout is absent at {}", requested.display())
        } else {
            anyhow::Error::new(error).context(format!(
                "The Rust checkout is unreadable at {}",
                requested.display()
            ))
        }
    })?;
    let revision = options
        .rust_revision
        .as_deref()
        .context("Missing Rust revision")?;
    let git = find_tool("git")?;
    let mut identity = Command::new(&git);
    identity
        .arg("-C")
        .arg(&checkout)
        .args(["rev-parse", "HEAD"]);
    let identity = session.run("compiletest-checkout-head", &mut identity)?;
    let actual_revision = identity.stdout.trim();
    if !process_passed(&identity) {
        let error = identity_error(&identity);
        return session.finish(
            &json!({
                "schema": 1, "request": request, "checkout": checkout,
                "actual_revision": actual_revision, "identity": identity,
                "outcome": Outcome::HarnessError, "error": error,
                "detail": super::sentence(error.clone()), "passed": false,
            }),
            false,
        );
    }
    if !actual_revision.eq_ignore_ascii_case(revision) {
        let error = revision_mismatch(actual_revision, revision);
        return session.finish(
            &json!({
                "schema": 1, "request": request, "checkout": checkout,
                "actual_revision": actual_revision, "identity": identity,
                "outcome": Outcome::Fail, "error": error,
                "detail": super::sentence(error.clone()),
                "passed": false,
            }),
            false,
        );
    }
    let mut status = Command::new(&git);
    status.arg("-C").arg(&checkout).args([
        "status",
        "--porcelain",
        "--untracked-files=all",
        "--ignore-submodules=none",
    ]);
    let status = session.run("compiletest-checkout-status", &mut status)?;
    if !process_passed(&status) || !status.stdout.is_empty() {
        let error = dirty_checkout_detail(&status);
        return session.finish(&json!({
            "schema": 1, "request": request, "checkout": checkout, "identity": identity, "status": status,
            "outcome": Outcome::Unverified, "error": error,
            "detail": super::sentence(error.clone()),
            "passed": false,
        }), false);
    }
    // A compiletest replay must match the retained request identity.
    let mut retained_compiletest: Option<Value> = None;
    if let Some(retained) = &options.compiletest_replay {
        let retained_request = retained.join("request.json");
        let saved: Value =
            serde_json::from_slice(&fs::read(&retained_request).with_context(|| {
                format!(
                    "Cannot read the retained request at {}",
                    retained_request.display()
                )
            })?)
            .with_context(|| {
                format!(
                    "Cannot parse the retained request at {}",
                    retained_request.display()
                )
            })?;
        let mut differs = Vec::new();
        if saved["rust_checkout"].as_str()
            != options
                .rust_checkout
                .as_ref()
                .and_then(|path| path.to_str())
        {
            differs.push("rust_checkout");
        }
        if saved["rust_revision"].as_str() != options.rust_revision.as_deref() {
            differs.push("rust_revision");
        }
        if saved["toolchain"].as_str() != Some(options.common.toolchain.as_str()) {
            differs.push("toolchain");
        }
        if saved["suite_filters"] != json!(options.suite_filter) {
            differs.push("suite_filters");
        }
        if saved["compiletest_control"] != json!(options.compiletest_control) {
            differs.push("compiletest_control");
        }
        if saved["debugger"].as_str() != options.debugger.as_ref().and_then(|path| path.to_str()) {
            differs.push("debugger");
        }
        if !differs.is_empty() {
            let error = format!("The replay identity differs at {}", differs.join(", "));
            return session.finish(
                &json!({
                    "schema": 1, "request": request, "checkout": checkout,
                    "actual_revision": actual_revision, "identity": identity, "status": status,
                    "outcome": Outcome::Fail, "error": error,
                    "detail": super::sentence(error.clone()), "passed": false,
                }),
                false,
            );
        }
        let report_path = retained.join("report.json");
        retained_compiletest = Some(
            serde_json::from_slice(&fs::read(&report_path).with_context(|| {
                format!(
                    "Cannot read the retained report at {}",
                    report_path.display()
                )
            })?)
            .with_context(|| {
                format!(
                    "Cannot parse the retained report at {}",
                    report_path.display()
                )
            })?,
        );
    }
    // A solver replay must match the retained request identity.
    let mut retained_report: Option<Value> = None;
    if let Some(retained) = &options.solver_replay {
        let retained_request = retained.join("request.json");
        let saved: Value =
            serde_json::from_slice(&fs::read(&retained_request).with_context(|| {
                format!(
                    "Cannot read the retained request at {}",
                    retained_request.display()
                )
            })?)
            .with_context(|| {
                format!(
                    "Cannot parse the retained request at {}",
                    retained_request.display()
                )
            })?;
        let mut differs = Vec::new();
        if saved["rust_checkout"].as_str()
            != options
                .rust_checkout
                .as_ref()
                .and_then(|path| path.to_str())
        {
            differs.push("rust_checkout");
        }
        if saved["rust_revision"].as_str() != options.rust_revision.as_deref() {
            differs.push("rust_revision");
        }
        if saved["toolchain"].as_str() != Some(options.common.toolchain.as_str()) {
            differs.push("toolchain");
        }
        if saved["suite_filters"] != json!(options.suite_filter) {
            differs.push("suite_filters");
        }
        if saved["solver_expect"].as_str()
            != options
                .solver_expect
                .as_ref()
                .and_then(|path| path.to_str())
        {
            differs.push("solver_expect");
        }
        if !differs.is_empty() {
            let error = format!("The replay identity differs at {}", differs.join(", "));
            return session.finish(
                &json!({
                    "schema": 1, "request": request, "checkout": checkout,
                    "actual_revision": actual_revision, "identity": identity, "status": status,
                    "outcome": Outcome::Fail, "error": error,
                    "detail": super::sentence(error.clone()), "passed": false,
                }),
                false,
            );
        }
        let report_path = retained.join("report.json");
        retained_report = Some(
            serde_json::from_slice(&fs::read(&report_path).with_context(|| {
                format!(
                    "Cannot read the retained report at {}",
                    report_path.display()
                )
            })?)
            .with_context(|| {
                format!(
                    "Cannot parse the retained report at {}",
                    report_path.display()
                )
            })?,
        );
    }
    let bootstrap = checked_checkout_path(&checkout, Path::new("x.py"))?;
    let bootstrap_blake3 = hash_file(&bootstrap)?;
    for filter in options.suite_filter.iter().chain(&options.exclude) {
        checked_checkout_path(&checkout, filter)?;
    }
    let mut suites = std::collections::BTreeSet::new();
    for filter in &options.suite_filter {
        let suite: PathBuf = filter.components().take(2).collect();
        suites.insert(suite);
    }
    for suite in suites {
        reject_source_symlinks(&checked_checkout_path(&checkout, &suite)?)?;
    }
    let mut snapshots = std::collections::BTreeSet::new();
    for filter in &options.suite_filter {
        let source = checked_checkout_path(&checkout, filter)?;
        let snapshot = if source.is_file() {
            filter
                .parent()
                .context("The test filter has no parent")?
                .to_owned()
        } else {
            filter.clone()
        };
        snapshots.insert(snapshot);
    }
    let mut origins = Vec::new();
    for (index, relative) in snapshots.into_iter().enumerate() {
        let source = checked_checkout_path(&checkout, &relative)?;
        let destination = session.root.join("upstream-inputs").join(&relative);
        copy_source_tree(session, &source, &destination, index)?;
        origins.push(json!({ "checkout": checkout, "revision": actual_revision,
            "source": source, "snapshot": destination }));
    }
    session.write("upstream-source-origins.json", &origins)?;
    let compiler = Compiler::resolve(session, &options.common.toolchain, &options.compiler)?;
    let python = match options.python.as_deref() {
        Some(path) if path.components().count() > 1 => path.canonicalize()?,
        Some(path) => find_tool(path.to_str().context("The Python name must use UTF-8")?)?,
        None => find_tool("python3")?,
    };
    let mut results = Vec::new();
    let mut outcomes = Vec::new();
    let mut first_failure: Option<String> = None;
    // Probe each required prerequisite once and record its identity. A missing
    // tool yields an explicit unavailable cell, never a silent skip.
    let mut profiles = Vec::new();
    for filter in &options.suite_filter {
        profiles.push(suite_profile(filter));
    }
    let mut prerequisites = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    for (name, option, arguments) in [
        (
            "FileCheck",
            &options.llvm_filecheck,
            &["--version".to_owned()][..],
        ),
        (
            "LLVM config",
            &options.llvm_config,
            &["--version".to_owned()][..],
        ),
        ("Debugger", &options.debugger, &["--version".to_owned()][..]),
    ] {
        let needed = profiles.iter().any(|profile| match name {
            "FileCheck" => profile.filecheck,
            "LLVM config" => profile.llvm_config,
            _ => profile.debugger,
        });
        if !needed {
            continue;
        }
        match option {
            Some(path) => {
                let path = path.canonicalize()?;
                if !path.is_file() {
                    missing.push(format!("{name} is absent at {}", path.display()));
                    continue;
                }
                let mut version_command = Command::new(&path);
                version_command.args(arguments);
                let version =
                    session.run(&format!("compiletest-probe-{name}"), &mut version_command);
                let Ok(version) = version else {
                    missing.push(format!("{name} at {} has no version", path.display()));
                    continue;
                };
                if !process_passed(&version) {
                    missing.push(format!("{name} at {} has no version", path.display()));
                    continue;
                }
                prerequisites.push(json!({
                    "tool": name, "path": path, "version": version.stdout.trim()
                }));
            }
            None => missing.push(format!(
                "The {} prerequisite is not set",
                name.to_lowercase()
            )),
        }
    }
    // The solver corpus fixtures carry their configurations as revisions
    // with their own compiler flags, so one plain cell runs every revision.
    let solver_manifest: Option<Value> = match &options.solver_expect {
        Some(expect_path) => Some(
            serde_json::from_slice(&fs::read(expect_path).with_context(|| {
                format!(
                    "Cannot read the solver manifest at {}",
                    expect_path.display()
                )
            })?)
            .with_context(|| {
                format!(
                    "Cannot parse the solver manifest at {}",
                    expect_path.display()
                )
            })?,
        ),
        None => None,
    };
    let runs: Vec<(String, u8)> = if solver_manifest.is_some() {
        vec![("default".to_owned(), 0u8)]
    } else {
        vec![("default".to_owned(), 0u8), ("default".to_owned(), 2u8)]
    };
    for (mode_name, optimization) in runs {
        for (index, filter) in options.suite_filter.iter().enumerate() {
            let profile = profiles[index].clone();
            let unavailable = (profile.filecheck
                && !prerequisites.iter().any(|item| item["tool"] == "FileCheck"))
                || (profile.llvm_config
                    && !prerequisites
                        .iter()
                        .any(|item| item["tool"] == "LLVM config"))
                || (profile.debugger
                    && !prerequisites.iter().any(|item| item["tool"] == "Debugger"));
            if unavailable {
                let error = format!(
                    "The {} suite needs an unavailable prerequisite: {}",
                    profile.suite,
                    missing.join(", ")
                );
                if first_failure.is_none() {
                    first_failure = Some(error.clone());
                }
                outcomes.push(Outcome::Unavailable);
                results.push(json!({ "filter": filter, "optimization": optimization,
                    "outcome": Outcome::Unavailable, "error": error, "suite": profile }));
                continue;
            }
            let label = format!("compiletest-{mode_name}-O{optimization}-{index}");
            let build = session.root.join("upstream").join(&label);
            fs::create_dir_all(&build)
                .with_context(|| format!("The {} build directory failed", build.display()))?;
            let config = build.join("bootstrap.toml");
            let mut configuration = json!({
                "change-id": "ignore",
                "build": {
                    "rustc": compiler.toolchain.rustc, "cargo": compiler.toolchain.cargo,
                    "build-dir": build, "bootstrap-cache-path": session.root.join("bootstrap-cache"),
                    "compiletest-allow-stage0": true, "submodules": false, "vendor": false,
                },
                "rust": { "download-rustc": false, "verbose-tests": true },
            });
            // The external LLVM tools need download-ci-llvm off, or bootstrap refuses the config.
            configuration["llvm"] = json!({ "download-ci-llvm": false });
            if let Some(debugger) = &options.debugger {
                configuration["build"]["lldb"] = json!(debugger.canonicalize()?);
            }
            let mut target = serde_json::Map::new();
            if let Some(filecheck) = &options.llvm_filecheck {
                target.insert(
                    "llvm-filecheck".into(),
                    json!(filecheck.canonicalize().with_context(|| format!(
                        "The FileCheck path failed: {}",
                        filecheck.display()
                    ))?),
                );
            }
            if let Some(llvm_config) = &options.llvm_config {
                target.insert(
                    "llvm-config".into(),
                    json!(llvm_config.canonicalize().with_context(|| format!(
                        "The LLVM config path failed: {}",
                        llvm_config.display()
                    ))?),
                );
            }
            if profile.profiler {
                target.insert("profiler".into(), json!(true));
                // The coverage tools must match the compiler's LLVM. The sysroot
                // ships its own llvm-tools, so the wrapped llvm-config reports
                // that bindir and the raw external llvm-config stays out.
                let bindir = compiler
                    .toolchain
                    .sysroot
                    .join("lib/rustlib")
                    .join(&compiler.toolchain.host)
                    .join("bin");
                ensure!(
                    bindir.join("llvm-profdata").is_file(),
                    "The sysroot llvm-tools are absent at {}",
                    bindir.display()
                );
                // Bootstrap derives the coverage tool bindir from the llvm-config
                // parent, so the wrapper lives inside a staged bin that links the
                // matching sysroot llvm-tools.
                let staged = build.join("llvm-wrapped").join("bin");
                fs::create_dir_all(&staged)?;
                for name in ["llvm-profdata", "llvm-cov"] {
                    let link = staged.join(name);
                    if !link.exists() {
                        std::os::unix::fs::symlink(bindir.join(name), &link)
                            .with_context(|| format!("The {} link failed", link.display()))?;
                    }
                }
                let wrapper = staged.join("llvm-config");
                // The bootstrap version parser wants a bare release line, so
                // the wrapper reduces the shipped profdata version to 23.1.1.
                fs::write(
                    &wrapper,
                    format!(
                        "#!/bin/bash\nif [ \"$1\" = \"--bindir\" ]; then dirname \"$0\"; exit 0; fi\nif [ \"$1\" = \"--version\" ]; then '{}/llvm-profdata' --version | sed -n 's/.*version \\([0-9.]*\\).*/\\1/p'; exit 0; fi\nexit 0\n",
                        staged.display(),
                    ),
                )
                .with_context(|| format!("The {} wrapper write failed", wrapper.display()))?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755))?;
                }
                target.insert("llvm-config".into(), json!(wrapper));
            }
            if !target.is_empty() {
                configuration["target"] = Value::Object(serde_json::Map::from_iter([(
                    compiler.toolchain.host.clone(),
                    Value::Object(target),
                )]));
            }
            fs::write(&config, toml::to_string_pretty(&configuration)?)
                .with_context(|| format!("The {} config write failed", config.display()))?;
            let compiler_command = compiler
                .command(optimization)
                .with_context(|| format!("The {} compiler selection failed", label))?;
            let mut command = Command::new(&python);
            command
                .arg(&bootstrap)
                .arg("test")
                .arg("--stage=0")
                .arg("--config")
                .arg(&config)
                .arg("--build-dir")
                .arg(&build)
                .arg("--jobs=1")
                .arg("--force-rerun")
                .arg("--color=never")
                .arg("--verbose")
                .arg(filter)
                .current_dir(&checkout)
                .env("CARGO_HOME", session.root.join("cargo-home"))
                .env("CARGO_TARGET_DIR", build.join("cargo-target"))
                .env("RUST_TEST_THREADS", "1");
            // The bootstrap tool build uses the ambient cc. A clang wrapper that
            // shares a libLLVM with the test compiler fails to link.
            command.env("CC", &compiler.toolchain.cc);
            clean_environment(&mut command);
            // The debuginfo suite reads a dsymutil bundle, and rustc builds
            // that bundle only for packed split debug information.
            if profile.debugger {
                command
                    .arg("--compiletest-rustc-args")
                    .arg("-Csplit-debuginfo=packed");
            }
            // The control flag reaches every comparison cell.
            for flag in &options.solver_flag {
                command.arg("--compiletest-rustc-args").arg(flag);
            }
            // Bootstrap separates each compiler argument at whitespace.
            for argument in compiler_command.get_args() {
                let argument = argument
                    .to_str()
                    .context("Bootstrap compiler arguments must use UTF-8")?;
                ensure!(
                    !argument.chars().any(char::is_whitespace),
                    "Bootstrap cannot preserve a compiler argument with whitespace"
                );
                command.arg("--compiletest-rustc-args").arg(argument);
            }
            for (key, value) in compiler_command.get_envs() {
                if let Some(value) = value {
                    command.env(key, value);
                } else {
                    command.env_remove(key);
                }
            }
            command
                .env("CARGO_HOME", session.root.join("cargo-home"))
                .env("CARGO_TARGET_DIR", build.join("cargo-target"));
            for exclusion in &options.exclude {
                command.arg("--skip").arg(exclusion);
            }
            let stdout = build.join("bootstrap.stdout");
            match session.run_to_file(&label, &mut command, &stdout) {
                Ok(process) => {
                    session.check_storage()?;
                    let summaries = read_harness_summaries(&stdout)?;
                    let outcome = harness_outcome(&process, &summaries);
                    if outcome != Outcome::Pass && first_failure.is_none() {
                        first_failure = Some(format!(
                            "The {} filter at O{optimization} reported {}",
                            filter.display(),
                            outcome.label()
                        ));
                    }
                    outcomes.push(outcome);
                    results.push(json!({ "filter": filter, "optimization": optimization,
                        "mode": mode_name, "outcome": outcome, "process": process,
                        "summaries": summaries, "stdout": stdout, "build": build,
                        "config": config }));
                }
                Err(error) => {
                    let outcome = Outcome::from_error(&error);
                    if first_failure.is_none() {
                        first_failure = Some(format!("{error:#}"));
                    }
                    outcomes.push(outcome);
                    results.push(json!({ "filter": filter, "optimization": optimization,
                        "mode": mode_name, "outcome": outcome, "error": format!("{error:#}"),
                        "stdout": stdout, "build": build, "config": config }))
                }
            }
        }
    }
    // Run each declared control once and expect its recorded failure. The
    // checkout holds the staged control only for the run and loses it after.
    let mut controls = Vec::new();
    for control in &options.compiletest_control {
        let corpus = control.canonicalize()?;
        let parts: Vec<_> = corpus.components().collect();
        let suite = parts
            .iter()
            .rev()
            .nth(1)
            .and_then(|part| part.as_os_str().to_str())
            .context("The control corpus path needs a suite parent")?
            .to_owned();
        let stem = corpus
            .file_stem()
            .context("The control corpus path needs a file stem")?
            .to_owned();
        let destination = checkout.join("tests").join(&suite);
        ensure!(
            destination.is_dir(),
            "The control suite directory is absent at {}",
            destination.display()
        );
        let staged: Vec<PathBuf> =
            fs::read_dir(corpus.parent().with_context(|| {
                format!("The control corpus has no parent {}", corpus.display())
            })?)?
            .collect::<Result<Vec<_>, _>>()?
            .iter()
            .filter(|entry| entry.path().file_stem() == Some(stem.as_os_str()))
            .map(|entry| entry.path())
            .collect();
        ensure!(
            staged
                .iter()
                .any(|path| path.extension() == Some("rs".as_ref())),
            "The control corpus has no Rust source for {}",
            stem.to_string_lossy()
        );
        let mut staged_names = Vec::new();
        for path in &staged {
            let mut name = format!("zz-lab-control-{}", stem.to_string_lossy());
            if let Some(extension) = path.extension().and_then(|part| part.to_str()) {
                name.push('.');
                name.push_str(extension);
            }
            let target = destination.join(&name);
            fs::copy(path, &target)?;
            staged_names.push(target);
        }
        let filter = staged_names
            .iter()
            .find(|path| path.extension() == Some("rs".as_ref()))
            .cloned()
            .context("The control corpus has no Rust source")?;
        let label = format!("compiletest-control-{}", stem.to_string_lossy());
        let build = session.root.join("upstream").join(&label);
        fs::create_dir_all(&build)?;
        let config = build.join("bootstrap.toml");
        let mut configuration = json!({
            "change-id": "ignore",
            "build": {
                "rustc": compiler.toolchain.rustc, "cargo": compiler.toolchain.cargo,
                "build-dir": build, "bootstrap-cache-path": session.root.join("bootstrap-cache"),
                "compiletest-allow-stage0": true, "submodules": false, "vendor": false,
            },
            "rust": { "download-rustc": false, "verbose-tests": true },
        });
        configuration["llvm"] = json!({ "download-ci-llvm": false });
        if let Some(debugger) = &options.debugger {
            configuration["build"]["lldb"] = json!(debugger.canonicalize()?);
        }
        if suite_profile(&filter).profiler {
            let mut target = serde_json::Map::new();
            if let Some(llvm_config) = &options.llvm_config {
                target.insert("llvm-config".into(), json!(llvm_config.canonicalize()?));
            }
            target.insert("profiler".into(), json!(true));
            configuration["target"] = Value::Object(serde_json::Map::from_iter([(
                compiler.toolchain.host.clone(),
                Value::Object(target),
            )]));
        } else if let Some(filecheck) = &options.llvm_filecheck {
            let mut target = serde_json::Map::new();
            target.insert("llvm-filecheck".into(), json!(filecheck.canonicalize()?));
            configuration["target"] = Value::Object(serde_json::Map::from_iter([(
                compiler.toolchain.host.clone(),
                Value::Object(target),
            )]));
        }
        fs::write(&config, toml::to_string_pretty(&configuration)?)?;
        let mut command = Command::new(&python);
        command
            .arg(&bootstrap)
            .arg("test")
            .arg("--stage=0")
            .arg("--config")
            .arg(&config)
            .arg("--build-dir")
            .arg(&build)
            .arg("--jobs=1")
            .arg("--force-rerun")
            .arg("--color=never")
            .arg(&filter)
            .current_dir(&checkout)
            .env("CARGO_HOME", session.root.join("cargo-home"))
            .env("CARGO_TARGET_DIR", build.join("cargo-target"))
            .env("RUST_TEST_THREADS", "1")
            .env("CC", &compiler.toolchain.cc);
        clean_environment(&mut command);
        let stdout = build.join("bootstrap.stdout");
        let observed = match session.run_to_file(&label, &mut command, &stdout) {
            Ok(process) => {
                let summaries = read_harness_summaries(&stdout).unwrap_or_default();
                harness_outcome(&process, &summaries)
            }
            Err(error) => Outcome::from_error(&error),
        };
        for path in &staged_names {
            let _ = fs::remove_file(path);
        }
        let mut clean = Command::new(&git);
        clean
            .arg("-C")
            .arg(&checkout)
            .args(["status", "--porcelain", "--untracked-files=all"]);
        let clean = session.run("compiletest-control-clean", &mut clean)?;
        let clean_ok = process_passed(&clean) && clean.stdout.is_empty();
        let control_ok = observed == Outcome::Fail && clean_ok;
        let record = json!({
            "control": corpus, "stem": stem.to_string_lossy(), "suite": suite,
            "staged": staged_names, "observed": observed,
            "outcome": if control_ok { Outcome::Pass } else { Outcome::Fail },
            "clean": clean_ok,
            "clean_status": clean.stdout,
        });
        if !control_ok && first_failure.is_none() {
            first_failure = Some(format!(
                "The {} control reported {}",
                stem.to_string_lossy(),
                observed.label()
            ));
        }
        controls.push(record);
        outcomes.push(if control_ok {
            Outcome::Pass
        } else {
            Outcome::Fail
        });
    }
    // A compiletest replay compares the per-cell outcomes and the control
    // outcomes with the retained report.
    let mut compiletest_replay_comparison = Value::Null;
    if let Some(saved) = &retained_compiletest {
        let saved_results = saved["results"]
            .as_array()
            .map(|r| r.as_slice())
            .unwrap_or(&[]);
        let mut cells = Vec::new();
        let mut reproduced = true;
        for result in &results {
            let filter = result["filter"].as_str().unwrap_or_default();
            let optimization = result["optimization"].as_i64().unwrap_or_default();
            let saved_result = saved_results.iter().find(|saved| {
                saved["filter"].as_str() == Some(filter)
                    && saved["optimization"].as_i64() == Some(optimization)
            });
            let same = saved_result.is_some_and(|saved| {
                saved["outcome"] == result["outcome"] && saved["summaries"] == result["summaries"]
            });
            reproduced &= same;
            cells.push(json!({
                "filter": filter, "optimization": optimization,
                "outcome": result["outcome"], "reproduced": same,
            }));
        }
        let saved_controls = saved["controls"]
            .as_array()
            .map(|c| c.as_slice())
            .unwrap_or(&[]);
        let mut control_matches = Vec::new();
        for control in &controls {
            let stem = control["stem"].as_str().unwrap_or_default();
            let saved_control = saved_controls
                .iter()
                .find(|saved| saved["stem"] == json!(stem));
            let same = saved_control.is_some_and(|saved| {
                saved["observed"] == control["observed"] && saved["outcome"] == control["outcome"]
            });
            reproduced &= same;
            control_matches.push(json!({"stem": stem, "reproduced": same}));
        }
        compiletest_replay_comparison = json!({
            "retained": options.compiletest_replay,
            "reproduced": reproduced, "cells": cells, "controls": control_matches,
        });
        if !reproduced {
            first_failure =
                Some("The compiletest replay differs from the retained report".to_owned());
            outcomes.push(Outcome::Fail);
        }
    }
    // The solver comparison reads each fixture's per-revision verdicts and
    // checks them against the manifest. Every declared revision needs the
    // harness result ok, and the classifications name the observed relation.
    let mut solver_comparison = Value::Null;
    if let (Some(manifest), Some(expect_path)) = (&solver_manifest, &options.solver_expect) {
        let mut cells = Vec::new();
        let mut matched = true;
        let mut parsed = Vec::new();
        for result in &results {
            let Some(stdout_path) = result["stdout"].as_str() else {
                continue;
            };
            let Ok(stdout_text) = fs::read_to_string(stdout_path) else {
                continue;
            };
            parsed.extend(revision_verdicts(&stdout_text));
        }
        for fixture in manifest["fixtures"]
            .as_array()
            .map(|fixtures| fixtures.as_slice())
            .unwrap_or(&[])
        {
            let filter = fixture["filter"].as_str().unwrap_or_default();
            let short = filter.rsplit('/').next().unwrap_or_default();
            let empty = serde_json::Map::new();
            let classifications = fixture["classification"].as_object().unwrap_or(&empty);
            let mut verdicts = Vec::new();
            let mut reasons = Vec::new();
            for (revision, classification) in classifications {
                let observed = parsed.iter().find(|item| {
                    item["test"]
                        .as_str()
                        .is_some_and(|test| test.ends_with(short))
                        && item["revision"] == json!(revision)
                });
                let verdict = observed
                    .map(|item| item["result"].as_str().unwrap_or_default().to_owned())
                    .unwrap_or_else(|| "missing".to_owned());
                if verdict != "ok" {
                    reasons.push(format!(
                        "The {revision} revision of {short} observed {verdict} and needs ok"
                    ));
                }
                // The classification must match the fixture's own check-pass
                // evidence, so an altered manifest entry cannot pass.
                let fixture_path = checkout.join(filter);
                let mut fixture_path_source = String::new();
                if let Ok(source) = fs::read_to_string(&fixture_path) {
                    fixture_path_source = source.clone();
                    let accepted = source.lines().any(|line| {
                        let line = line.trim_start();
                        line.starts_with("//@")
                            && line.contains("check-pass")
                            && (line.contains(&format!("[{revision}]")) || !line.contains('['))
                    });
                    let derived = if accepted { "accepted" } else { "rejected" };
                    let declared = classification.as_str().unwrap_or_default();
                    if derived != declared {
                        reasons.push(format!(
                            "The {revision} revision of {short} declares {declared} and the fixture shows {derived}"
                        ));
                    }
                }
                verdicts.push(json!({
                    "revision": revision,
                    "classification": classification,
                    "observed": verdict,
                    "flags": revision_flags(&fixture_path_source, revision),
                }));
            }
            let values: std::collections::BTreeSet<&str> = classifications
                .values()
                .filter_map(|value| value.as_str())
                .collect();
            matched &= reasons.is_empty();
            cells.push(json!({
                "filter": filter,
                "revisions": verdicts,
                "acceptance_difference": values.len() > 1,
                "matched": reasons.is_empty(),
                "reasons": reasons,
            }));
        }
        let mut replay_reproduced = None;
        if let Some(saved) = &retained_report {
            let saved_cells = saved["solver_comparison"]["cells"]
                .as_array()
                .map(|cells| cells.as_slice())
                .unwrap_or(&[]);
            for cell in &cells {
                let filter = cell["filter"].as_str().unwrap_or_default();
                let saved_cell = saved_cells
                    .iter()
                    .find(|saved| saved["filter"].as_str() == Some(filter));
                let same = saved_cell.is_some_and(|saved| {
                    saved["revisions"] == cell["revisions"]
                        && saved["acceptance_difference"] == cell["acceptance_difference"]
                });
                if !same {
                    matched = false;
                    if first_failure.is_none() {
                        first_failure = Some(format!(
                            "The replay relation for {filter} differs from the retained report"
                        ));
                    }
                }
            }
            replay_reproduced = Some(matched);
        }
        solver_comparison = json!({
            "manifest": expect_path, "matched": matched, "cells": cells,
            "replay_reproduced": replay_reproduced,
        });
        if !matched {
            first_failure = Some(format!(
                "The solver comparison mismatched: {}",
                cells
                    .iter()
                    .find_map(|cell| cell["reasons"]
                        .as_array()
                        .and_then(|reasons| reasons.first().map(|reason| reason.to_string())))
                    .unwrap_or_else(|| "no cell reasons".to_owned())
            ));
            outcomes.push(Outcome::Fail);
        }
    }
    let passed = !results.is_empty()
        && results
            .iter()
            .all(|result| result["outcome"] == json!(Outcome::Pass))
        && controls
            .iter()
            .all(|record| record["outcome"] == json!(Outcome::Pass));
    let outcome = compiletest_outcome(&outcomes);
    let detail = match (first_failure, passed) {
        (Some(failure), _) => super::sentence(failure),
        (None, true) if options.solver_replay.is_some() => {
            super::sentence("The replay reproduced the classified relation".to_owned())
        }
        (None, true) if options.compiletest_replay.is_some() => {
            super::sentence("The compiletest replay reproduced the retained outcomes".to_owned())
        }
        (None, true) => super::sentence("Every requested compiletest filter passed".to_owned()),
        (None, false) => {
            super::sentence(format!("The compiletest run reported {}", outcome.label()))
        }
    };
    session.finish(&json!({
        "schema": 1, "request": request, "checkout": checkout, "actual_revision": actual_revision,
        "identity": identity, "status": status, "bootstrap_blake3": bootstrap_blake3,
        "toolchain": compiler.toolchain, "results": results, "outcome": outcome, "detail": detail,
        "passed": passed, "exclusions": options.exclude,
        "suite_profiles": profiles, "prerequisites": prerequisites, "controls": controls,
        "solver_comparison": solver_comparison,
        "compiletest_replay": compiletest_replay_comparison,
        "source_origins": "upstream-source-origins.json",
        "limitations": [
            "The upstream harness owns directives and test expectations.",
            "Only specific filters in the admitted suites are accepted. LLVM IR suites are not semantic oracles.",
            "Each filter and optimization uses a new build directory. --force-rerun disables successful-test reuse.",
            "Upstream directives can override optimization flags. The command records the requested optimization.",
            "A file filter snapshots its parent directory. This retains auxiliary sources and expected result files.",
            "Bootstrap can label an external stage0 compiler as LLVM. The explicit compiler arguments still select the requested backend.",
            "The bootstrap download cache and Cargo home are private to this session. Network access can still occur.",
            "The storage bound covers session files. External tool caches and checkout files are outside that bound.",
            "The selected compiler must build this revision of bootstrap and compiletest. A version mismatch is not a pass.",
            "Ignored tests do not count as passes. An empty harness result is unverified.",
            "Bootstrap splits compiler arguments at whitespace. Such arguments are rejected before execution.",
            "The adapter does not claim complete upstream coverage or an operating-system security sandbox.",
        ],
        "protocol_sources": ["https://rustc-dev-guide.rust-lang.org/tests/running.html",
            "https://rustc-dev-guide.rust-lang.org/tests/compiletest.html"],
    }), passed)
}

fn run_daemon(options: &Options, session: &mut Session, request: Value) -> Result<bool> {
    use super::daemon::{DaemonKind, IsolatedDaemon};
    let reference = llvm_reference(options, session)?;
    let kind = match options.daemon {
        DaemonSelection::RaJit => DaemonKind::RaJit,
        DaemonSelection::Rustd => DaemonKind::Rustd,
    };
    let fixtures = selected_fixtures(options);
    let sources = materialize_sources(session, &fixtures)?;
    let reference_release = release(&reference.toolchain.version);
    let daemon = IsolatedDaemon::create(session, kind, &options.daemon_tools)?;
    let mut results = Vec::new();
    let workspaces = session.root.join("daemon-workspaces");
    let mut shutdown_workspace = session.root.clone();
    let attempt = (|| -> Result<()> {
        fs::create_dir(&workspaces)?;
        for fixture in fixtures {
            let source = sources.join(format!("{}.rs", fixture.name()));
            for optimization in [0, 2] {
                let reference_run = execute_fixture(
                    session,
                    &reference,
                    fixture,
                    &source,
                    optimization,
                    "reference",
                );
                let candidate = if options.daemon_codegen == DaemonCodegen::Cranelift
                    && (optimization != 0 || fixture.requires_unwind())
                {
                    let mut execution = Execution::empty(Outcome::Unsupported);
                    execution.error = Some(
                        "The daemon Cranelift mode has no proven O2 or unwind contract".into(),
                    );
                    execution
                } else {
                    let workspace = workspaces.join(format!("{}-O{optimization}", fixture.name()));
                    fs::create_dir(&workspace)?;
                    shutdown_workspace = workspace.clone();
                    execute_daemon_fixture(
                        session,
                        &daemon,
                        &reference,
                        options.daemon_codegen,
                        fixture,
                        optimization,
                        &workspace,
                    )
                };
                results.push(semantic_result(
                    fixture,
                    optimization,
                    source.clone(),
                    reference_run,
                    candidate,
                    reference_release.clone(),
                    reference_release.clone(),
                ));
            }
        }
        Ok(())
    })();
    let shutdown = daemon.finish(session, &reference.toolchain, &shutdown_workspace);
    let passed = attempt.is_ok()
        && shutdown.as_ref().is_ok_and(|passed| *passed)
        && !results.is_empty()
        && results.iter().all(|result| result.passed);
    let detail = attempt
        .as_ref()
        .err()
        .map(|error| format!("{error:#}"))
        .or_else(|| shutdown.as_ref().err().map(|error| format!("{error:#}")));
    let failed = results.iter().filter(|result| !result.passed).count();
    let unsupported = results
        .iter()
        .filter(|result| !result.passed && result.candidate.outcome == Outcome::Unsupported)
        .count();
    let outcome = if passed {
        Outcome::Pass
    } else if failed > 0 && unsupported == failed {
        Outcome::Unverified
    } else {
        Outcome::Fail
    };
    let detail = detail.or_else(|| Some(daemon_detail(&results, failed, unsupported)));
    session.finish(&json!({
        "schema": 1, "request": request, "daemon": kind, "daemon_codegen": options.daemon_codegen,
        "reference_toolchain": reference.toolchain, "results": results,
        "outcome": outcome, "detail": detail,
        "error": attempt.err().map(|error| format!("{error:#}")),
        "shutdown_passed": shutdown.as_ref().is_ok_and(|passed| *passed),
        "shutdown_error": shutdown.err().map(|error| format!("{error:#}")), "passed": passed,
        "limitations": [
            "Compiler evidence needs the daemon-specific Finished marker. A Cargo fallback cannot pass.",
            "The ra-jit preparation build is not compiler evidence. The measured build follows an actual source edit.",
            "The Cranelift daemon mode does not promise O2 or unwind. These requests are unsupported.",
            "The LLVM daemon mode needs an installed daemon with LLVM support.",
            "Each fixture and optimization uses a separate workspace. The daemon home and cache are private.",
            "These checks compare executable assertions and exact outputs. No LLVM IR snapshot is an oracle.",
        ],
        "protocol_sources": ["https://github.com/indexable-inc/ra-jit/blob/main/docs/cargo.md",
            "https://github.com/DioxusLabs/rustd/blob/main/docs/cargo.md"],
    }), passed)
}

fn execute_daemon_fixture(
    session: &mut Session,
    daemon: &super::daemon::IsolatedDaemon,
    reference: &Compiler,
    codegen: DaemonCodegen,
    fixture: Fixture,
    optimization: u8,
    workspace: &Path,
) -> Execution {
    use super::daemon::{DaemonKind, compiler_proof};
    let mut result = Execution::empty(Outcome::HarnessError);
    let attempt = (|| -> Result<()> {
        fs::create_dir(workspace.join("src"))?;
        let cross_crate = fixture == Fixture::CrossCrateGenerics;
        let manifest = if cross_crate {
            "[package]\nname = \"semantic_fixture\"\nversion = \"0.0.0\"\nedition = \"2021\"\n[workspace]\nmembers = [\"generic_aux\"]\n[dependencies]\ngeneric_aux = { path = \"generic_aux\" }\n"
        } else {
            "[package]\nname = \"semantic_fixture\"\nversion = \"0.0.0\"\nedition = \"2021\"\n[workspace]\n"
        };
        let profile = format!(
            "\n[profile.dev]\nopt-level = {optimization}\npanic = \"{}\"\n",
            if fixture.requires_unwind() {
                "unwind"
            } else {
                "abort"
            }
        );
        fs::write(workspace.join("Cargo.toml"), format!("{manifest}{profile}"))?;
        if cross_crate {
            fs::create_dir_all(workspace.join("generic_aux/src"))?;
            fs::write(
                workspace.join("generic_aux/Cargo.toml"),
                "[package]\nname = \"generic_aux\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
            )?;
            fs::write(
                workspace.join("generic_aux/src/lib.rs"),
                include_str!("conformance_fixtures/generic_aux.rs"),
            )?;
        }
        let main = workspace.join("src/main.rs");
        let label = format!("{}-daemon-O{optimization}", fixture.name());
        let command = || -> Result<Command> {
            let mut command = daemon.command(&reference.toolchain, workspace)?;
            let prefix = if daemon.kind == DaemonKind::RaJit {
                "RA_JIT"
            } else {
                "RUSTD"
            };
            command
                .args(["build", "--offline", "--manifest-path"])
                .arg(workspace.join("Cargo.toml"))
                .env(
                    format!("{prefix}_BACKEND"),
                    match codegen {
                        DaemonCodegen::Cranelift => "cranelift",
                        DaemonCodegen::Llvm => "llvm",
                    },
                )
                .env(format!("{prefix}_OPT"), optimization.to_string())
                .env(
                    "CARGO_ENCODED_RUSTFLAGS",
                    format!(
                        "-Copt-level={optimization}\u{1f}-Cpanic={}\u{1f}--sysroot\u{1f}{}",
                        if fixture.requires_unwind() {
                            "unwind"
                        } else {
                            "abort"
                        },
                        reference.toolchain.sysroot.display()
                    ),
                );
            Ok(command)
        };
        if daemon.kind == DaemonKind::RaJit {
            let preparation_source = "fn main() {}\n";
            fs::write(&main, preparation_source)?;
            fs::write(workspace.join("preparation-main.rs"), preparation_source)?;
            let preparation = session.run(&format!("{label}-preparation"), &mut command()?)?;
            let preparation_passed = process_passed(&preparation);
            session.write(&format!("{label}-preparation.json"), &preparation)?;
            if !preparation_passed {
                result.outcome = Outcome::from_process(&preparation);
                return Ok(());
            }
            let deadline = std::time::Instant::now() + session.timeout;
            let mut index = 0;
            loop {
                let status = daemon.status(
                    session,
                    &reference.toolchain,
                    workspace,
                    &format!("{label}-ready-{index}"),
                )?;
                if !process_passed(&status) {
                    result.outcome = Outcome::from_process(&status);
                    return Ok(());
                }
                if daemon_workspace_ready(&status, workspace) {
                    break;
                }
                if std::time::Instant::now() >= deadline {
                    result.outcome = Outcome::Timeout;
                    result.error = Some(
                        "The daemon workspace did not become ready before the deadline".into(),
                    );
                    return Ok(());
                }
                index += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        fs::write(&main, fixture.source())?;
        let output = session.run(&format!("{label}-compile"), &mut command()?)?;
        let proof = compiler_proof(&output, daemon.kind);
        let compiled = process_passed(&output);
        result.outcome = Outcome::from_process(&output);
        result.compile = Some(output);
        if !compiled {
            return Ok(());
        }
        if !proof {
            result.outcome = Outcome::Unverified;
            result.error = Some(
                "The build has no daemon compiler evidence. Cargo fallback is not a pass".into(),
            );
            return Ok(());
        }
        daemon.verify_private_state()?;
        let binary = workspace.join("target/debug/semantic_fixture");
        let output = session.run(
            &format!("{label}-execute"),
            Command::new(&binary).current_dir(workspace),
        )?;
        result.outcome = semantic_outcome(&output, fixture.expected_stdout());
        result.execute = Some(output);
        Ok(())
    })();
    if let Err(error) = attempt {
        result.outcome = Outcome::from_error(&error);
        result.error = Some(format!("{error:#}"));
    }
    result
}

fn daemon_workspace_ready(output: &ProcessOutput, workspace: &Path) -> bool {
    let Some(workspace) = workspace.to_str() else {
        return false;
    };
    process_passed(output)
        && output
            .stdout
            .lines()
            .chain(output.stderr.lines())
            .any(|line| line.trim().strip_suffix(": ready") == Some(workspace))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::ProcessStatus;
    /// A repeated fixture name refuses, and distinct names stay.
    #[test]
    fn a_repeated_fixture_name_refuses() {
        assert_eq!(
            repeated_fixture(&[Fixture::Enums, Fixture::Enums]),
            Some("enums")
        );
        assert_eq!(repeated_fixture(&[Fixture::Enums, Fixture::Generics]), None);
        assert_eq!(repeated_fixture(&[]), None);
    }

    /// The builtin outcome and its empty-run refusal.
    #[test]
    fn a_builtin_pass_names_its_fixtures() {
        assert_eq!(
            fixture_detail(&[], false, "builtin"),
            "The first failing builtin fixture is no fixture ran."
        );
        assert_eq!(
            fixture_detail(&[], false, "daemon"),
            "The first failing daemon fixture is no fixture ran."
        );
    }

    /// The version gate compares semantic release numbers.
    #[test]
    fn a_release_gate_compares_semantic_versions() {
        assert!(release_at_least("1.100.0", "1.100.0"));
        assert!(release_at_least("1.101.0", "1.100.0"));
        assert!(!release_at_least("1.99.0", "1.100.0"));
        assert!(!release_at_least("nightly", "1.100.0"));
        assert_eq!(
            release("release: 1.100.0\nhost: aarch64"),
            Some("1.100.0".to_owned())
        );
    }

    fn process(stdout: &str) -> ProcessOutput {
        ProcessOutput {
            peak_group_rss_bytes: None,
            termination: crate::process::ProcessTermination::unknown(
                crate::process::UnknownTermination::Unavailable,
            ),
            status: ProcessStatus::Success,
            exit_code: Some(0),
            stdout_utf8: Some(true),
            stderr_utf8: Some(true),
            stdout_raw: None,
            stderr_raw: None,
            stdout: stdout.into(),
            stderr: String::new(),
            elapsed_ms: 0,
        }
    }

    #[test]
    fn exact_output_rejects_extra_output_and_assertion_failure() {
        assert_eq!(
            semantic_outcome(&process("correct\n"), "correct\n"),
            Outcome::Pass
        );
        assert_eq!(
            semantic_outcome(&process("correct\nextra\n"), "correct\n"),
            Outcome::Fail
        );
        let mut rejected = process("correct\n");
        rejected.status = ProcessStatus::Failure;
        rejected.exit_code = Some(101);
        assert_eq!(semantic_outcome(&rejected, "correct\n"), Outcome::Fail);
    }

    #[test]
    fn unavailable_unwind_cannot_match_a_reference() {
        let reference = Execution {
            execute: Some(process("drop-unwind:inner,outer\n")),
            ..Execution::empty(Outcome::Pass)
        };
        assert!(!exact_execution_match(
            &reference,
            &Execution::empty(Outcome::Unsupported)
        ));
    }

    #[test]
    fn upstream_ignored_and_empty_runs_do_not_pass() {
        let ignored =
            "test result: ok. 2 passed; 0 failed; 1 ignored; 4 filtered out; finished in 0.01s\n";
        assert_eq!(
            harness_outcome(&process(ignored), &harness_summaries(ignored)),
            Outcome::Unsupported
        );
        let empty =
            "test result: ok. 0 passed; 0 failed; 0 ignored; 4 filtered out; finished in 0.01s\n";
        assert_eq!(
            harness_outcome(&process(empty), &harness_summaries(empty)),
            Outcome::Unverified
        );
        assert_eq!(
            harness_outcome(&process("bootstrap complete"), &[]),
            Outcome::Unverified
        );
    }

    #[test]
    fn explicit_filters_reject_traversal_broad_suites_and_ir_suites() {
        for path in [
            "tests",
            "tests/ui",
            "tests/ui/../codegen/test.rs",
            "tests/codegen/example.rs",
            "/tests/ui/a.rs",
        ] {
            assert!(validate_filter(Path::new(path)).is_err(), "{path}");
        }
        assert!(validate_filter(Path::new("tests/ui/traits/example.rs")).is_ok());
        assert!(validate_filter(Path::new("tests/run-make/generic-call")).is_ok());
        assert!(validate_revision("main").is_err());
        assert!(validate_revision("0123456789abcdef0123456789abcdef01234567").is_ok());
    }

    #[test]
    fn daemon_readiness_requires_the_exact_workspace() {
        let output = process("  /tmp/other: ready\n  /tmp/project: loading\n");
        assert!(!daemon_workspace_ready(&output, Path::new("/tmp/project")));
        assert!(daemon_workspace_ready(
            &process("  /tmp/project: ready\n"),
            Path::new("/tmp/project")
        ));
    }

    #[test]
    fn upstream_revision_mismatch_stops_before_compiler_resolution() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let checkout = directory.path().join("rust");
        fs::create_dir(&checkout)?;
        let git = find_tool("git")?;
        for arguments in [
            vec!["init", "--quiet"],
            vec![
                "-c",
                "user.name=Compiler Lab",
                "-c",
                "user.email=compiler-lab@example.invalid",
                "commit",
                "--allow-empty",
                "--quiet",
                "-m",
                "Initial fixture",
            ],
        ] {
            ensure!(
                Command::new(&git)
                    .args(arguments)
                    .current_dir(&checkout)
                    .status()?
                    .success(),
                "The local Git test fixture failed"
            );
        }
        let out = directory.path().join("evidence");
        let options = Options {
            common: CommonOptions {
                out: out.clone(),
                toolchain: "absent-toolchain-for-revision-test".into(),
                timeout_ms: 30000,
                max_storage_mib: 32,
                min_free_mib: 0,
                check_lifecycle: false,
            },
            compiler: CompilerOptions {
                backend: Backend::Rustc,
                gcc_backend: None,
                gcc_sysroot: None,
                gcc_library: None,
            },
            mode: Mode::Compiletest,
            fixture: Vec::new(),
            release: false,
            rust_checkout: Some(checkout),
            rust_revision: Some("0000000000000000000000000000000000000000".into()),
            solver_expect: None,
            solver_replay: None,
            compiletest_replay: None,
            solver_flag: Vec::new(),
            suite_filter: vec![PathBuf::from("tests/ui/example.rs")],
            exclude: Vec::new(),
            python: None,
            llvm_filecheck: None,
            llvm_config: None,
            debugger: None,
            compiletest_control: Vec::new(),
            daemon: DaemonSelection::RaJit,
            daemon_tools: PathBuf::from(".tools/bin"),
            daemon_codegen: DaemonCodegen::Cranelift,
        };
        assert!(!run(options)?);
        let report: Value = serde_json::from_slice(&fs::read(out.join("report.json"))?)?;
        assert_eq!(report["outcome"], json!(Outcome::Fail));
        assert!(!out.join("compiler.json").exists());
        Ok(())
    }

    #[test]
    fn assertion_export_rejects_output_differences_and_resource_stops() {
        let output = process("wrong output\n");
        assert!(assertion_diagnostic(&output).is_none());
        let mut failure = process("");
        failure.status = ProcessStatus::Failure;
        failure.exit_code = None;
        failure.stderr = "thread 'main' panicked at fixture.rs:3:5:\nassertion `left == right` failed\n  left: 2\n right: 3\nnote: run with RUST_BACKTRACE=1\n".into();
        let diagnostic =
            assertion_diagnostic(&failure).expect("An assertion diagnostic must remain available");
        assert!(diagnostic.contains("left: 2") && diagnostic.contains("right: 3"));
        failure.status = ProcessStatus::Timeout;
        assert!(assertion_diagnostic(&failure).is_none());
        failure.status = ProcessStatus::StorageLimit;
        assert!(assertion_diagnostic(&failure).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn checkout_source_rejects_symbolic_link_escapes() -> Result<()> {
        let checkout = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        fs::write(outside.path().join("fixture.rs"), "fn main() {}")?;
        std::os::unix::fs::symlink(outside.path(), checkout.path().join("escape"))?;
        assert!(checked_checkout_path(checkout.path(), Path::new("escape/fixture.rs")).is_err());
        Ok(())
    }

    #[test]
    fn a_suite_profile_names_its_family_and_prerequisites() {
        let mir = suite_profile(Path::new("tests/mir-opt/simple.rs"));
        assert_eq!(mir.suite, "mir-opt");
        assert_eq!(mir.evidence, "mir-snapshot");
        assert!(!mir.filecheck && !mir.debugger && !mir.profiler);
        let codegen = suite_profile(Path::new("tests/codegen-llvm/simple.rs"));
        assert_eq!(codegen.evidence, "filecheck");
        assert!(codegen.filecheck && codegen.llvm_config);
        let assembly = suite_profile(Path::new("tests/assembly-llvm/simple.rs"));
        assert!(assembly.filecheck && !assembly.llvm_config);
        let units = suite_profile(Path::new("tests/codegen-units/simple.rs"));
        assert_eq!(units.evidence, "unit-partition");
        let debuginfo = suite_profile(Path::new("tests/debuginfo/simple.rs"));
        assert_eq!(debuginfo.evidence, "debugger");
        assert!(debuginfo.debugger);
        let coverage = suite_profile(Path::new("tests/coverage/simple.rs"));
        assert!(coverage.profiler && coverage.llvm_config);
        let ui = suite_profile(Path::new("tests/ui/simple.rs"));
        assert_eq!(ui.evidence, "compile-fail");
        assert!(!ui.filecheck && !ui.llvm_config);
    }
}
