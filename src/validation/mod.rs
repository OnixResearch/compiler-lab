//! Compiler checks with explicit identities and bounded child processes.

pub mod adapter_conformance;
pub mod assembly_proof;
mod ast_grep;
pub mod binary_proof;
pub mod build_system;
pub mod cache_protocol;
pub mod clif_checker;
pub mod conformance;
pub mod corpus;
pub mod daemon;
pub mod debugger;
pub mod ecosystem;
pub mod elf_facts;
pub mod guard_memory;
pub mod hardware;
pub mod hermetic_llvm;
pub mod incremental;
pub mod isolation;
#[cfg(feature = "validation-schema")]
pub mod json_schema;
pub mod jvm;
pub mod kani;
pub mod lean_recheck;
pub mod lifecycle;
pub mod llvm_pair;
pub mod llvm_translation;
pub mod matrix;
pub mod mca;
pub mod memory;
pub mod mir;
pub mod mm0_certificate;
pub mod optimization_pilot;
#[cfg(feature = "validation-verus")]
pub mod oracle_matrix;
pub mod pipeline;
pub mod process_net;
pub mod provenance;
pub mod regression;
pub mod relax;
pub mod relax_live;
pub mod relibc;
#[cfg(feature = "validation-verus")]
pub mod repair;
#[cfg(feature = "validation-verus")]
mod repair_audit;
mod repair_checker;
#[cfg(feature = "validation-verus")]
mod repair_contract;
pub mod repair_protocol;
#[cfg(feature = "validation-verus")]
mod repair_provenance;
pub mod repair_semantics;
mod repair_support;
pub mod revisions;
pub mod riscv_proof;
pub mod rtl_comparison;
pub mod rtl_equivalence;
pub mod rtl_protocol;
pub mod rtl_source;
pub mod rtl_synthesis;
pub mod self_profile;
pub mod semantic;
pub mod snapshots;
pub mod source_fuzz;
pub mod sql_rust;
#[cfg(feature = "validation-verus")]
pub mod statement_audit;
pub mod target;
pub mod terrane;
pub mod tools;
pub mod vein_equiv;
pub mod vein_mir;
#[cfg(feature = "validation-verus")]
pub mod verus_artifact;
pub mod wasm2c;
pub mod wasm_proof;

use crate::codegen::{CodegenSelection, GccConfig};
use crate::process::{
    ProcessOutput, ProcessStatus, run_command_to_file_with_budget, run_command_traced,
    run_command_with_budget,
};
use crate::rust_backend::{CompilerSetupTimeout, CompilerStorageStop, UnavailableTool};
use crate::storage::{StorageBudget, StorageLimitError, StorageLimits};
use anyhow::{Context, Result, ensure};
use clap::{Args, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Duration;

#[derive(Debug, Subcommand)]
#[allow(clippy::large_enum_variant)]
pub enum Checks {
    /// Compare clean and retained compiler states across source edits.
    Revisions(revisions::Options),
    /// Check cache publication models and recorded revision events.
    CacheProtocol(cache_protocol::Options),
    /// Check native allocation dataflow, spills, and retained compilation identity.
    ClifChecker(clif_checker::Options),
    /// Check MIR with the selected compiler and validation flags.
    Mir(mir::Options),
    /// Execute Rust semantic fixtures or a pinned upstream suite.
    Conformance(conformance::Options),
    /// Export and reproduce a saved compiler failure.
    Regression(regression::Options),
    /// Compare check, build, and test results for pinned projects.
    Corpus(corpus::Options),
    /// Inspect actual breakpoints, local values, and stack frames.
    Debugger(debugger::Options),
    /// Export bounded ELF facts and fixed queries over explicit retained inputs.
    ElfFacts(elf_facts::Options),
    /// Check guarded-load hoisting against a frozen cache observation model.
    GuardMemory(guard_memory::Options),
    /// Compile mutations of an explicit Rust source corpus.
    SourceFuzz(source_fuzz::Options),
    /// Run selected checks for several Rust backends.
    Matrix(matrix::Options),
    /// Record llvm-mca estimates for one retained assembly block.
    Mca(mca::Options),
    /// Compare the Charon and Eurydice pipeline with rustc.
    Pipeline(pipeline::Options),
    /// Check a finite process network against a compiled net and bounded channels.
    ProcessNet(process_net::Options),
    /// Classify native-tool adapter records and their bindings.
    AdapterConformance(adapter_conformance::Options),
    /// Capture or compare versioned MIR snapshots.
    Snapshots(snapshots::Options),
    /// Record identities for the external compiler and proof tools.
    Tools(tools::Options),
    /// Drive Verus and Vermilion external runners.
    Ecosystem(ecosystem::Options),
    /// Attribute front-end drift across two toolchain cells.
    Provenance(provenance::Options),
    #[cfg(feature = "validation-verus")]
    /// Ask runtime, Verus, and Lean about each generated mutant.
    OracleMatrix(oracle_matrix::Options),
    #[cfg(feature = "validation-verus")]
    /// Run external proof repair and recheck each candidate.
    Repair(repair::Options),
    /// Check repair acceptance models and recorded verifier events.
    RepairProtocol(repair_protocol::Options),
    /// Check a repair policy against a finite codec domain.
    RepairSemantics(repair_semantics::Options),
    /// Compare optional Rust build systems with direct Cargo products.
    BuildSystem(build_system::Options),
    #[cfg(feature = "validation-verus")]
    /// Audit frozen Lean statements with isolated SemantEq checks.
    StatementAudit(statement_audit::Options),
    /// Check final AArch64 bytes with a fresh HOL kernel.
    AssemblyProof(assembly_proof::Options),
    #[cfg(feature = "validation-verus")]
    /// Connect a checked Verus function to exact rustc bytes and HOL proofs.
    VerusArtifact(verus_artifact::Options),
    /// Check exact RISC-V bytes with the pinned Sail Lean model.
    RiscvProof(riscv_proof::Options),
    /// Check external combinational RTL candidates against a signed-scale contract.
    RtlEquivalence(rtl_equivalence::Options),
    /// Check single-clock ready/valid and FIFO transition contracts at a finite bound.
    RtlProtocol(rtl_protocol::Options),
    /// Synthesize combinational RTL and retain comparable measurements.
    RtlSynthesis(rtl_synthesis::Options),
    /// Compare admitted synthesis measurements under one comparability key.
    RtlComparison(rtl_comparison::Options),
    /// Search for concrete inputs that execute each program location.
    SemanticCoverage(semantic::Options),
    /// Attach retained rustc self-profiles to a generated case.
    SelfProfile(self_profile::Options),
    /// Check exact Core Wasm bytes with the pinned WasmCert model.
    Wasm2c(wasm2c::Options),
    WasmProof(wasm_proof::Options),
    /// Admit caller-supplied LLVM IR pairs under one versioned relation.
    LlvmPair(llvm_pair::Options),
    /// Check caller-frozen MM0 certificates with the pinned parser-enabled mm0-c.
    Mm0Certificate(mm0_certificate::Options),
    /// Compare exact rustc and C LLVM optimization inputs.
    LlvmTranslation(llvm_translation::Options),
    /// Run a retained graph and LLVM optimization pilot with separate claim edges.
    OptimizationPilot(optimization_pilot::Options),
    /// Check a pinned static RISC-V binary with the upstream Rocq kernel.
    BinaryProof(binary_proof::Options),
    /// Check process lifecycle models and event traces with native Rust.
    Lifecycle(lifecycle::Options),
    /// Check filesystem and network isolation with native Rust probes.
    Isolation(isolation::Options),
    /// Check bounded symbolic properties with a pinned Kani verifier.
    Kani(kani::Options),
    /// Compare pinned Terrane arithmetic and record fresh local proofs.
    Terrane(terrane::Options),
    /// Check memory validity before native compiler comparisons.
    Memory(memory::Options),
    /// Compare host libc and static relibc with bounded C checks.
    Relibc(relibc::Options),
    /// Compare scalar cases under a pinned Relax host with the evaluator and rustc.
    Relax(relax::Options),
    /// Run bounded live-update scenarios under a pinned Relax host against Noble's corpus.
    RelaxLive(relax_live::Options),
    /// Validate versioned hardware contracts and supplied evidence receipts.
    Hardware(hardware::Options),
    /// Measure repeated small-edit incremental builds across frontend job counts.
    Incremental(incremental::Options),
    /// Compare generated Rust query rows with SQLite.
    SqlRust(sql_rust::Options),
    #[cfg(feature = "validation-schema")]
    /// Compare generated Rust deserialization with an independent JSON Schema validator.
    JsonSchema(json_schema::Options),
    /// Compare the native Rust reference with the pinned JVM codegen backend.
    Jvm(jvm::Options),
    /// Compare host and pinned LLVM toolchains on the same C cases.
    HermeticLlvm(hermetic_llvm::Options),
    /// Compile and execute an explicit target through a named runner.
    Target(target::Options),
    /// Independently audit a Vein Lean 4 equivalence certificate and optional Kani harness.
    VeinEquiv(vein_equiv::Options),
}

pub const DISABLED_CHECKS: &[(&str, &str)] = &[
    #[cfg(not(feature = "validation-schema"))]
    ("json-schema", "validation-schema"),
    #[cfg(not(feature = "validation-verus"))]
    ("oracle-matrix", "validation-verus"),
    #[cfg(not(feature = "validation-verus"))]
    ("repair", "validation-verus"),
    #[cfg(not(feature = "validation-verus"))]
    ("statement-audit", "validation-verus"),
    #[cfg(not(feature = "validation-verus"))]
    ("verus-artifact", "validation-verus"),
];

pub const fn disabled_checks_help() -> &'static str {
    macro_rules! help {
        ($schema:literal) => {
            concat!(
                "Checks not compiled in this binary:\n",
                $schema,
                "  oracle-matrix: build with --features validation-verus\n",
                "  repair: build with --features validation-verus\n",
                "  statement-audit: build with --features validation-verus\n",
                "  verus-artifact: build with --features validation-verus",
            )
        };
    }
    if cfg!(feature = "validation-schema") {
        help!("")
    } else {
        help!("  json-schema: build with --features validation-schema\n")
    }
}

