//! Repeatable component and compiler measurements with explicit cache boundaries.

mod drivers;

use crate::lab;
use anyhow::{Context, Result, bail, ensure};
use clap::{Args, ValueEnum};
use compiler_lab::{
    case::{Case, generate},
    engine,
    process::{ProcessOutput, ProcessStatus},
    rust_backend::{RustBackend, RustRunner},
    source_backend::{CCompiler, Language, c_compilers},
    storage::{StorageBudget, StorageLimits},
    validation::{CommonOptions, Outcome, Session, Toolchain},
    wasm,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    hint::black_box,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const SCHEMA: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
enum Group {
    All,
    Components,
    Compilers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
enum Cache {
    Cold,
    Warm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
enum RustCandidate {
    CgClif,
    CgGcc,
    RaJit,
    Rustd,
}

impl RustCandidate {
    fn backend(self) -> RustBackend {
        match self {
            Self::CgClif => RustBackend::CgClif,
            Self::CgGcc => RustBackend::CgGcc,
            Self::RaJit => RustBackend::RaJit,
            Self::Rustd => RustBackend::Rustd,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
enum InstancePolicy {
    RetainedInstance,
    RepeatedInstantiation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RepeatedWorkload {
    schema: u32,
    invocation_unit: String,
    invocations: u32,
    input_pairs: usize,
    input_traversal: String,
    module_lifetime: String,
    engine_lifetime: String,
    instance_policy: InstancePolicy,
    source_blake3: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RepeatedTiming {
    engine_preparation_ns: u64,
    instantiation_ns: u64,
    instances: u32,
    invocations: u32,
}

#[derive(Args)]
pub struct Options {
    #[command(flatten)]
    common: CommonOptions,
    #[arg(long, value_enum, default_value = "all")]
    group: Group,
    #[arg(long, value_enum, value_delimiter = ',', default_value = "all")]
    lane: Vec<lab::Lane>,
    #[arg(long, value_enum, value_delimiter = ',', default_value = "ordinary")]
    clif_profile: Vec<engine::CompilationProfile>,
    #[arg(long, value_delimiter = ',', default_value = "3,24,96")]
    sizes: Vec<u32>,
    #[arg(long, value_delimiter = ',', default_value = "1,17")]
    seeds: Vec<u64>,
    #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u32).range(1..=100))]
    warmup: u32,
    #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u32).range(2..=10000))]
    samples: u32,
    /// Operations per component sample. Compiler samples use one case.
    #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..=1000000))]
    iterations: u32,
    #[arg(long, value_enum, value_delimiter = ',', default_value = "cold,warm")]
    cache: Vec<Cache>,
    #[arg(long, value_enum)]
    rust_backend: Vec<RustCandidate>,
    /// Forward a nightly frontend job count to every rustc invocation.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=64))]
    frontend_jobs: Option<u32>,
    #[command(flatten)]
    codegen: crate::CodegenOptions,
    #[arg(long, default_value = "cc")]
    c_compiler: String,
    #[arg(long, default_value = "c++")]
    cpp_compiler: String,
    #[arg(long)]
    compiler_matrix: bool,
    /// Include opt-in `-O3 -march=native` C/C++ targets (`c-O3-native`, setting `NIX_ENFORCE_NO_NATIVE=0`).
    #[arg(long)]
    c_native: bool,
    #[arg(long, default_value = "zig")]
    zig_compiler: String,
    #[arg(long, default_value = "go")]
    go_compiler: String,
    #[arg(long, default_value = "javac")]
    javac: String,
    #[arg(long, default_value = "ocamlopt")]
    ocaml_compiler: String,
    #[arg(long, default_value = "ghc")]
    haskell_compiler: String,
    #[arg(long, default_value = "node")]
    node: String,
    #[arg(long, default_value = "swiftc")]
    swift_compiler: String,
    #[arg(long, default_value = "kotlinc")]
    kotlin_compiler: String,
    #[arg(long, default_value = "java")]
    java: String,
    /// Compare this run with a complete report from a compatible host.
    #[arg(long)]
    baseline: Option<PathBuf>,
    /// Compare different known external drivers. All other workload checks still apply.
    #[arg(long, requires = "baseline")]
    allow_cross_compiler: bool,
    /// Exact generated-function calls per Wasm sample. Inputs cycle in case order.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=1000000))]
    wasm_invocations: Option<u32>,
    /// Instance reuse for the opt-in repeated-call experiment.
    #[arg(long, value_enum, default_value = "retained-instance")]
    wasm_instance_policy: InstancePolicy,
}

#[derive(Args)]
pub struct WorkerOptions {
    #[arg(long)]
    request: PathBuf,
    #[arg(long)]
    out: PathBuf,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Target {
    Rust {
        backend: RustBackend,
        optimization: u8,
    },
    C {
        optimization: u8,
        compiler: CCompiler,
        #[serde(default, skip_serializing_if = "is_false")]
        native_arch: bool,
    },
    Cpp {
        optimization: u8,
        compiler: CCompiler,
        #[serde(default, skip_serializing_if = "is_false")]
        native_arch: bool,
    },
    Source {
        language: Language,
        optimized: bool,
    },
    Clif {
        optimization: String,
        #[serde(default)]
        profile: engine::CompilationProfile,
    },
    Wasm {
        strategy: String,
    },
}

fn c_family_name(family: &str, compiler_name: &str, optimization: u8, native_arch: bool) -> String {
    let suffix = if native_arch { "-native" } else { "" };
    if compiler_name == "selected" {
        format!("{family}-O{optimization}{suffix}")
    } else {
        format!("{family}-{compiler_name}-O{optimization}{suffix}")
    }
}

impl Target {
    fn name(&self) -> String {
        match self {
            Self::Rust {
                backend,
                optimization,
            } => format!("{}-O{optimization}", backend.name()),
            Self::C {
                compiler,
                optimization,
                native_arch,
            } => c_family_name("c", &compiler.name, *optimization, *native_arch),
            Self::Cpp {
                compiler,
                optimization,
                native_arch,
            } => c_family_name("cpp", &compiler.name, *optimization, *native_arch),
            Self::Source {
                language,
                optimized,
            } => language.backend(*optimized).to_owned(),
            Self::Clif {
                optimization,
                profile,
            } => {
                if profile.is_checked() {
                    format!("clif-checked-{optimization}")
                } else {
                    format!("clif-{optimization}")
                }
            }
            Self::Wasm { strategy } => format!("wasm-{strategy}"),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerRequest {
    schema: u32,
    root: PathBuf,
    case: Case,
    target: Target,
    toolchain: String,
    codegen: compiler_lab::codegen::CodegenConfig,
    c_compiler: String,
    cpp_compiler: String,
    zig_compiler: String,
    go_compiler: String,
    javac: String,
    ocaml_compiler: String,
    haskell_compiler: String,
    node: String,
    swift_compiler: String,
    kotlin_compiler: String,
    java: String,
    timeout_ms: u64,
    limits: StorageLimits,
    warmup: u32,
    samples: u32,
    #[serde(default)]
    frontend_jobs: Option<u32>,
    #[serde(default)]
    repeated_workload: Option<RepeatedWorkload>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClifInstrumentation {
    requested: engine::NativeSettings,
    effective: Option<engine::NativeSettings>,
    compilation_includes_evidence_capture: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sample {
    index: u32,
    warmup: bool,
    operations: u64,
    setup_ns: u64,
    compilation_ns: u64,
    execution_ns: u64,
    evidence_ns: u64,
    total_ns: u64,
    process_wall_ns: Option<u64>,
    phase_resolution_ns: u64,
    outcome: Outcome,
    detail: String,
    result_blake3: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repeated_timing: Option<RepeatedTiming>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    clif_instrumentation: Option<ClifInstrumentation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    compilation_evidence: Option<engine::CompilationEvidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    native_execution: Option<engine::CheckStatus>,
}

impl Sample {
    fn new(index: u32, warmup: bool, operations: u64) -> Self {
        Self {
            index,
            warmup,
            operations,
            setup_ns: 0,
            compilation_ns: 0,
            execution_ns: 0,
            evidence_ns: 0,
            total_ns: 0,
            process_wall_ns: None,
            phase_resolution_ns: 1,
            outcome: Outcome::Unverified,
            detail: String::new(),
            result_blake3: None,
            repeated_timing: None,
            clif_instrumentation: None,
            compilation_evidence: None,
            native_execution: None,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerReport {
    schema: u32,
    request_blake3: String,
    target: String,
    samples: Vec<Sample>,
    processes: Vec<ProcessOutput>,
    detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Distribution {
    minimum_ns: f64,
    p50_ns: f64,
    p90_ns: f64,
    p99_ns: f64,
    maximum_ns: f64,
    mean_ns: f64,
    operations_per_second: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    key: String,
    group: String,
    backend: String,
    seed: u64,
    size: u32,
    cache: String,
    cache_boundary: String,
    unit: String,
    case_blake3: String,
    outcome: Outcome,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    detail: String,
    samples: Vec<Sample>,
    distributions: BTreeMap<String, Distribution>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repeated_workload: Option<RepeatedWorkload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    target: Option<Target>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Host {
    os: String,
    architecture: String,
    cpu: String,
    logical_cpus: usize,
    os_version: String,
}

#[derive(Serialize, Deserialize)]
struct Report {
    schema: u32,
    kind: String,
    commit: String,
    dirty: bool,
    binary_blake3: String,
    debug_assertions: bool,
    dependency_lock_blake3: String,
    host: Host,
    configuration: serde_json::Value,
    #[serde(default)]
    identities: BTreeMap<String, serde_json::Value>,
    campaign_setup_ns: u64,
    rows: Vec<Row>,
    comparison: Option<Comparison>,
    outcome: Outcome,
    detail: String,
}

#[derive(Serialize, Deserialize)]
struct Comparison {
    baseline: PathBuf,
    baseline_blake3: String,
    baseline_commit: String,
    compatible: bool,
    #[serde(default)]
    allow_cross_compiler: bool,
    #[serde(default)]
    drivers: BTreeMap<String, drivers::DriverPair>,
    reasons: Vec<String>,
    rows: Vec<Change>,
}

#[derive(Serialize, Deserialize)]
struct Change {
    key: String,
    outcome: String,
    baseline_p50_ns: Option<f64>,
    current_p50_ns: Option<f64>,
    percent_change: Option<f64>,
}

fn elapsed(start: Instant) -> u64 {
    start.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64
}

fn digest<T: Serialize>(value: &T) -> Result<String> {
    compiler_lab::validation::hash_json_blake3(value)
}

fn phases(sample: &Sample) -> [(&'static str, u64); 5] {
    [
        ("setup", sample.setup_ns),
        ("compilation", sample.compilation_ns),
        ("execution", sample.execution_ns),
        ("evidence", sample.evidence_ns),
        ("total", sample.total_ns),
    ]
}

fn distribution(values: &[(u64, u64)]) -> Distribution {
    let mut sorted: Vec<f64> = values
        .iter()
        .map(|&(ns, operations)| ns as f64 / operations as f64)
        .collect();
    sorted.sort_by(f64::total_cmp);
    let quantile = |percent: usize| {
        let index = (sorted.len() * percent).div_ceil(100).saturating_sub(1);
        sorted[index]
    };
    let total_ns: f64 = values.iter().map(|&(ns, _)| ns as f64).sum();
    let operations: f64 = values
        .iter()
        .map(|&(_, operations)| operations as f64)
        .sum();
    Distribution {
        minimum_ns: sorted[0],
        p50_ns: quantile(50),
        p90_ns: quantile(90),
        p99_ns: quantile(99),
        maximum_ns: *sorted.last().expect("sample list is not empty"),
        mean_ns: sorted.iter().sum::<f64>() / sorted.len() as f64,
        operations_per_second: (total_ns > 0.0).then_some(operations * 1_000_000_000.0 / total_ns),
    }
}

fn summarize(row: &mut Row, expected: u32) {
    let measured: Vec<_> = row.samples.iter().filter(|sample| !sample.warmup).collect();
    row.outcome = if measured.len() == expected as usize
        && row
            .samples
            .iter()
            .all(|sample| sample.outcome == Outcome::Pass)
    {
        Outcome::Pass
    } else {
        row.samples
            .iter()
            .find(|sample| sample.outcome != Outcome::Pass)
            .map_or(Outcome::Unverified, |sample| sample.outcome)
    };
    // A failed workload has no successful substitute latency distribution.
    if row.outcome != Outcome::Pass {
        row.detail = row
            .samples
            .iter()
            .find(|sample| sample.outcome != Outcome::Pass)
            .map_or_else(
                || "The sample count is incomplete".to_owned(),
                |sample| sample.detail.clone(),
            );
        return;
    }
    for (phase, _) in phases(measured[0]) {
        let values: Vec<_> = measured
            .iter()
            .map(|sample| {
                let value = phases(sample)
                    .into_iter()
                    .find(|(name, _)| *name == phase)
                    .unwrap()
                    .1;
                (value, sample.operations)
            })
            .collect();
        row.distributions
            .insert(phase.to_owned(), distribution(&values));
    }
}

fn component_sample(
    case: &Case,
    component: &str,
    iterations: u32,
    index: u32,
    warmup: bool,
) -> Result<Sample> {
    let operations = u64::from(iterations)
        * if component == "reference" {
            case.inputs.len() as u64
        } else {
            1
        };
    let mut sample = Sample::new(index, warmup, operations);
    let start = Instant::now();
    for _ in 0..iterations {
        match component {
            "generation" => {
                black_box(generate(black_box(case.seed), black_box(case.steps.len())));
            }
            "reference" => {
                black_box(black_box(case).expected());
            }
            "rust-emission" => {
                black_box(black_box(case).to_rust());
            }
            "clif-emission" => {
                black_box(black_box(case).to_clif()?);
            }
            "c-emission" => {
                black_box(black_box(case).to_c());
            }
            "swift-emission" => {
                black_box(Language::Swift.source(black_box(case)));
            }
            "kotlin-emission" => {
                black_box(Language::Kotlin.source(black_box(case)));
            }
            "wasm-emission" => {
                black_box(wasm::encode(black_box(case))?);
            }
            _ => bail!("Unknown benchmark component"),
        }
    }
    sample.execution_ns = elapsed(start);
    sample.total_ns = sample.execution_ns;
    sample.outcome = Outcome::Pass;
    Ok(sample)
}

/// Validated selection of one or more benchmark lanes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LaneSelection<'a>(&'a [lab::Lane]);

impl<'a> LaneSelection<'a> {
    fn includes_clif(self) -> bool {
        self.0.iter().any(|lane| lane.includes_clif())
    }

    fn includes_rust(self) -> bool {
        self.0.iter().any(|lane| lane.includes_rust())
    }

    fn includes_wasm(self) -> bool {
        self.0.iter().any(|lane| lane.includes_wasm())
    }

    fn includes_c(self) -> bool {
        self.0.iter().any(|lane| lane.includes_c())
    }

    fn includes_cpp(self) -> bool {
        self.0.iter().any(|lane| lane.includes_cpp())
    }

    fn includes_zig(self) -> bool {
        self.0.iter().any(|lane| lane.includes_zig())
    }

    fn includes_go(self) -> bool {
        self.0.iter().any(|lane| lane.includes_go())
    }

    fn includes_java(self) -> bool {
        self.0.iter().any(|lane| lane.includes_java())
    }

    fn includes_swift(self) -> bool {
        self.0.iter().any(|lane| lane.includes_swift())
    }

    fn includes_kotlin(self) -> bool {
        self.0.iter().any(|lane| lane.includes_kotlin())
    }

    fn includes_ocaml(self) -> bool {
        self.0.iter().any(|lane| lane.includes_ocaml())
    }

    fn includes_haskell(self) -> bool {
        self.0.iter().any(|lane| lane.includes_haskell())
    }

    fn includes_javascript(self) -> bool {
        self.0.iter().any(|lane| lane.includes_javascript())
    }

    fn is_only_wasm(self) -> bool {
        self.0.len() == 1 && matches!(self.0[0], lab::Lane::Wasm)
    }

    fn has_proof_or_extraction_lane(self) -> bool {
        self.0.iter().any(|lane| {
            matches!(
                lane,
                lab::Lane::Bend | lab::Lane::Rocq | lab::Lane::Fstar | lab::Lane::Lean
            )
        })
    }

    /// Preserve single-lane JSON string compatibility (`"clif"`) while representing
    /// multi-lane requests cleanly as JSON arrays (`["clif", "c"]`).
    fn to_json_value(self) -> serde_json::Value {
        if self.0.len() == 1 {
            serde_json::json!(self.0[0])
        } else {
            serde_json::json!(self.0)
        }
    }
}

/// The inputs that `targets` needs from a benchmark command.
struct TargetSelection<'a> {
    lanes: LaneSelection<'a>,
    rust_backend: &'a [RustCandidate],
    clif_profiles: &'a [engine::CompilationProfile],
    c_compiler: &'a str,
    cpp_compiler: &'a str,
    compiler_matrix: bool,
    c_native: bool,
    zig_compiler: &'a str,
}

impl Options {
    fn lanes(&self) -> LaneSelection<'_> {
        LaneSelection(&self.lane)
    }

    fn selection(&self) -> TargetSelection<'_> {
        TargetSelection {
            lanes: self.lanes(),
            rust_backend: &self.rust_backend,
            clif_profiles: &self.clif_profile,
            c_compiler: &self.c_compiler,
            cpp_compiler: &self.cpp_compiler,
            compiler_matrix: self.compiler_matrix,
            c_native: self.c_native,
            zig_compiler: &self.zig_compiler,
        }
    }
}

impl Target {
    /// Return the target family that the capability matrix publishes.
    #[cfg(test)]
    pub(crate) fn family(&self) -> &'static str {
        match self {
            Self::Rust { .. } => "rust",
            Self::C { .. } => "c",
            Self::Cpp { .. } => "cpp",
            Self::Source { .. } => "source",
            Self::Clif { .. } => "clif",
            Self::Wasm { .. } => "wasm",
        }
    }
}

/// Return the (family, name) pairs that one lane selects with default tools.
///
/// The capability matrix calls this function, so a new benchmark target cannot
/// leave the published inventory stale.
#[cfg(test)]
pub(crate) fn capability_targets(lane: lab::Lane) -> Vec<(&'static str, String)> {
    let lanes = [lane];
    let selection = TargetSelection {
        lanes: LaneSelection(&lanes),
        rust_backend: &[],
        clif_profiles: &[engine::CompilationProfile::Ordinary],
        c_compiler: "cc",
        cpp_compiler: "c++",
        compiler_matrix: false,
        c_native: false,
        zig_compiler: "zig",
    };
    targets(&selection)
        .iter()
        .map(|target| (target.family(), target.name()))
        .collect()
}

fn targets(selection: &TargetSelection<'_>) -> Vec<Target> {
    let mut result = Vec::new();
    if selection.lanes.includes_rust() {
        let mut backends = vec![RustBackend::Rustc];
        backends.extend(
            selection
                .rust_backend
                .iter()
                .map(|backend| backend.backend()),
        );
        for backend in backends {
            for optimization in [0, 2] {
                if optimization == 2 && matches!(backend, RustBackend::RaJit | RustBackend::Rustd) {
                    continue;
                }
                result.push(Target::Rust {
                    backend,
                    optimization,
                });
            }
        }
    }
    for (cpp, selected, program) in [
        (false, selection.lanes.includes_c(), selection.c_compiler),
        (true, selection.lanes.includes_cpp(), selection.cpp_compiler),
    ] {
        if !selected {
            continue;
        }
        for compiler in c_compilers(
            program,
            cpp,
            selection.compiler_matrix,
            selection.zig_compiler,
        ) {
            let mut specs = vec![(0u8, false), (2u8, false)];
            if selection.c_native && compiler.name != "tcc" {
                specs.push((3u8, true));
            }
            for (optimization, native_arch) in specs {
                result.push(if cpp {
                    Target::Cpp {
                        optimization,
                        compiler: compiler.clone(),
                        native_arch,
                    }
                } else {
                    Target::C {
                        optimization,
                        compiler: compiler.clone(),
                        native_arch,
                    }
                });
            }
        }
    }
    for (language, selected) in [
        (Language::Swift, selection.lanes.includes_swift()),
        (Language::Kotlin, selection.lanes.includes_kotlin()),
        (Language::Go, selection.lanes.includes_go()),
        (Language::Java, selection.lanes.includes_java()),
        (Language::Zig, selection.lanes.includes_zig()),
        (Language::Ocaml, selection.lanes.includes_ocaml()),
        (Language::Haskell, selection.lanes.includes_haskell()),
        (Language::Javascript, selection.lanes.includes_javascript()),
    ] {
        if selected {
            result.push(Target::Source {
                language,
                optimized: false,
            });
            if language.has_optimized() {
                result.push(Target::Source {
                    language,
                    optimized: true,
                });
            }
        }
    }
    if selection.lanes.includes_clif() {
        for &profile in selection.clif_profiles {
            result.extend(
                ["none", "speed", "speed_and_size"].map(|optimization| Target::Clif {
                    optimization: optimization.to_owned(),
                    profile,
                }),
            );
        }
    }
    if selection.lanes.includes_wasm() {
        result.extend(["cranelift", "winch"].map(|strategy| Target::Wasm {
            strategy: strategy.to_owned(),
        }));
    }
    result
}

fn validate_clif_profiles(
    lanes: LaneSelection<'_>,
    profiles: &[engine::CompilationProfile],
) -> Result<()> {
    ensure!(!profiles.is_empty(), "CLIF profiles must not be empty");
    ensure!(
        profiles
            .iter()
            .enumerate()
            .all(|(index, profile)| !profiles[..index].contains(profile)),
        "CLIF profiles must not repeat"
    );
    ensure!(
        lanes.includes_clif() || profiles.iter().all(|profile| !profile.is_checked()),
        "The --clif-profile checked value needs a CLIF lane"
    );
    Ok(())
}

fn row(
    case: &Case,
    size: u32,
    group: &str,
    backend: &str,
    cache: &str,
    boundary: &str,
    unit: &str,
) -> Result<Row> {
    Ok(Row {
        key: format!("{group}/{backend}/seed-{}/size-{size}/{cache}", case.seed),
        group: group.to_owned(),
        backend: backend.to_owned(),
        seed: case.seed,
        size,
        cache: cache.to_owned(),
        cache_boundary: boundary.to_owned(),
        unit: unit.to_owned(),
        case_blake3: digest(case)?,
        outcome: Outcome::Unverified,
        detail: String::new(),
        samples: vec![],
        distributions: BTreeMap::new(),
        repeated_workload: None,
        target: None,
    })
}

fn capture_identity(
    session: &mut Session,
    label: &str,
    program: &str,
    arguments: &[&str],
) -> Result<serde_json::Value> {
    let mut command = Command::new(program);
    command.args(arguments);
    match session.run(label, &mut command) {
        Ok(process) => {
            let path = compiler_lab::validation::find_tool(program)
                .ok()
                .and_then(|path| std::path::absolute(path).ok());
            let hash = path
                .as_ref()
                .and_then(|path| compiler_lab::validation::hash_file(path).ok());
            Ok(serde_json::json!({
                "outcome": Outcome::from_process(&process),
                "program": program, "path": path, "blake3": hash,
                "arguments": arguments, "process": process
            }))
        }
        Err(error) => Ok(
            serde_json::json!({"outcome": Outcome::from_error(&error), "detail": format!("{error:#}")}),
        ),
    }
}

fn linux_cpu_identity(cpuinfo: &str) -> Result<String> {
    let mut arm = [None; 5];
    for (name, value) in cpuinfo.lines().filter_map(|line| line.split_once(':')) {
        let (name, value) = (name.trim(), value.trim());
        if value.is_empty() {
            continue;
        }
        let index = match name {
            "model name" | "Hardware" | "Processor" => return Ok(value.to_owned()),
            "CPU implementer" => 0,
            "CPU architecture" => 1,
            "CPU variant" => 2,
            "CPU part" => 3,
            "CPU revision" => 4,
            _ => continue,
        };
        arm[index].get_or_insert(value);
    }
    let [
        Some(implementer),
        Some(architecture),
        Some(variant),
        Some(part),
        Some(revision),
    ] = arm
    else {
        bail!("The CPU identity is incomplete");
    };
    Ok(format!(
        "CPU implementer={implementer}, CPU architecture={architecture}, \
         CPU variant={variant}, CPU part={part}, CPU revision={revision}"
    ))
}

fn metadata(
    session: &mut Session,
    configuration: serde_json::Value,
    options: &Options,
) -> Result<Report> {
    let start = Instant::now();
    let mut revision = Command::new("git");
    revision.args(["rev-parse", "HEAD"]);
    let revision = session.run("benchmark-revision", &mut revision)?;
    ensure!(
        revision.status == ProcessStatus::Success,
        "The source commit probe ended with the {} status",
        revision.status.label()
    );
    let mut dirty = Command::new("git");
    dirty.args(["status", "--porcelain", "--untracked-files=normal"]);
    let dirty = session.run("benchmark-source-state", &mut dirty)?;
    ensure!(
        dirty.status == ProcessStatus::Success,
        "The source state probe ended with the {} status",
        dirty.status.label()
    );
    let mut platform = Command::new("uname");
    platform.args(["-srv"]);
    let platform = session.run("benchmark-platform", &mut platform)?;
    ensure!(
        platform.status == ProcessStatus::Success,
        "The host version probe ended with the {} status",
        platform.status.label()
    );
    let cpu = if cfg!(target_os = "macos") {
        // A restricted PATH still holds the system CPU probe at its fixed location.
        let program = match Path::new("/usr/sbin/sysctl").exists() {
            true => "/usr/sbin/sysctl",
            false => "sysctl",
        };
        let mut cpu = Command::new(program);
        cpu.args(["-n", "machdep.cpu.brand_string"]);
        let cpu = session.run("benchmark-cpu", &mut cpu)?;
        ensure!(
            cpu.status == ProcessStatus::Success,
            "The CPU identity probe ended with the {} status",
            cpu.status.label()
        );
        cpu.stdout.trim().to_owned()
    } else {
        linux_cpu_identity(&fs::read_to_string("/proc/cpuinfo")?)?
    };
    let mut identities = BTreeMap::new();
    identities.insert("cargo-lock".to_owned(), serde_json::json!({"blake3": blake3::hash(include_bytes!("../Cargo.lock")).to_hex().to_string()}));
    identities.insert(
        "cranelift".to_owned(),
        serde_json::json!({"version": cranelift_codegen::VERSION}),
    );
    identities.insert(
        "wasmtime".to_owned(),
        serde_json::json!({"version": wasm::WASMTIME_VERSION}),
    );
    identities.insert(
        "c-compiler".to_owned(),
        capture_identity(
            session,
            "benchmark-c-compiler",
            &options.c_compiler,
            &["--version"],
        )?,
    );
    let lanes = options.lanes();
    for (selected, name, program, flags) in [
        (
            lanes.includes_cpp(),
            "cpp-compiler",
            &options.cpp_compiler,
            &["--version"][..],
        ),
        (
            lanes.includes_zig(),
            "zig-compiler",
            &options.zig_compiler,
            &["version"][..],
        ),
        (
            lanes.includes_go(),
            "go-compiler",
            &options.go_compiler,
            &["version"][..],
        ),
        (
            lanes.includes_java(),
            "javac",
            &options.javac,
            &["-version"][..],
        ),
        (
            lanes.includes_ocaml(),
            "ocaml-compiler",
            &options.ocaml_compiler,
            &["-version"][..],
        ),
        (
            lanes.includes_haskell(),
            "haskell-compiler",
            &options.haskell_compiler,
            &["--version"][..],
        ),
        (
            lanes.includes_javascript(),
            "node",
            &options.node,
            &["--version"][..],
        ),
        (
            lanes.includes_swift(),
            "swift-compiler",
            &options.swift_compiler,
            &["--version"][..],
        ),
        (
            lanes.includes_kotlin(),
            "kotlin-compiler",
            &options.kotlin_compiler,
            &["-version"][..],
        ),
        (
            lanes.includes_kotlin() || lanes.includes_java(),
            "java",
            &options.java,
            &["-version"][..],
        ),
    ] {
        if selected {
            identities.insert(
                name.to_owned(),
                capture_identity(session, &format!("benchmark-{name}"), program, flags)?,
            );
        }
    }
    if options.compiler_matrix {
        for (cpp, selected, program) in [
            (false, lanes.includes_c(), &options.c_compiler),
            (true, lanes.includes_cpp(), &options.cpp_compiler),
        ] {
            if !selected {
                continue;
            }
            for compiler in c_compilers(program, cpp, true, &options.zig_compiler) {
                let language = if cpp { "cpp" } else { "c" };
                let name = format!("{language}-{}", compiler.name);
                let mut arguments: Vec<_> = compiler.arguments.iter().map(String::as_str).collect();
                arguments.push("--version");
                identities.insert(
                    name.clone(),
                    capture_identity(
                        session,
                        &format!("benchmark-{name}"),
                        &compiler.program,
                        &arguments,
                    )?,
                );
            }
        }
    }
    if lanes.includes_rust() {
        let name = configuration["toolchain"]
            .as_str()
            .context("The toolchain setting is absent")?;
        use compiler_lab::rust_backend::driver_executable;
        let identity = match Toolchain::resolve_with(session, name, driver_executable) {
            Ok(toolchain) => serde_json::json!({"outcome": Outcome::Pass, "toolchain": toolchain}),
            Err(error) => {
                serde_json::json!({"outcome": Outcome::from_error(&error), "detail": format!("{error:#}")})
            }
        };
        identities.insert("rust".to_owned(), identity);
        let plugins = options.rust_backend.iter().filter_map(|candidate| {
            let (plugin, _) = candidate.backend().daemon_tools()?;
            Some((plugin, plugin))
        });
        for (role, program) in std::iter::once(("cargo-launcher", "cargo")).chain(plugins) {
            let path = driver_executable(program).ok();
            let hash = path
                .as_ref()
                .and_then(|p| compiler_lab::validation::hash_file(p).ok());
            identities.insert(
                role.to_owned(),
                serde_json::json!({"path": path, "blake3": hash}),
            );
        }
    }
    Ok(Report {
        schema: SCHEMA,
        kind: "compiler-lab-benchmark".to_owned(),
        commit: revision.stdout.trim().to_owned(),
        dirty: !dirty.stdout.is_empty(),
        binary_blake3: compiler_lab::validation::hash_file(&std::env::current_exe()?)?,
        debug_assertions: cfg!(debug_assertions),
        dependency_lock_blake3: blake3::hash(include_bytes!("../Cargo.lock"))
            .to_hex()
            .to_string(),
        host: Host {
            os: std::env::consts::OS.to_owned(),
            architecture: std::env::consts::ARCH.to_owned(),
            cpu,
            logical_cpus: std::thread::available_parallelism()?.get(),
            os_version: platform.stdout.trim().to_owned(),
        },
        configuration,
        identities,
        campaign_setup_ns: elapsed(start),
        rows: vec![],
        comparison: None,
        outcome: Outcome::Unverified,
        detail: String::new(),
    })
}

/// A partial input cycle would compare unequal invocation counts.
fn check_invocation_cycles(sizes: &[u32], seeds: &[u64], invocations: u32) -> Result<()> {
    for &size in sizes {
        for &seed in seeds {
            let pairs = generate(seed, size as usize).inputs.len();
            ensure!(
                (invocations as usize).is_multiple_of(pairs),
                "The invocation count must contain complete input cycles. {invocations} does not divide the {pairs} input pairs of size {size} seed {seed}"
            );
        }
    }
    Ok(())
}

pub fn run(options: Options) -> Result<bool> {
    ensure!(!options.sizes.is_empty(), "The request names no case size");
    ensure!(
        options.sizes.iter().all(|size| (3..=256u32).contains(size)),
        "The case size {} is outside 3 through 256",
        options
            .sizes
            .iter()
            .find(|size| !(3..=256u32).contains(*size))
            .copied()
            .unwrap_or_default()
    );
    ensure!(
        !options.seeds.is_empty() && !options.cache.is_empty(),
        "Seeds and cache scenarios must not be empty"
    );
    ensure!(
        options.sizes.iter().copied().collect::<BTreeSet<_>>().len() == options.sizes.len(),
        "Case sizes must not repeat"
    );
    ensure!(
        options.seeds.iter().copied().collect::<BTreeSet<_>>().len() == options.seeds.len(),
        "Seeds must not repeat"
    );
    ensure!(
        options
            .cache
            .iter()
            .map(|cache| *cache as u8)
            .collect::<BTreeSet<_>>()
            .len()
            == options.cache.len(),
        "Cache scenarios must not repeat"
    );
    ensure!(!options.lane.is_empty(), "Lanes must not be empty");
    ensure!(
        options
            .lane
            .iter()
            .enumerate()
            .all(|(index, lane)| !options.lane[..index].contains(lane)),
        "Lanes must not repeat"
    );
    let lanes = options.lanes();
    validate_clif_profiles(lanes, &options.clif_profile)?;
    ensure!(
        !options.compiler_matrix || lanes.includes_c() || lanes.includes_cpp(),
        "The compiler matrix needs a C or C++ lane"
    );
    ensure!(
        !options.c_native || lanes.includes_c() || lanes.includes_cpp(),
        "--c-native needs a C or C++ lane"
    );
    if options.frontend_jobs.is_some() {
        ensure!(lanes.includes_rust(), "Frontend jobs need the Rust lane");
        ensure!(
            options.common.toolchain.starts_with("nightly"),
            "Frontend jobs need a nightly toolchain"
        );
    }
    ensure!(
        lanes.includes_rust()
            || (options.rust_backend.is_empty() && options.common.toolchain == "1.99.0"),
        "Rust candidates need a Rust lane"
    );
    for (in_lane, value, default, message) in [
        (
            lanes.includes_c() || lanes.includes_cpp() || lanes.includes_zig(),
            &options.c_compiler,
            "cc",
            "--c-compiler needs a lane that generates C",
        ),
        (
            lanes.includes_cpp(),
            &options.cpp_compiler,
            "c++",
            "--cpp-compiler needs a C++ lane",
        ),
        (
            lanes.includes_zig(),
            &options.zig_compiler,
            "zig",
            "--zig-compiler needs a Zig lane",
        ),
        (
            lanes.includes_go(),
            &options.go_compiler,
            "go",
            "--go-compiler needs a Go lane",
        ),
        (
            lanes.includes_java(),
            &options.javac,
            "javac",
            "--javac needs a Java lane",
        ),
        (
            lanes.includes_java() || lanes.includes_kotlin(),
            &options.java,
            "java",
            "--java needs a Java or Kotlin lane",
        ),
        (
            lanes.includes_ocaml(),
            &options.ocaml_compiler,
            "ocamlopt",
            "--ocaml-compiler needs an OCaml, Rocq, or F* lane",
        ),
        (
            lanes.includes_haskell(),
            &options.haskell_compiler,
            "ghc",
            "--haskell-compiler needs a Haskell lane",
        ),
        (
            lanes.includes_javascript(),
            &options.node,
            "node",
            "--node needs a JavaScript lane",
        ),
        (
            lanes.includes_swift(),
            &options.swift_compiler,
            "swiftc",
            "--swift-compiler needs a Swift lane",
        ),
        (
            lanes.includes_kotlin(),
            &options.kotlin_compiler,
            "kotlinc",
            "--kotlin-compiler needs a Kotlin lane",
        ),
    ] {
        ensure!(in_lane || value.is_empty() || value == default, "{message}");
    }
    ensure!(
        options
            .rust_backend
            .iter()
            .map(|backend| *backend as u8)
            .collect::<BTreeSet<_>>()
            .len()
            == options.rust_backend.len(),
        "Rust backends must not repeat"
    );
    ensure!(
        options.rust_backend.is_empty() || lanes.includes_rust(),
        "Rust candidates need the Rust lane"
    );
    ensure!(
        !lanes.has_proof_or_extraction_lane(),
        "Proof and extraction lanes use run and replay, not the compiler benchmark"
    );
    ensure!(
        options.wasm_invocations.is_none()
            || (lanes.is_only_wasm() && options.group == Group::Compilers),
        "Repeated Wasm calls need --lane wasm and --group compilers"
    );
    ensure!(
        options.wasm_invocations.is_some()
            || options.wasm_instance_policy == InstancePolicy::RetainedInstance,
        "The instance policy needs an invocation count"
    );
    if let Some(invocations) = options.wasm_invocations {
        check_invocation_cycles(&options.sizes, &options.seeds, invocations)?;
    }
    let codegen = options.codegen.clone().config()?;
    let configuration = serde_json::json!({
        "group": options.group, "lane": lanes.to_json_value(), "sizes": options.sizes,
        "seeds": options.seeds, "warmup": options.warmup, "samples": options.samples,
        "iterations": options.iterations, "cache": options.cache,
        "clif_profiles": options.clif_profile,
        "clif_compilation_timer": "Checked compilation includes checker and evidence capture. Ordinary compilation does not capture evidence.",
        "clif_evidence_timer": "Evidence validation, persistence, and other sample work outside compilation and execution",
        "rust_backends": options.rust_backend, "codegen": codegen,
        "frontend_jobs": options.frontend_jobs,
        "c_compiler": options.c_compiler, "toolchain": options.common.toolchain,
        "cpp_compiler": options.cpp_compiler, "zig_compiler": options.zig_compiler,
        "go_compiler": options.go_compiler, "javac": options.javac,
        "ocaml_compiler": options.ocaml_compiler, "haskell_compiler": options.haskell_compiler,
        "node": options.node,
        "compiler_matrix": options.compiler_matrix,
        "c_native": options.c_native,
        "swift_compiler": options.swift_compiler,
        "kotlin_compiler": options.kotlin_compiler, "java": options.java,
        "timeout_ms": options.common.timeout_ms,
        "wasm_invocations": options.wasm_invocations,
        "wasm_instance_policy": options.wasm_instance_policy,
        "component_timer": "Instant wall time with black_box inputs and outputs",
        "compiler_timer": "Worker phase timers and controlled process wall time",
        "cold_cache": "Fresh worker, compiler setup, and private target directory for every sample. OS and filesystem caches remain unchanged.",
        "warm_cache": "One worker retains prepared state. Rust retains Cargo targets. C, Swift, and Kotlin recompile. Kotlin uses a fresh interpreter-only JVM. Wasm retains its engine. CLIF recompiles.",
    });
    let mut session = options.common.session()?;
    session.check_storage()?;
    session.write("request.json", &configuration)?;
    let mut report = metadata(&mut session, configuration, &options)?;
    if let Some(path) = &options.baseline
        && let Err(error) = read_baseline(path)
    {
        // Read the baseline first, so a wrong path fails before the measurement.
        report.outcome = Outcome::HarnessError;
        report.detail =
            compiler_lab::validation::sentence(format!("Baseline comparison failed: {error:#}"));
        return session.finish(&report, false);
    }
    let result = campaign(&options, &codegen, &mut session, &mut report);
    if let Err(error) = result {
        report.outcome = Outcome::from_error(&error);
        report.detail = format!("{error:#}");
    } else {
        report.outcome = selection_outcome(&report.rows);
        report.detail = selection_detail(&report.rows);
    }
    if let Some(path) = &options.baseline {
        match compare(&report, path, options.allow_cross_compiler) {
            Ok(comparison) => {
                if !comparison.compatible && report.outcome == Outcome::Pass {
                    report.outcome = Outcome::Unverified;
                    report.detail = format!(
                        "The baseline comparison is incompatible. {}.",
                        comparison
                            .reasons
                            .iter()
                            .map(|reason| reason.trim().trim_end_matches('.'))
                            .collect::<Vec<_>>()
                            .join(". ")
                    );
                }
                report.comparison = Some(comparison);
            }
            Err(error) => {
                report.outcome = Outcome::HarnessError;
                report.detail = compiler_lab::validation::sentence(format!(
                    "Baseline comparison failed: {error:#}"
                ));
            }
        }
    }
    for row in &report.rows {
        if let Some(total) = row.distributions.get("total") {
            crate::output::line(format_args!(
                "{}: p50 {:.0} ns/{}, p99 {:.0} ns/{}",
                row.key, total.p50_ns, row.unit, total.p99_ns, row.unit
            ));
        } else if row.detail.trim().is_empty() {
            crate::output::line(format_args!("{} ({})", row.key, row.outcome.label()));
        } else {
            crate::output::line(format_args!(
                "{} ({}). {}",
                row.key,
                row.outcome.label(),
                row.detail.trim()
            ));
        }
    }
    let passed = report.outcome == Outcome::Pass;
    session.finish(&report, passed)
}

/// An empty selection is not a pass, and one failure kind keeps its own name.
fn selection_outcome(rows: &[Row]) -> Outcome {
    if rows.is_empty() {
        return Outcome::Unverified;
    }
    if rows.iter().all(|row| row.outcome == Outcome::Pass) {
        return Outcome::Pass;
    }
    let failed = rows
        .iter()
        .filter(|row| row.outcome != Outcome::Pass)
        .map(|row| row.outcome)
        .collect::<Vec<_>>();
    match failed.split_first() {
        Some((first, rest)) if rest.iter().all(|outcome| outcome == first) => *first,
        _ => Outcome::Fail,
    }
}

/// A selection detail names its absence or its row count.
fn selection_detail(rows: &[Row]) -> String {
    if rows.is_empty() {
        return compiler_lab::validation::sentence(
            "The request selected no latency row, so no sample exists".to_owned(),
        );
    }
    if rows.iter().all(|row| row.outcome == Outcome::Pass) {
        return pass_detail(rows.len());
    }
    let detail = match rows.iter().find(|row| row.outcome != Outcome::Pass) {
        Some(row) if row.detail.trim().is_empty() => {
            format!(
                "The first failing row is {} ({})",
                row.key,
                row.outcome.label()
            )
        }
        Some(row) => format!(
            "The first failing row is {} ({}). {}",
            row.key,
            row.outcome.label(),
            compiler_lab::validation::sentence(row.detail.trim().to_owned())
        ),
        None => "The benchmark recorded no failing row".to_owned(),
    };
    compiler_lab::validation::sentence(detail)
}

/// A benchmark pass names the rows that it measured.
fn pass_detail(rows: usize) -> String {
    if rows == 1 {
        "One latency row ran to completion, and its samples met the policy.".to_owned()
    } else {
        format!(
            "Every one of the {rows} latency rows ran to completion, and their samples met the policy."
        )
    }
}

fn campaign(
    options: &Options,
    codegen: &compiler_lab::codegen::CodegenConfig,
    session: &mut Session,
    report: &mut Report,
) -> Result<()> {
    let targets = targets(&options.selection());
    for &size in &options.sizes {
        for &seed in &options.seeds {
            let case = generate(seed, size as usize);
            let case_directory = session.root.join(format!("cases/size-{size}-seed-{seed}"));
            fs::create_dir_all(&case_directory)?;
            lab::write_json(&case_directory.join("case.json"), &case)?;
            if options.group != Group::Compilers {
                for component in [
                    "generation",
                    "reference",
                    "rust-emission",
                    "clif-emission",
                    "c-emission",
                    "swift-emission",
                    "kotlin-emission",
                    "wasm-emission",
                ] {
                    let mut row = row(
                        &case,
                        size,
                        "component",
                        component,
                        "not_applicable",
                        "Fixed input in one process. Warm-up samples precede measurements.",
                        if component == "reference" {
                            "input_pair"
                        } else {
                            "case"
                        },
                    )?;
                    for index in 0..options.warmup + options.samples {
                        session.check_storage()?;
                        let sample = component_sample(
                            &case,
                            component,
                            options.iterations,
                            index,
                            index < options.warmup,
                        );
                        match sample {
                            Ok(sample) => row.samples.push(sample),
                            Err(error) => {
                                let mut sample = Sample::new(
                                    index,
                                    index < options.warmup,
                                    u64::from(options.iterations),
                                );
                                sample.outcome = Outcome::from_error(&error);
                                sample.detail = format!("{error:#}");
                                row.samples.push(sample);
                                break;
                            }
                        }
                    }
                    summarize(&mut row, options.samples);
                    report.rows.push(row);
                    session.write("report.json", report)?;
                }
            }
            if options.group == Group::Components {
                continue;
            }
            for target in &targets {
                for &cache in &options.cache {
                    let boundary = match cache {
                        Cache::Cold => {
                            "Fresh worker and private compiler target for each sample. OS caches remain unchanged."
                        }
                        Cache::Warm => {
                            "One worker retains prepared state across warm-up and measured samples. Builder-specific cache effects remain explicit."
                        }
                    };
                    let mut row = row(
                        &case,
                        size,
                        "compiler",
                        &target.name(),
                        if cache == Cache::Cold { "cold" } else { "warm" },
                        boundary,
                        if options.wasm_invocations.is_some() {
                            "wasm_function_invocation"
                        } else {
                            "case"
                        },
                    )?;
                    row.target = Some(target.clone());
                    row.repeated_workload = options
                        .wasm_invocations
                        .map(|invocations| {
                            Ok::<_, anyhow::Error>(RepeatedWorkload {
                                schema: 1,
                                invocation_unit: "one generated(i64,i64) call".to_owned(),
                                invocations,
                                input_pairs: case.inputs.len(),
                                input_traversal:
                                    "Cycle case.inputs in order, starting at index zero per sample"
                                        .to_owned(),
                                module_lifetime: "One new compiled module per sample".to_owned(),
                                engine_lifetime: if cache == Cache::Cold {
                                    "One new engine per sample"
                                } else {
                                    "One engine per worker, shared by warm-up and measured samples"
                                }
                                .to_owned(),
                                instance_policy: options.wasm_instance_policy,
                                source_blake3: blake3::hash(&wasm::encode(&case)?)
                                    .to_hex()
                                    .to_string(),
                            })
                        })
                        .transpose()?;
                    let directory = session
                        .root
                        .join(format!("workloads/{:05}", report.rows.len()));
                    fs::create_dir_all(&directory)?;
                    let attempts = if cache == Cache::Cold {
                        options.warmup + options.samples
                    } else {
                        1
                    };
                    for attempt in 0..attempts {
                        session.check_storage()?;
                        let workspace = directory.join(format!("attempt-{attempt:05}"));
                        fs::create_dir(&workspace)?;
                        let request = WorkerRequest {
                            schema: SCHEMA,
                            root: session.root.clone(),
                            case: case.clone(),
                            target: target.clone(),
                            toolchain: options.common.toolchain.clone(),
                            codegen: codegen.clone(),
                            c_compiler: options.c_compiler.clone(),
                            cpp_compiler: options.cpp_compiler.clone(),
                            zig_compiler: options.zig_compiler.clone(),
                            go_compiler: options.go_compiler.clone(),
                            javac: options.javac.clone(),
                            ocaml_compiler: options.ocaml_compiler.clone(),
                            haskell_compiler: options.haskell_compiler.clone(),
                            node: options.node.clone(),
                            swift_compiler: options.swift_compiler.clone(),
                            kotlin_compiler: options.kotlin_compiler.clone(),
                            java: options.java.clone(),
                            timeout_ms: options.common.timeout_ms,
                            frontend_jobs: options.frontend_jobs,
                            limits: StorageLimits {
                                max_bytes: options
                                    .common
                                    .max_storage_mib
                                    .checked_mul(1024 * 1024)
                                    .context("The storage bound is too large")?,
                                min_free_bytes: options
                                    .common
                                    .min_free_mib
                                    .checked_mul(1024 * 1024)
                                    .context("The free-space bound is too large")?,
                            },
                            warmup: if cache == Cache::Cold {
                                0
                            } else {
                                options.warmup
                            },
                            samples: if cache == Cache::Cold {
                                1
                            } else {
                                options.samples
                            },
                            repeated_workload: row.repeated_workload.clone(),
                        };
                        let request_path = workspace.join("request.json");
                        let output_path = workspace.join("result.json");
                        lab::write_json(&request_path, &request)?;
                        let start = Instant::now();
                        let completion = if matches!(target, Target::Rust { .. } | Target::C { .. })
                        {
                            // Nested process groups must not sit below a killable worker.
                            worker(WorkerOptions {
                                request: request_path.clone(),
                                out: output_path.clone(),
                            })
                            .map(Completion::Inline)
                        } else {
                            let mut command = Command::new(std::env::current_exe()?);
                            command
                                .arg("__benchmark-worker")
                                .arg("--request")
                                .arg(&request_path)
                                .arg("--out")
                                .arg(&output_path);
                            session
                                .run(
                                    &format!("benchmark-{}-{attempt}", target.name()),
                                    &mut command,
                                )
                                .map(Completion::Process)
                        };
                        let process_wall_ns = elapsed(start);
                        let samples = read_worker(
                            &request,
                            &request_path,
                            &output_path,
                            completion,
                            process_wall_ns,
                        );
                        let mut samples = match samples {
                            Ok(samples) => samples,
                            Err(error) => {
                                let mut sample = Sample::new(
                                    attempt,
                                    cache == Cache::Cold && attempt < options.warmup,
                                    1,
                                );
                                sample.outcome = Outcome::from_error(&error);
                                sample.detail = format!("{error:#}");
                                sample.process_wall_ns = Some(process_wall_ns);
                                vec![sample]
                            }
                        };
                        if cache == Cache::Cold {
                            for sample in &mut samples {
                                sample.index = attempt;
                                sample.warmup = attempt < options.warmup;
                            }
                        }
                        let failed = samples.iter().any(|sample| sample.outcome != Outcome::Pass);
                        row.samples.extend(samples);
                        if failed {
                            break;
                        }
                    }
                    summarize(&mut row, options.samples);
                    report.rows.push(row);
                    session.write("report.json", report)?;
                }
            }
        }
    }
    Ok(())
}

enum Completion {
    Inline(bool),
    Process(ProcessOutput),
}

fn read_worker(
    request: &WorkerRequest,
    request_path: &Path,
    output: &Path,
    completion: Result<Completion>,
    process_wall_ns: u64,
) -> Result<Vec<Sample>> {
    let completed = match completion? {
        Completion::Inline(passed) => passed,
        Completion::Process(process) => {
            if matches!(
                process.status,
                ProcessStatus::Timeout | ProcessStatus::StorageLimit
            ) {
                let mut sample = Sample::new(0, false, 1);
                sample.outcome = Outcome::from_process(&process);
                sample.detail = "The benchmark worker did not complete".to_owned();
                sample.process_wall_ns = Some(process_wall_ns);
                return Ok(vec![sample]);
            }
            ensure!(
                matches!(process.exit_code, Some(0 | 1)),
                "The benchmark worker failed: {}",
                process.stderr
            );
            process.exit_code == Some(0)
        }
    };
    let bytes = fs::read(output).context("The benchmark worker omitted its report")?;
    ensure!(
        bytes.len() <= 32 * 1024 * 1024,
        "The worker report exceeds 32 MiB"
    );
    let mut report: WorkerReport = serde_json::from_slice(&bytes)?;
    ensure!(
        report.schema == SCHEMA
            && report.request_blake3 == compiler_lab::validation::hash_file(request_path)?
            && report.target == request.target.name(),
        "The benchmark worker identity differs"
    );
    ensure!(
        report.samples.len() == (request.warmup + request.samples) as usize
            || report
                .samples
                .last()
                .is_some_and(|sample| sample.outcome != Outcome::Pass),
        "The benchmark worker result is incomplete"
    );
    ensure!(
        completed
            == report
                .samples
                .iter()
                .all(|sample| sample.outcome == Outcome::Pass),
        "The worker process and report disagree"
    );
    if let Target::Clif {
        optimization,
        profile,
    } = &request.target
    {
        for sample in &report.samples {
            if sample.outcome == Outcome::Pass {
                validate_clif_sample(&request.case, optimization, *profile, sample)?;
            }
        }
    }
    // Worker wall time belongs to the whole batch, not to each warm sample.
    if request.warmup + request.samples == 1 {
        report.samples[0].process_wall_ns = Some(process_wall_ns);
    }
    Ok(report.samples)
}

fn outcome(run: &ProcessOutput) -> Outcome {
    Outcome::from_process(run)
}

fn output_values(process: &ProcessOutput, expected: &[u64]) -> Result<()> {
    ensure!(
        process.status == ProcessStatus::Success,
        "The compiled program failed"
    );
    let values = compiler_lab::source_backend::parse_values(&process.stdout, expected.len())?;
    ensure!(
        values == expected,
        "The compiled program differs from the reference"
    );
    Ok(())
}

pub fn worker(options: WorkerOptions) -> Result<bool> {
    let bytes = fs::read(&options.request).with_context(|| {
        format!(
            "Cannot read the worker request {}",
            options.request.display()
        )
    })?;
    ensure!(
        bytes.len() <= 1024 * 1024,
        "The worker request exceeds 1 MiB"
    );
    let request: WorkerRequest = serde_json::from_slice(&bytes)?;
    ensure!(
        request.schema == SCHEMA
            && request.samples > 0
            && request.samples <= 10000
            && request.warmup <= 100,
        "The benchmark worker bounds are invalid"
    );
    request.case.validate()?;
    if let Some(workload) = &request.repeated_workload {
        ensure!(
            matches!(request.target, Target::Wasm { .. })
                && workload.schema == 1
                && (1..=1_000_000).contains(&workload.invocations)
                && workload.input_pairs == request.case.inputs.len()
                && workload.source_blake3
                    == blake3::hash(&wasm::encode(&request.case)?)
                        .to_hex()
                        .to_string(),
            "The repeated workload identity is invalid"
        );
    }
    let workspace = options
        .out
        .parent()
        .context("The worker output has no parent")?;
    let budget = StorageBudget::new(&request.root, request.limits)?;
    let mut report = WorkerReport {
        schema: SCHEMA,
        request_blake3: blake3::hash(&bytes).to_hex().to_string(),
        target: request.target.name(),
        samples: vec![],
        processes: vec![],
        detail: String::new(),
    };
    let setup_start = Instant::now();
    let expected = request.case.expected();
    let mut rust_runner = None;
    let prepared = prepare_worker(&request, workspace, &budget, &mut rust_runner);
    let preparation_ns = elapsed(setup_start);
    match prepared {
        Ok(mut state) => {
            for index in 0..request.warmup + request.samples {
                let mut sample = Sample::new(
                    index,
                    index < request.warmup,
                    request
                        .repeated_workload
                        .as_ref()
                        .map_or(1, |workload| u64::from(workload.invocations)),
                );
                let start = Instant::now();
                let result = worker_sample(
                    &request,
                    workspace,
                    &budget,
                    &expected,
                    &mut state,
                    &mut report,
                    &mut sample,
                );
                sample.total_ns = elapsed(start);
                if index == 0 {
                    sample.setup_ns += preparation_ns;
                    sample.total_ns += preparation_ns;
                    if let Some(timing) = &mut sample.repeated_timing {
                        timing.engine_preparation_ns = preparation_ns;
                    }
                }
                let accounted = sample
                    .setup_ns
                    .saturating_add(sample.compilation_ns)
                    .saturating_add(sample.execution_ns);
                sample.evidence_ns = sample.total_ns.saturating_sub(accounted);
                match result {
                    Ok(()) => {
                        if sample.outcome == Outcome::Unverified {
                            sample.outcome = Outcome::Pass;
                        }
                    }
                    Err(error) => {
                        sample.outcome =
                            if matches!(sample.outcome, Outcome::Pass | Outcome::Unverified)
                                && sample.compilation_evidence.is_none()
                            {
                                Outcome::from_error(&error)
                            } else {
                                sample.outcome
                            };
                        sample.detail = format!("{error:#}");
                    }
                }
                let failed = sample.outcome != Outcome::Pass;
                report.samples.push(sample);
                lab::write_json(&options.out, &report)?;
                if failed {
                    break;
                }
            }
            if let State::Rust(runner) = &mut state {
                runner.cleanup_targets()?;
            }
        }
        Err(error) => {
            let mut sample = Sample::new(0, request.warmup > 0, 1);
            sample.setup_ns = preparation_ns;
            sample.total_ns = preparation_ns;
            sample.outcome = Outcome::from_error(&error);
            sample.detail = format!("{error:#}");
            report.samples.push(sample);
        }
    }
    let passed = report.samples.len() == (request.samples + request.warmup) as usize
        && report
            .samples
            .iter()
            .all(|sample| sample.outcome == Outcome::Pass);
    lab::write_json(&options.out, &report)?;
    Ok(passed)
}

enum State<'a> {
    Rust(&'a mut RustRunner),
    C,
    Source,
    Clif,
    Wasm(wasmtime::Engine, Vec<u8>),
}

fn preserve_source(root: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    fs::write(root.join(name), bytes)?;
    lab::write_json(
        &root.join("source-identity.json"),
        &serde_json::json!({
            "path": name,
            "bytes": bytes.len(),
            "blake3": blake3::hash(bytes).to_hex().to_string(),
        }),
    )
}

fn prepare_worker<'a>(
    request: &WorkerRequest,
    workspace: &Path,
    budget: &StorageBudget,
    rust_runner: &'a mut Option<RustRunner>,
) -> Result<State<'a>> {
    fs::create_dir(workspace.join("source"))?;
    let source = workspace.join("source");
    match &request.target {
        Target::Rust { optimization, .. } => {
            fs::create_dir(source.join("src"))?;
            fs::write(source.join("src/main.rs"), request.case.to_rust())?;
            fs::write(
                source.join("Cargo.toml"),
                format!(
                    "[package]\nname = \"compiler-lab-benchmark-case\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n\n[profile.dev]\nopt-level = {optimization}\ndebug = 0\nincremental = false\ncodegen-units = 1\noverflow-checks = false\n"
                ),
            )?;
            fs::write(
                source.join("Cargo.lock"),
                "version = 4\n\n[[package]]\nname = \"compiler-lab-benchmark-case\"\nversion = \"0.0.0\"\n",
            )?;
            let mut runner = RustRunner::new(
                workspace,
                &request.toolchain,
                Duration::from_millis(request.timeout_ms),
            )?;
            runner.set_storage_budget(budget.clone());
            runner.set_codegen_config(request.codegen.clone());
            runner.set_frontend_jobs(request.frontend_jobs);
            Ok(State::Rust(rust_runner.insert(runner)))
        }
        Target::C { .. } => {
            preserve_source(&source, "case.c", request.case.to_c().as_bytes())?;
            Ok(State::C)
        }
        Target::Cpp { .. } => {
            preserve_source(&source, "case.cpp", request.case.to_cpp().as_bytes())?;
            Ok(State::C)
        }
        Target::Source { language, .. } => {
            preserve_source(
                &source,
                language.source_name(),
                language.source(&request.case).as_bytes(),
            )?;
            Ok(State::Source)
        }
        Target::Clif { .. } => Ok(State::Clif),
        Target::Wasm { strategy } => {
            let mut config = wasmtime::Config::new();
            config.strategy(match strategy.as_str() {
                "cranelift" => wasmtime::Strategy::Cranelift,
                "winch" => wasmtime::Strategy::Winch,
                _ => bail!("Unsupported Wasmtime strategy"),
            });
            let engine = wasmtime::Engine::new(&config)
                .map_err(|error| anyhow::Error::from_boxed(error.into_boxed_dyn_error()))?;
            let bytes = wasm::encode(&request.case)?;
            fs::write(source.join("case.wasm"), &bytes)?;
            Ok(State::Wasm(engine, bytes))
        }
    }
}

struct WasmInstance {
    store: wasmtime::Store<()>,
    function: wasmtime::TypedFunc<(i64, i64), i64>,
    memory: Option<wasmtime::Memory>,
}

impl WasmInstance {
    fn append_call(&mut self, case: &Case, x: u64, y: u64, values: &mut Vec<u64>) -> Result<()> {
        values.push(black_box(
            self.function
                .call(&mut self.store, (x as i64, y as i64))
                .map_err(|error| anyhow::Error::from_boxed(error.into_boxed_dyn_error()))?
                as u64,
        ));
        if let Some(memory) = self.memory {
            wasm::append_wasmtime_output(case, memory, &self.store, values)?;
        }
        Ok(())
    }
}

fn wasm_instance(
    engine: &wasmtime::Engine,
    module: &wasmtime::Module,
    case: &Case,
) -> Result<WasmInstance> {
    let mut store = wasmtime::Store::new(engine, ());
    let instance = wasmtime::Instance::new(&mut store, module, &[])
        .map_err(|error| anyhow::Error::from_boxed(error.into_boxed_dyn_error()))?;
    let function = instance
        .get_typed_func::<(i64, i64), i64>(&mut store, "generated")
        .map_err(|error| anyhow::Error::from_boxed(error.into_boxed_dyn_error()))?;
    let memory = if case.buffers.is_some() {
        let memory = instance
            .get_memory(&mut store, "memory")
            .context("The buffered module does not export memory")?;
        wasm::initialize_wasmtime_buffers(case, memory, &mut store)?;
        Some(memory)
    } else {
        None
    };
    Ok(WasmInstance {
        store,
        function,
        memory,
    })
}

fn repeated_wasm_sample(
    workload: &RepeatedWorkload,
    case: &Case,
    expected: &[u64],
    engine: &wasmtime::Engine,
    module: &wasmtime::Module,
    sample: &mut Sample,
) -> Result<()> {
    let mut timing = RepeatedTiming::default();
    // Allocate evidence before execution. Check every return and output word afterward.
    let mut values = Vec::with_capacity(workload.invocations as usize * case.output_stride());
    match workload.instance_policy {
        InstancePolicy::RetainedInstance => {
            let start = Instant::now();
            let mut instance = wasm_instance(engine, module, case)?;
            timing.instantiation_ns = elapsed(start);
            timing.instances = 1;
            let start = Instant::now();
            for index in 0..workload.invocations as usize {
                let [x, y] = black_box(case.inputs[index % case.inputs.len()]);
                instance.append_call(case, x, y, &mut values)?;
            }
            sample.execution_ns = elapsed(start);
            let start = Instant::now();
            drop(instance);
            timing.instantiation_ns += elapsed(start);
        }
        InstancePolicy::RepeatedInstantiation => {
            for index in 0..workload.invocations as usize {
                let start = Instant::now();
                let mut instance = wasm_instance(engine, module, case)?;
                timing.instantiation_ns += elapsed(start);
                timing.instances += 1;
                let [x, y] = black_box(case.inputs[index % case.inputs.len()]);
                let start = Instant::now();
                instance.append_call(case, x, y, &mut values)?;
                sample.execution_ns += elapsed(start);
                let start = Instant::now();
                drop(instance);
                timing.instantiation_ns += elapsed(start);
            }
        }
    }
    timing.invocations = workload.invocations;
    sample.setup_ns = timing.instantiation_ns;
    sample.repeated_timing = Some(timing);
    ensure!(
        values
            .chunks_exact(case.output_stride())
            .enumerate()
            .all(|(index, words)| {
                let start = index % case.inputs.len() * case.output_stride();
                words == &expected[start..start + case.output_stride()]
            }),
        "A repeated Wasm result differs from the reference"
    );
    Ok(())
}

fn worker_sample(
    request: &WorkerRequest,
    workspace: &Path,
    budget: &StorageBudget,
    expected: &[u64],
    state: &mut State<'_>,
    report: &mut WorkerReport,
    sample: &mut Sample,
) -> Result<()> {
    budget.check()?;
    let source = workspace.join("source");
    match (&request.target, state) {
        (
            Target::Rust {
                backend,
                optimization,
            },
            State::Rust(runner),
        ) => {
            let run = runner.run_project(
                &source.join("Cargo.toml"),
                "compiler-lab-benchmark-case",
                *backend,
                *optimization,
                &[],
            )?;
            sample.phase_resolution_ns = 1_000_000;
            sample.compilation_ns = run.build.elapsed_ms.saturating_mul(1_000_000);
            if let Some(preparation) = run.preparation {
                let compilation_ns = preparation.build.elapsed_ms.saturating_mul(1_000_000);
                sample.compilation_ns = sample.compilation_ns.saturating_add(compilation_ns);
                sample.setup_ns = preparation.elapsed_ns.saturating_sub(compilation_ns);
                report.processes.push(preparation.build);
            }
            sample.outcome = outcome(&run.build);
            report.processes.push(run.build);
            ensure!(sample.outcome == Outcome::Pass, "The Rust build failed");
            ensure!(
                run.backend_verified,
                "The requested Rust backend has no execution evidence"
            );
            let execution = run.execution.context("The Rust execution is absent")?;
            sample.execution_ns = execution.elapsed_ms.saturating_mul(1_000_000);
            sample.outcome = outcome(&execution);
            let checked = output_values(&execution, expected);
            report.processes.push(execution);
            checked?;
        }
        (
            Target::C {
                compiler,
                optimization,
                native_arch,
            }
            | Target::Cpp {
                compiler,
                optimization,
                native_arch,
            },
            State::C,
        ) => {
            let cpp = matches!(request.target, Target::Cpp { .. });
            let binary = workspace.join("case-c");
            compiler_lab::source_backend::invalidate_artifact(&binary)?;
            let mut command = compiler.compile_command_with_native(
                cpp,
                *optimization,
                *native_arch,
                &source.join(if cpp { "case.cpp" } else { "case.c" }),
                &binary,
            );
            let start = Instant::now();
            let process = compiler_lab::process::run_command_with_budget(
                &mut command,
                Duration::from_millis(request.timeout_ms),
                budget,
            )?;
            sample.compilation_ns = elapsed(start);
            sample.outcome = outcome(&process);
            report.processes.push(process);
            ensure!(sample.outcome == Outcome::Pass, "The C build failed");
            if !compiler_lab::source_backend::executable_artifact(&binary) {
                sample.outcome = Outcome::Fail;
                bail!("The compiler exited successfully without an eligible artifact");
            }
            let start = Instant::now();
            let process = compiler_lab::process::run_command_with_budget(
                &mut Command::new(&binary),
                Duration::from_millis(request.timeout_ms),
                budget,
            )?;
            sample.execution_ns = elapsed(start);
            sample.outcome = outcome(&process);
            let checked = output_values(&process, expected);
            report.processes.push(process);
            checked?;
        }
        (
            Target::Source {
                language,
                optimized,
            },
            State::Source,
        ) => {
            let artifact = if language.runtime_only() {
                source.join(language.source_name())
            } else {
                workspace.join(language.artifact_name())
            };
            let timeout = Duration::from_millis(request.timeout_ms);
            if !language.runtime_only() {
                if *language == Language::Java {
                    fs::create_dir_all(&artifact)?;
                    compiler_lab::source_backend::invalidate_artifact(
                        &artifact.join("Case.class"),
                    )?;
                } else {
                    compiler_lab::source_backend::invalidate_artifact(&artifact)?;
                }
                let compiler = match language {
                    Language::Swift => &request.swift_compiler,
                    Language::Kotlin => &request.kotlin_compiler,
                    Language::Go => &request.go_compiler,
                    Language::Java => &request.javac,
                    Language::Zig => &request.zig_compiler,
                    Language::Ocaml => &request.ocaml_compiler,
                    Language::Haskell => &request.haskell_compiler,
                    Language::Javascript => &request.node,
                };
                let mut command = language.compile_command(
                    compiler,
                    *optimized,
                    &source.join(language.source_name()),
                    &artifact,
                );
                command.current_dir(workspace);
                let start = Instant::now();
                let process =
                    compiler_lab::process::run_command_with_budget(&mut command, timeout, budget)?;
                sample.compilation_ns = elapsed(start);
                sample.outcome = outcome(&process);
                report.processes.push(process);
                ensure!(sample.outcome == Outcome::Pass, "The source build failed");
                if !language.artifact_is_eligible(&artifact) {
                    sample.outcome = Outcome::Fail;
                    bail!("The compiler exited successfully without an eligible artifact");
                }
            }
            let runtime = if *language == Language::Javascript {
                &request.node
            } else {
                &request.java
            };
            let start = Instant::now();
            let process = compiler_lab::process::run_command_with_budget(
                &mut language.execution_command(runtime, &artifact, *optimized),
                timeout,
                budget,
            )?;
            sample.execution_ns = elapsed(start);
            sample.outcome = outcome(&process);
            let checked = output_values(&process, expected);
            report.processes.push(process);
            checked?;
        }
        (
            Target::Clif {
                optimization,
                profile,
            },
            State::Clif,
        ) => {
            clif_sample(
                &request.case,
                optimization,
                *profile,
                expected,
                workspace,
                sample,
            )?;
        }
        (Target::Wasm { .. }, State::Wasm(engine, bytes)) => {
            let start = Instant::now();
            let module = wasmtime::Module::from_binary(engine, bytes)
                .map_err(|error| anyhow::Error::from_boxed(error.into_boxed_dyn_error()))?;
            sample.compilation_ns = elapsed(start);
            if let Some(workload) = &request.repeated_workload {
                repeated_wasm_sample(workload, &request.case, expected, engine, &module, sample)?;
                sample.result_blake3 = Some(digest(&expected)?);
                return Ok(());
            }
            let start = Instant::now();
            let mut instance = wasm_instance(engine, &module, &request.case)?;
            sample.setup_ns = elapsed(start);
            let start = Instant::now();
            let mut values = Vec::with_capacity(request.case.output_word_count());
            for &[x, y] in &request.case.inputs {
                instance.append_call(&request.case, x, y, &mut values)?;
            }
            sample.execution_ns = elapsed(start);
            ensure!(
                values == expected,
                "The Wasm result differs from the reference"
            );
        }
        _ => bail!("The worker target and prepared state differ"),
    }
    sample.result_blake3 = Some(digest(&expected)?);
    Ok(())
}

fn retain_compilation_evidence(
    workspace: &Path,
    sample: &mut Sample,
    evidence: engine::CompilationEvidence,
) -> Result<()> {
    if let Some(instrumentation) = &mut sample.clif_instrumentation {
        instrumentation.effective = evidence.effective.clone();
    }
    sample.compilation_evidence = Some(evidence);
    let evidence = sample
        .compilation_evidence
        .as_ref()
        .expect("evidence exists");
    fs::write(
        workspace.join(format!("compilation-{:05}.clif", sample.index)),
        &evidence.clif,
    )?;
    lab::write_json(
        &workspace.join(format!("compilation-{:05}.json", sample.index)),
        evidence,
    )
}

fn clif_sample(
    case: &Case,
    optimization: &str,
    profile: engine::CompilationProfile,
    expected: &[u64],
    workspace: &Path,
    sample: &mut Sample,
) -> Result<()> {
    let mode = profile.mode(optimization)?;
    sample.clif_instrumentation = Some(ClifInstrumentation {
        requested: engine::NativeSettings {
            optimization: optimization.to_owned(),
            enable_verifier: true,
            regalloc_checker: profile.is_checked(),
        },
        effective: None,
        compilation_includes_evidence_capture: profile.is_checked(),
    });
    sample.native_execution = Some(engine::CheckStatus::NotReached);
    let start = Instant::now();
    let compiled = if profile.is_checked() {
        engine::NativeProgram::compile_with_evidence(case, mode)
            .map(|(program, evidence)| (program, Some(evidence)))
    } else {
        engine::NativeProgram::compile(case, mode).map(|program| (program, None))
    };
    sample.compilation_ns = elapsed(start);
    let (program, evidence) = match compiled {
        Ok(compiled) => compiled,
        Err(error) => {
            let outcome = Outcome::from_error(&error);
            sample.outcome = if outcome == Outcome::HarnessError {
                Outcome::Fail
            } else {
                outcome
            };
            if let Some(failure) = error.downcast_ref::<engine::CompilationFailure>() {
                if sample.outcome == Outcome::Fail
                    && failure.evidence.compilation == engine::CheckStatus::Unsupported
                {
                    sample.outcome = Outcome::Unsupported;
                } else if sample.outcome == Outcome::Fail
                    && failure.evidence.compilation == engine::CheckStatus::Exhausted
                {
                    sample.outcome = Outcome::Unverified;
                }
                retain_compilation_evidence(workspace, sample, failure.evidence.clone())
                    .with_context(|| {
                        format!("Cannot retain compilation evidence. Compiler error: {error:#}")
                    })?;
            }
            return Err(error);
        }
    };
    if let Some(evidence) = evidence {
        retain_compilation_evidence(workspace, sample, evidence)?;
        sample
            .compilation_evidence
            .as_ref()
            .expect("evidence exists")
            .validate_for_case(case, mode)?;
    }
    let start = Instant::now();
    let values = program.execute(case);
    sample.execution_ns = elapsed(start);
    if values != expected {
        sample.native_execution = Some(engine::CheckStatus::Fail);
        sample.outcome = Outcome::Fail;
        bail!("The native CLIF result differs from the reference");
    }
    sample.native_execution = Some(engine::CheckStatus::Pass);
    validate_clif_sample(case, optimization, profile, sample)
}

fn same_clif_settings(
    instrumentation: &ClifInstrumentation,
    evidence: &engine::CompilationEvidence,
) -> bool {
    let same = |left: &engine::NativeSettings, right: &engine::NativeSettings| {
        left.optimization == right.optimization
            && left.enable_verifier == right.enable_verifier
            && left.regalloc_checker == right.regalloc_checker
    };
    same(&instrumentation.requested, &evidence.requested)
        && match (&instrumentation.effective, &evidence.effective) {
            (Some(left), Some(right)) => same(left, right),
            (None, None) => true,
            _ => false,
        }
}

fn validate_clif_sample(
    case: &Case,
    optimization: &str,
    profile: engine::CompilationProfile,
    sample: &Sample,
) -> Result<()> {
    ensure!(
        sample.native_execution == Some(engine::CheckStatus::Pass),
        "The native execution has no agreement evidence"
    );
    let instrumentation = sample
        .clif_instrumentation
        .as_ref()
        .context("The CLIF instrumentation is absent")?;
    ensure!(
        instrumentation.requested.optimization == optimization
            && instrumentation.requested.enable_verifier
            && instrumentation.requested.regalloc_checker == profile.is_checked()
            && instrumentation.compilation_includes_evidence_capture == profile.is_checked(),
        "The CLIF instrumentation differs from the requested profile"
    );
    if profile.is_checked() {
        let evidence = sample
            .compilation_evidence
            .as_ref()
            .context("The checked compilation evidence is absent")?;
        evidence.validate_for_case(case, profile.mode(optimization)?)?;
        ensure!(
            evidence.compilation == engine::CheckStatus::Pass
                && evidence.ir_verification == engine::CheckStatus::Pass
                && evidence.allocation_checking == engine::CheckStatus::Pass
                && same_clif_settings(instrumentation, evidence),
            "The checked compilation has no valid checker acceptance"
        );
    } else {
        ensure!(
            sample.compilation_evidence.is_none() && instrumentation.effective.is_none(),
            "The ordinary sample includes unexpected evidence capture"
        );
    }
    Ok(())
}

fn compatible_compilation(before: &Row, after: &Row) -> Result<()> {
    ensure!(
        before.backend == after.backend,
        "The backend identity is {}, not {}",
        before.backend,
        after.backend
    );
    for row in [before, after] {
        if let Some(target) = &row.target {
            ensure!(
                target.name() == row.backend,
                "The target identity {} is not the row identity {}",
                target.name(),
                row.backend
            );
        }
    }
    if let (Some(before), Some(after)) = (&before.target, &after.target) {
        // The row name already binds the C-family language, matrix entry and optimization.
        // Compare the program by its recorded executable below, not its lookup name.
        let same = match (before, after) {
            (
                Target::C {
                    compiler: a,
                    optimization: opt_a,
                    native_arch: nat_a,
                },
                Target::C {
                    compiler: b,
                    optimization: opt_b,
                    native_arch: nat_b,
                },
            )
            | (
                Target::Cpp {
                    compiler: a,
                    optimization: opt_a,
                    native_arch: nat_a,
                },
                Target::Cpp {
                    compiler: b,
                    optimization: opt_b,
                    native_arch: nat_b,
                },
            ) => a.arguments == b.arguments && opt_a == opt_b && nat_a == nat_b,
            _ => digest(before)? == digest(after)?,
        };
        ensure!(same, "The compiler target differs");
    } else if let Some(target) = before.target.as_ref().or(after.target.as_ref())
        && !matches!(target, Target::Wasm { .. } | Target::Clif { .. })
    {
        bail!("One report has no external compiler target");
    }
    if !before.backend.starts_with("clif-") {
        return Ok(());
    }
    let checked = before.backend.starts_with("clif-checked-");
    if !checked {
        for sample in before.samples.iter().chain(&after.samples) {
            ensure!(
                sample.compilation_evidence.is_none()
                    && sample
                        .clif_instrumentation
                        .as_ref()
                        .is_none_or(|instrumentation| {
                            !instrumentation.compilation_includes_evidence_capture
                                && !instrumentation.requested.regalloc_checker
                                && instrumentation.effective.is_none()
                        }),
                "An ordinary row includes checked instrumentation"
            );
        }
        return Ok(());
    }
    let reference = before
        .samples
        .first()
        .and_then(|sample| sample.compilation_evidence.as_ref())
        .context("The original checked compilation evidence is absent")?;
    for row in [before, after] {
        let Some(Target::Clif {
            optimization,
            profile,
        }) = &row.target
        else {
            bail!("The checked target identity is absent");
        };
        ensure!(
            profile.is_checked(),
            "The checked row selects an ordinary target"
        );
        ensure!(!row.samples.is_empty(), "The checked row has no samples");
        for sample in &row.samples {
            let evidence = sample
                .compilation_evidence
                .as_ref()
                .context("The checked sample evidence is absent")?;
            let instrumentation = sample
                .clif_instrumentation
                .as_ref()
                .context("The checked sample instrumentation is absent")?;
            ensure!(
                evidence.profile == *profile
                    && evidence.optimization == *optimization
                    && evidence.case_blake3.as_deref() == Some(row.case_blake3.as_str())
                    && evidence.subject_kind == "case"
                    && evidence.schema == 1
                    && evidence.clif_blake3
                        == blake3::hash(evidence.clif.as_bytes()).to_hex().as_str()
                    && evidence.compilation == engine::CheckStatus::Pass
                    && evidence.ir_verification == engine::CheckStatus::Pass
                    && evidence.allocation_checking == engine::CheckStatus::Pass
                    && (sample.outcome != Outcome::Pass
                        || sample.native_execution == Some(engine::CheckStatus::Pass))
                    && instrumentation.compilation_includes_evidence_capture
                    && instrumentation.requested.regalloc_checker
                    && instrumentation.requested.enable_verifier
                    && instrumentation.requested.optimization == *optimization
                    && instrumentation.effective.as_ref().is_some_and(|effective| {
                        effective.regalloc_checker
                            && effective.enable_verifier
                            && effective.optimization == *optimization
                    })
                    && same_clif_settings(instrumentation, evidence),
                "The checked sample has no bound checker and execution acceptance"
            );
            reference.compatible_with(evidence)?;
        }
    }
    Ok(())
}

fn host_identity(host: &Host) -> String {
    format!(
        "{} {} with {} CPUs on {} {}",
        host.architecture, host.cpu, host.logical_cpus, host.os, host.os_version
    )
}

/// Read a baseline report, and name an absent or malformed file.
fn read_baseline(path: &Path) -> Result<(Report, String)> {
    // The length check runs before the read, so a huge baseline never enters memory.
    let length = fs::metadata(path)
        .map_err(|error| {
            compiler_lab::process::map_not_found(
                error,
                || {
                    format!(
                        "The baseline report is absent at {}. Name its report.json file, not its directory",
                        path.display()
                    )
                },
                || {
                    format!(
                        "The baseline report is unreadable at {}. Name its report.json file, not its directory",
                        path.display()
                    )
                },
            )
        })?
        .len();
    ensure!(
        length <= 128 * 1024 * 1024,
        "The baseline at {} exceeds 128 MiB",
        path.display()
    );
    let bytes = fs::read(path).with_context(|| {
        format!(
            "The baseline report is unreadable at {}. Name its report.json file, not its directory",
            path.display()
        )
    })?;
    ensure!(
        bytes.len() <= 128 * 1024 * 1024,
        "The baseline at {} exceeds 128 MiB",
        path.display()
    );
    let baseline: Report = serde_json::from_slice(&bytes)
        .with_context(|| format!("The baseline report does not decode at {}", path.display()))?;
    ensure!(
        baseline.schema == SCHEMA,
        "The baseline schema at {} is {}, not {SCHEMA}",
        path.display(),
        baseline.schema
    );
    ensure!(
        baseline.kind == "compiler-lab-benchmark",
        "The baseline kind at {} is {}, not compiler-lab-benchmark",
        path.display(),
        baseline.kind
    );
    let baseline_blake3 = blake3::hash(&bytes).to_hex().to_string();
    Ok((baseline, baseline_blake3))
}

fn compare(current: &Report, path: &Path, allow_cross_compiler: bool) -> Result<Comparison> {
    let (baseline, baseline_blake3) = read_baseline(path)?;
    let mut reasons = vec![];
    if baseline.host != current.host {
        reasons.push(format!(
            "The baseline host is {}, not {}",
            host_identity(&baseline.host),
            host_identity(&current.host)
        ));
    }
    if baseline.debug_assertions != current.debug_assertions {
        reasons.push(format!(
            "The baseline executable profile has debug assertions {}, not {}",
            baseline.debug_assertions, current.debug_assertions
        ));
    }
    let profiles = |configuration: &serde_json::Value| {
        configuration
            .get("clif_profiles")
            .cloned()
            .unwrap_or_else(|| serde_json::json!(["ordinary"]))
    };
    if profiles(&baseline.configuration) != profiles(&current.configuration) {
        reasons.push(format!(
            "The baseline CLIF profile selection is {}, not {}",
            profiles(&baseline.configuration),
            profiles(&current.configuration)
        ));
    }
    let c_native = |configuration: &serde_json::Value| {
        configuration
            .get("c_native")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    };
    if c_native(&baseline.configuration) != c_native(&current.configuration) {
        reasons.push(format!(
            "The c_native setting is {}, not {}",
            c_native(&baseline.configuration),
            c_native(&current.configuration)
        ));
    }
    for field in [
        "iterations",
        "group",
        "lane",
        "cache",
        "warmup",
        "samples",
        "toolchain",
        "codegen",
        "rust_backends",
        "frontend_jobs",
        "wasm_invocations",
        "wasm_instance_policy",
    ] {
        if baseline.configuration[field] != current.configuration[field] {
            reasons.push(format!(
                "The {field} setting is {}, not {}",
                baseline.configuration[field], current.configuration[field]
            ));
        }
    }
    let previous: BTreeMap<_, _> = baseline
        .rows
        .iter()
        .map(|row| (row.key.as_str(), row))
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    if let Some(repeated) = baseline
        .rows
        .iter()
        .map(|row| row.key.as_str())
        .find(|key| !seen.insert(*key))
    {
        anyhow::bail!("The baseline repeats the workload {repeated}");
    }
    let present: BTreeMap<_, _> = current
        .rows
        .iter()
        .map(|row| (row.key.as_str(), row))
        .collect();
    ensure!(
        present.len() == current.rows.len(),
        "The current report repeats a workload"
    );
    let mut incompatible_compilations = BTreeSet::new();
    for (key, before) in &previous {
        if let Some(after) = present.get(key)
            && let Err(error) = compatible_compilation(before, after)
        {
            incompatible_compilations.insert(*key);
            reasons.push(format!("The compilation for {key} differs: {error:#}"));
        }
    }
    let keys: BTreeSet<_> = previous.keys().chain(present.keys()).copied().collect();
    let run_compatible = reasons.is_empty();
    let mut drivers = BTreeMap::new();
    let mut rows = vec![];
    for key in keys {
        let before = previous.get(key);
        let after = present.get(key);
        let status = match (before, after) {
            (None, _) => "new_workload",
            (_, None) => "missing_current_workload",
            (Some(before), Some(after))
                if before.case_blake3 != after.case_blake3
                    || before.unit != after.unit
                    || before.repeated_workload != after.repeated_workload =>
            {
                "different_workload"
            }
            _ if incompatible_compilations.contains(key) => "different_compilation",
            (Some(before), Some(after))
                if before.outcome != Outcome::Pass || after.outcome != Outcome::Pass =>
            {
                "non_success"
            }
            (Some(_), Some(after)) => {
                let identity = after
                    .target
                    .as_ref()
                    .map_or(drivers::DriverMatch::Same, |target| {
                        drivers::compare(target, &baseline, current, &mut drivers)
                    });
                match identity {
                    drivers::DriverMatch::Missing => "missing_compiler_identity",
                    drivers::DriverMatch::Different if !allow_cross_compiler => {
                        "different_compiler"
                    }
                    _ if !run_compatible => "incompatible_run",
                    drivers::DriverMatch::Different => "compared_cross_compiler",
                    drivers::DriverMatch::Same => "compared",
                }
            }
        };
        let before_ns = before
            .and_then(|row| row.distributions.get("total"))
            .map(|value| value.p50_ns);
        let after_ns = after
            .and_then(|row| row.distributions.get("total"))
            .map(|value| value.p50_ns);
        let percent_change = if matches!(status, "compared" | "compared_cross_compiler") {
            before_ns.zip(after_ns).and_then(|(before, after)| {
                (before > 0.0).then_some(100.0 * (after / before - 1.0))
            })
        } else {
            None
        };
        rows.push(Change {
            key: key.to_owned(),
            outcome: status.to_owned(),
            baseline_p50_ns: before_ns,
            current_p50_ns: after_ns,
            percent_change,
        });
    }
    reasons.extend(
        drivers
            .iter()
            .filter_map(|(role, pair)| pair.reason(role, allow_cross_compiler)),
    );
    Ok(Comparison {
        baseline: path.to_owned(),
        baseline_blake3,
        baseline_commit: baseline.commit,
        compatible: reasons.is_empty(),
        allow_cross_compiler,
        drivers,
        reasons,
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clif_profiles_select_distinct_targets_and_rows() {
        let profiles = [
            engine::CompilationProfile::Ordinary,
            engine::CompilationProfile::Checked,
        ];
        assert!(validate_clif_profiles(LaneSelection(&[lab::Lane::Clif]), &profiles).is_ok());
        assert!(validate_clif_profiles(LaneSelection(&[lab::Lane::Clif]), &[]).is_err());
        assert!(
            validate_clif_profiles(
                LaneSelection(&[lab::Lane::Clif]),
                &[profiles[0], profiles[0]]
            )
            .is_err()
        );
        assert!(validate_clif_profiles(LaneSelection(&[lab::Lane::Wasm]), &profiles).is_err());
        assert!(validate_clif_profiles(LaneSelection(&[lab::Lane::Wasm]), &profiles[..1]).is_ok());
        let targets = targets(&TargetSelection {
            lanes: LaneSelection(&[lab::Lane::Clif]),
            rust_backend: &[],
            clif_profiles: &profiles,
            c_compiler: "cc",
            cpp_compiler: "c++",
            compiler_matrix: false,
            c_native: false,
            zig_compiler: "zig",
        });
        let case = generate(1, 3);
        let rows: Vec<_> = targets
            .iter()
            .map(|target| {
                row(
                    &case,
                    3,
                    "compiler",
                    &target.name(),
                    "cold",
                    "private",
                    "case",
                )
                .unwrap()
            })
            .collect();
        assert_eq!(rows.len(), 6);
        assert_eq!(
            rows.iter()
                .map(|row| &row.key)
                .collect::<BTreeSet<_>>()
                .len(),
            6
        );
        assert!(rows.iter().any(|row| row.backend == "clif-speed"));
        assert!(rows.iter().any(|row| row.backend == "clif-checked-speed"));
        assert!(compatible_compilation(&rows[0], &rows[3]).is_err());
    }

    #[test]
    fn checked_allocation_acceptance_cannot_hide_a_native_mismatch() {
        let case = generate(17, 24);
        for optimization in ["none", "speed", "speed_and_size"] {
            for profile in [
                engine::CompilationProfile::Ordinary,
                engine::CompilationProfile::Checked,
            ] {
                let directory = tempfile::tempdir().unwrap();
                let mut wrong = case.expected();
                wrong[0] ^= 1;
                let mut mismatch = Sample::new(1, false, 1);
                clif_sample(
                    &case,
                    optimization,
                    profile,
                    &wrong,
                    directory.path(),
                    &mut mismatch,
                )
                .unwrap_err();
                assert_eq!(mismatch.native_execution, Some(engine::CheckStatus::Fail));
                assert_eq!(mismatch.outcome, Outcome::Fail);
                assert!(mismatch.result_blake3.is_none());
                if profile.is_checked() {
                    assert_eq!(
                        mismatch
                            .compilation_evidence
                            .as_ref()
                            .unwrap()
                            .allocation_checking,
                        engine::CheckStatus::Pass
                    );
                }
            }
        }
    }

    #[test]
    fn checked_baselines_need_bound_compilation_and_execution_evidence() {
        let case = generate(1, 24);
        let directory = tempfile::tempdir().unwrap();
        let mut sample = Sample::new(0, false, 1);
        clif_sample(
            &case,
            "speed",
            engine::CompilationProfile::Checked,
            &case.expected(),
            directory.path(),
            &mut sample,
        )
        .unwrap();
        sample.outcome = Outcome::Pass;
        let target = Target::Clif {
            optimization: "speed".to_owned(),
            profile: engine::CompilationProfile::Checked,
        };
        let mut original = row(
            &case,
            24,
            "compiler",
            &target.name(),
            "cold",
            "private",
            "case",
        )
        .unwrap();
        original.target = Some(target);
        original.outcome = Outcome::Pass;
        original.samples.push(sample);
        assert!(compatible_compilation(&original, &original).is_ok());

        let mut changed = original.clone();
        changed.samples[0].compilation_evidence = None;
        assert!(compatible_compilation(&changed, &original).is_err());
        let mut changed = original.clone();
        changed.target = None;
        assert!(compatible_compilation(&original, &changed).is_err());
        let mut changed = original.clone();
        changed.samples[0].native_execution = Some(engine::CheckStatus::Fail);
        assert!(compatible_compilation(&original, &changed).is_err());
        changed.outcome = Outcome::Fail;
        changed.samples[0].outcome = Outcome::Fail;
        assert!(compatible_compilation(&original, &changed).is_ok());
        let mut changed = original.clone();
        changed.samples[0]
            .clif_instrumentation
            .as_mut()
            .unwrap()
            .compilation_includes_evidence_capture = false;
        assert!(compatible_compilation(&original, &changed).is_err());
        for field in [
            "clif",
            "compiler",
            "compiler_binary",
            "flags",
            "target",
            "case",
            "settings",
            "checker",
        ] {
            let mut changed = original.clone();
            let evidence = changed.samples[0].compilation_evidence.as_mut().unwrap();
            match field {
                "clif" => evidence.clif.push('\n'),
                "compiler" => evidence.compiler.push_str("-other"),
                "compiler_binary" => evidence.compiler_binary_blake3.push('0'),
                "flags" => evidence.flags.push_str("-other"),
                "target" => evidence.target.push_str("-other"),
                "case" => evidence.case_blake3 = Some("different-case".to_owned()),
                "settings" => evidence.effective.as_mut().unwrap().regalloc_checker = false,
                "checker" => evidence.allocation_checking = engine::CheckStatus::Disabled,
                _ => unreachable!(),
            }
            assert!(
                compatible_compilation(&original, &changed).is_err(),
                "Accepted a different {field}"
            );
        }
    }

    #[test]
    fn ordinary_baselines_keep_the_no_capture_contract() {
        let case = generate(1, 3);
        let before = row(
            &case,
            3,
            "compiler",
            "clif-speed",
            "cold",
            "private",
            "case",
        )
        .unwrap();
        let mut after = before.clone();
        after.target = Some(Target::Clif {
            optimization: "speed".to_owned(),
            profile: engine::CompilationProfile::Ordinary,
        });
        let directory = tempfile::tempdir().unwrap();
        let mut sample = Sample::new(0, false, 1);
        clif_sample(
            &case,
            "speed",
            engine::CompilationProfile::Ordinary,
            &case.expected(),
            directory.path(),
            &mut sample,
        )
        .unwrap();
        after.samples.push(sample);
        assert!(compatible_compilation(&before, &after).is_ok());
    }

    /// A failing selection names its first failing row.
    #[test]
    fn a_failing_selection_names_its_first_row() {
        let row = Row {
            key: "compiler/zig-Debug/seed-1/size-3/cold".to_owned(),
            group: "compiler".to_owned(),
            backend: "zig-Debug".to_owned(),
            seed: 1,
            size: 3,
            cache: "cold".to_owned(),
            cache_boundary: "not_applicable".to_owned(),
            unit: "case".to_owned(),
            case_blake3: String::new(),
            outcome: Outcome::Timeout,
            detail: "The benchmark worker did not complete".to_owned(),
            samples: Vec::new(),
            distributions: Default::default(),
            repeated_workload: None,
            target: None,
        };
        assert_eq!(
            selection_outcome(std::slice::from_ref(&row)),
            Outcome::Timeout
        );
        assert_eq!(
            selection_detail(std::slice::from_ref(&row)),
            "The first failing row is compiler/zig-Debug/seed-1/size-3/cold (timeout). The benchmark worker did not complete."
        );
    }

    /// One failure kind stays, and two kinds become a fail.
    #[test]
    fn a_mixed_selection_reads_as_fail() {
        let row = Row {
            key: "compiler/zig-Debug/seed-1/size-3/cold".to_owned(),
            group: "compiler".to_owned(),
            backend: "zig-Debug".to_owned(),
            seed: 1,
            size: 3,
            cache: "cold".to_owned(),
            cache_boundary: "not_applicable".to_owned(),
            unit: "case".to_owned(),
            case_blake3: String::new(),
            outcome: Outcome::Fail,
            detail: "The candidate output differs".to_owned(),
            samples: Vec::new(),
            distributions: Default::default(),
            repeated_workload: None,
            target: None,
        };
        let mut timeout = row.clone();
        timeout.outcome = Outcome::Timeout;
        assert_eq!(selection_outcome(&[row.clone(), timeout]), Outcome::Fail);
        assert_eq!(selection_outcome(&[row]), Outcome::Fail);
    }

    /// An empty selection is not a pass, and it names its absence.
    #[test]
    fn an_empty_benchmark_selection_names_its_absence() {
        assert_eq!(selection_outcome(&[]), Outcome::Unverified);
        assert_eq!(
            selection_detail(&[]),
            "The request selected no latency row, so no sample exists."
        );
    }

    /// A benchmark pass names its row count in either number.
    #[test]
    fn a_benchmark_pass_names_its_row_count() {
        assert!(pass_detail(1).starts_with("One latency row ran to completion"));
        assert!(pass_detail(8).starts_with("Every one of the 8 latency rows ran"));
    }

    #[test]
    fn linux_cpu_identity_accepts_model_names_and_arm_identifiers() {
        assert_eq!(
            linux_cpu_identity("processor: 0\nmodel name: Example CPU\n").unwrap(),
            "Example CPU"
        );
        assert_eq!(
            linux_cpu_identity(
                "processor: 0\nCPU implementer: 0x61\nCPU architecture: 8\n\
                 CPU variant: 0x0\nCPU part: 0x000\nCPU revision: 0\n"
            )
            .unwrap(),
            "CPU implementer=0x61, CPU architecture=8, CPU variant=0x0, CPU part=0x000, CPU revision=0"
        );
        assert!(linux_cpu_identity("processor: 0\nCPU implementer: 0x61\n").is_err());
        assert!(linux_cpu_identity("processor: 0\nmodel name:\n").is_err());
    }

    #[test]
    fn invocation_counts_must_cover_complete_input_cycles() {
        let pairs = generate(1, 3).inputs.len();
        assert!(check_invocation_cycles(&[3], &[1], pairs as u32).is_ok());
        assert!(check_invocation_cycles(&[3], &[1], 2 * pairs as u32).is_ok());
        let error = check_invocation_cycles(&[3], &[1], 3).unwrap_err();
        assert!(format!("{error:#}").contains("complete input cycles"));
    }

    #[test]
    fn failed_or_incomplete_samples_cannot_receive_distributions() {
        let case = generate(1, 3);
        let mut row = row(
            &case,
            3,
            "compiler",
            "clif-speed",
            "cold",
            "private",
            "case",
        )
        .unwrap();
        let mut first = Sample::new(0, false, 1);
        first.outcome = Outcome::Pass;
        first.total_ns = 10;
        row.samples.push(first);
        summarize(&mut row, 2);
        assert_eq!(row.outcome, Outcome::Unverified);
        assert!(row.distributions.is_empty());
        let mut failed = Sample::new(1, false, 1);
        failed.outcome = Outcome::Timeout;
        row.samples.push(failed);
        summarize(&mut row, 2);
        assert_eq!(row.outcome, Outcome::Timeout);
        assert!(row.distributions.is_empty());
    }

    #[test]
    fn warmup_does_not_change_measured_latency_or_throughput() {
        let case = generate(1, 3);
        let mut row = row(
            &case,
            3,
            "component",
            "reference",
            "not_applicable",
            "fixed",
            "input_pair",
        )
        .unwrap();
        for (index, warmup, total) in [(0, true, 10000), (1, false, 20), (2, false, 40)] {
            let mut sample = Sample::new(index, warmup, 2);
            sample.outcome = Outcome::Pass;
            sample.total_ns = total;
            row.samples.push(sample);
        }
        summarize(&mut row, 2);
        let latency = &row.distributions["total"];
        assert_eq!(latency.p50_ns, 10.0);
        assert_eq!(latency.p99_ns, 20.0);
        assert_eq!(latency.mean_ns, 15.0);
        assert_eq!(latency.operations_per_second, Some(4_000_000_000.0 / 60.0));
    }

    #[test]
    fn multi_lane_selection_preserves_single_lane_json_and_combines_targets() {
        let single = LaneSelection(&[lab::Lane::Clif]);
        assert_eq!(single.to_json_value(), serde_json::json!("clif"));

        let multi = LaneSelection(&[lab::Lane::Clif, lab::Lane::C]);
        assert_eq!(multi.to_json_value(), serde_json::json!(["clif", "c"]));
        assert!(multi.includes_clif());
        assert!(multi.includes_c());
        assert!(!multi.includes_rust());
        assert!(!multi.is_only_wasm());
        assert!(
            validate_clif_profiles(
                multi,
                &[
                    engine::CompilationProfile::Ordinary,
                    engine::CompilationProfile::Checked,
                ]
            )
            .is_ok()
        );

        let selected = targets(&TargetSelection {
            lanes: multi,
            rust_backend: &[],
            clif_profiles: &[engine::CompilationProfile::Ordinary],
            c_compiler: "cc",
            cpp_compiler: "c++",
            compiler_matrix: false,
            c_native: false,
            zig_compiler: "zig",
        });
        let names: Vec<_> = selected.iter().map(Target::name).collect();
        assert_eq!(
            names,
            vec![
                "c-O0",
                "c-O2",
                "clif-none",
                "clif-speed",
                "clif-speed_and_size"
            ]
        );
    }

    #[test]
    fn opt_in_c_native_adds_c_o3_native_and_preserves_legacy_target_json() {
        let legacy_json = serde_json::json!({
            "kind": "c",
            "optimization": 2,
            "compiler": {
                "name": "selected",
                "program": "cc",
                "arguments": []
            }
        });
        let legacy: Target = serde_json::from_value(legacy_json.clone()).unwrap();
        assert_eq!(legacy.name(), "c-O2");
        assert_eq!(serde_json::to_value(&legacy).unwrap(), legacy_json);

        let c_only = [lab::Lane::C];
        let with_native = targets(&TargetSelection {
            lanes: LaneSelection(&c_only),
            rust_backend: &[],
            clif_profiles: &[engine::CompilationProfile::Ordinary],
            c_compiler: "cc",
            cpp_compiler: "c++",
            compiler_matrix: false,
            c_native: true,
            zig_compiler: "zig",
        });
        let names: Vec<_> = with_native.iter().map(Target::name).collect();
        assert_eq!(names, vec!["c-O0", "c-O2", "c-O3-native"]);

        let native_target = &with_native[2];
        let native_json = serde_json::to_value(native_target).unwrap();
        assert_eq!(native_json["native_arch"], serde_json::json!(true));
        assert_eq!(native_json["optimization"], serde_json::json!(3));

        let matrix_with_native = targets(&TargetSelection {
            lanes: LaneSelection(&c_only),
            rust_backend: &[],
            clif_profiles: &[engine::CompilationProfile::Ordinary],
            c_compiler: "cc",
            cpp_compiler: "c++",
            compiler_matrix: true,
            c_native: true,
            zig_compiler: "zig",
        });
        let matrix_names: Vec<_> = matrix_with_native.iter().map(Target::name).collect();
        assert!(matrix_names.contains(&"c-O3-native".to_owned()));
        assert!(matrix_names.contains(&"c-clang-O3-native".to_owned()));
        assert!(matrix_names.contains(&"c-gcc-O3-native".to_owned()));
        assert!(matrix_names.contains(&"c-zig-cc-O3-native".to_owned()));
        assert!(!matrix_names.contains(&"c-tcc-O3-native".to_owned()));
    }
}

#[cfg(test)]
mod repeated_tests {
    use super::*;

    #[test]
    fn repeated_calls_check_every_result_under_both_instance_policies() {
        let case = generate(1, 3);
        let bytes = wasm::encode(&case).unwrap();
        let mut config = wasmtime::Config::new();
        config.strategy(wasmtime::Strategy::Cranelift);
        let engine = wasmtime::Engine::new(&config).unwrap();
        let module = wasmtime::Module::from_binary(&engine, &bytes).unwrap();
        let invocations = case.inputs.len() as u32 + 1;
        for policy in [
            InstancePolicy::RetainedInstance,
            InstancePolicy::RepeatedInstantiation,
        ] {
            let workload = RepeatedWorkload {
                schema: 1,
                invocation_unit: "one generated(i64,i64) call".to_owned(),
                invocations,
                input_pairs: case.inputs.len(),
                input_traversal: "Cycle case.inputs in order, starting at index zero per sample"
                    .to_owned(),
                module_lifetime: "One new compiled module per sample".to_owned(),
                engine_lifetime: "One new engine per sample".to_owned(),
                instance_policy: policy,
                source_blake3: blake3::hash(&bytes).to_hex().to_string(),
            };
            let mut sample = Sample::new(0, false, u64::from(invocations));
            repeated_wasm_sample(
                &workload,
                &case,
                &case.expected(),
                &engine,
                &module,
                &mut sample,
            )
            .unwrap();
            let timing = sample.repeated_timing.unwrap();
            assert_eq!(timing.invocations, invocations);
            assert_eq!(
                timing.instances,
                if policy == InstancePolicy::RetainedInstance {
                    1
                } else {
                    invocations
                }
            );
            assert_eq!(sample.setup_ns, timing.instantiation_ns);
        }
    }

    #[test]
    fn old_sample_evidence_has_no_repeated_call_claim() {
        let sample = Sample::new(0, false, 1);
        let value = serde_json::to_value(sample).unwrap();
        assert!(value.get("repeated_timing").is_none());
        let sample: Sample = serde_json::from_value(value).unwrap();
        assert!(sample.repeated_timing.is_none());
    }
}
