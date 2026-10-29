use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use compiler_lab::{
    case::{Case, generate},
    codegen::CodegenConfig,
    coverage_runtime::{self, CounterTimings, Snapshot},
    process::{ProcessOutput, ProcessStatus, run_command},
    rust_backend::{RustBackend, RustRun, RustRunner, UnavailableTool},
    source_backend::Language,
    wasm,
};
use serde::{Deserialize, Serialize, ser::SerializeStruct};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Lane {
    Clif,
    Rust,
    C,
    Swift,
    Kotlin,
    Both,
    Wasm,
    All,
}

impl Lane {
    pub(crate) fn includes_clif(self) -> bool {
        matches!(self, Self::Clif | Self::Both | Self::All)
    }

    pub(crate) fn includes_rust(self) -> bool {
        matches!(self, Self::Rust | Self::Both | Self::All)
    }

    pub(crate) fn includes_wasm(self) -> bool {
        matches!(self, Self::Wasm | Self::All)
    }

    pub(crate) fn includes_c(self) -> bool {
        matches!(self, Self::C | Self::All)
    }

    pub(crate) fn includes_swift(self) -> bool {
        matches!(self, Self::Swift | Self::All)
    }

    pub(crate) fn includes_kotlin(self) -> bool {
        matches!(self, Self::Kotlin | Self::All)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunConfig {
    pub lane: Lane,
    pub daemons: Vec<RustBackend>,
    #[serde(default)]
    pub codegen_backends: Vec<RustBackend>,
    #[serde(default)]
    pub codegen: CodegenConfig,
    #[serde(default = "default_c_compiler")]
    pub c_compiler: String,
    #[serde(default = "default_swift_compiler")]
    pub swift_compiler: String,
    #[serde(default = "default_kotlin_compiler")]
    pub kotlin_compiler: String,
    #[serde(default = "default_java")]
    pub java: String,
    pub toolchain: String,
    pub timeout_ms: u64,
}

fn default_c_compiler() -> String {
    "cc".to_owned()
}

fn default_swift_compiler() -> String {
    "swiftc".to_owned()
}

fn default_kotlin_compiler() -> String {
    "kotlinc".to_owned()
}

fn default_java() -> String {
    "java".to_owned()
}

impl Default for RunConfig {
    fn default() -> Self {
        Self {
            lane: Lane::Clif,
            daemons: Vec::new(),
            codegen_backends: Vec::new(),
            codegen: CodegenConfig::default(),
            c_compiler: default_c_compiler(),
            swift_compiler: default_swift_compiler(),
            kotlin_compiler: default_kotlin_compiler(),
            java: default_java(),
            toolchain: "1.99.0".to_owned(),
            timeout_ms: 10_000,
        }
    }
}

impl RunConfig {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            (1..=3_600_000).contains(&self.timeout_ms),
            "Invalid process timeout"
        );
        ensure!(!self.toolchain.is_empty(), "The Rust toolchain is empty");
        ensure!(
            !self.c_compiler.is_empty() && !self.c_compiler.contains(['\n', '\r']),
            "The C compiler name is invalid"
        );
        for (name, program) in [
            ("Swift compiler", &self.swift_compiler),
            ("Kotlin compiler", &self.kotlin_compiler),
            ("Java runtime", &self.java),
        ] {
            ensure!(
                !program.is_empty() && !program.contains(['\n', '\r']),
                "The {name} name is invalid"
            );
        }
        ensure!(
            self.lane.includes_rust()
                || (self.daemons.is_empty() && self.codegen_backends.is_empty()),
            "Rust candidates need a Rust lane"
        );
        ensure!(
            self.daemons
                .iter()
                .all(|backend| matches!(backend, RustBackend::RaJit | RustBackend::Rustd)),
            "The daemon list contains a non-daemon backend"
        );
        ensure!(
            self.codegen_backends
                .iter()
                .all(|backend| matches!(backend, RustBackend::CgClif | RustBackend::CgGcc)),
            "The codegen list contains a different backend type"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    Pass,
    Mismatch,
    OracleDisagreement,
    CompilerFailure,
    ExecutionFailure,
    Timeout,
    StorageLimit,
    Unavailable,
    Unverified,
    InvalidOutput,
    HarnessError,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Observation {
    pub(crate) backend: String,
    pub(crate) phase: String,
    pub(crate) outcome: Outcome,
    pub(crate) values: Option<Vec<u64>>,
    pub(crate) note: String,
    pub(crate) process: Option<ProcessOutput>,
    pub(crate) rust_run: Option<RustRun>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CaseReport {
    pub(crate) schema: u32,
    pub(crate) seed: u64,
    pub(crate) expected: Vec<u64>,
    pub(crate) observations: Vec<Observation>,
}

impl CaseReport {
    pub(crate) fn passed(&self) -> bool {
        !self.observations.is_empty()
            && self
                .observations
                .iter()
                .all(|item| item.outcome == Outcome::Pass)
    }
}

#[derive(Serialize)]
struct CampaignReport {
    schema: u32,
    lab_version: &'static str,
    cranelift_version: &'static str,
    host_os: &'static str,
    wasmtime_version: &'static str,
    host_arch: &'static str,
    config: RunConfig,
    seed: u64,
    size: usize,
    requested_cases: u32,
    completed_cases: usize,
    passed_cases: usize,
    failed_cases: usize,
    failure_groups: BTreeMap<String, Vec<String>>,
    results: Vec<CaseReport>,
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let file = File::create(path).with_context(|| format!("Create {}", path.display()))?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, value)
        .with_context(|| format!("Write {}", path.display()))?;
    writer
        .flush()
        .with_context(|| format!("Flush {}", path.display()))
}

pub fn reserve_directory(path: &Path) -> Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(path)
        .with_context(|| format!("Create a new output directory at {}", path.display()))
}

pub fn default_output(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    PathBuf::from("runs").join(format!("{prefix}-{nanos}-{}", std::process::id()))
}

pub fn save_bundle(
    directory: &Path,
    case: &Case,
    config: &RunConfig,
    report: Option<&CaseReport>,
) -> Result<()> {
    case.validate()?;
    write_json(&directory.join("case.json"), case)?;
    write_json(&directory.join("config.json"), config)?;
    fs::write(directory.join("case.rs"), case.to_rust())?;
    fs::write(directory.join("case.clif"), case.to_clif()?)?;
    fs::write(directory.join("case.c"), case.to_c())?;
    fs::write(directory.join("case.wasm"), wasm::encode(case)?)?;
    for language in [Language::Swift, Language::Kotlin] {
        fs::write(
            directory.join(language.source_name()),
            language.source(case),
        )?;
    }
    if let Some(report) = report {
        write_json(&directory.join("report.json"), report)?;
    }
    Ok(())
}

fn process_outcome(process: &ProcessOutput, build: bool) -> Outcome {
    match process.status {
        ProcessStatus::Success => Outcome::Pass,
        ProcessStatus::Timeout => Outcome::Timeout,
        ProcessStatus::StorageLimit => Outcome::StorageLimit,
        ProcessStatus::Failure => {
            if process.stderr.contains("no such command:")
                || process.stderr.contains("toolchain")
                    && process.stderr.contains("is not installed")
            {
                Outcome::Unavailable
            } else if build {
                Outcome::CompilerFailure
            } else {
                Outcome::ExecutionFailure
            }
        }
    }
}

fn error_observation(backend: &str, error: anyhow::Error) -> Observation {
    let unavailable = error.downcast_ref::<UnavailableTool>().is_some()
        || error.chain().any(|source| {
            source
                .downcast_ref::<std::io::Error>()
                .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        });
    Observation {
        backend: backend.to_owned(),
        phase: "launch".to_owned(),
        outcome: if unavailable {
            Outcome::Unavailable
        } else {
            Outcome::HarnessError
        },
        values: None,
        note: format!("{error:#}"),
        process: None,
        rust_run: None,
    }
}

fn compare(observation: &mut Observation, expected: &[u64], oracle: bool) {
    if observation.outcome != Outcome::Pass {
        return;
    }
    if observation.values.as_deref() != Some(expected) {
        observation.outcome = if oracle {
            Outcome::OracleDisagreement
        } else {
            Outcome::Mismatch
        };
        observation.note = if oracle {
            "The reference result differs from the integer model".to_owned()
        } else {
            "The candidate result differs from the reference".to_owned()
        };
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerTimings {
    worker_engine_ns: u64,
    worker_capture_ns: u64,
    worker_encode_ns: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClifWorkerReport {
    values: Vec<u64>,
    counters: Option<Snapshot>,
    timings: Option<WorkerTimings>,
}

struct WorkerResponse<'a> {
    values: &'a [u64],
    counters: Option<&'a Snapshot>,
    engine_ns: u64,
    capture_ns: u64,
}

impl Serialize for WorkerResponse<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut report = serializer.serialize_struct("ClifWorkerReport", 3)?;
        report.serialize_field("values", self.values)?;
        let start = Instant::now();
        report.serialize_field("counters", &self.counters)?;
        // Counter output is one interval. It excludes values and timing fields.
        let encode_ns = elapsed_ns(start);
        let timings = self.counters.map(|_| WorkerTimings {
            worker_engine_ns: self.engine_ns,
            worker_capture_ns: self.capture_ns,
            worker_encode_ns: encode_ns,
        });
        report.serialize_field("timings", &timings)?;
        report.end()
    }
}

fn elapsed_ns(start: Instant) -> u64 {
    start.elapsed().as_nanos().min(u64::MAX as u128) as u64
}

pub fn write_worker_report(
    values: Vec<u64>,
    counters: Option<Snapshot>,
    engine_ns: u64,
    capture_ns: u64,
) -> Result<()> {
    let stdout = std::io::stdout();
    let mut writer = BufWriter::new(stdout.lock());
    serde_json::to_writer(
        &mut writer,
        &WorkerResponse {
            values: &values,
            counters: counters.as_ref(),
            engine_ns,
            capture_ns,
        },
    )
    .context("Encode the CLIF worker result")?;
    writer.write_all(b"\n")?;
    writer.flush().context("Write the CLIF worker result")
}

fn decode_clif_report(
    stdout: &str,
    input_count: usize,
    collect_counters: bool,
    record: impl FnOnce(Snapshot, CounterTimings) -> Result<()>,
) -> Result<Vec<u64>> {
    let start = Instant::now();
    let report: ClifWorkerReport =
        serde_json::from_str(stdout).context("Decode the CLIF worker result")?;
    let decode_ns = elapsed_ns(start);
    if collect_counters {
        let counters = report
            .counters
            .context("The CLIF worker omitted LLVM counter evidence")?;
        let timings = report
            .timings
            .context("The CLIF worker omitted counter timing evidence")?;
        record(
            counters,
            CounterTimings {
                worker_engine_ns: timings.worker_engine_ns,
                worker_capture_ns: timings.worker_capture_ns,
                worker_encode_ns: timings.worker_encode_ns,
                worker_decode_ns: decode_ns,
                worker_payload_bytes: stdout.len() as u64,
                ..CounterTimings::default()
            },
        )
        .context("Validate the CLIF worker counter evidence")?;
    } else {
        ensure!(
            report.counters.is_none(),
            "The CLIF worker returned unrequested LLVM counters"
        );
        ensure!(
            report.timings.is_none(),
            "The CLIF worker returned unrequested counter timing evidence"
        );
    }
    ensure!(
        report.values.len() == input_count,
        "The worker result does not match the case input count"
    );
    Ok(report.values)
}

fn worker(
    case_path: &Path,
    mode: &str,
    input_count: usize,
    timeout: Duration,
) -> Result<Observation> {
    let backend = format!("clif-{mode}");
    let collect_counters = coverage_runtime::is_collecting();
    let result = (|| -> Result<ProcessOutput> {
        let mut command = Command::new(std::env::current_exe()?);
        command
            .args(["worker", "--case"])
            .arg(case_path)
            .args(["--mode", mode]);
        if collect_counters {
            command.arg("--collect-counters");
        }
        run_command(&mut command, timeout)
    })();
    let mut process = match result {
        Ok(process) => process,
        Err(error) => return Ok(error_observation(&backend, error)),
    };
    let mut outcome = process_outcome(&process, true);
    let mut note = String::new();
    let values = if outcome == Outcome::Pass {
        let parsed = if collect_counters {
            // Consume the counter payload. Case reports retain only process metadata.
            let stdout = std::mem::take(&mut process.stdout);
            decode_clif_report(&stdout, input_count, true, coverage_runtime::record)
        } else {
            decode_clif_report(
                &process.stdout,
                input_count,
                false,
                coverage_runtime::record,
            )
        };
        match parsed {
            Ok(values) => Some(values),
            Err(error) if collect_counters => {
                return Err(error).with_context(|| format!("Read {backend} replay evidence"));
            }
            Err(error) => {
                outcome = Outcome::InvalidOutput;
                note = format!("{error:#}");
                None
            }
        }
    } else {
        None
    };
    Ok(Observation {
        backend,
        phase: "compile_and_execute".to_owned(),
        outcome,
        values,
        note,
        process: Some(process),
        rust_run: None,
    })
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WasmWorkerReport {
    pub(crate) schema: u32,
    pub(crate) wasmtime_version: String,
    pub(crate) strategy: String,
    pub(crate) module_blake3: String,
    pub(crate) host_os: String,
    pub(crate) host_arch: String,
    pub(crate) values: Vec<u64>,
}

fn wasm_worker(
    case_path: &Path,
    module_path: &Path,
    strategy: &str,
    module_hash: &str,
    input_count: usize,
    timeout: Duration,
) -> Observation {
    let backend = format!("wasm-{strategy}");
    let result = (|| -> Result<ProcessOutput> {
        let mut command = Command::new(std::env::current_exe()?);
        command
            .args(["wasm-worker", "--case"])
            .arg(case_path)
            .arg("--module")
            .arg(module_path)
            .args(["--strategy", strategy]);
        run_command(&mut command, timeout)
    })();
    let process = match result {
        Ok(process) => process,
        Err(error) => return error_observation(&backend, error),
    };
    let mut outcome = process_outcome(&process, true);
    let mut values = None;
    let mut note = String::new();
    if outcome == Outcome::Pass {
        match serde_json::from_str::<WasmWorkerReport>(&process.stdout) {
            Ok(report)
                if report.schema == 1
                    && report.wasmtime_version == wasm::WASMTIME_VERSION
                    && report.strategy == strategy
                    && report.module_blake3 == module_hash
                    && report.host_os == std::env::consts::OS
                    && report.host_arch == std::env::consts::ARCH =>
            {
                note = format!(
                    "Wasmtime: {}\nStrategy: {}\nModule BLAKE3: {}\nHost: {} {}\n",
                    report.wasmtime_version,
                    report.strategy,
                    report.module_blake3,
                    report.host_os,
                    report.host_arch
                );
                if report.values.len() == input_count {
                    values = Some(report.values);
                } else {
                    outcome = Outcome::InvalidOutput;
                    note.push_str("The Wasm result count differs from the case input count");
                }
            }
            Ok(_) => {
                outcome = Outcome::Unverified;
                note = "The Wasm worker identity differs from the requested compiler or module"
                    .to_owned();
            }
            Err(error) => {
                outcome = Outcome::InvalidOutput;
                note = format!("Decode the Wasm worker result: {error}");
            }
        }
    }
    Observation {
        backend,
        phase: "compile_and_execute".to_owned(),
        outcome,
        values,
        note,
        process: Some(process),
        rust_run: None,
    }
}

fn rust_observation(
    runner: &mut RustRunner,
    case: &Case,
    backend: RustBackend,
    opt: u8,
) -> Observation {
    let name = match backend {
        RustBackend::Rustc | RustBackend::CgClif | RustBackend::CgGcc => {
            format!("{}-O{opt}", backend.name())
        }
        RustBackend::RaJit | RustBackend::Rustd => backend.name().to_owned(),
    };
    let run = match runner.run(case, backend, opt) {
        Ok(run) => run,
        Err(error) => return error_observation(&name, error),
    };
    let mut outcome = process_outcome(&run.build, true);
    let mut phase = "build";
    let mut note = run.evidence.clone();
    let mut values = None;
    if outcome == Outcome::Pass {
        phase = "execute";
        if let Some(execution) = &run.execution {
            outcome = process_outcome(execution, false);
            if outcome == Outcome::Pass {
                let parsed: Result<Vec<u64>, _> =
                    execution.stdout.lines().map(str::parse).collect();
                match parsed {
                    Ok(parsed) if parsed.len() == case.inputs.len() => values = Some(parsed),
                    _ => {
                        outcome = Outcome::InvalidOutput;
                        note.push_str(
                            "\nThe executable result does not match the case input count",
                        );
                    }
                }
            }
        } else {
            outcome = Outcome::HarnessError;
            note.push_str("\nThe build succeeded but no execution result exists");
        }
    }
    if outcome == Outcome::Pass && !run.backend_verified {
        outcome = Outcome::Unverified;
        note.push_str("\nNo evidence proves candidate compiler execution");
    }
    Observation {
        backend: name,
        phase: phase.to_owned(),
        outcome,
        values,
        note,
        process: None,
        rust_run: Some(run),
    }
}

fn c_observation(
    work: &Path,
    case: &Case,
    compiler: &str,
    optimization: u8,
    timeout: Duration,
) -> Result<Observation> {
    let backend = format!("c-o{optimization}");
    let directory = work.join("c").join(format!("{:016x}", case.seed));
    fs::create_dir_all(&directory)?;
    let source = directory.join("case.c");
    fs::write(&source, case.to_c())?;
    let binary = directory.join("program");
    let mut compile = Command::new(compiler);
    compile
        .current_dir(&directory)
        .arg("-std=c11")
        .arg(format!("-O{optimization}"))
        .arg(&source)
        .arg("-o")
        .arg(&binary);
    let compiled = match run_command(&mut compile, timeout) {
        Ok(process) => process,
        Err(error) => return Ok(error_observation(&backend, error)),
    };
    let mut outcome = process_outcome(&compiled, true);
    if outcome == Outcome::Pass {
        let mut execution = Command::new(&binary);
        execution.current_dir(&directory);
        let run = match run_command(&mut execution, timeout) {
            Ok(process) => process,
            Err(error) => return Ok(error_observation(&backend, error)),
        };
        outcome = process_outcome(&run, false);
        let values = if outcome == Outcome::Pass {
            match run
                .stdout
                .split_whitespace()
                .map(str::parse::<u64>)
                .collect::<std::result::Result<Vec<_>, _>>()
            {
                Ok(values) if values.len() == case.inputs.len() => Some(values),
                Ok(_) => {
                    outcome = Outcome::InvalidOutput;
                    None
                }
                Err(_) => {
                    outcome = Outcome::InvalidOutput;
                    None
                }
            }
        } else {
            None
        };
        return Ok(Observation {
            backend,
            phase: "execute".to_owned(),
            outcome,
            values,
            note: format!("Compiled with {compiler} -O{optimization}"),
            process: Some(run),
            rust_run: None,
        });
    }
    Ok(Observation {
        backend,
        phase: "compile".to_owned(),
        outcome,
        values: None,
        note: format!("Compiled with {compiler} -O{optimization}"),
        process: Some(compiled),
        rust_run: None,
    })
}

fn source_observation(
    source_directory: &Path,
    input_count: usize,
    config: &RunConfig,
    language: Language,
    optimized: bool,
) -> Result<Observation> {
    let backend = language.backend(optimized);
    let source = source_directory.join(language.source_name());
    let directory = source_directory.join(backend);
    fs::create_dir_all(&directory)?;
    let artifact = directory.join(language.artifact_name());
    let compiler = match language {
        Language::Swift => &config.swift_compiler,
        Language::Kotlin => &config.kotlin_compiler,
    };
    let mut compile = language.compile_command(compiler, optimized, &source, &artifact);
    compile.current_dir(&directory);
    let note = format!("Compiler command: {compile:?}");
    let timeout = Duration::from_millis(config.timeout_ms);
    let compiled = match run_command(&mut compile, timeout) {
        Ok(process) => process,
        Err(error) => return Ok(error_observation(backend, error)),
    };
    let outcome = process_outcome(&compiled, true);
    if outcome != Outcome::Pass {
        return Ok(Observation {
            backend: backend.to_owned(),
            phase: "compile".to_owned(),
            outcome,
            values: None,
            note,
            process: Some(compiled),
            rust_run: None,
        });
    }
    let mut execution = language.execution_command(&config.java, &artifact);
    execution.current_dir(&directory);
    let run = match run_command(&mut execution, timeout) {
        Ok(process) => process,
        Err(error) => return Ok(error_observation(backend, error)),
    };
    let mut outcome = process_outcome(&run, false);
    let values = if outcome == Outcome::Pass {
        match run
            .stdout
            .split_whitespace()
            .map(str::parse::<u64>)
            .collect::<std::result::Result<Vec<_>, _>>()
        {
            Ok(values) if values.len() == input_count => Some(values),
            _ => {
                outcome = Outcome::InvalidOutput;
                None
            }
        }
    } else {
        None
    };
    Ok(Observation {
        backend: backend.to_owned(),
        phase: "execute".to_owned(),
        outcome,
        values,
        note,
        process: Some(run),
        rust_run: None,
    })
}

pub(crate) fn evaluate(
    case: &Case,
    config: &RunConfig,
    work: &Path,
    rust: &mut Option<RustRunner>,
) -> Result<CaseReport> {
    case.validate()?;
    let case_path = work.join("case.json");
    write_json(&case_path, case)?;
    let expected = case.expected();
    let mut observations = Vec::new();
    if config.lane.includes_clif() {
        let timeout = Duration::from_millis(config.timeout_ms);
        let mut reference = worker(&case_path, "interpreter", case.inputs.len(), timeout)?;
        compare(&mut reference, &expected, true);
        let reference_values = reference.values.clone();
        observations.push(reference);
        if let Some(reference_values) = reference_values {
            for mode in ["none", "speed", "speed_and_size"] {
                let mut candidate = worker(&case_path, mode, case.inputs.len(), timeout)?;
                compare(&mut candidate, &reference_values, false);
                observations.push(candidate);
            }
        }
    }
    if config.lane.includes_c() {
        let timeout = Duration::from_millis(config.timeout_ms);
        let mut reference = c_observation(work, case, &config.c_compiler, 0, timeout)?;
        compare(&mut reference, &expected, true);
        let reference_values = reference.values.clone();
        observations.push(reference);
        if let Some(reference_values) = reference_values {
            let mut candidate = c_observation(work, case, &config.c_compiler, 2, timeout)?;
            compare(&mut candidate, &reference_values, false);
            observations.push(candidate);
        }
    }
    for (language, selected) in [
        (Language::Swift, config.lane.includes_swift()),
        (Language::Kotlin, config.lane.includes_kotlin()),
    ] {
        if !selected {
            continue;
        }
        let directory = work
            .join(language.name())
            .join(format!("{:016x}", case.seed));
        fs::create_dir_all(&directory)?;
        fs::write(
            directory.join(language.source_name()),
            language.source(case),
        )?;
        let mut reference =
            source_observation(&directory, case.inputs.len(), config, language, false)?;
        compare(&mut reference, &expected, true);
        let candidate = if let Some(reference_values) = reference.values.as_deref() {
            let mut candidate =
                source_observation(&directory, case.inputs.len(), config, language, true)?;
            compare(&mut candidate, reference_values, false);
            Some(candidate)
        } else {
            None
        };
        observations.push(reference);
        if let Some(candidate) = candidate {
            observations.push(candidate);
        }
    }
    if config.lane.includes_wasm() {
        let bytes = wasm::encode(case)?;
        let module_path = work.join("case.wasm");
        fs::write(&module_path, &bytes)?;
        let module_hash = blake3::hash(&bytes).to_hex().to_string();
        let timeout = Duration::from_millis(config.timeout_ms);
        for strategy in ["cranelift", "winch"] {
            let mut observation = wasm_worker(
                &case_path,
                &module_path,
                strategy,
                &module_hash,
                case.inputs.len(),
                timeout,
            );
            compare(&mut observation, &expected, strategy == "cranelift");
            observations.push(observation);
        }
    }
    if config.lane.includes_rust() {
        if rust.is_none() {
            *rust = Some(RustRunner::new(
                work,
                &config.toolchain,
                Duration::from_millis(config.timeout_ms),
            )?);
            rust.as_mut()
                .context("The Rust runner is absent")?
                .set_codegen_config(config.codegen.clone());
        }
        let runner = rust.as_mut().context("The Rust runner is absent")?;
        let mut reference = rust_observation(runner, case, RustBackend::Rustc, 0);
        compare(&mut reference, &expected, true);
        let reference_values = reference.values.clone();
        observations.push(reference);
        if let Some(reference_values) = reference_values {
            let mut optimized = rust_observation(runner, case, RustBackend::Rustc, 2);
            compare(&mut optimized, &reference_values, false);
            observations.push(optimized);
            for backend in &config.daemons {
                let mut candidate = rust_observation(runner, case, *backend, 0);
                compare(&mut candidate, &reference_values, false);
                observations.push(candidate);
            }
            for backend in &config.codegen_backends {
                for opt in [0, 2] {
                    let mut candidate = rust_observation(runner, case, *backend, opt);
                    compare(&mut candidate, &reference_values, false);
                    observations.push(candidate);
                }
            }
        }
    }
    Ok(CaseReport {
        schema: 1,
        seed: case.seed,
        expected,
        observations,
    })
}

fn fingerprint(observation: &Observation) -> String {
    let mut hash = blake3::Hasher::new();
    hash.update(observation.backend.as_bytes());
    hash.update(format!("{:?}:{}", observation.outcome, observation.phase).as_bytes());
    if let Some(process) = &observation.process {
        hash.update(format!("{:?}", process.exit_code).as_bytes());
    }
    if let Some(run) = &observation.rust_run {
        hash.update(format!("{:?}", run.build.exit_code).as_bytes());
        if let Some(execution) = &run.execution {
            hash.update(format!("{:?}", execution.exit_code).as_bytes());
        }
    }
    hash.finalize().to_hex()[..16].to_owned()
}

pub fn campaign(out: &Path, seed: u64, cases: u32, size: usize, config: RunConfig) -> Result<bool> {
    config.validate()?;
    reserve_directory(out)?;
    let out = fs::canonicalize(out)?;
    let work = out.join("work");
    fs::create_dir(&work)?;
    fs::create_dir(out.join("failures"))?;
    let mut rust = None;
    let mut report = CampaignReport {
        schema: 1,
        lab_version: env!("CARGO_PKG_VERSION"),
        cranelift_version: cranelift_codegen::VERSION,
        host_os: std::env::consts::OS,
        wasmtime_version: wasm::WASMTIME_VERSION,
        host_arch: std::env::consts::ARCH,
        config,
        seed,
        size,
        requested_cases: cases,
        completed_cases: 0,
        passed_cases: 0,
        failed_cases: 0,
        failure_groups: BTreeMap::new(),
        results: Vec::new(),
    };
    for index in 0..cases {
        let case = generate(seed.wrapping_add(u64::from(index)), size);
        let result = evaluate(&case, &report.config, &work, &mut rust)?;
        if result.passed() {
            report.passed_cases += 1;
        } else {
            report.failed_cases += 1;
            let name = format!("case-{index:06}-seed-{}", case.seed);
            let bundle = out.join("failures").join(&name);
            fs::create_dir(&bundle)?;
            save_bundle(&bundle, &case, &report.config, Some(&result))?;
            for observation in &result.observations {
                if observation.outcome != Outcome::Pass {
                    report
                        .failure_groups
                        .entry(fingerprint(observation))
                        .or_default()
                        .push(name.clone());
                }
            }
        }
        report.completed_cases += 1;
        println!(
            "case {} seed {}: {}",
            index + 1,
            case.seed,
            if result.passed() { "pass" } else { "failure" }
        );
        report.results.push(result);
        write_json(&out.join("campaign.json"), &report)?;
    }
    println!(
        "Cases: {} pass, {} fail",
        report.passed_cases, report.failed_cases
    );
    println!("Report: {}", out.join("campaign.json").display());
    Ok(report.failed_cases == 0)
}

pub fn replay(bundle: &Path, out: &Path) -> Result<bool> {
    let case: Case = serde_json::from_slice(&fs::read(bundle.join("case.json"))?)
        .context("Read the case schema")?;
    let config: RunConfig = serde_json::from_slice(&fs::read(bundle.join("config.json"))?)
        .context("Read the replay configuration")?;
    case.validate()?;
    config.validate()?;
    reserve_directory(out)?;
    let out = fs::canonicalize(out)?;
    let work = out.join("work");
    fs::create_dir(&work)?;
    let result = evaluate(&case, &config, &work, &mut None)?;
    save_bundle(&out, &case, &config, Some(&result))?;
    if !coverage_runtime::is_collecting() {
        println!(
            "Replay seed {}: {}",
            case.seed,
            if result.passed() { "pass" } else { "failure" }
        );
        println!("Report: {}", out.join("report.json").display());
    }
    Ok(result.passed())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn successful(values: Vec<u64>) -> Observation {
        Observation {
            backend: "candidate".to_owned(),
            phase: "execute".to_owned(),
            outcome: Outcome::Pass,
            values: Some(values),
            note: String::new(),
            process: None,
            rust_run: None,
        }
    }

    #[test]
    fn mismatches_do_not_hide_reference_disagreement() {
        let mut reference = successful(vec![0, u64::MAX]);
        compare(&mut reference, &[0, 1], true);
        assert_eq!(reference.outcome, Outcome::OracleDisagreement);
        let mut candidate = successful(vec![0, 1]);
        compare(&mut candidate, &[0, u64::MAX], false);
        assert_eq!(candidate.outcome, Outcome::Mismatch);
    }

    #[test]
    fn unavailable_and_unverified_candidates_cannot_pass() {
        let mut candidate = successful(vec![7]);
        candidate.outcome = Outcome::Unverified;
        compare(&mut candidate, &[7], false);
        let report = CaseReport {
            schema: 1,
            seed: 1,
            expected: vec![7],
            observations: vec![candidate],
        };
        assert!(!report.passed());
    }

    fn counter_report(counters: &str) -> String {
        format!(
            r#"{{"values":[7],"counters":{counters},"timings":{{"worker_engine_ns":23,"worker_capture_ns":5,"worker_encode_ns":7}}}}"#
        )
    }

    #[test]
    fn clif_workers_reject_missing_or_malformed_evidence() {
        for stdout in [
            r#"{"values":[7],"counters":null}"#,
            r#"{"values":[7]}"#,
            r#"{"values":[7],"counters":{"version":11,"functions":[]}}"#,
            r#"{"values":[7],"counters":{"version":11,"functions":[]}"#,
            r#"[7]"#,
        ] {
            assert!(
                decode_clif_report(stdout, 1, true, |_, _| {
                    panic!("Incomplete evidence must not reach the numeric merge")
                })
                .is_err()
            );
        }
    }

    #[test]
    fn clif_workers_reject_invalid_counters_before_numeric_acceptance() {
        for counters in [
            r#"{"version":11}"#,
            r#"{"version":10,"functions":[]}"#,
            r#"{"version":1152921504606846987,"functions":[]}"#,
            r#"{"version":11,"functions":[{"name_hash":1,"func_hash":2,"counters":[]}]}"#,
            r#"{"version":11,"functions":[{"name_hash":1,"func_hash":2,"counters":[1]},{"name_hash":1,"func_hash":2,"counters":[2]}]}"#,
        ] {
            let stdout = counter_report(counters);
            assert!(
                decode_clif_report(&stdout, 1, true, |snapshot, _| {
                    Snapshot {
                        version: 11,
                        functions: Vec::new(),
                    }
                    .merge(snapshot)
                })
                .is_err()
            );
        }
        let stdout = counter_report(r#"{"version":11,"functions":[]}"#);
        let error = decode_clif_report(&stdout, 1, true, |_, _| {
            anyhow::bail!("Worker counters contain an unknown LLVM function identity")
        })
        .unwrap_err();
        assert!(format!("{error:#}").contains("unknown LLVM function identity"));
    }

    #[test]
    fn clif_workers_reject_incomplete_or_forged_timing_evidence() {
        for timings in [
            "null",
            r#"{"worker_engine_ns":1,"worker_capture_ns":2}"#,
            r#"{"worker_engine_ns":-1,"worker_capture_ns":2,"worker_encode_ns":3}"#,
            r#"{"worker_engine_ns":1,"worker_capture_ns":2,"worker_encode_ns":3,"worker_payload_bytes":1}"#,
            r#"{"worker_engine_ns":1,"worker_capture_ns":2,"worker_encode_ns":3,"merge_ns":1}"#,
        ] {
            let stdout = format!(
                r#"{{"values":[7],"counters":{{"version":11,"functions":[]}},"timings":{timings}}}"#
            );
            assert!(
                decode_clif_report(&stdout, 1, true, |_, _| {
                    panic!("Invalid timing evidence must not reach the numeric merge")
                })
                .is_err()
            );
        }
    }

    #[test]
    fn clif_workers_record_counters_before_values() {
        let mut recorded = false;
        let stdout = counter_report(r#"{"version":11,"functions":[]}"#);
        let values = decode_clif_report(&stdout, 1, true, |_, _| {
            recorded = true;
            Ok(())
        })
        .unwrap();
        assert!(recorded);
        assert_eq!(values, [7]);
        recorded = false;
        assert!(
            decode_clif_report(&stdout, 2, true, |_, _| {
                recorded = true;
                Ok(())
            })
            .is_err()
        );
        assert!(recorded);
    }

    #[test]
    fn normal_clif_workers_need_no_counter_runtime() {
        let values = decode_clif_report(r#"{"values":[7],"counters":null}"#, 1, false, |_, _| {
            panic!("Normal workers must not record counters")
        })
        .unwrap();
        assert_eq!(values, [7]);
        assert!(
            decode_clif_report(r#"{"values":[],"counters":null}"#, 1, false, |_, _| Ok(()))
                .is_err()
        );
        assert!(
            decode_clif_report(
                r#"{"values":[7],"counters":{"version":11,"functions":[]}}"#,
                1,
                false,
                |_, _| Ok(()),
            )
            .is_err()
        );
        assert!(
            decode_clif_report(
                r#"{"values":[7],"counters":null,"timings":{"worker_engine_ns":1,"worker_capture_ns":2,"worker_encode_ns":3}}"#,
                1,
                false,
                |_, _| panic!("Normal workers must not record counters"),
            )
            .is_err()
        );
    }
}