pub fn execute(check: Checks) -> Result<bool> {
    match check {
        Checks::Revisions(options) => revisions::run(options),
        Checks::CacheProtocol(options) => cache_protocol::run(options),
        Checks::ClifChecker(options) => clif_checker::run(options),
        Checks::Mir(options) => mir::run(options),
        Checks::Conformance(options) => conformance::run(options),
        Checks::Regression(options) => regression::run(options),
        Checks::Corpus(options) => corpus::run(options),
        Checks::Debugger(options) => debugger::run(options),
        Checks::SourceFuzz(options) => source_fuzz::run(options),
        Checks::ElfFacts(options) => elf_facts::run(options),
        Checks::GuardMemory(options) => guard_memory::run(options),
        Checks::Matrix(options) => matrix::run(options),
        Checks::Mca(options) => mca::run(options),
        Checks::Pipeline(options) => pipeline::run(options),
        Checks::ProcessNet(options) => process_net::run(options),
        Checks::AdapterConformance(options) => adapter_conformance::run(options),
        Checks::Snapshots(options) => snapshots::run(options),
        Checks::Tools(options) => tools::run(options),
        Checks::Ecosystem(options) => ecosystem::run(options),
        Checks::Provenance(options) => provenance::run(options),
        #[cfg(feature = "validation-verus")]
        Checks::OracleMatrix(options) => oracle_matrix::run(options),
        #[cfg(feature = "validation-verus")]
        Checks::Repair(options) => repair::run(options),
        Checks::RepairProtocol(options) => repair_protocol::run(options),
        Checks::RepairSemantics(options) => repair_semantics::run(options),
        Checks::BinaryProof(options) => binary_proof::run(options),
        Checks::AssemblyProof(options) => assembly_proof::run(options),
        #[cfg(feature = "validation-verus")]
        Checks::VerusArtifact(options) => verus_artifact::run(options),
        Checks::RiscvProof(options) => riscv_proof::run(options),
        Checks::RtlEquivalence(options) => rtl_equivalence::run(options),
        Checks::RtlProtocol(options) => rtl_protocol::run(options),
        Checks::RtlSynthesis(options) => rtl_synthesis::run(options),
        Checks::RtlComparison(options) => rtl_comparison::run(options),
        Checks::SemanticCoverage(options) => semantic::run(options),
        Checks::SelfProfile(options) => self_profile::run(options),
        Checks::Wasm2c(options) => wasm2c::run(options),
        Checks::WasmProof(options) => wasm_proof::run(options),
        Checks::LlvmPair(options) => llvm_pair::run(options),
        Checks::Mm0Certificate(options) => mm0_certificate::run(options),
        Checks::LlvmTranslation(options) => llvm_translation::run(options),
        Checks::OptimizationPilot(options) => optimization_pilot::run(options),
        Checks::BuildSystem(options) => build_system::run(options),
        #[cfg(feature = "validation-verus")]
        Checks::StatementAudit(options) => statement_audit::run(options),
        Checks::Lifecycle(options) => lifecycle::run(options),
        Checks::Isolation(options) => isolation::run(options),
        Checks::Kani(options) => kani::run(options),
        Checks::Terrane(options) => terrane::run(options),
        Checks::Memory(options) => memory::run(options),
        Checks::Relibc(options) => relibc::run(options),
        Checks::Relax(options) => relax::run(options),
        Checks::RelaxLive(options) => relax_live::run(options),
        Checks::Hardware(options) => hardware::run(options),
        Checks::Incremental(options) => incremental::run(options),
        Checks::SqlRust(options) => sql_rust::run(options),
        #[cfg(feature = "validation-schema")]
        Checks::JsonSchema(options) => json_schema::run(options),
        Checks::Jvm(options) => jvm::run(options),
        Checks::HermeticLlvm(options) => hermetic_llvm::run(options),
        Checks::Target(options) => target::run(options),
        Checks::VeinEquiv(options) => vein_equiv::run(options),
    }
}

