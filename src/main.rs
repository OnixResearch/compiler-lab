mod benchmark;
mod build_inputs;
mod capability;
mod coverage;
mod coverage_cache;
mod docs_contract;
mod doctor;
mod guided;
mod lab;
mod operation_masks;
mod output;
mod panic_probe;
mod reduce;
#[cfg(unix)]
mod research_rpc;
mod self_probe;
mod self_test;

use anyhow::{Context, Result, ensure};
use clap::{
    ArgMatches, Args, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum,
    parser::ValueSource,
};
use compiler_lab::{
    case::{self, GenerationProfile},
    codegen::{CodegenConfig, GccConfig},
    coverage_runtime::{self, Snapshot},
    engine,
    rust_backend::RustBackend,
    storage::StorageLimits,
    wasm,
};
use std::io::{BufWriter, Write};
use std::{collections::BTreeSet, fs, path::PathBuf, process::ExitCode};

#[derive(Parser)]
#[command(
    version,
    about = "Differential checks for scalar compiler and runtime implementations"
)]
#[cfg_attr(
    not(feature = "spacewasm"),
    command(after_help = "Wasm uses Wasmtime Cranelift and Winch. For SpaceWasm, build with --features spacewasm.")
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Check compilers, C libraries, semantic fixtures, MIR, proofs, and RTL targets.
    #[cfg_attr(
        not(feature = "validation-verus"),
        command(after_help = compiler_lab::validation::disabled_checks_help())
    )]
    Validate {
        #[command(subcommand)]
        check: Box<compiler_lab::validation::Checks>,
    },
    /// Measure component and compiler latency with repeatable workloads.
    Benchmark(Box<benchmark::Options>),
    /// Print the versioned capability matrix as JSON.
    Capabilities(capability::Options),
    /// Discover lane tools or run an explicit fixed fixture.
    Doctor(doctor::Options),
    /// Serve versioned research requests over a local Unix socket.
    #[cfg(unix)]
    ServeLocalResearch(research_rpc::Options),
    /// Export teacher artifacts and disjoint feedback and scored inputs.
    Dataset(compiler_lab::dataset::Options),
    /// Check feedback or score retained external assembly in isolation.
    NativeCandidate(compiler_lab::native_candidate::Options),
    /// Score and differentially verify a single `noble-ssa/0` program through Cranelift.
    NobleSsaScore(compiler_lab::noble_ssa::ScoreOptions),
    /// Batch neural-differential fuzzing and cost scoring over a `noble-ssa/0` JSONL corpus.
    NobleSsaDiff(compiler_lab::noble_ssa::DiffOptions),
    #[command(name = "__benchmark-worker", hide = true)]
    BenchmarkWorker(benchmark::WorkerOptions),
    /// Generate a reproducible case bundle for every language.
    Generate {
        #[arg(long, default_value_t = 1)]
        seed: u64,
        #[arg(long, default_value_t = 24, value_parser = clap::value_parser!(u32).range(3..=256))]
        size: u32,
        /// Select the versioned case-generation profile.
        #[arg(long, value_enum, default_value_t = GenerationProfile::ScalarV2)]
        generation: GenerationProfile,
        #[command(flatten)]
        mask: operation_masks::Options,
        #[arg(long)]
        out: PathBuf,
    },
    /// Measure how well generated cases expose single-step miscompiles.
    GeneratorMetrics {
        #[arg(long, default_value_t = 120, value_parser = clap::value_parser!(u32).range(1..=100000))]
        cases: u32,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        #[arg(long, default_value_t = 24, value_parser = clap::value_parser!(u32).range(3..=256))]
        size: u32,
        /// Select the versioned case-generation profile.
        #[arg(long, value_enum, default_value_t = GenerationProfile::ScalarV2)]
        generation: GenerationProfile,
    },
    /// Compare compiler results and preserve failures.
    Run {
        #[command(flatten)]
        options: Box<RunOptions>,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Repeat a case with its saved compiler configuration.
    Replay {
        bundle: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long, hide = true)]
        collect_counters: bool,
    },
    /// Collect Cranelift compiler coverage through cargo-llvm-cov.
    Coverage {
        #[arg(long, default_value_t = 32, value_parser = clap::value_parser!(u32).range(1..=100000))]
        cases: u32,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        #[arg(long, default_value_t = 24, value_parser = clap::value_parser!(u32).range(3..=256))]
        size: u32,
        #[arg(long, default_value = "Cargo.toml")]
        manifest_path: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[command(flatten)]
        storage: StorageOptions,
    },
    /// Retain integer cases that reach new Cranelift compiler code.
    Guided {
        #[arg(long, default_value_t = 32, value_parser = clap::value_parser!(u32).range(1..=100000))]
        cases: u32,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        #[arg(long, default_value_t = 24, value_parser = clap::value_parser!(u32).range(3..=256))]
        size: u32,
        /// Select the versioned case-generation profile.
        #[arg(long, value_enum, default_value_t = GenerationProfile::ScalarV2)]
        generation: GenerationProfile,
        #[command(flatten)]
        mask: operation_masks::Options,
        #[arg(long, default_value_t = 10000, value_parser = clap::value_parser!(u64).range(1..=3600000))]
        timeout_ms: u64,
        #[arg(long, default_value_t = 128, value_parser = clap::value_parser!(u32).range(1..=10000))]
        max_reduction_evaluations: u32,
        #[command(flatten)]
        semantics: GuidedSemanticsOptions,
        /// Select the retained-parent policy.
        #[arg(long, value_enum, default_value_t = guided::Policy::RoundRobin)]
        policy: guided::Policy,
        /// Read ranked parent actions from a JSON policy file.
        #[arg(long)]
        policy_actions: Option<PathBuf>,
        /// Run a live parent-policy adapter with request and response paths.
        #[arg(long, conflicts_with = "policy_actions")]
        policy_adapter: Option<PathBuf>,
        /// Policy adapter process budget in milliseconds.
        #[arg(long, default_value_t = 5000, value_parser = clap::value_parser!(u64).range(1..=3600000))]
        policy_timeout_ms: u64,
        /// Maximum adapter calls. The default equals the case count.
        #[arg(long, value_parser = clap::value_parser!(u32).range(0..=100000))]
        policy_budget: Option<u32>,
        /// Replay retained parent decisions from a decisions.json file.
        #[arg(long)]
        replay_decisions: Option<PathBuf>,
        /// Test aid: replace the instrumented compiler with this program.
        #[arg(long, hide = true)]
        compiler_fault: Option<PathBuf>,
        #[arg(long, default_value = "Cargo.toml")]
        manifest_path: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
        #[command(flatten)]
        cache: BuildCacheOptions,
        #[command(flatten)]
        storage: StorageOptions,
    },
    /// Reduce a saved compiler defect and preserve its failure.
    Reduce {
        bundle: PathBuf,
        #[arg(long, default_value_t = 128, value_parser = clap::value_parser!(u32).range(1..=10000))]
        max_evaluations: u32,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Compile this tool and compare its self-probe results.
    SelfTest {
        #[arg(long, default_value = "Cargo.toml")]
        manifest_path: PathBuf,
        #[command(flatten)]
        options: ProbeOptions,
        #[arg(long, value_enum)]
        rust_backend: Vec<RustCandidate>,
        #[command(flatten)]
        codegen: CodegenOptions,
        #[arg(long)]
        out: Option<PathBuf>,
        #[command(flatten)]
        storage: StorageOptions,
    },
    #[command(name = "__lifecycle-check", hide = true)]
    LifecycleCheck {
        #[command(flatten)]
        options: compiler_lab::validation::lifecycle::WorkerOptions,
    },
    #[command(name = "__lifecycle-probe", hide = true)]
    LifecycleProbe {
        #[command(flatten)]
        options: compiler_lab::validation::lifecycle::child::Options,
    },
    #[command(name = "__isolation-probe", hide = true)]
    IsolationProbe {
        #[command(flatten)]
        options: compiler_lab::validation::isolation::ProbeOptions,
    },
    #[command(name = "__repair-protocol-check", hide = true)]
    RepairProtocolCheck {
        #[command(flatten)]
        options: compiler_lab::validation::repair_protocol::WorkerOptions,
    },
    #[command(name = "__repair-semantics-check", hide = true)]
    RepairSemanticsCheck {
        #[command(flatten)]
        options: compiler_lab::validation::repair_semantics::WorkerOptions,
    },
    #[command(name = "__cache-protocol-check", hide = true)]
    CacheProtocolCheck {
        #[command(flatten)]
        options: compiler_lab::validation::cache_protocol::WorkerOptions,
    },
    #[command(hide = true)]
    PanicProbe {
        #[arg(long, value_enum)]
        scenario: panic_probe::Scenario,
    },
    #[command(hide = true)]
    SelfProbe {
        #[command(flatten)]
        options: ProbeOptions,
        #[arg(long)]
        work: PathBuf,
        #[arg(long)]
        numeric_only: bool,
    },
    #[command(hide = true)]
    Worker {
        #[arg(long)]
        case: PathBuf,
        #[arg(long)]
        mode: String,
        #[arg(long, hide = true)]
        collect_counters: bool,
        #[arg(long, hide = true)]
        compilation_out: Option<PathBuf>,
    },
    #[command(name = "__campaign-worker", hide = true)]
    CampaignWorker {
        role: String,
        #[arg(last = true)]
        arguments: Vec<String>,
    },
    #[command(hide = true)]
    WasmWorker {
        #[arg(long)]
        case: PathBuf,
        #[arg(long)]
        module: PathBuf,
        #[arg(long)]
        strategy: String,
    },
    #[command(name = "__target-wasm-worker", hide = true)]
    TargetWasmWorker {
        #[arg(long)]
        module: PathBuf,
    },
    #[command(name = "__clif-checker-worker", hide = true)]
    ClifCheckerWorker {
        #[arg(long)]
        mode: String,
        #[arg(long)]
        out: PathBuf,
    },
    #[command(name = "__elf-facts-worker", hide = true)]
    ElfFactsWorker {
        #[arg(long)]
        request: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
}

#[derive(Args)]
struct RunOptions {
    #[arg(long, default_value_t = 32, value_parser = clap::value_parser!(u32).range(1..=100000))]
    cases: u32,
    #[arg(long, default_value_t = 1)]
    seed: u64,
    #[arg(long, default_value_t = 24, value_parser = clap::value_parser!(u32).range(3..=256))]
    size: u32,
    #[arg(long, value_enum, default_value_t = lab::Lane::Clif)]
    lane: lab::Lane,
    /// Select an isolated execution policy. Linux supports ordinary CLIF and C with system Clang 19.
    #[arg(long, value_enum)]
    execution_policy: Option<lab::RunPolicy>,
    /// Select ordinary or checked native CLIF compilation.
    #[arg(long, value_enum, value_delimiter = ',', default_value = "ordinary")]
    clif_profile: Vec<engine::CompilationProfile>,
    /// Select the versioned case-generation profile.
    #[arg(long, value_enum, default_value_t = GenerationProfile::ScalarV2)]
    generation: GenerationProfile,
    #[command(flatten)]
    mask: operation_masks::Options,
    /// Add a compiler candidate to the Rust lane.
    #[arg(long, value_enum)]
    rust_backend: Vec<RustCandidate>,
    #[command(flatten)]
    codegen: CodegenOptions,
    #[arg(long, default_value = compiler_lab::PINNED_RUST)]
    toolchain: String,
    /// Select the C compiler for the C lane.
    #[arg(long, default_value = "cc")]
    c_compiler: String,
    /// Select the C++ compiler for the C++ lane.
    #[arg(long, default_value = "c++")]
    cpp_compiler: String,
    /// Add Clang, GCC, TinyCC, and Zig C-family drivers.
    #[arg(long)]
    compiler_matrix: bool,
    /// Select the Zig compiler for the Zig lane.
    #[arg(long, default_value = "zig")]
    zig_compiler: String,
    /// Select the Go compiler for the Go lane.
    #[arg(long, default_value = "go")]
    go_compiler: String,
    /// Select the Java compiler for the Java lane.
    #[arg(long, default_value = "javac")]
    javac: String,
    /// Select the OCaml compiler for the OCaml lane.
    #[arg(long, default_value = "ocamlopt")]
    ocaml_compiler: String,
    /// Select the Haskell compiler for the Haskell lane.
    #[arg(long, default_value = "ghc")]
    haskell_compiler: String,
    /// Select the Swift compiler for the Swift lane.
    #[arg(long, default_value = "swiftc")]
    swift_compiler: String,
    /// Select the Kotlin/JVM compiler for the Kotlin lane.
    #[arg(long, default_value = "kotlinc")]
    kotlin_compiler: String,
    /// Select the Java runtime for JVM execution.
    #[arg(long, default_value = "java")]
    java: String,
    /// Select the Node.js runtime for the JavaScript lane.
    #[arg(long, default_value = "node")]
    node: String,
    /// Select the Bend frontend for the generated-C lane.
    #[arg(long, default_value = "bend")]
    bend_compiler: String,
    /// Select the Rocq frontend for OCaml extraction.
    #[arg(long, default_value = "coqc")]
    rocq_compiler: String,
    /// Select the F* frontend for OCaml extraction.
    #[arg(long, default_value = "fstar.exe")]
    fstar_compiler: String,
    /// Select the OCaml package tool for extraction lanes.
    #[arg(long, default_value = "ocamlfind")]
    ocamlfind: String,
    /// Select the Lean compiler for kernel and interpreter checks.
    #[arg(long, default_value = "lean")]
    lean_compiler: String,
    /// Select the Lake build tool for the Lean lane.
    #[arg(long, default_value = "lake")]
    lake: String,
    /// Select the Lean C driver for native compilation.
    #[arg(long, default_value = "leanc")]
    leanc: String,
    /// Select the Icarus Verilog compiler for the Verilog lane.
    #[arg(long, default_value = "iverilog")]
    iverilog: String,
    /// Select the Icarus Verilog runtime for the Verilog lane.
    #[arg(long, default_value = "vvp")]
    vvp: String,
    /// Select the Verilator translator for the Verilog lane.
    #[arg(long, default_value = "verilator")]
    verilator: String,
    /// Select the Souffle engine for the Datalog lane.
    #[arg(long, default_value = "souffle")]
    souffle: String,
    /// Select SWI-Prolog for the Prolog lane.
    #[arg(long, default_value = "swipl")]
    swipl: String,
    /// Select Scryer Prolog for the Prolog lane.
    #[arg(long = "scryer-prolog", default_value = "scryer-prolog")]
    scryer: String,
    /// Select Trealla Prolog for the Prolog lane.
    #[arg(long, default_value = "tpl")]
    tpl: String,
    /// Select the CHICKEN compiler for the CHICKEN lane.
    #[arg(long, default_value = "csc")]
    csc: String,
    /// Select the CHICKEN interpreter for the CHICKEN lane.
    #[arg(long, default_value = "csi")]
    csi: String,
    /// Add a -fixnum-arithmetic CHICKEN build as a fault control.
    #[arg(long)]
    chicken_inject_fixnum_arithmetic: bool,
    #[arg(long, default_value_t = 10000, value_parser = clap::value_parser!(u64).range(1..=3600000))]
    timeout_ms: u64,
    /// Witness-search budget for the semantic coverage profile. Zero turns it off.
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u32).range(0..=100_000))]
    semantic_budget: u32,
}