#[derive(Args, Debug, Clone, Serialize)]
pub struct CommonOptions {
    #[arg(long)]
    pub out: PathBuf,
    #[arg(long, default_value = crate::PINNED_RUST)]
    pub toolchain: String,
    #[arg(long, default_value_t = 30000, value_parser = clap::value_parser!(u64).range(1..=3600000))]
    pub timeout_ms: u64,
    #[arg(long, default_value_t = 2048, value_parser = clap::value_parser!(u64).range(1..))]
    pub max_storage_mib: u64,
    #[arg(long, default_value_t = 1024)]
    pub min_free_mib: u64,
    /// Check each captured command against the finite process lifecycle model.
    #[arg(long)]
    pub check_lifecycle: bool,
}

impl CommonOptions {
    pub fn session(&self) -> Result<Session> {
        ensure!(!self.toolchain.is_empty(), "The toolchain name is empty");
        ensure!(self.timeout_ms > 0, "The process timeout must exceed zero");
        let limits = StorageLimits {
            max_bytes: self
                .max_storage_mib
                .checked_mul(1024 * 1024)
                .context("The storage limit is too large")?,
            min_free_bytes: self
                .min_free_mib
                .checked_mul(1024 * 1024)
                .context("The free-space limit is too large")?,
        };
        ensure!(limits.max_bytes > 0, "The storage limit must exceed zero");
        if let Some(parent) = self
            .out
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
        {
            if parent.is_file() {
                anyhow::bail!(
                    "The output parent path is not a directory at {}",
                    parent.display()
                );
            }
            fs::create_dir_all(parent).with_context(|| {
                format!(
                    "The output parent path is not usable at {}",
                    parent.display()
                )
            })?;
        }
        fs::create_dir(&self.out).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                anyhow::anyhow!(
                    "The output path already exists at {}, so the command needs another path",
                    self.out.display()
                )
            } else {
                anyhow::Error::new(error).context(format!(
                    "The output directory is not usable at {}",
                    self.out.display()
                ))
            }
        })?;
        let root = self.out.canonicalize()?;
        let budget = StorageBudget::new(&root, limits)?;
        let mut session = Session {
            root,
            budget,
            timeout: Duration::from_millis(self.timeout_ms),
            deadline: None,
            limits,
            sequence: 0,
            lifecycle_checker: None,
            archives: BTreeMap::new(),
        };
        if self.check_lifecycle {
            session.lifecycle_checker = Some(lifecycle::runtime_identity(&session)?);
        }
        session.write("request.json", self)?;
        Ok(session)
    }
}

pub struct Session {
    pub root: PathBuf,
    pub budget: StorageBudget,
    pub timeout: Duration,
    pub(crate) deadline: Option<std::time::Instant>,
    limits: StorageLimits,
    sequence: u64,
    lifecycle_checker: Option<lifecycle::RuntimeIdentity>,
    archives: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
struct CommandEvidence {
    program: PathBuf,
    arguments: Vec<OsString>,
    directory: Option<PathBuf>,
    environment_blake3: BTreeMap<String, Option<String>>,
}

impl Session {
    fn command_archive(&mut self, label: &str, command: &Command) -> Result<PathBuf> {
        ensure!(!label.is_empty(), "The command label is empty");
        let label: String = label
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                    character
                } else {
                    '_'
                }
            })
            .collect();
        let relative = format!("commands/{:06}-{label}", self.sequence);
        self.sequence = self
            .sequence
            .checked_add(1)
            .context("The command counter is too large")?;
        let archive = self.root.join(&relative);
        let environment_blake3 = command
            .get_envs()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.map(|value| blake3::hash(value.as_encoded_bytes()).to_hex().to_string()),
                )
            })
            .collect();
        self.write(
            &format!("{relative}/command.json"),
            &CommandEvidence {
                program: PathBuf::from(command.get_program()),
                arguments: command.get_args().map(OsString::from).collect(),
                directory: command.get_current_dir().map(Path::to_owned),
                environment_blake3,
            },
        )?;
        self.archives.insert(label.to_owned(), relative);
        Ok(archive)
    }

    /// Return the archive directory for the last command with this label.
    pub fn archive(&self, label: &str) -> Option<PathBuf> {
        let relative = self.archives.get(label)?;
        Some(self.root.join(relative))
    }

    pub fn run(&mut self, label: &str, command: &mut Command) -> Result<ProcessOutput> {
        let archive = self.command_archive(label, command)?;
        self.capture(command, &archive, None)
    }

    pub fn run_to_file(
        &mut self,
        label: &str,
        command: &mut Command,
        stdout: &Path,
    ) -> Result<ProcessOutput> {
        let archive = self.command_archive(label, command)?;
        self.capture(command, &archive, Some(stdout))
    }

    fn capture(
        &self,
        command: &mut Command,
        archive: &Path,
        stdout: Option<&Path>,
    ) -> Result<ProcessOutput> {
        let timeout = if let Some(deadline) = self.deadline {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            ensure!(!remaining.is_zero(), "The session deadline expired");
            self.timeout.min(remaining)
        } else {
            self.timeout
        };
        let (result, trace) = if self.lifecycle_checker.is_some() {
            let (result, trace) = run_command_traced(command, timeout, stdout, Some(&self.budget));
            (result, Some(trace))
        } else {
            let result = match stdout {
                Some(path) => run_command_to_file_with_budget(command, timeout, path, &self.budget),
                None => run_command_with_budget(command, timeout, &self.budget),
            };
            (result, None)
        };
        let process_path = match &result {
            Ok(output) => {
                let relative = archive
                    .join("process.json")
                    .strip_prefix(&self.root)?
                    .to_owned();
                self.write(
                    relative
                        .to_str()
                        .context("The evidence path is not UTF-8")?,
                    &output,
                )?;
                relative
            }
            Err(error) => {
                let relative = archive
                    .join("error.json")
                    .strip_prefix(&self.root)?
                    .to_owned();
                self.write(relative.to_str().context("The evidence path is not UTF-8")?, &serde_json::json!({"outcome": Outcome::from_error(error), "error": format!("{error:#}")}))?;
                relative
            }
        };
        if let Some(trace) = trace {
            let relative = archive.strip_prefix(&self.root)?;
            let trace_path = relative.join("lifecycle-trace.json");
            self.write(
                trace_path
                    .to_str()
                    .context("The lifecycle trace path is not UTF-8")?,
                &trace,
            )?;
            let check = lifecycle::validate_runtime_trace(&trace)?;
            self.write(
                relative
                    .join("lifecycle-check.json")
                    .to_str()
                    .context("The lifecycle check path is not UTF-8")?,
                &serde_json::json!({
                    "schema": 1,
                    "kind": "observed_trace",
                    "checker": self.lifecycle_checker,
                    "command_blake3": hash_file(&archive.join("command.json"))?,
                    "process": {
                        "path": process_path,
                        "blake3": hash_file(&self.root.join(&process_path))?,
                    },
                    "process_completed": result.is_ok(),
                    "trace": {
                        "path": trace_path,
                        "blake3": hash_file(&self.root.join(&trace_path))?,
                    },
                    "check": check,
                }),
            )?;
            ensure!(
                result.is_err() || (check.outcome == Outcome::Pass && check.complete),
                "The command lifecycle trace is invalid: {:?}",
                check
            );
        }
        result
    }

    pub fn write<T: Serialize>(&self, relative: &str, value: &T) -> Result<()> {
        let relative = Path::new(relative);
        safe_relative(relative)?;
        let mut path = self.root.clone();
        let mut components = relative.components().peekable();
        while let Some(component) = components.next() {
            path.push(component);
            match fs::symlink_metadata(&path) {
                Ok(metadata) => ensure!(
                    !metadata.file_type().is_symlink(),
                    "Evidence cannot traverse a symbolic link"
                ),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    if components.peek().is_some() {
                        fs::create_dir(&path)?;
                    }
                }
                Err(error) => return Err(error.into()),
            }
        }
        let file = self.budget.create_stdout(&path)?;
        let mut writer = BufWriter::new(file);
        serde_json::to_writer_pretty(&mut writer, value)?;
        writer.write_all(b"\n")?;
        writer.flush().context("Flush validation evidence")
    }

    pub fn check_storage(&self) -> Result<()> {
        self.budget.check().map(|_| ())
    }

    pub fn finish<T: Serialize>(&self, report: &T, passed: bool) -> Result<bool> {
        let (final_passed, _) = self.finish_inner(report, passed, true)?;
        Ok(final_passed)
    }

    pub fn finish_quiet<T: Serialize>(
        &self,
        report: &T,
        passed: bool,
    ) -> Result<(bool, serde_json::Value)> {
        self.finish_inner(report, passed, false)
    }

    fn finish_inner<T: Serialize>(
        &self,
        report: &T,
        passed: bool,
        announce_stdout: bool,
    ) -> Result<(bool, serde_json::Value)> {
        let mut value = serde_json::to_value(report)?;
        let object = value
            .as_object_mut()
            .context("The validation report must be an object")?;
        object.insert("passed".into(), serde_json::Value::Bool(passed));
        if let Some(checker) = &self.lifecycle_checker {
            object.insert("lifecycle_checker".into(), serde_json::to_value(checker)?);
        }
        object.insert(
            "host_os".into(),
            serde_json::Value::String(std::env::consts::OS.into()),
        );
        object.insert(
            "host_arch".into(),
            serde_json::Value::String(std::env::consts::ARCH.into()),
        );
        self.write("report.json", &value)?;
        let check = self.budget.check();
        let (usage, storage_failure) = match &check {
            Ok(usage) => (Some(usage), None),
            Err(error) => (
                error
                    .downcast_ref::<StorageLimitError>()
                    .map(|stop| &stop.usage),
                Some(error),
            ),
        };
        let storage_outcome = storage_failure.map(Outcome::from_error);
        let storage_error = storage_failure.map(|error| format!("{error:#}"));
        self.write(
            "storage.json",
            &serde_json::json!({
                "limits": self.limits,
                "usage": usage,
                "error": storage_error,
            }),
        )?;
        let final_passed = passed && storage_error.is_none();
        if let Some(message) = storage_error {
            let object = value.as_object_mut().expect("The report is an object");
            if !passed {
                let before: serde_json::Map<_, _> = ["outcome", "detail"]
                    .into_iter()
                    .filter_map(|key| object.remove_entry(key))
                    .collect();
                if !before.is_empty() {
                    object.insert(
                        "before_storage_check".into(),
                        serde_json::Value::Object(before),
                    );
                }
            }
            object.insert("passed".into(), serde_json::Value::Bool(false));
            object.insert("outcome".into(), serde_json::to_value(storage_outcome)?);
            if let Some(complete) = object.get_mut("complete") {
                *complete = serde_json::Value::Bool(false);
            }
            let cause = crate::rust_backend::storage_cause(&message);
            object.insert("storage_error".into(), serde_json::Value::String(message));
            object.insert(
                "detail".into(),
                serde_json::Value::String(sentence(format!(
                    "The storage budget stopped the command: {cause}"
                ))),
            );
            self.write("report.json", &value)?;
        }
        if announce_stdout {
            let verdict = value
                .get("outcome")
                .and_then(|outcome| outcome.as_str())
                .unwrap_or(if final_passed { "pass" } else { "fail" });
            announce(verdict, &self.root.join("report.json"));
        }
        Ok((final_passed, value))
    }
}