#[derive(Args)]
struct ProbeOptions {
    #[arg(long, default_value_t = 8, value_parser = clap::value_parser!(u32).range(1..=32))]
    cases: u32,
    #[arg(long, default_value_t = 1)]
    seed: u64,
    #[arg(long, default_value_t = 24, value_parser = clap::value_parser!(u32).range(3..=256))]
    size: u32,
    #[arg(long, default_value = compiler_lab::PINNED_RUST)]
    toolchain: String,
    #[arg(long, default_value_t = 300000, value_parser = clap::value_parser!(u64).range(1..=3600000))]
    timeout_ms: u64,
}

/// Semantic-trace policy options for guided campaigns.
#[derive(Args)]
struct GuidedSemanticsOptions {
    /// Witness-search budget for each case. Zero turns the profile off.
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u32).range(0..=100_000))]
    budget: u32,
    /// Select the corpus-retention criterion. Semantic retention needs a positive --budget.
    #[arg(long, value_enum, default_value_t = guided::Retention::CompilerRegion)]
    retention: guided::Retention,
}

#[derive(Args)]
struct BuildCacheOptions {
    #[arg(long)]
    build_cache: Option<PathBuf>,
    #[arg(long, default_value_t = 512, value_parser = clap::value_parser!(u64).range(1..))]
    max_cache_mib: u64,
}

impl BuildCacheOptions {
    fn settings(self, min_free_bytes: u64) -> Result<coverage_cache::CacheSettings> {
        Ok(coverage_cache::CacheSettings {
            directory: self.build_cache,
            max_bytes: self
                .max_cache_mib
                .checked_mul(1024 * 1024)
                .context("The cache size limit is too large")?,
            min_free_bytes,
        })
    }
}

#[derive(Args, Clone)]
struct CodegenOptions {
    #[arg(long, requires_all = ["gcc_sysroot", "gcc_library"])]
    gcc_backend: Option<PathBuf>,
    #[arg(long, requires_all = ["gcc_backend", "gcc_library"])]
    gcc_sysroot: Option<PathBuf>,
    #[arg(long, requires_all = ["gcc_backend", "gcc_sysroot"])]
    gcc_library: Option<PathBuf>,
}

impl CodegenOptions {
    fn config(self) -> Result<CodegenConfig> {
        let gcc = match (self.gcc_backend, self.gcc_sysroot, self.gcc_library) {
            (None, None, None) => None,
            (Some(backend), Some(sysroot), Some(library)) => Some(GccConfig {
                backend: std::path::absolute(backend).context("Resolve the GCC backend path")?,
                sysroot: std::path::absolute(sysroot).context("Resolve the GCC sysroot path")?,
                library: std::path::absolute(library).context("Resolve the GCC library path")?,
            }),
            _ => anyhow::bail!("GCC needs its backend, sysroot, and library paths"),
        };
        Ok(CodegenConfig { gcc })
    }
}