/// Print the verdict and report path. A closed pipe is not a run failure.
fn announce(verdict: &str, report: &Path) {
    use std::io::Write;
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "Validation: {verdict}");
    let _ = writeln!(stdout, "Report: {}", report.display());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Pass,
    Fail,
    Unavailable,
    Unsupported,
    Unverified,
    Timeout,
    StorageLimit,
    HarnessError,
}

/// A user-facing detail that ends with one full stop.
pub fn sentence(text: String) -> String {
    let trimmed = text.trim_end();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut chars = trimmed.chars().rev();
    let last = chars.next();
    let closed = matches!(chars.next(), Some('.' | '!' | '?')) && matches!(last, Some(')' | ']'));
    if closed || matches!(last, Some('.' | '!' | '?')) {
        trimmed.to_owned()
    } else {
        format!("{trimmed}.")
    }
}

impl Outcome {
    pub fn from_process(process: &ProcessOutput) -> Self {
        match process.status {
            ProcessStatus::Success => Self::Pass,
            ProcessStatus::Failure => Self::Fail,
            ProcessStatus::Timeout => Self::Timeout,
            ProcessStatus::StorageLimit => Self::StorageLimit,
        }
    }

    /// Name the outcome for report details.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Unavailable => "unavailable",
            Self::Unsupported => "unsupported",
            Self::Unverified => "unverified",
            Self::Timeout => "timeout",
            Self::StorageLimit => "storage_limit",
            Self::HarnessError => "harness_error",
        }
    }

    pub fn from_error(error: &anyhow::Error) -> Self {
        if error.downcast_ref::<UnavailableTool>().is_some()
            || error
                .downcast_ref::<crate::process::MissingProgram>()
                .is_some()
            || error
                .downcast_ref::<crate::process::AbsentInput>()
                .is_some()
            || error
                .downcast_ref::<crate::process::AbsentPrerequisite>()
                .is_some()
            || error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        {
            Self::Unavailable
        } else if error.downcast_ref::<CompilerSetupTimeout>().is_some() {
            Self::Timeout
        } else if error.downcast_ref::<StorageLimitError>().is_some()
            || error.downcast_ref::<CompilerStorageStop>().is_some()
        {
            Self::StorageLimit
        } else {
            Self::HarnessError
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Toolchain {
    pub name: String,
    pub rustc: PathBuf,
    pub cargo: PathBuf,
    pub sysroot: PathBuf,
    pub host: String,
    pub version: String,
    pub rustc_blake3: String,
    pub cargo_blake3: String,
    #[serde(default)]
    pub cc: PathBuf,
    #[serde(default)]
    pub linker: PathBuf,
    #[serde(default)]
    pub tool_paths: Vec<PathBuf>,
}

impl Toolchain {
    pub fn resolve(session: &mut Session, name: &str) -> Result<Self> {
        Self::resolve_with(session, name, find_tool)
    }

    /// Select rustup with the caller's executable search policy.
    pub fn resolve_with(
        session: &mut Session,
        name: &str,
        find: impl FnOnce(&str) -> Result<PathBuf>,
    ) -> Result<Self> {
        ensure!(!name.is_empty(), "The toolchain name is empty");
        let rustup = find("rustup")?;
        let mut rustc = Command::new(&rustup);
        clean_environment(&mut rustc);
        rustc.args(["which", "--toolchain", name, "rustc"]);
        let output = session.run("select-rustc", &mut rustc)?;
        require_tool_output(&output, name)?;
        let rustc = selected_path(&output.stdout)?;
        let mut cargo = Command::new(rustup);
        clean_environment(&mut cargo);
        cargo.args(["which", "--toolchain", name, "cargo"]);
        let output = session.run("select-cargo", &mut cargo)?;
        require_tool_output(&output, name)?;
        let cargo = selected_path(&output.stdout)?;
        let mut version = Command::new(&rustc);
        clean_environment(&mut version);
        version.arg("-vV");
        let output = session.run("rustc-version", &mut version)?;
        require_tool_output(&output, name)?;
        let version = output.stdout;
        let host = version
            .lines()
            .find_map(|line| line.strip_prefix("host: "))
            .context("The compiler has no host triple")?
            .to_owned();
        ensure!(
            !host.is_empty() && !host.contains(['/', '\\']),
            "The compiler host triple is invalid"
        );
        let mut sysroot = Command::new(&rustc);
        clean_environment(&mut sysroot);
        sysroot.args(["--print", "sysroot"]);
        let output = session.run("rustc-sysroot", &mut sysroot)?;
        require_tool_output(&output, name)?;
        let sysroot = PathBuf::from(output.stdout.trim())
            .canonicalize()
            .context("Resolve the compiler sysroot")?;
        let cc = resolve_c_compiler()?;
        let linker = resolve_linker()?;
        let tool_paths = toolchain_paths(&rustc, &cc, &linker)?;
        let selected = Self {
            name: name.to_owned(),
            rustc_blake3: hash_file(&rustc)?,
            cargo_blake3: hash_file(&cargo)?,
            rustc,
            cargo,
            sysroot,
            host,
            version,
            cc,
            linker,
            tool_paths,
        };
        session.write("toolchain.json", &selected)?;
        Ok(selected)
    }

    pub fn rustc_command(&self) -> Command {
        let mut command = Command::new(&self.rustc);
        clean_environment(&mut command);
        if let Ok(path) = std::env::join_paths(&self.tool_paths) {
            command.env("PATH", path);
        }
        command
            .env("RUSTUP_TOOLCHAIN", &self.name)
            .env("CC", &self.cc)
            .arg(format!("-Clinker={}", self.linker.display()));
        command
    }

    pub fn cargo_command(&self) -> Command {
        let mut command = Command::new(&self.cargo);
        clean_environment(&mut command);
        if let Ok(path) = std::env::join_paths(&self.tool_paths) {
            command.env("PATH", path);
        }
        command
            .env("RUSTUP_TOOLCHAIN", &self.name)
            .env("RUSTC", &self.rustc)
            .env("CC", &self.cc)
            .env(
                "CARGO_ENCODED_RUSTFLAGS",
                format!("-Clinker={}", self.linker.display()),
            )
            .env("CARGO_TERM_COLOR", "never");
        command
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Backend {
    Rustc,
    CgClif,
    CgGcc,
}

#[derive(Args, Debug, Clone, Serialize)]
pub struct CompilerOptions {
    #[arg(long, value_enum, default_value_t = Backend::Rustc)]
    pub backend: Backend,
    #[arg(long, requires_all = ["gcc_sysroot", "gcc_library"])]
    pub gcc_backend: Option<PathBuf>,
    #[arg(long, requires_all = ["gcc_backend", "gcc_library"])]
    pub gcc_sysroot: Option<PathBuf>,
    #[arg(long, requires_all = ["gcc_backend", "gcc_sysroot"])]
    pub gcc_library: Option<PathBuf>,
}

pub struct Compiler {
    pub toolchain: Toolchain,
    pub backend: Backend,
    selection: Option<CodegenSelection>,
}

impl Compiler {
    pub fn resolve(
        session: &mut Session,
        toolchain: &str,
        options: &CompilerOptions,
    ) -> Result<Self> {
        let toolchain = Toolchain::resolve(session, toolchain)?;
        let selection = match options.backend {
            Backend::Rustc => None,
            Backend::CgClif => Some(CodegenSelection::cranelift(
                &toolchain.sysroot,
                &toolchain.rustc,
                &toolchain.host,
            )?),
            Backend::CgGcc => {
                let config = match (
                    &options.gcc_backend,
                    &options.gcc_sysroot,
                    &options.gcc_library,
                ) {
                    (Some(backend), Some(sysroot), Some(library)) => Some(GccConfig {
                        backend: backend.clone(),
                        sysroot: sysroot.clone(),
                        library: library.clone(),
                    }),
                    _ => None,
                };
                Some(CodegenSelection::gcc(
                    config.as_ref(),
                    &toolchain.rustc,
                    &toolchain.host,
                )?)
            }
        };
        session.write("compiler.json", &serde_json::json!({"backend": options.backend, "toolchain": toolchain, "selection": selection}))?;
        Ok(Self {
            toolchain,
            backend: options.backend,
            selection,
        })
    }

    pub fn command(&self, optimization: u8) -> Result<Command> {
        ensure!(
            optimization <= 3,
            "The optimization level must be 0 through 3"
        );
        let mut command = self.toolchain.rustc_command();
        if let Some(selection) = &self.selection {
            command.args(selection.flags(optimization)?);
            configure_library(&mut command, selection);
        } else {
            command.arg(format!("-Copt-level={optimization}"));
        }
        Ok(command)
    }

    pub fn cargo_command(&self, optimization: u8) -> Result<Command> {
        ensure!(
            optimization <= 3,
            "The optimization level must be 0 through 3"
        );
        let mut command = self.toolchain.cargo_command();
        if let Some(selection) = &self.selection {
            selection.configure(&mut command, &selection.flags(optimization)?);
        } else {
            command.env(
                "CARGO_ENCODED_RUSTFLAGS",
                format!("-Copt-level={optimization}"),
            );
        }
        Ok(command)
    }

    pub fn panic_unwind(&self) -> bool {
        self.backend == Backend::Rustc
    }
}

fn configure_library(command: &mut Command, selection: &CodegenSelection) {
    if let (Some(library), Some(directory)) = (&selection.library, &selection.library_directory) {
        command
            .env("CG_GCCJIT_LIBRARY_PATH", &library.path)
            .env("GCC_PATH", directory)
            .env("LIBRARY_PATH", directory)
            .env("LD_LIBRARY_PATH", directory)
            .env("DYLD_LIBRARY_PATH", directory);
    }
}

fn selected_path(stdout: &str) -> Result<PathBuf> {
    let path = PathBuf::from(stdout.trim());
    ensure!(
        path.is_absolute() && executable(&path),
        "Tool selection returned an invalid executable"
    );
    Ok(path)
}

fn require_tool_output(output: &ProcessOutput, name: &str) -> Result<()> {
    match output.status {
        ProcessStatus::Success => Ok(()),
        ProcessStatus::Timeout => Err(CompilerSetupTimeout {
            stage: "Validation toolchain selection",
            evidence: PathBuf::from("commands"),
        }
        .into()),
        ProcessStatus::StorageLimit => Err(CompilerStorageStop {
            evidence: PathBuf::from("commands"),
            detail: output.stderr.clone(),
        }
        .into()),
        ProcessStatus::Failure => Err(UnavailableTool {
            tool: name.to_owned(),
            detail: tool_output_detail(output),
        }
        .into()),
    }
}

/// The captured streams of a refused tool, and a sentence when both are empty.
/// A user-facing detail that ends with one full stop.
#[cfg(test)]
mod sentence_tests {
    use super::sentence;

    #[test]
    fn a_sentence_ends_with_one_full_stop() {
        assert_eq!(sentence("A cause".to_owned()), "A cause.");
        assert_eq!(sentence("A cause.\n".to_owned()), "A cause.");
        assert_eq!(sentence("Is it?".to_owned()), "Is it?");
        assert_eq!(
            sentence("No such file (os error 2)".to_owned()),
            "No such file (os error 2)."
        );
        assert_eq!(
            sentence("Permission denied (debug processes.)".to_owned()),
            "Permission denied (debug processes.)"
        );
    }
}

fn tool_output_detail(output: &ProcessOutput) -> String {
    let mut detail = String::new();
    for stream in [&output.stdout, &output.stderr] {
        let trimmed = stream.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !detail.is_empty() {
            detail.push('\n');
        }
        detail.push_str(trimmed);
    }
    if detail.is_empty() {
        return "The tool exited unsuccessfully and captured no message".to_owned();
    }
    detail
}

/// A refused tool keeps a message, so the summary does not end with a colon.
#[test]
fn a_refused_tool_keeps_a_message() {
    let output = |stdout: &str, stderr: &str| ProcessOutput {
        termination: crate::process::ProcessTermination::unknown(
            crate::process::UnknownTermination::Unavailable,
        ),
        status: ProcessStatus::Failure,
        exit_code: Some(1),
        stdout_utf8: Some(true),
        stderr_utf8: Some(true),
        stdout_raw: None,
        stderr_raw: None,
        stdout: stdout.to_owned(),
        stderr: stderr.to_owned(),
        peak_group_rss_bytes: None,
        elapsed_ms: 0,
    };
    assert_eq!(
        tool_output_detail(&output("", "\n")),
        "The tool exited unsuccessfully and captured no message"
    );
    assert_eq!(
        tool_output_detail(&output("first\n", "second\n")),
        "first\nsecond"
    );
    assert_eq!(tool_output_detail(&output("only\n", " ")), "only");
}

fn resolve_c_compiler() -> Result<PathBuf> {
    resolve_named_tool("CC", "cc")
}

fn resolve_linker() -> Result<PathBuf> {
    resolve_named_tool("LINKER", "cc")
}

fn resolve_named_tool(variable: &str, fallback: &str) -> Result<PathBuf> {
    let Some(value) = std::env::var_os(variable).filter(|value| !value.is_empty()) else {
        return find_tool(fallback);
    };
    let path = PathBuf::from(value);
    if path.is_absolute() {
        ensure!(
            executable(&path),
            "The {variable} tool is not executable: {}",
            path.display()
        );
        return Ok(path);
    }
    if path.components().count() > 1 {
        let path = std::path::absolute(path)?;
        ensure!(
            executable(&path),
            "The {variable} tool is not executable: {}",
            path.display()
        );
        return Ok(path);
    }
    find_tool(
        path.to_str()
            .with_context(|| format!("The {variable} tool path is not UTF-8"))?,
    )
}

fn toolchain_paths(rustc: &Path, cc: &Path, linker: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = vec![
        rustc
            .parent()
            .context("The pinned compiler has no parent directory")?
            .to_path_buf(),
        cc.parent()
            .context("The selected C compiler has no parent directory")?
            .to_path_buf(),
        linker
            .parent()
            .context("The selected linker has no parent directory")?
            .to_path_buf(),
    ];
    for directory in ["/usr/bin", "/bin", "/usr/sbin", "/sbin"] {
        let directory = Path::new(directory);
        if directory.is_dir() {
            paths.push(directory.to_path_buf());
        }
    }
    paths.dedup();
    Ok(paths)
}

pub fn find_tool(name: &str) -> Result<PathBuf> {
    let path = Path::new(name);
    let detail = if path.components().count() > 1 || path.is_absolute() {
        let path = std::path::absolute(path)?;
        if executable(&path) {
            return Ok(path);
        }
        "That path holds no executable".to_owned()
    } else {
        for directory in tool_directories() {
            let candidate = directory.join(name);
            if executable(&candidate) {
                return Ok(candidate);
            }
        }
        format!("No executable named {name} exists on PATH")
    };
    Err(UnavailableTool {
        tool: name.to_owned(),
        detail,
    }
    .into())
}

fn tool_directories() -> Vec<PathBuf> {
    let mut directories: Vec<_> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME") {
        directories.push(PathBuf::from(home).join(".cargo/bin"));
    }
    if let Ok(directory) = std::env::current_dir() {
        directories.push(directory.join(".tools/bin"));
        // The pinned lane tools come last, so the ambient PATH keeps priority
        // and a missing tool still resolves from its pinned out-link.
        if let Ok(entries) = fs::read_dir(directory.join(".tools/lane-tools")) {
            let mut bins: Vec<PathBuf> = entries
                .collect::<Result<Vec<_>, _>>()
                .unwrap_or_default()
                .into_iter()
                .filter(|entry| entry.path().is_dir())
                .map(|entry| entry.path().join("bin"))
                .filter(|bin| bin.is_dir())
                .collect();
            bins.sort();
            directories.append(&mut bins);
        }
    }
    directories
}

pub(crate) fn clean_environment(command: &mut Command) {
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy();
        if matches!(
            name.as_ref(),
            "RUSTFLAGS"
                | "CARGO_ENCODED_RUSTFLAGS"
                | "RUSTC_WRAPPER"
                | "RUSTC_WORKSPACE_WRAPPER"
                | "RUSTC_BOOTSTRAP"
                | "CARGO_TARGET_DIR"
                | "CARGO_BUILD_TARGET"
                | "CARGO_INCREMENTAL"
                | "LLVM_PROFILE_FILE"
                | "CG_GCCJIT_LIBRARY_PATH"
                | "GCC_PATH"
        ) || name.starts_with("CARGO_PROFILE_")
            || name.starts_with("CARGO_BUILD_RUST")
            || name.starts_with("CARGO_TARGET_")
            || name.starts_with("CARGO_LLVM_COV")
            || name.starts_with("__CARGO_LLVM_COV")
        {
            command.env_remove(key);
        }
    }
    if let Ok(path) = std::env::join_paths(tool_directories()) {
        command.env("PATH", path);
    }
    command.env("RUSTUP_AUTO_INSTALL", "0");
}

fn executable(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

pub fn blake3_hex(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

pub fn hash_json_blake3<T: Serialize>(value: &T) -> Result<String> {
    Ok(blake3_hex(&serde_json::to_vec(value)?))
}

pub fn update_framed_blake3(hasher: &mut blake3::Hasher, bytes: &[u8]) {
    hasher.update(&(bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

pub fn hash_reader_blake3(mut reader: impl Read) -> Result<String> {
    let mut hash = blake3::Hasher::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(hash.finalize().to_hex().to_string())
}

pub fn hash_file(path: &Path) -> Result<String> {
    let file = File::open(path)
        .with_context(|| format!("Cannot read the identity at {}", path.display()))?;
    hash_reader_blake3(file)
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let file = File::create(path).with_context(|| format!("Create {}", path.display()))?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, value)?;
    writer.write_all(b"\n")?;
    writer
        .flush()
        .with_context(|| format!("Flush {}", path.display()))
}

pub fn process_passed(process: &ProcessOutput) -> bool {
    process.status == ProcessStatus::Success && process.exit_code == Some(0)
}

pub fn safe_relative(path: &Path) -> Result<()> {
    ensure!(!path.as_os_str().is_empty(), "The relative path is empty");
    ensure!(
        path.components()
            .all(|part| matches!(part, Component::Normal(_))),
        "The path {} must contain only normal relative components",
        path.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;

    #[test]
    fn an_absent_wrapped_input_reports_unavailable() {
        let error: anyhow::Error = std::fs::read("/definitely/absent/evidence.json")
            .context("The evidence is absent")
            .expect_err("The read fails");
        assert_eq!(Outcome::from_error(&error), Outcome::Unavailable);
    }

    #[test]
    fn another_failure_reports_a_harness_error() {
        let error = anyhow::anyhow!("The evidence is malformed");
        assert_eq!(Outcome::from_error(&error), Outcome::HarnessError);
    }

    fn session(root: &Path, max_bytes: u64) -> Session {
        let limits = StorageLimits {
            max_bytes,
            min_free_bytes: 0,
        };
        Session {
            root: root.to_owned(),
            budget: StorageBudget::new(root, limits).unwrap(),
            timeout: Duration::from_secs(1),
            deadline: None,
            limits,
            sequence: 0,
            lifecycle_checker: None,
            archives: BTreeMap::new(),
        }
    }

    #[test]
    fn hash_file_matches_the_published_blake3() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("fixture.txt");
        std::fs::write(&path, "compiler-lab\n").unwrap();
        assert_eq!(
            hash_file(&path).unwrap(),
            "8b7746e57dbc8bfa3918742e8fead7b630684e1e46210c0fff293bd22df42ff7",
            "The BLAKE3 digest of the fixture"
        );
    }

    #[test]
    fn a_recorded_command_archive_is_readable() {
        let directory = tempfile::tempdir().unwrap();
        let mut session = session(directory.path(), 1024 * 1024);
        session
            .run("probe", &mut Command::new("/usr/bin/true"))
            .unwrap();
        let archive = session.archive("probe").expect("The archive is recorded");
        assert!(
            archive.join("command.json").is_file(),
            "The command record exists"
        );
        assert!(
            archive.join("process.json").is_file(),
            "The process record exists"
        );
        assert_eq!(session.archive("absent-label"), None);
    }

    #[cfg(unix)]
    #[test]
    fn lifecycle_check_preserves_spawn_errors_as_incomplete_evidence() {
        let directory = tempfile::tempdir().unwrap();
        let mut session = session(directory.path(), 1024 * 1024);
        session.lifecycle_checker = Some(lifecycle::runtime_identity(&session).unwrap());
        let error = session
            .run(
                "missing",
                &mut Command::new(directory.path().join("absent")),
            )
            .unwrap_err();
        assert!(
            error
                .downcast_ref::<crate::process::MissingProgram>()
                .is_some(),
            "The error names the absent program"
        );
        let archive = directory.path().join("commands/000000-missing");
        let evidence: serde_json::Value =
            serde_json::from_reader(File::open(archive.join("lifecycle-check.json")).unwrap())
                .unwrap();
        assert_eq!(evidence["process_completed"], false);
        assert_eq!(evidence["check"]["outcome"], "fail");
        assert_eq!(evidence["check"]["complete"], false);
        let process: serde_json::Value =
            serde_json::from_reader(File::open(archive.join("error.json")).unwrap()).unwrap();
        assert_eq!(process["outcome"], "unavailable");
    }

    #[test]
    fn final_report_growth_cannot_preserve_a_pass() {
        let directory = tempfile::tempdir().unwrap();
        let session = session(directory.path(), 128);
        let report = serde_json::json!({"schema": 1, "passed": true, "complete": true, "outcome": "pass", "evidence": "x".repeat(1024)});
        assert!(!session.finish(&report, true).unwrap());
        let report: serde_json::Value =
            serde_json::from_reader(File::open(directory.path().join("report.json")).unwrap())
                .unwrap();
        assert_eq!(report["passed"], false);
        assert_eq!(report["outcome"], "storage_limit");
        assert_eq!(report["complete"], false);
        assert!(report.get("before_storage_check").is_none());
    }

    #[test]
    fn a_final_storage_stop_keeps_the_failed_check() -> Result<()> {
        let check = serde_json::json!({
            "outcome": "unavailable",
            "detail": "The compiler is absent at tools/bin/rustc.",
        });
        for (limit, storage_stop) in [(1, true), (1024 * 1024, false)] {
            let directory = tempfile::tempdir()?;
            let session = session(directory.path(), limit);
            assert!(!session.finish(&check, false)?);
            let report: serde_json::Value =
                serde_json::from_reader(File::open(directory.path().join("report.json"))?)?;
            assert_eq!(report["passed"], false);
            let storage: serde_json::Value =
                serde_json::from_reader(File::open(directory.path().join("storage.json"))?)?;
            if storage_stop {
                assert_eq!(report["outcome"], "storage_limit");
                assert_eq!(report["before_storage_check"], check);
                let usage = crate::storage::StorageUsage {
                    used_bytes: storage["usage"]["used_bytes"].as_u64().unwrap(),
                    free_bytes: storage["usage"]["free_bytes"].as_u64().unwrap(),
                };
                let stop = StorageLimitError {
                    usage,
                    limits: session.limits,
                };
                assert_eq!(storage["error"], stop.to_string());
                assert_eq!(report["storage_error"], storage["error"]);
            } else {
                assert_eq!(report["outcome"], check["outcome"]);
                assert_eq!(report["detail"], check["detail"]);
                assert!(report.get("before_storage_check").is_none());
                assert!(storage["error"].is_null());
                assert_eq!(
                    storage["usage"]["used_bytes"],
                    fs::metadata(directory.path().join("report.json"))?.len()
                );
            }
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn evidence_links_cannot_replace_an_external_file() {
        use std::os::unix::fs::symlink;
        let directory = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();
        let destination = external.path().join("report.json");
        fs::write(&destination, b"retain").unwrap();
        symlink(external.path(), directory.path().join("redirect")).unwrap();
        let session = session(directory.path(), 1024 * 1024);
        assert!(session.write("redirect/report.json", &true).is_err());
        assert_eq!(fs::read(destination).unwrap(), b"retain");
    }

    #[cfg(unix)]
    #[test]
    fn command_evidence_rejects_links_before_directory_creation() {
        use std::os::unix::fs::symlink;
        let directory = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();
        symlink(external.path(), directory.path().join("commands")).unwrap();
        let mut session = session(directory.path(), 1024 * 1024);
        assert!(
            session
                .command_archive("probe", &Command::new("unused"))
                .is_err()
        );
        assert!(!external.path().join("000000-probe").exists());
    }
}