#[derive(Args)]
struct StorageOptions {
    #[arg(long, default_value_t = 2048, value_parser = clap::value_parser!(u64).range(1..))]
    max_storage_mib: u64,
    #[arg(long, default_value_t = 1024)]
    min_free_mib: u64,
}

impl StorageOptions {
    fn limits(self) -> Result<StorageLimits> {
        const MIB: u64 = 1024 * 1024;
        Ok(StorageLimits {
            max_bytes: self
                .max_storage_mib
                .checked_mul(MIB)
                .context("The storage limit is too large")?,
            min_free_bytes: self
                .min_free_mib
                .checked_mul(MIB)
                .context("The free-space limit is too large")?,
        })
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum RustCandidate {
    RaJit,
    Rustd,
    CgClif,
    CgGcc,
}

fn selected_backends(candidates: Vec<RustCandidate>) -> (Vec<RustBackend>, Vec<RustBackend>) {
    let mut daemons = Vec::new();
    let mut codegen = Vec::new();
    for candidate in candidates {
        let backend = match candidate {
            RustCandidate::RaJit => RustBackend::RaJit,
            RustCandidate::Rustd => RustBackend::Rustd,
            RustCandidate::CgClif => RustBackend::CgClif,
            RustCandidate::CgGcc => RustBackend::CgGcc,
        };
        let selected = match backend {
            RustBackend::RaJit | RustBackend::Rustd => &mut daemons,
            _ => &mut codegen,
        };
        if !selected.contains(&backend) {
            selected.push(backend);
        }
    }
    (daemons, codegen)
}

fn execute(cli: Cli, explicit: &BTreeSet<&'static str>) -> Result<bool> {
    match cli.command {
        Commands::Validate { check } => compiler_lab::validation::execute(*check),
        Commands::Benchmark(options) => benchmark::run(*options),
        Commands::Capabilities(options) => capability::run(options),
        Commands::Doctor(options) => doctor::run(options),
        #[cfg(unix)]
        Commands::ServeLocalResearch(options) => research_rpc::run(options),
        Commands::Dataset(options) => compiler_lab::dataset::run(options),
        Commands::NativeCandidate(options) => compiler_lab::native_candidate::run(options),
        Commands::NobleSsaScore(options) => compiler_lab::noble_ssa::run_score(&options),
        Commands::NobleSsaDiff(options) => compiler_lab::noble_ssa::run_diff(&options),
        Commands::BenchmarkWorker(options) => benchmark::worker(options),
        Commands::LifecycleCheck { options } => {
            compiler_lab::validation::lifecycle::run_worker(options)
        }
        Commands::LifecycleProbe { options } => {
            compiler_lab::validation::lifecycle::child::run(options)
        }
        Commands::IsolationProbe { options } => {
            compiler_lab::validation::isolation::run_probe(options)
        }
        Commands::RepairProtocolCheck { options } => {
            compiler_lab::validation::repair_protocol::run_worker(options)
        }
        Commands::RepairSemanticsCheck { options } => {
            compiler_lab::validation::repair_semantics::run_worker(options)
        }
        Commands::CacheProtocolCheck { options } => {
            compiler_lab::validation::cache_protocol::run_worker(
                options,
                coverage_cache::run_protocol_actor,
            )
        }
        Commands::TargetWasmWorker { module } => {
            compiler_lab::validation::target::wasm_worker(&module)?;
            Ok(true)
        }
        Commands::ClifCheckerWorker { mode, out } => {
            compiler_lab::validation::clif_checker::run_worker(&mode, &out)
        }
        Commands::ElfFactsWorker { request, out } => {
            compiler_lab::validation::elf_facts::run_worker(&request, &out)
        }
        Commands::GeneratorMetrics {
            cases,
            seed,
            size,
            generation,
        } => {
            let seeds = (0..u64::from(cases)).map(|offset| seed.wrapping_add(offset));
            let mut out = BufWriter::new(std::io::stdout().lock());
            if generation == GenerationProfile::BoundedBuffers {
                let report = compiler_lab::detection::store_omissions::measure(size as usize, seeds);
                serde_json::to_writer_pretty(&mut out, &report)?;
            } else {
                let metrics = compiler_lab::detection::measure(generation, size as usize, seeds);
                serde_json::to_writer_pretty(&mut out, &metrics.summary())?;
            }
            writeln!(out)?;
            out.flush()?;
            Ok(true)
        }
        Commands::Generate {
            seed,
            size,
            generation,
            mask,
            out,
        } => {
            let mask = mask.select(generation)?;
            // A saved bundle keeps the `run` default, not the bare config default.
            let config = lab::RunConfig {
                generation,
                mask,
                timeout_ms: 10_000,
                ..lab::RunConfig::default()
            };
            let case = operation_masks::generate(
                seed,
                size as usize,
                generation,
                config.mask.as_ref(),
            )?;
            lab::reserve_directory(&out)?;
            lab::save_bundle(&out, &case, &config, None)?;
            crate::output::line(format_args!("Case: {}", out.display()));
            Ok(true)
        }
        Commands::Run { options, out } => {
            let options = *options;
            let generation = options.generation;
            let mask = options.mask.select(generation)?;
            let lane = options.lane;
            let ocaml_family =
                lane.includes_ocaml() || lane.includes_rocq() || lane.includes_fstar();
            let c_family = lane.includes_c()
                || lane.includes_cpp()
                || lane.includes_zig()
                || lane.includes_bend()
                || lane.includes_lean()
                || lane.includes_rocq()
                || lane.includes_fstar();
            ensure!(
                lane.includes_rust() || options.rust_backend.is_empty(),
                "--rust-backend needs a Rust lane"
            );
            ensure!(
                lane.includes_rust() || !explicit.contains("toolchain"),
                "--toolchain needs a Rust lane"
            );
            ensure!(
                lane.includes_chicken() || !options.chicken_inject_fixnum_arithmetic,
                "--chicken-inject-fixnum-arithmetic needs a CHICKEN lane"
            );
            for (in_lane, supplied, message) in [
                (
                    lane.includes_bend(),
                    explicit.contains("bend_compiler"),
                    "--bend-compiler needs a Bend lane",
                ),
                (
                    lane.includes_go(),
                    explicit.contains("go_compiler"),
                    "--go-compiler needs a Go lane",
                ),
                (
                    lane.includes_java(),
                    explicit.contains("javac"),
                    "--javac needs a Java lane",
                ),
                (
                    lane.includes_java() || lane.includes_kotlin(),
                    explicit.contains("java"),
                    "--java needs a Java or Kotlin lane",
                ),
                (
                    lane.includes_javascript(),
                    explicit.contains("node"),
                    "--node needs a JavaScript lane",
                ),
                (
                    lane.includes_swift(),
                    explicit.contains("swift_compiler"),
                    "--swift-compiler needs a Swift lane",
                ),
                (
                    lane.includes_kotlin(),
                    explicit.contains("kotlin_compiler"),
                    "--kotlin-compiler needs a Kotlin lane",
                ),
                (
                    lane.includes_haskell(),
                    explicit.contains("haskell_compiler"),
                    "--haskell-compiler needs a Haskell lane",
                ),
                (
                    ocaml_family,
                    explicit.contains("ocaml_compiler"),
                    "--ocaml-compiler needs an OCaml, Rocq, or F* lane",
                ),
                (
                    ocaml_family,
                    explicit.contains("ocamlfind"),
                    "--ocamlfind needs an OCaml, Rocq, or F* lane",
                ),
                (
                    lane.includes_rocq(),
                    explicit.contains("rocq_compiler"),
                    "--rocq-compiler needs a Rocq lane",
                ),
                (
                    lane.includes_fstar(),
                    explicit.contains("fstar_compiler"),
                    "--fstar-compiler needs an F* lane",
                ),
                (
                    lane.includes_lean(),
                    explicit.contains("lean_compiler"),
                    "--lean-compiler needs a Lean lane",
                ),
                (
                    lane.includes_lean(),
                    explicit.contains("lake"),
                    "--lake needs a Lean lane",
                ),
                (
                    lane.includes_lean(),
                    explicit.contains("leanc"),
                    "--leanc needs a Lean lane",
                ),
                (
                    lane.includes_verilog(),
                    explicit.contains("iverilog"),
                    "--iverilog needs a Verilog lane",
                ),
                (
                    lane.includes_verilog(),
                    explicit.contains("vvp"),
                    "--vvp needs a Verilog lane",
                ),
                (
                    lane.includes_verilog(),
                    explicit.contains("verilator"),
                    "--verilator needs a Verilog lane",
                ),
                (
                    lane.includes_datalog(),
                    explicit.contains("souffle"),
                    "--souffle needs a Datalog lane",
                ),
                (
                    lane.includes_prolog(),
                    explicit.contains("swipl"),
                    "--swipl needs a Prolog lane",
                ),
                (
                    lane.includes_prolog(),
                    explicit.contains("scryer"),
                    "--scryer-prolog needs a Prolog lane",
                ),
                (
                    lane.includes_prolog(),
                    explicit.contains("tpl"),
                    "--tpl needs a Prolog lane",
                ),
                (
                    lane.includes_chicken(),
                    explicit.contains("csc"),
                    "--csc needs a CHICKEN lane",
                ),
                (
                    lane.includes_chicken(),
                    explicit.contains("csi"),
                    "--csi needs a CHICKEN lane",
                ),
                (
                    c_family,
                    explicit.contains("c_compiler"),
                    "--c-compiler needs a lane that generates C",
                ),
                (
                    lane.includes_cpp(),
                    explicit.contains("cpp_compiler"),
                    "--cpp-compiler needs a C++ lane",
                ),
                (
                    lane.includes_zig()
                        || (options.compiler_matrix && (lane.includes_c() || lane.includes_cpp())),
                    explicit.contains("zig_compiler"),
                    "--zig-compiler needs a Zig lane or a C/C++ compiler matrix",
                ),
            ] {
                ensure!(in_lane || !supplied, "{message}");
            }
            let (daemons, codegen_backends) = selected_backends(options.rust_backend);
            let config = lab::RunConfig {
                schema: 1,
                lane: options.lane,
                clif_profiles: options.clif_profile,
                generation,
                mask,
                daemons,
                codegen_backends,
                codegen: options.codegen.config()?,
                toolchain: options.toolchain,
                c_compiler: options.c_compiler,
                cpp_compiler: options.cpp_compiler,
                compiler_matrix: options.compiler_matrix,
                zig_compiler: options.zig_compiler,
                go_compiler: options.go_compiler,
                javac: options.javac,
                ocaml_compiler: options.ocaml_compiler,
                haskell_compiler: options.haskell_compiler,
                swift_compiler: options.swift_compiler,
                kotlin_compiler: options.kotlin_compiler,
                java: options.java,
                node: options.node,
                bend_compiler: options.bend_compiler,
                rocq_compiler: options.rocq_compiler,
                fstar_compiler: options.fstar_compiler,
                ocamlfind: options.ocamlfind,
                lean_compiler: options.lean_compiler,
                lake: options.lake,
                leanc: options.leanc,
                iverilog: options.iverilog,
                vvp: options.vvp,
                verilator: options.verilator,
                souffle: options.souffle,
                swipl: options.swipl,
                scryer: options.scryer,
                tpl: options.tpl,
                csc: options.csc,
                csi: options.csi,
                chicken_inject_fixnum_arithmetic: options.chicken_inject_fixnum_arithmetic,
                timeout_ms: options.timeout_ms,
                semantic_budget: options.semantic_budget,
                execution_policy: options.execution_policy,
            };
            let out = out.unwrap_or_else(|| lab::default_output("run"));
            lab::campaign(
                &out,
                options.seed,
                options.cases,
                options.size as usize,
                config,
            )
        }
        Commands::Replay {
            bundle,
            out,
            collect_counters,
        } => {
            let out = out.unwrap_or_else(|| lab::default_output("replay"));
            if collect_counters {
                // SAFETY: Replay sets up coverage before engine work. No other thread
                // can start exit handlers or call the LLVM writer or reset here.
                unsafe { coverage_runtime::begin_collection()? };
            }
            let passed = lab::replay(&bundle, &out)?;
            if collect_counters {
                let counters = coverage_runtime::finish_collection()?;
                serde_json::to_writer(std::io::stdout().lock(), &counters)?;
            }
            Ok(passed)
        }
        Commands::Coverage {
            cases,
            seed,
            size,
            manifest_path,
            out,
            storage,
        } => coverage::collect(&manifest_path, &out, cases, seed, size, storage.limits()?),
        Commands::Guided {
            cases,
            seed,
            size,
            generation,
            mask,
            timeout_ms,
            max_reduction_evaluations,
            semantics,
            policy,
            policy_actions,
            policy_adapter,
            policy_timeout_ms,
            policy_budget,
            replay_decisions,
            compiler_fault,
            manifest_path,
            out,
            storage,
            cache,
        } => {
            let mask = mask.select(generation)?;
            let out = out.unwrap_or_else(|| lab::default_output("guided"));
            let storage_limits = storage.limits()?;
            let cache = cache.settings(storage_limits.min_free_bytes)?;
            guided::run(
                &manifest_path,
                &out,
                guided::Settings {
                    cases,
                    seed,
                    size: size as usize,
                    generation,
                    mask,
                    timeout_ms,
                    max_reduction_evaluations,
                    storage_limits,
                    cache,
                    semantic_budget: semantics.budget,
                    retention: semantics.retention,
                    policy,
                    policy_actions,
                    policy_adapter,
                    policy_timeout_ms,
                    policy_budget,
                    replay_decisions,
                    compiler_fault,
                },
            )
        }
        Commands::Reduce {
            bundle,
            max_evaluations,
            out,
        } => {
            let out = out.unwrap_or_else(|| lab::default_output("reduce"));
            reduce::run(&bundle, &out, max_evaluations)
        }
        Commands::PanicProbe { scenario } => panic_probe::execute(scenario),
        Commands::SelfTest {
            manifest_path,
            options,
            rust_backend,
            codegen,
            out,
            storage,
        } => {
            let (daemons, codegen_backends) = selected_backends(rust_backend);
            let out = out.unwrap_or_else(|| lab::default_output("self-test"));
            self_test::run(
                &manifest_path,
                &out,
                self_test::Settings {
                    cases: options.cases,
                    seed: options.seed,
                    size: options.size as usize,
                    toolchain: &options.toolchain,
                    timeout: std::time::Duration::from_millis(options.timeout_ms),
                    daemons,
                    codegen_backends,
                    codegen: codegen.config()?,
                    storage_limits: storage.limits()?,
                },
            )
        }
        Commands::SelfProbe {
            options,
            work,
            numeric_only,
        } => {
            let report = self_probe::run(
                options.cases,
                options.seed,
                options.size as usize,
                &work,
                &options.toolchain,
                std::time::Duration::from_millis(options.timeout_ms),
                numeric_only,
            )?;
            serde_json::to_writer(std::io::stdout().lock(), &report)?;
            Ok(if numeric_only {
                report.numeric_passed()
            } else {
                report.passed()
            })
        }
        Commands::CampaignWorker { role, arguments } => lab::isolated_worker_entry(&role, &arguments),
        Commands::Worker {
            case,
            mode,
            collect_counters,
            compilation_out,
        } => {
            let preparation_started = collect_counters.then(std::time::Instant::now);
            if collect_counters {
                // SAFETY: This is worker startup, before engine work. No other thread
                // can start exit handlers or call the LLVM writer or reset here.
                unsafe { coverage_runtime::prepare_worker()? };
            }
            let preparation_ns = preparation_started.map_or(0, |started| {
                started.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64
            });
            let bytes = fs::read(&case).with_context(|| format!("Read {}", case.display()))?;
            let case: case::Case = serde_json::from_slice(&bytes)
                .with_context(|| format!("Read the case schema at {}", case.display()))?;
            case.validate()?;
            let engine_started = collect_counters.then(std::time::Instant::now);
            let (values, compilation) = if mode != "interpreter"
                && engine::CompilationProfile::from_mode(&mode)?.0.is_checked()
            {
                match engine::NativeProgram::compile_with_evidence(&case, &mode) {
                    Ok((program, evidence)) => {
                        if let Some(path) = &compilation_out {
                            lab::write_json(path, &evidence)?;
                        }
                        (program.execute(&case), Some(evidence))
                    }
                    Err(error) => {
                        if let Some(failure) = error.downcast_ref::<engine::CompilationFailure>() {
                            if let Some(path) = &compilation_out {
                                lab::write_json(path, &failure.evidence)?;
                            }
                            lab::write_worker_report(None, None, 0, 0, Some(&failure.evidence))?;
                        }
                        return Err(error);
                    }
                }
            } else {
                (engine::run(&case, &mode)?, None)
            };
            let engine_ns = engine_started.map_or(0, |started| {
                started.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64
            });
            let (counters, capture_ns) = if collect_counters {
                let started = std::time::Instant::now();
                let counters = Snapshot::capture()?;
                let elapsed = started.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
                (Some(counters), elapsed.saturating_add(preparation_ns))
            } else {
                (None, 0)
            };
            lab::write_worker_report(
                Some(values),
                counters,
                engine_ns,
                capture_ns,
                compilation.as_ref(),
            )?;
            Ok(true)
        }
        Commands::WasmWorker {
            case,
            module,
            strategy,
        } => {
            let case: case::Case = serde_json::from_slice(
                &fs::read(&case).with_context(|| format!("Read {}", case.display()))?,
            )
            .context("Read the case schema")?;
            case.validate()?;
            let bytes = fs::read(&module)
                .with_context(|| format!("Read the Wasm module {}", module.display()))?;
            let values = wasm::run_encoded(&case, &bytes, &strategy)?;
            let (engine, version, execution_kind) = wasm::engine_identity(&strategy)?;
            let report = lab::WasmWorkerReport {
                schema: 1,
                engine: engine.to_owned(),
                engine_version: version.to_owned(),
                execution_kind: execution_kind.to_owned(),
                strategy,
                module_blake3: blake3::hash(&bytes).to_hex().to_string(),
                host_os: std::env::consts::OS.to_owned(),
                host_arch: std::env::consts::ARCH.to_owned(),
                values,
            };
            serde_json::to_writer(std::io::stdout().lock(), &report)?;
            Ok(true)
        }
    }
}

/// Names of the run tool options that the caller can supply.
const TOOL_OPTIONS: &[&str] = &[
    "toolchain",
    "c_compiler",
    "cpp_compiler",
    "zig_compiler",
    "go_compiler",
    "javac",
    "java",
    "node",
    "swift_compiler",
    "kotlin_compiler",
    "haskell_compiler",
    "ocaml_compiler",
    "ocamlfind",
    "rocq_compiler",
    "fstar_compiler",
    "lean_compiler",
    "lake",
    "leanc",
    "iverilog",
    "vvp",
    "verilator",
    "souffle",
    "swipl",
    "scryer",
    "tpl",
    "csc",
    "csi",
    "bend_compiler",
];

/// Return the tool options that the caller supplied on the command line.
fn explicit_tool_options(matches: &ArgMatches) -> BTreeSet<&'static str> {
    let mut explicit = BTreeSet::new();
    if let Some(run) = matches.subcommand_matches("run") {
        for id in TOOL_OPTIONS {
            if run.value_source(id) == Some(ValueSource::CommandLine) {
                explicit.insert(*id);
            }
        }
    }
    explicit
}

fn main() -> ExitCode {
    if !compiler_lab::validation::DISABLED_CHECKS.is_empty() {
        let mut args = std::env::args_os().skip(1);
        if args.next().is_some_and(|arg| arg == "validate")
            && let Some(check) = args.next()
        {
            for &(name, feature) in compiler_lab::validation::DISABLED_CHECKS {
                if check == name {
                    crate::output::error_line(format_args!(
                        "error: validate {name} is not compiled. Build with --features {feature}."
                    ));
                    return ExitCode::from(2);
                }
            }
        }
    }
    let matches = Cli::command().get_matches();
    let explicit = explicit_tool_options(&matches);
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|error| error.exit());
    match execute(cli, &explicit) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(error) => {
            crate::output::error_line(format_args!("error: {error:#}"));
            ExitCode::from(2)
        }
    }
}
