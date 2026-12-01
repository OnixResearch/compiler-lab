use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use compiler_lab::{
    case::{Case, GenerationProfile, OperationMask},
    codegen::CodegenConfig,
    coverage_runtime::{self, CounterTimings, Snapshot},
    engine::{CheckStatus, CompilationEvidence, CompilationProfile},
    process::{ProcessOutput, ProcessStatus, run_command},
    rust_backend::{RustBackend, RustRun, RustRunner, UnavailableTool},
    source_backend::{
        CCompiler, Language, c_compilers, executable_artifact, invalidate_artifact, parse_values,
    },
    wasm,
};
use crate::operation_masks;
use serde::{Deserialize, Serialize, ser::SerializeStruct};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

mod campaign_store;
mod chicken;
mod datalog;
mod extraction;
mod isolated_worker;
mod lean;
mod prolog;
mod verilog;

pub(crate) use isolated_worker::{RunPolicy, worker as isolated_worker_entry};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Lane {
    Clif,
    Rust,
    C,
    Cpp,
    Zig,
    Go,
    Java,
    Swift,
    Kotlin,
    Ocaml,
    Haskell,
    Javascript,
    Bend,
    Rocq,
    Fstar,
    Lean,
    Verilog,
    Datalog,
    Chicken,
    Prolog,
    Both,
    Native,
    Wasm,
    All,
}

impl Lane {
    pub(crate) fn includes_clif(self) -> bool {
        matches!(self, Self::Clif | Self::Both | Self::All)
    }

    pub(crate) fn includes_rust(self) -> bool {
        matches!(self, Self::Rust | Self::Both | Self::Native | Self::All)
    }

    pub(crate) fn includes_wasm(self) -> bool {
        matches!(self, Self::Wasm | Self::All)
    }

    pub(crate) fn includes_c(self) -> bool {
        matches!(self, Self::C | Self::Native | Self::All)
    }

    pub(crate) fn includes_cpp(self) -> bool {
        matches!(self, Self::Cpp | Self::Native | Self::All)
    }

    pub(crate) fn includes_zig(self) -> bool {
        matches!(self, Self::Zig | Self::Native | Self::All)
    }

    pub(crate) fn includes_go(self) -> bool {
        matches!(self, Self::Go | Self::All)
    }

    pub(crate) fn includes_java(self) -> bool {
        matches!(self, Self::Java | Self::All)
    }

    pub(crate) fn includes_swift(self) -> bool {
        matches!(self, Self::Swift | Self::All)
    }

    pub(crate) fn includes_kotlin(self) -> bool {
        matches!(self, Self::Kotlin | Self::All)
    }

    pub(crate) fn includes_ocaml(self) -> bool {
        matches!(self, Self::Ocaml | Self::All)
    }

    pub(crate) fn includes_haskell(self) -> bool {
        matches!(self, Self::Haskell | Self::All)
    }

    pub(crate) fn includes_javascript(self) -> bool {
        matches!(self, Self::Javascript | Self::All)
    }

    pub(crate) fn includes_bend(self) -> bool {
        matches!(self, Self::Bend | Self::All)
    }

    pub(crate) fn includes_rocq(self) -> bool {
        matches!(self, Self::Rocq | Self::All)
    }

    pub(crate) fn includes_fstar(self) -> bool {
        matches!(self, Self::Fstar | Self::All)
    }

    pub(crate) fn includes_lean(self) -> bool {
        matches!(self, Self::Lean | Self::All)
    }

    /// The Verilog lane alone supports the RTL reduction target.
    pub(crate) fn verilog_reduction(self) -> bool {
        matches!(self, Self::Verilog)
    }

    pub(crate) fn includes_verilog(self) -> bool {
        matches!(self, Self::Verilog | Self::All)
    }

    pub(crate) fn includes_datalog(self) -> bool {
        matches!(self, Self::Datalog | Self::All)
    }

    pub(crate) fn includes_prolog(self) -> bool {
        matches!(self, Self::Prolog | Self::All)
    }

    pub(crate) fn includes_chicken(self) -> bool {
        matches!(self, Self::Chicken | Self::All)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunConfig {
    pub schema: u32,
    pub lane: Lane,
    #[serde(default = "default_clif_profiles")]
    pub clif_profiles: Vec<CompilationProfile>,
    #[serde(default)]
    pub generation: GenerationProfile,
    /// The frozen operation subset. An absent field keeps old bundles valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<OperationMask>,
    pub daemons: Vec<RustBackend>,
    #[serde(default)]
    pub codegen_backends: Vec<RustBackend>,
    #[serde(default)]
    pub codegen: CodegenConfig,
    #[serde(default = "default_c_compiler")]
    pub c_compiler: String,
    #[serde(default = "default_cpp_compiler")]
    pub cpp_compiler: String,
    #[serde(default)]
    pub compiler_matrix: bool,
    #[serde(default = "default_zig_compiler")]
    pub zig_compiler: String,
    #[serde(default = "default_go_compiler")]
    pub go_compiler: String,
    #[serde(default = "default_javac")]
    pub javac: String,
    #[serde(default = "default_ocaml_compiler")]
    pub ocaml_compiler: String,
    #[serde(default = "default_haskell_compiler")]
    pub haskell_compiler: String,
    #[serde(default = "default_swift_compiler")]
    pub swift_compiler: String,
    #[serde(default = "default_kotlin_compiler")]
    pub kotlin_compiler: String,
    #[serde(default = "default_java")]
    pub java: String,
    #[serde(default = "default_node")]
    pub node: String,
    #[serde(default = "default_bend_compiler")]
    pub bend_compiler: String,
    #[serde(default = "default_rocq_compiler")]
    pub rocq_compiler: String,
    #[serde(default = "default_fstar_compiler")]
    pub fstar_compiler: String,
    #[serde(default = "default_ocamlfind")]
    pub ocamlfind: String,
    #[serde(default = "default_lean_compiler")]
    pub lean_compiler: String,
    #[serde(default = "default_lake")]
    pub lake: String,
    #[serde(default = "default_leanc")]
    pub leanc: String,
    #[serde(default = "default_iverilog")]
    pub iverilog: String,
    #[serde(default = "default_vvp")]
    pub vvp: String,
    #[serde(default = "default_verilator")]
    pub verilator: String,
    #[serde(default = "default_souffle")]
    pub souffle: String,
    #[serde(default = "default_swipl")]
    pub swipl: String,
    #[serde(default = "default_scryer")]
    pub scryer: String,
    #[serde(default = "default_tpl")]
    pub tpl: String,
    #[serde(default = "default_csc")]
    pub csc: String,
    #[serde(default = "default_csi")]
    pub csi: String,
    #[serde(default)]
    pub chicken_inject_fixnum_arithmetic: bool,
    pub toolchain: String,
    pub timeout_ms: u64,
    /// Witness-search budget for the semantic coverage profile. Zero turns it off.
    #[serde(default)]
    pub semantic_budget: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_policy: Option<RunPolicy>,
}

fn default_clif_profiles() -> Vec<CompilationProfile> {
    vec![CompilationProfile::Ordinary]
}

fn default_c_compiler() -> String {
    "cc".to_owned()
}

fn default_cpp_compiler() -> String {
    "c++".to_owned()
}

fn default_swipl() -> String {
    "swipl".to_owned()
}

fn default_scryer() -> String {
    "scryer-prolog".to_owned()
}

fn default_csc() -> String {
    "csc".to_owned()
}

fn default_csi() -> String {
    "csi".to_owned()
}

fn default_tpl() -> String {
    "tpl".to_owned()
}

fn default_souffle() -> String {
    "souffle".to_owned()
}

fn default_iverilog() -> String {
    "iverilog".to_owned()
}

fn default_vvp() -> String {
    "vvp".to_owned()
}

fn default_verilator() -> String {
    "verilator".to_owned()
}

fn default_zig_compiler() -> String {
    "zig".to_owned()
}

fn default_go_compiler() -> String {
    "go".to_owned()
}

fn default_javac() -> String {
    "javac".to_owned()
}

fn default_ocaml_compiler() -> String {
    "ocamlopt".to_owned()
}

fn default_haskell_compiler() -> String {
    "ghc".to_owned()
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

fn default_node() -> String {
    "node".to_owned()
}

fn default_bend_compiler() -> String {
    "bend".to_owned()
}

fn default_rocq_compiler() -> String {
    "coqc".to_owned()
}

fn default_fstar_compiler() -> String {
    "fstar.exe".to_owned()
}

fn default_ocamlfind() -> String {
    "ocamlfind".to_owned()
}

fn default_lean_compiler() -> String {
    "lean".to_owned()
}

fn default_lake() -> String {
    "lake".to_owned()
}

fn default_leanc() -> String {
    "leanc".to_owned()
}

impl Default for RunConfig {
    fn default() -> Self {
        Self {
            schema: 1,
            lane: Lane::Clif,
            clif_profiles: default_clif_profiles(),
            generation: GenerationProfile::Scalar,
            mask: None,
            daemons: Vec::new(),
            codegen_backends: Vec::new(),
            codegen: CodegenConfig::default(),
            c_compiler: default_c_compiler(),
            cpp_compiler: default_cpp_compiler(),
            compiler_matrix: false,
            zig_compiler: default_zig_compiler(),
            go_compiler: default_go_compiler(),
            javac: default_javac(),
            ocaml_compiler: default_ocaml_compiler(),
            haskell_compiler: default_haskell_compiler(),
            swift_compiler: default_swift_compiler(),
            kotlin_compiler: default_kotlin_compiler(),
            java: default_java(),
            node: default_node(),
            bend_compiler: default_bend_compiler(),
            rocq_compiler: default_rocq_compiler(),
            fstar_compiler: default_fstar_compiler(),
            ocamlfind: default_ocamlfind(),
            lean_compiler: default_lean_compiler(),
            lake: default_lake(),
            leanc: default_leanc(),
            iverilog: default_iverilog(),
            vvp: default_vvp(),
            verilator: default_verilator(),
            souffle: default_souffle(),
            swipl: default_swipl(),
            scryer: default_scryer(),
            tpl: default_tpl(),
            csc: default_csc(),
            csi: default_csi(),
            chicken_inject_fixnum_arithmetic: false,
            toolchain: compiler_lab::PINNED_RUST.to_owned(),
            // Tests share one host, so their default must tolerate load.
            // Only tests read this value, and they set explicit short timeouts where needed.
            timeout_ms: if cfg!(test) { 120_000 } else { 10_000 },
            semantic_budget: 0,
            execution_policy: None,
        }
    }
}

impl RunConfig {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            self.schema == 1,
            "Unsupported replay configuration schema {}",
            self.schema
        );
        ensure!(
            !self.clif_profiles.is_empty(),
            "The CLIF profile list is empty"
        );
        for (index, profile) in self.clif_profiles.iter().enumerate() {
            ensure!(
                !self.clif_profiles[..index].contains(profile),
                "The CLIF profile list contains a duplicate"
            );
        }
        ensure!(
            self.lane.includes_clif() || !self.clif_profiles.contains(&CompilationProfile::Checked),
            "The --clif-profile checked value needs a CLIF lane"
        );
        if let Some(mask) = &self.mask {
            mask.validate_profile(self.generation)?;
        }
        ensure!(
            (1..=3_600_000).contains(&self.timeout_ms),
            "Invalid process timeout"
        );
        ensure!(!self.toolchain.is_empty(), "The Rust toolchain is empty");
        for (name, program) in [
            ("C compiler", &self.c_compiler),
            ("C++ compiler", &self.cpp_compiler),
            ("Zig compiler", &self.zig_compiler),
            ("Go compiler", &self.go_compiler),
            ("Java compiler", &self.javac),
            ("Lean compiler", &self.lean_compiler),
            ("Lake", &self.lake),
            ("Lean C driver", &self.leanc),
            ("OCaml compiler", &self.ocaml_compiler),
            ("Haskell compiler", &self.haskell_compiler),
            ("Swift compiler", &self.swift_compiler),
            ("Kotlin compiler", &self.kotlin_compiler),
            ("Java runtime", &self.java),
            ("Node.js runtime", &self.node),
            ("Bend compiler", &self.bend_compiler),
            ("Rocq compiler", &self.rocq_compiler),
            ("F* compiler", &self.fstar_compiler),
            ("OCaml package tool", &self.ocamlfind),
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
            !self.compiler_matrix || self.lane.includes_c() || self.lane.includes_cpp(),
            "The compiler matrix needs a C or C++ lane"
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    #[default]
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

impl Outcome {
    /// The snake_case name that the reports and the printed lines share.
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Mismatch => "mismatch",
            Self::OracleDisagreement => "oracle_disagreement",
            Self::CompilerFailure => "compiler_failure",
            Self::ExecutionFailure => "execution_failure",
            Self::Timeout => "timeout",
            Self::StorageLimit => "storage_limit",
            Self::Unavailable => "unavailable",
            Self::Unverified => "unverified",
            Self::InvalidOutput => "invalid_output",
            Self::HarnessError => "harness_error",
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Observation {
    pub(crate) backend: String,
    pub(crate) phase: String,
    pub(crate) outcome: Outcome,
    pub(crate) values: Option<Vec<u64>>,
    pub(crate) note: String,
    pub(crate) process: Option<ProcessOutput>,
    #[serde(default)]
    pub(crate) compile_process: Option<ProcessOutput>,
    pub(crate) rust_run: Option<RustRun>,
}

/// The signature schema version. A necessary change needs a new version.
pub(crate) const FAILURE_SIGNATURE_SCHEMA: u32 = 1;

/// The process status that the failure signature preserves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ProcessIdentity {
    pub(crate) status: Option<ProcessStatus>,
    pub(crate) exit_code: Option<i32>,
    pub(crate) build_status: Option<ProcessStatus>,
    pub(crate) build_exit_code: Option<i32>,
}

/// A stable diagnostic identity with the explicitly normalized fields named.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DiagnosticIdentity {
    pub(crate) stream: String,
    pub(crate) text: String,
    pub(crate) normalized: Vec<String>,
}

/// The exact failing input and its expected and observed output words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ValueWitness {
    pub(crate) first_mismatch_word: usize,
    pub(crate) input_index: Option<usize>,
    pub(crate) input: Option<[u64; 2]>,
    pub(crate) output_stride: usize,
    pub(crate) expected_window: Vec<u64>,
    pub(crate) actual_window: Vec<u64>,
    pub(crate) mismatched_words: Vec<usize>,
    pub(crate) expected_len: usize,
    pub(crate) actual_len: usize,
}

/// One versioned, inspectable failure signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FailureSignature {
    pub(crate) schema: u32,
    pub(crate) backend: String,
    pub(crate) phase: String,
    pub(crate) outcome: Outcome,
    pub(crate) process: ProcessIdentity,
    pub(crate) diagnostic: Option<DiagnosticIdentity>,
    pub(crate) witness: Option<ValueWitness>,
}

/// Run one process for a lane and keep its report beside the case.
///
/// The Verilog, Datalog, CHICKEN and Lean lanes share this stage.
fn stage(
    backend: &str,
    phase: &str,
    command: &mut Command,
    directory: &Path,
    timeout: Duration,
) -> Result<Observation> {
    let note = format!("Command: {command:?}");
    let observation = match run_command(command, timeout) {
        Ok(process) => Observation {
            backend: backend.to_owned(),
            phase: phase.to_owned(),
            outcome: process_outcome(&process, phase != "execute"),
            values: None,
            note,
            process: Some(process),
            compile_process: None,
            rust_run: None,
        },
        Err(error) => {
            let mut observation = error_observation(backend, error);
            observation.phase = phase.to_owned();
            observation.note = format!("{note}\n{}", observation.note);
            observation
        }
    };
    write_json(
        &directory.join(format!("{backend}-{phase}.json")),
        &observation,
    )?;
    Ok(observation)
}

/// Make one fresh directory for this case, and never reuse an earlier attempt.
fn lane_directory(work: &Path, lane: &str, seed: u64) -> Result<PathBuf> {
    let seed_directory = work.join(lane).join(format!("{seed:016x}"));
    fs::create_dir_all(&seed_directory)?;
    let mut attempt = 0_u64;
    loop {
        let path = seed_directory.join(format!("attempt-{attempt}"));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(fs::canonicalize(path)?),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => attempt += 1,
            Err(error) => return Err(error.into()),
        }
    }
}

/// Write the emitted sources, their identities, and the case and expected records.
fn lane_records(
    directory: &Path,
    case: &Case,
    expected: &[u64],
    sources: &[(&str, &str)],
) -> Result<()> {
    let mut identities = BTreeMap::new();
    for (name, text) in sources {
        let path = directory.join(name);
        fs::write(&path, text)?;
        identities.insert(*name, compiler_lab::validation::hash_file(&path)?);
    }
    write_json(&directory.join("source-identities.json"), &identities)?;
    write_json(&directory.join("case.json"), case)?;
    write_json(&directory.join("expected.json"), &expected)?;
    Ok(())
}

/// Reject a build that produced no current artifact, and record its hash.
fn artifact(observation: &mut Observation, path: &Path) -> Result<bool> {
    if observation.outcome != Outcome::Pass {
        return Ok(false);
    }
    if !fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0) {
        observation.outcome = Outcome::CompilerFailure;
        observation.phase = "artifact".to_owned();
        observation
            .note
            .push_str("\nThe compiler did not produce the current artifact.");
        return Ok(false);
    }
    observation.note.push_str(&format!(
        "\nArtifact: {}\nBLAKE3: {}",
        path.display(),
        compiler_lab::validation::hash_file(path)?
    ));
    Ok(true)
}

/// Read one unsigned decimal word from each line of a finished execution.
fn parse(observation: &mut Observation, word_count: usize) {
    if observation.outcome != Outcome::Pass {
        return;
    }
    match parse_values(
        &observation
            .process
            .as_ref()
            .expect("successful stage has process evidence")
            .stdout,
        word_count,
    ) {
        Ok(values) => observation.values = Some(values),
        Err(error) => {
            observation.outcome = Outcome::InvalidOutput;
            observation.note.push_str(&format!("\n{error:#}"));
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CaseReport {
    pub(crate) schema: u32,
    pub(crate) seed: u64,
    pub(crate) expected: Vec<u64>,
    pub(crate) observations: Vec<Observation>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) compilations: BTreeMap<String, CompilationEvidence>,
    /// Semantic trace summary when the configuration asks for one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) semantic: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) isolation: Option<isolated_worker::Evidence>,
}

#[derive(Clone, Copy)]
enum CaseVerdict<'a> {
    Pass,
    Unverified(Option<&'a Observation>),
    Failed(&'a Observation),
}

impl CaseVerdict<'_> {
    fn outcome(self) -> Outcome {
        match self {
            Self::Pass => Outcome::Pass,
            Self::Unverified(None) => Outcome::Unverified,
            Self::Unverified(Some(cause)) | Self::Failed(cause) => cause.outcome,
        }
    }
}

impl CaseReport {
    // r[impl campaigns.case_classification]
    fn verdict(&self) -> CaseVerdict<'_> {
        let mut unresolved = None;
        let mut has_values = false;
        let mut checks_passed = true;
        for item in &self.observations {
            match item.outcome {
                Outcome::Unavailable | Outcome::Unverified => {
                    unresolved.get_or_insert(item);
                }
                Outcome::Pass => {
                    has_values |= item.values.is_some();
                    if item.backend.starts_with("clif-checked-") {
                        checks_passed &=
                            self.compilations
                                .get(&item.backend)
                                .is_some_and(|evidence| {
                                    evidence.profile == CompilationProfile::Checked
                                        && evidence.ir_verification == CheckStatus::Pass
                                        && evidence.allocation_checking == CheckStatus::Pass
                                        && evidence.compilation == CheckStatus::Pass
                                });
                    }
                }
                _ => return CaseVerdict::Failed(item),
            }
        }
        if unresolved.is_none() && has_values && checks_passed {
            CaseVerdict::Pass
        } else {
            CaseVerdict::Unverified(unresolved)
        }
    }

    pub(crate) fn passed(&self) -> bool {
        matches!(self.verdict(), CaseVerdict::Pass)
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
    tools: BTreeMap<String, serde_json::Value>,
    /// The frozen mask for this campaign, when one is set.
    #[serde(skip_serializing_if = "Option::is_none")]
    operation_mask: Option<OperationMask>,
    /// The versioned trial identity for each generated case.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    trial_identities: BTreeMap<String, operation_masks::Binding>,
    seed: u64,
    size: usize,
    #[serde(flatten)]
    progress: CampaignProgress,
    failure_groups: BTreeMap<String, Vec<String>>,
    failure_subgroups: BTreeMap<String, Vec<String>>,
    failure_signatures: BTreeMap<String, FailureSignature>,
}

#[derive(Clone, Copy, Serialize)]
struct CampaignProgress {
    requested_cases: u32,
    completed_cases: usize,
    passed_cases: usize,
    failed_cases: usize,
    unverified_cases: usize,
    // Only the final report states a campaign outcome.
    #[serde(skip)]
    outcome: Outcome,
}

impl CampaignProgress {
    fn new(requested_cases: u32) -> Self {
        Self {
            requested_cases,
            completed_cases: 0,
            passed_cases: 0,
            failed_cases: 0,
            unverified_cases: 0,
            outcome: Outcome::Unverified,
        }
    }

    // Keep the first cause within the highest observed class, including across cases.
    fn record(&mut self, verdict: CaseVerdict<'_>) {
        self.completed_cases += 1;
        match verdict {
            CaseVerdict::Pass => {
                self.passed_cases += 1;
                if self.passed_cases == self.requested_cases as usize {
                    self.outcome = Outcome::Pass;
                }
            }
            CaseVerdict::Unverified(_) => {
                if self.failed_cases == 0 && self.unverified_cases == 0 {
                    self.outcome = verdict.outcome();
                }
                self.unverified_cases += 1;
            }
            CaseVerdict::Failed(cause) => {
                if self.failed_cases == 0 {
                    self.outcome = cause.outcome;
                }
                self.failed_cases += 1;
            }
        }
    }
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
    ensure!(
        !path.exists() || path.is_dir(),
        "The output path is not a directory at {}",
        path.display()
    );
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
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
    fs::create_dir(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            anyhow::anyhow!(
                "The output path already exists at {}, so the command needs another path",
                path.display()
            )
        } else {
            anyhow::Error::new(error).context(format!(
                "The output directory is not usable at {}",
                path.display()
            ))
        }
    })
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
    if let Some(mask) = &config.mask {
        mask.validate_case(case)?;
    }
    write_json(&directory.join("case.json"), case)?;
    write_json(&directory.join("config.json"), config)?;
    operation_masks::save(directory, case, config.mask.as_ref())?;
    if config.execution_policy.is_some() {
        let report = report.context("An isolated bundle needs its case report")?;
        report.isolation.as_ref().context("An isolated bundle needs its worker policy evidence")?.save(directory)?;
        return write_json(&directory.join("report.json"), &report.verdict().summary(report));
    }
    ensure!(report.is_none_or(|report| report.isolation.is_none()), "Isolated evidence needs an isolated configuration");
    fs::write(directory.join("case.rs"), case.to_rust())?;
    fs::write(directory.join("case.clif"), case.to_clif()?)?;
    fs::write(directory.join("case.c"), case.to_c())?;
    fs::write(directory.join("case.cpp"), case.to_cpp())?;
    fs::write(directory.join("case.wasm"), wasm::encode(case)?)?;
    fs::write(directory.join("case.bend"), case.to_bend())?;
    fs::write(directory.join("case.v"), case.to_rocq())?;
    fs::write(
        directory.join("Extract.v"),
        compiler_lab::rocq::extraction(),
    )?;
    fs::write(
        directory.join("DriverRocq.ml"),
        compiler_lab::rocq::driver(case),
    )?;
    fs::write(directory.join("case.fst"), case.to_fstar())?;
    fs::write(directory.join("case.lean"), case.to_lean())?;
    fs::write(
        directory.join("DriverFstar.ml"),
        compiler_lab::fstar::driver(case),
    )?;
    for language in [
        Language::Swift,
        Language::Kotlin,
        Language::Go,
        Language::Java,
        Language::Zig,
        Language::Ocaml,
        Language::Haskell,
        Language::Javascript,
    ] {
        fs::write(
            directory.join(language.source_name()),
            language.source(case),
        )?;
    }
    if let Some(report) = report {
        preserve_compilations(directory, report)?;
        write_json(
            &directory.join("report.json"),
            &report.verdict().summary(report),
        )?;
    }
    Ok(())
}

pub(crate) fn preserve_compilations(directory: &Path, report: &CaseReport) -> Result<()> {
    if report.compilations.is_empty() {
        return Ok(());
    }
    let records = directory.join("compilations");
    fs::create_dir_all(&records)?;
    for (backend, evidence) in &report.compilations {
        let mode = backend
            .strip_prefix("clif-")
            .context("Invalid compilation backend")?;
        CompilationProfile::from_mode(mode)?;
        write_json(&records.join(format!("{backend}.json")), evidence)?;
        fs::write(records.join(format!("{backend}.clif")), &evidence.clif)?;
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
        || error
            .downcast_ref::<compiler_lab::process::MissingProgram>()
            .is_some()
        || error
            .downcast_ref::<compiler_lab::process::AbsentInput>()
            .is_some()
        || error
            .downcast_ref::<compiler_lab::process::AbsentPrerequisite>()
            .is_some()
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
        compile_process: None,
        rust_run: None,
    }
}

fn compare(observation: &mut Observation, expected: &[u64], oracle: bool, output_stride: usize) {
    if observation.outcome != Outcome::Pass {
        return;
    }
    if observation.values.as_deref() != Some(expected) {
        observation.outcome = if oracle {
            Outcome::OracleDisagreement
        } else {
            Outcome::Mismatch
        };
        let reference = if oracle { "integer model" } else { "reference" };
        if let Some(values) = &observation.values {
            if let Some(index) = values
                .iter()
                .zip(expected)
                .position(|(actual, expected)| actual != expected)
            {
                observation.note.push_str(&format!(
                    "\nInput index {}, output word {}: expected {} from the {reference}, observed {}",
                    index / output_stride, index % output_stride, expected[index], values[index]
                ));
            } else {
                observation.note.push_str(&format!(
                    "\nThe result count differs from the {reference}: expected {}, observed {}",
                    expected.len(),
                    values.len()
                ));
            }
        } else {
            observation.note.push_str("\nThe value vector is absent");
        }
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
    values: Option<Vec<u64>>,
    counters: Option<Snapshot>,
    timings: Option<WorkerTimings>,
    compilation: Option<CompilationEvidence>,
}

struct WorkerResponse<'a> {
    values: Option<&'a [u64]>,
    counters: Option<&'a Snapshot>,
    engine_ns: u64,
    capture_ns: u64,
    compilation: Option<&'a CompilationEvidence>,
}

impl Serialize for WorkerResponse<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut report = serializer.serialize_struct("ClifWorkerReport", 4)?;
        report.serialize_field("values", &self.values)?;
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
        report.serialize_field("compilation", &self.compilation)?;
        report.end()
    }
}

fn elapsed_ns(start: Instant) -> u64 {
    start.elapsed().as_nanos().min(u64::MAX as u128) as u64
}

pub fn write_worker_report(
    values: Option<Vec<u64>>,
    counters: Option<Snapshot>,
    engine_ns: u64,
    capture_ns: u64,
    compilation: Option<&CompilationEvidence>,
) -> Result<()> {
    let stdout = std::io::stdout();
    let mut writer = BufWriter::new(stdout.lock());
    serde_json::to_writer(
        &mut writer,
        &WorkerResponse {
            values: values.as_deref(),
            counters: counters.as_ref(),
            engine_ns,
            capture_ns,
            compilation,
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
    let values = report
        .values
        .context("The CLIF worker omitted execution values")?;
    ensure!(
        values.len() == input_count,
        "The worker result does not match the case input count"
    );
    Ok(values)
}

fn checked_compilation(
    path: &Path,
    case: &Case,
    mode: &str,
    process: &ProcessOutput,
) -> Result<CompilationEvidence> {
    let evidence: CompilationEvidence =
        serde_json::from_slice(&fs::read(path).context("Read checked compilation checkpoint")?)
            .context("Decode checked compilation checkpoint")?;
    evidence.validate_for_case(case, mode)?;
    // Failed processes can interrupt the payload without invalidating the compilation checkpoint.
    if process.status == ProcessStatus::Success {
        let report: ClifWorkerReport =
            serde_json::from_str(&process.stdout).context("Decode checked compilation evidence")?;
        ensure!(
            report.compilation.as_ref() == Some(&evidence),
            "The checked worker receipt differs from its compilation checkpoint"
        );
    }
    Ok(evidence)
}

fn worker(
    case_path: &Path,
    mode: &str,
    input_count: usize,
    timeout: Duration,
    case: &Case,
    compilations: &mut BTreeMap<String, CompilationEvidence>,
) -> Result<Observation> {
    let backend = format!("clif-{mode}");
    let collect_counters = coverage_runtime::is_collecting();
    let checked = mode != "interpreter" && CompilationProfile::from_mode(mode)?.0.is_checked();
    let compilation_path =
        checked.then(|| case_path.with_file_name(format!("{backend}.compilation.json")));
    let result = (|| -> Result<ProcessOutput> {
        let mut command = Command::new(std::env::current_exe()?);
        command
            .args(["worker", "--case"])
            .arg(case_path)
            .args(["--mode", mode]);
        if let Some(path) = &compilation_path {
            invalidate_artifact(path)?;
            command.arg("--compilation-out").arg(path);
        }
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
    if let Some(path) = &compilation_path {
        let receipt = checked_compilation(path, case, mode, &process);
        match receipt {
            Ok(evidence) => {
                if outcome == Outcome::Pass
                    && (evidence.ir_verification != CheckStatus::Pass
                        || evidence.allocation_checking != CheckStatus::Pass
                        || evidence.compilation != CheckStatus::Pass)
                {
                    outcome = Outcome::InvalidOutput;
                    note = "The checked worker did not pass every compilation check".to_owned();
                }
                if outcome == Outcome::CompilerFailure
                    && matches!(
                        evidence.compilation,
                        CheckStatus::Unsupported | CheckStatus::Exhausted
                    )
                {
                    outcome = Outcome::Unverified;
                    note = evidence.detail.clone().unwrap_or_default();
                }
                if outcome == Outcome::CompilerFailure && evidence.compilation == CheckStatus::Pass
                {
                    outcome = Outcome::ExecutionFailure;
                }
                compilations.insert(backend.clone(), evidence);
            }
            Err(error) => {
                if outcome == Outcome::Pass {
                    outcome = Outcome::InvalidOutput;
                }
                note = format!("{error:#}");
            }
        }
    }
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
    // A worker failure without a reason reads as an unknown defect, so name the last error line.
    if outcome != Outcome::Pass && note.is_empty() {
        note = process_reason(&process);
    }
    Ok(Observation {
        backend,
        phase: "compile_and_execute".to_owned(),
        outcome,
        values,
        note,
        process: Some(process),
        compile_process: None,
        rust_run: None,
    })
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WasmWorkerReport {
    pub(crate) schema: u32,
    pub(crate) engine: String,
    pub(crate) engine_version: String,
    pub(crate) execution_kind: String,
    pub(crate) strategy: String,
    pub(crate) module_blake3: String,
    pub(crate) host_os: String,
    pub(crate) host_arch: String,
    pub(crate) values: Vec<u64>,
}

/// Return the last non-empty stderr line, then the last stdout line, or an exit description.
fn process_reason(process: &ProcessOutput) -> String {
    for text in [&process.stderr, &process.stdout] {
        if let Some(line) = text.lines().rev().find(|line| !line.trim().is_empty()) {
            return format!("Worker reported: {}", line.trim());
        }
    }
    format!(
        "Worker produced no output with status {status:?}",
        status = process.status
    )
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
    let (engine, version, execution_kind) = match wasm::engine_identity(strategy) {
        Ok(identity) => identity,
        Err(error) => return error_observation(&backend, error),
    };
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
    let mut outcome = process_outcome(&process, strategy != "spacewasm");
    let mut values = None;
    let mut note = String::new();
    if outcome == Outcome::Pass {
        match serde_json::from_str::<WasmWorkerReport>(&process.stdout) {
            Ok(report)
                if report.schema == 1
                    && report.engine == engine
                    && report.engine_version == version
                    && report.execution_kind == execution_kind
                    && report.strategy == strategy
                    && report.module_blake3 == module_hash
                    && report.host_os == std::env::consts::OS
                    && report.host_arch == std::env::consts::ARCH =>
            {
                note = format!(
                    "Engine: {} {}\nExecution: {}\nStrategy: {}\nModule BLAKE3: {}\nHost: {} {}\n",
                    report.engine,
                    report.engine_version,
                    report.execution_kind,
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
    } else if note.is_empty() {
        // A worker failure without a reason reads as an unknown defect.
        note = process_reason(&process);
    }
    Observation {
        backend,
        phase: if strategy == "spacewasm" {
            "interpret"
        } else {
            "compile_and_execute"
        }
        .to_owned(),
        outcome,
        values,
        note,
        process: Some(process),
        compile_process: None,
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
                match parse_values(&execution.stdout, case.output_word_count()) {
                    Ok(parsed) => values = Some(parsed),
                    Err(_) => {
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
        compile_process: None,
        rust_run: Some(run),
    }
}

#[cfg(test)]
fn c_observation(
    work: &Path,
    case: &Case,
    compiler: &str,
    optimization: u8,
    timeout: Duration,
) -> Result<Observation> {
    c_family_observation(
        work,
        case,
        &CCompiler::selected(compiler),
        optimization,
        timeout,
        false,
    )
}

#[cfg(test)]
fn cpp_observation(
    work: &Path,
    case: &Case,
    compiler: &str,
    optimization: u8,
    timeout: Duration,
) -> Result<Observation> {
    c_family_observation(
        work,
        case,
        &CCompiler::selected(compiler),
        optimization,
        timeout,
        true,
    )
}

fn c_family_observation(
    work: &Path,
    case: &Case,
    compiler: &CCompiler,
    optimization: u8,
    timeout: Duration,
    cpp: bool,
) -> Result<Observation> {
    let language = if cpp { "cpp" } else { "c" };
    let backend = if compiler.name == "selected" {
        format!("{language}-o{optimization}")
    } else {
        format!("{language}-{}-o{optimization}", compiler.name)
    };
    let directory = work
        .join(language)
        .join(format!("{:016x}", case.seed))
        .join(&compiler.name);
    fs::create_dir_all(&directory)?;
    let source = directory.join(if cpp { "case.cpp" } else { "case.c" });
    let source_text = if cpp { case.to_cpp() } else { case.to_c() };
    let source_hash = blake3::hash(source_text.as_bytes());
    fs::write(&source, source_text)?;
    let binary = directory.join("program");
    invalidate_artifact(&binary)?;
    let mut compile = compiler.compile_command(cpp, optimization, &source, &binary);
    compile.current_dir(&directory);
    let compiled = match run_command(&mut compile, timeout) {
        Ok(process) => process,
        Err(error) => return Ok(error_observation(&backend, error)),
    };
    let mut outcome = process_outcome(&compiled, true);
    let note = format!(
        "Compiler command: {compile:?}\nSource BLAKE3: {source_hash}\nExpected artifact: {}",
        binary.display()
    );
    if outcome == Outcome::Pass && !executable_artifact(&binary) {
        outcome = Outcome::CompilerFailure;
        return Ok(Observation {
            backend,
            phase: "artifact".to_owned(),
            outcome,
            values: None,
            note: format!("{note}\nThe compiler exited successfully without an eligible artifact"),
            process: Some(compiled),
            compile_process: None,
            rust_run: None,
        });
    }
    if outcome == Outcome::Pass {
        let mut execution = Command::new(&binary);
        execution.current_dir(&directory);
        let run = match run_command(&mut execution, timeout) {
            Ok(process) => process,
            Err(error) => {
                #[cfg(unix)]
                let malformed = error.chain().any(|source| {
                    source
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|error| error.raw_os_error() == Some(libc::ENOEXEC))
                });
                let mut failure = error_observation(&backend, error);
                #[cfg(unix)]
                if malformed {
                    failure.outcome = Outcome::ExecutionFailure;
                }
                failure.phase = "execute".to_owned();
                failure.note = format!("{note}\n{}", failure.note);
                failure.compile_process = Some(compiled);
                return Ok(failure);
            }
        };
        outcome = process_outcome(&run, false);
        let values = if outcome == Outcome::Pass {
            match parse_values(&run.stdout, case.output_word_count()) {
                Ok(values) => Some(values),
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
            note,
            process: Some(run),
            compile_process: Some(compiled),
            rust_run: None,
        });
    }
    Ok(Observation {
        backend,
        phase: "compile".to_owned(),
        outcome,
        values: None,
        note,
        process: Some(compiled),
        compile_process: None,
        rust_run: None,
    })
}

fn language_compiler(config: &RunConfig, language: Language) -> &str {
    match language {
        Language::Swift => &config.swift_compiler,
        Language::Kotlin => &config.kotlin_compiler,
        Language::Go => &config.go_compiler,
        Language::Java => &config.javac,
        Language::Zig => &config.zig_compiler,
        Language::Ocaml => &config.ocaml_compiler,
        Language::Haskell => &config.haskell_compiler,
        Language::Javascript => &config.node,
    }
}

fn language_runtime(config: &RunConfig, language: Language) -> &str {
    match language {
        Language::Kotlin | Language::Java => &config.java,
        Language::Javascript => &config.node,
        _ => "",
    }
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
    let source_hash = compiler_lab::validation::hash_file(&source)?;
    let directory = source_directory.join(backend);
    fs::create_dir_all(&directory)?;
    let artifact = if language == Language::Javascript {
        source.clone()
    } else {
        directory.join(language.artifact_name())
    };
    if language == Language::Java {
        invalidate_artifact(&artifact.join("Case.class"))?;
        fs::create_dir_all(&artifact)?;
    } else if language != Language::Javascript {
        invalidate_artifact(&artifact)?;
    }
    let timeout = Duration::from_millis(config.timeout_ms);
    if language.runtime_only() {
        let mut execution =
            language.execution_command(language_runtime(config, language), &artifact, optimized);
        execution.current_dir(&directory);
        let note = format!("Runtime command: {execution:?}\nSource BLAKE3: {source_hash}");
        let run = match run_command(&mut execution, timeout) {
            Ok(process) => process,
            Err(error) => return Ok(error_observation(backend, error)),
        };
        let mut outcome = process_outcome(&run, false);
        let values = if outcome == Outcome::Pass {
            match parse_values(&run.stdout, input_count) {
                Ok(values) => Some(values),
                Err(_) => {
                    outcome = Outcome::InvalidOutput;
                    None
                }
            }
        } else {
            None
        };
        return Ok(Observation {
            backend: backend.to_owned(),
            phase: "execute".to_owned(),
            outcome,
            values,
            note,
            process: Some(run),
            compile_process: None,
            rust_run: None,
        });
    }
    let compiler = language_compiler(config, language);
    let mut compile = language.compile_command(compiler, optimized, &source, &artifact);
    compile.current_dir(&directory);
    let note = format!("Compiler command: {compile:?}\nSource BLAKE3: {source_hash}");
    let compiled = match run_command(&mut compile, timeout) {
        Ok(process) => process,
        Err(error) => return Ok(error_observation(backend, error)),
    };
    let mut outcome = process_outcome(&compiled, true);
    if outcome == Outcome::Pass && !language.artifact_is_eligible(&artifact) {
        outcome = Outcome::CompilerFailure;
        return Ok(Observation {
            backend: backend.to_owned(),
            phase: "artifact".to_owned(),
            outcome,
            values: None,
            note: format!("{note}\nThe compiler exited successfully without an eligible artifact"),
            process: Some(compiled),
            compile_process: None,
            rust_run: None,
        });
    }
    if outcome != Outcome::Pass {
        return Ok(Observation {
            backend: backend.to_owned(),
            phase: "compile".to_owned(),
            outcome,
            values: None,
            note,
            process: Some(compiled),
            compile_process: None,
            rust_run: None,
        });
    }
    let mut execution =
        language.execution_command(language_runtime(config, language), &artifact, optimized);
    execution.current_dir(&directory);
    let note = format!("{note}\nExecution command: {execution:?}");
    let run = match run_command(&mut execution, timeout) {
        Ok(process) => process,
        Err(error) => return Ok(error_observation(backend, error)),
    };
    outcome = process_outcome(&run, false);
    let values = if outcome == Outcome::Pass {
        match parse_values(&run.stdout, input_count) {
            Ok(values) => Some(values),
            Err(_) => {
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
        compile_process: Some(compiled),
        rust_run: None,
    })
}

/// A raw RTL bundle can supply generated.v. A reduced witness identifies its candidate by digest.
pub(crate) fn retained_verilog_module(
    bundle: &Path,
    case: &Case,
    config: &RunConfig,
) -> Result<Option<String>> {
    if !config.lane.verilog_reduction() {
        return Ok(None);
    }
    #[derive(Deserialize)]
    struct Reduction {
        rtl: Option<Witness>,
    }
    #[derive(Deserialize)]
    #[serde(tag = "witness_mode", rename_all = "kebab-case")]
    enum Witness {
        GeneratedCandidate,
        RetainedCandidate { candidate_blake3: String },
    }

    let receipt = bundle.join("reduction.json");
    if receipt.try_exists()? {
        let reduction: Reduction =
            serde_json::from_reader(std::io::BufReader::new(File::open(&receipt)?))
                .with_context(|| format!("Read the RTL witness mode from {}", receipt.display()))?;
        match reduction.rtl {
            Some(Witness::GeneratedCandidate) => return Ok(None),
            Some(Witness::RetainedCandidate { candidate_blake3 }) => {
                let original = bundle.join("original/case.json");
                let reference: Case = serde_json::from_slice(
                    &fs::read(&original).with_context(|| format!("Read {}", original.display()))?,
                )?;
                ensure!(
                    case.schema == reference.schema
                        && case.seed == reference.seed
                        && case.steps == reference.steps
                        && case.buffers == reference.buffers
                        && case.contract == reference.contract,
                    "The reduced case changed the retained reference program"
                );
                let path = bundle.join("candidate.v");
                let module = fs::read_to_string(&path)
                    .with_context(|| format!("Read {}", path.display()))?;
                ensure!(
                    blake3::hash(module.as_bytes()).to_hex().as_str() == candidate_blake3,
                    "The retained candidate at {} differs from the reduction digest",
                    path.display()
                );
                return Ok(Some(module));
            }
            None => {}
        }
    }
    for name in [compiler_lab::verilog::MODULE_FILE, "candidate.v"] {
        let path = bundle.join(name);
        match fs::read_to_string(&path) {
            Ok(module) => return Ok(Some(module)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error).with_context(|| format!("Read {}", path.display())),
        }
    }
    Ok(None)
}

/// Evaluate one witness case against one retained Verilog candidate module.
pub(crate) fn evaluate_retained_verilog(
    case: &Case,
    config: &RunConfig,
    work: &Path,
    retained: &str,
) -> Result<CaseReport> {
    case.validate()?;
    if config.execution_policy.is_some() {
        config.validate()?;
        return isolated_worker::Campaign::new().evaluate(case, config, None);
    }
    ensure!(
        config.lane.includes_verilog(),
        "A retained Verilog candidate needs the Verilog lane"
    );
    let expected = case.expected();
    let observations = verilog::run_retained(case, config, work, &expected, Some(retained))?;
    Ok(CaseReport {
        schema: 1,
        seed: case.seed,
        expected,
        observations,
        compilations: BTreeMap::new(),
        semantic: None,
        isolation: None,
    })
}

pub(crate) fn evaluate(
    case: &Case,
    config: &RunConfig,
    work: &Path,
    rust: &mut Option<RustRunner>,
) -> Result<CaseReport> {
    case.validate()?;
    config.validate()?;
    if config.execution_policy.is_some() {
        return isolated_worker::Campaign::new().evaluate(case, config, None);
    }
    let case_path = work.join("case.json");
    write_json(&case_path, case)?;
    let expected = case.expected();
    let mut observations = Vec::new();
    let mut compilations = BTreeMap::new();
    if config.lane.includes_clif() {
        let timeout = Duration::from_millis(config.timeout_ms);
        let mut reference = worker(
            &case_path,
            "interpreter",
            case.output_word_count(),
            timeout,
            case,
            &mut compilations,
        )?;
        compare(&mut reference, &expected, true, case.output_stride());
        let reference_values = reference.values.clone();
        let reference_matches_model = reference.outcome == Outcome::Pass;
        observations.push(reference);
        for profile in &config.clif_profiles {
            if !profile.is_checked() && reference_values.is_none() {
                continue;
            }
            for optimization in ["none", "speed", "speed_and_size"] {
                let mode = profile.mode(optimization)?;
                let mut candidate = worker(
                    &case_path,
                    mode,
                    case.output_word_count(),
                    timeout,
                    case,
                    &mut compilations,
                )?;
                if let Some(reference_values) = reference_values.as_deref() {
                    compare(
                        &mut candidate,
                        reference_values,
                        false,
                        case.output_stride(),
                    );
                }
                if !reference_matches_model {
                    compare(&mut candidate, &expected, true, case.output_stride());
                }
                observations.push(candidate);
            }
        }
    }
    for (cpp, selected, program) in [
        (false, config.lane.includes_c(), &config.c_compiler),
        (true, config.lane.includes_cpp(), &config.cpp_compiler),
    ] {
        if !selected {
            continue;
        }
        let timeout = Duration::from_millis(config.timeout_ms);
        for compiler in c_compilers(program, cpp, config.compiler_matrix, &config.zig_compiler) {
            let mut reference = c_family_observation(work, case, &compiler, 0, timeout, cpp)?;
            compare(&mut reference, &expected, true, case.output_stride());
            let reference_values = reference.values.clone();
            let reference_matches_model = reference.outcome == Outcome::Pass;
            observations.push(reference);
            if let Some(reference_values) = reference_values {
                let mut candidate = c_family_observation(work, case, &compiler, 2, timeout, cpp)?;
                compare(
                    &mut candidate,
                    &reference_values,
                    false,
                    case.output_stride(),
                );
                if !reference_matches_model {
                    compare(&mut candidate, &expected, true, case.output_stride());
                }
                observations.push(candidate);
            }
        }
    }
    for (language, selected) in [
        (Language::Swift, config.lane.includes_swift()),
        (Language::Kotlin, config.lane.includes_kotlin()),
        (Language::Go, config.lane.includes_go()),
        (Language::Java, config.lane.includes_java()),
        (Language::Zig, config.lane.includes_zig()),
        (Language::Ocaml, config.lane.includes_ocaml()),
        (Language::Haskell, config.lane.includes_haskell()),
        (Language::Javascript, config.lane.includes_javascript()),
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
        let mut reference = source_observation(
            &directory,
            case.output_word_count(),
            config,
            language,
            false,
        )?;
        compare(&mut reference, &expected, true, case.output_stride());
        let candidate = if language.has_optimized() {
            if let Some(reference_values) = reference.values.as_deref() {
                let mut candidate = source_observation(
                    &directory,
                    case.output_word_count(),
                    config,
                    language,
                    true,
                )?;
                compare(
                    &mut candidate,
                    reference_values,
                    false,
                    case.output_stride(),
                );
                if reference.outcome != Outcome::Pass {
                    compare(&mut candidate, &expected, true, case.output_stride());
                }
                Some(candidate)
            } else {
                None
            }
        } else {
            None
        };
        observations.push(reference);
        if let Some(candidate) = candidate {
            observations.push(candidate);
        }
    }
    if config.lane.includes_bend() {
        observations.extend(extraction::run_bend(case, config, work, &expected)?);
    }
    if config.lane.includes_rocq() {
        observations.extend(extraction::run_rocq(case, config, work, &expected)?);
    }
    if config.lane.includes_fstar() {
        observations.extend(extraction::run_fstar(case, config, work, &expected)?);
    }
    if config.lane.includes_lean() {
        observations.extend(lean::run(case, config, work, &expected)?);
    }
    if config.lane.includes_verilog() {
        observations.extend(verilog::run(case, config, work, &expected)?);
    }
    if config.lane.includes_datalog() {
        observations.extend(datalog::run(case, config, work, &expected)?);
    }
    if config.lane.includes_prolog() {
        observations.extend(prolog::run(case, config, work, &expected)?);
    }
    if config.lane.includes_chicken() {
        observations.extend(chicken::run(case, config, work, &expected)?);
    }
    if config.lane.includes_wasm() {
        let bytes = wasm::encode(case)?;
        let module_path = work.join("case.wasm");
        fs::write(&module_path, &bytes)?;
        let module_hash = blake3::hash(&bytes).to_hex().to_string();
        let timeout = Duration::from_millis(config.timeout_ms);
        for strategy in wasm::STRATEGIES
            .into_iter()
            .filter(|strategy| *strategy != "spacewasm" || cfg!(feature = "spacewasm"))
        {
            let mut observation = wasm_worker(
                &case_path,
                &module_path,
                strategy,
                &module_hash,
                case.output_word_count(),
                timeout,
            );
            compare(
                &mut observation,
                &expected,
                strategy != "winch",
                case.output_stride(),
            );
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
        compare(&mut reference, &expected, true, case.output_stride());
        let reference_values = reference.values.clone();
        let reference_matches_model = reference.outcome == Outcome::Pass;
        observations.push(reference);
        if let Some(reference_values) = reference_values {
            let mut optimized = rust_observation(runner, case, RustBackend::Rustc, 2);
            compare(
                &mut optimized,
                &reference_values,
                false,
                case.output_stride(),
            );
            if !reference_matches_model {
                compare(&mut optimized, &expected, true, case.output_stride());
            }
            observations.push(optimized);
            for backend in &config.daemons {
                let mut candidate = rust_observation(runner, case, *backend, 0);
                compare(
                    &mut candidate,
                    &reference_values,
                    false,
                    case.output_stride(),
                );
                if !reference_matches_model {
                    compare(&mut candidate, &expected, true, case.output_stride());
                }
                observations.push(candidate);
            }
            for backend in &config.codegen_backends {
                for opt in [0, 2] {
                    let mut candidate = rust_observation(runner, case, *backend, opt);
                    compare(
                        &mut candidate,
                        &reference_values,
                        false,
                        case.output_stride(),
                    );
                    if !reference_matches_model {
                        compare(&mut candidate, &expected, true, case.output_stride());
                    }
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
        compilations,
        semantic: semantic_summary(case, config)?,
        isolation: None,
    })
}

/// Record the semantic trace summary when the configuration asks for one.
fn semantic_summary(case: &Case, config: &RunConfig) -> Result<Option<serde_json::Value>> {
    if config.semantic_budget == 0 {
        return Ok(None);
    }
    let search = compiler_lab::semantic_trace::search(case, config.semantic_budget, case.seed)?;
    Ok(Some(serde_json::json!({
        "profile": search.profile,
        "evaluator": search.evaluator,
        "case_blake3": search.case_blake3,
        "budget": search.budget,
        "evaluations": search.evaluations,
        "targets": search.targets.len(),
        "exercised": search.exercised.len(),
        "unresolved": search.unresolved.len(),
        "unreachable": search.unreachable.len(),
        "unreachable_evidence": search.unreachable_evidence,
        "witnesses": search.witnesses.len(),
        "termination": search.termination,
    })))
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

/// Replace only a numeric panic thread identifier and keep every other byte.
fn normalize_thread_ids(text: &str) -> String {
    let mut normalized = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find("thread '") {
        let head = index + "thread '".len();
        normalized.push_str(&rest[..head]);
        let digits = rest[head..]
            .bytes()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        if digits > 0 && rest.as_bytes().get(head + digits) == Some(&b'\'') {
            normalized.push_str("<id>'");
            rest = &rest[head + digits + 1..];
        } else {
            rest = &rest[head..];
        }
    }
    normalized.push_str(rest);
    normalized
}

fn signature_process(observation: &Observation) -> ProcessIdentity {
    let execution = observation.process.as_ref().or_else(|| {
        let run = observation.rust_run.as_ref()?;
        if observation.phase == "build" {
            Some(&run.build)
        } else {
            run.execution.as_ref()
        }
    });
    let build = observation.rust_run.as_ref().map(|run| &run.build);
    ProcessIdentity {
        status: execution.map(|process| process.status.clone()),
        exit_code: execution.and_then(|process| process.exit_code),
        build_status: build.map(|process| process.status.clone()),
        build_exit_code: build.and_then(|process| process.exit_code),
    }
}

/// Return the last nonempty diagnostic stream, with numeric thread identifiers normalized.
fn signature_diagnostic(observation: &Observation) -> Option<DiagnosticIdentity> {
    if matches!(
        observation.outcome,
        Outcome::Pass | Outcome::Mismatch | Outcome::OracleDisagreement
    ) {
        return None;
    }
    let process = observation.process.as_ref().or_else(|| {
        let run = observation.rust_run.as_ref()?;
        run.execution.as_ref().or(Some(&run.build))
    })?;
    for (stream, text) in [("stderr", &process.stderr), ("stdout", &process.stdout)] {
        let text = text.trim();
        if !text.is_empty() {
            return Some(DiagnosticIdentity {
                stream: stream.to_owned(),
                text: normalize_thread_ids(text),
                normalized: vec!["thread_id".to_owned()],
            });
        }
    }
    None
}

/// Return the exact failing input and its expected and observed output words.
fn signature_witness(
    case: &Case,
    expected: &[u64],
    observation: &Observation,
) -> Option<ValueWitness> {
    if !matches!(
        observation.outcome,
        Outcome::Mismatch | Outcome::OracleDisagreement
    ) {
        return None;
    }
    let actual = observation.values.as_deref()?;
    let mut mismatched_words: Vec<usize> = actual
        .iter()
        .zip(expected)
        .enumerate()
        .filter_map(|(index, (actual, expected))| (actual != expected).then_some(index))
        .collect();
    if actual.len() != expected.len() {
        mismatched_words.extend(actual.len().min(expected.len())..actual.len().max(expected.len()));
    }
    let first_mismatch_word = *mismatched_words.first()?;
    let stride = case.output_stride();
    let input_index =
        (first_mismatch_word / stride < case.inputs.len()).then_some(first_mismatch_word / stride);
    let input = input_index.map(|index| case.inputs[index]);
    let window = |values: &[u64]| -> Vec<u64> {
        input_index.map_or_else(Vec::new, |index| {
            let start = index * stride;
            let end = (start + stride).min(values.len());
            values.get(start..end).unwrap_or(&[]).to_vec()
        })
    };
    Some(ValueWitness {
        first_mismatch_word,
        input_index,
        input,
        output_stride: stride,
        expected_window: window(expected),
        actual_window: window(actual),
        mismatched_words,
        expected_len: expected.len(),
        actual_len: actual.len(),
    })
}

/// Build the versioned signature and its 16-character digest.
pub(crate) fn failure_signature(
    case: &Case,
    expected: &[u64],
    observation: &Observation,
) -> (String, FailureSignature) {
    let signature = FailureSignature {
        schema: FAILURE_SIGNATURE_SCHEMA,
        backend: observation.backend.clone(),
        phase: observation.phase.clone(),
        outcome: observation.outcome,
        process: signature_process(observation),
        diagnostic: signature_diagnostic(observation),
        witness: signature_witness(case, expected, observation),
    };
    let bytes = serde_json::to_vec(&signature).expect("The failure signature serializes");
    let digest = blake3::hash(&bytes).to_hex()[..16].to_owned();
    (digest, signature)
}

fn tool_identities(config: &RunConfig) -> BTreeMap<String, serde_json::Value> {
    if let Some(policy) = config.execution_policy {
        // The parent records admitted identities in each isolated case. Do not run tool discovery.
        return BTreeMap::from([("execution_policy".to_owned(), serde_json::json!(policy))]);
    }
    let mut tools = BTreeMap::new();
    let timeout = Duration::from_millis(config.timeout_ms);
    for (cpp, selected, program) in [
        (
            false,
            config.lane.includes_c() || config.lane.includes_bend(),
            &config.c_compiler,
        ),
        (true, config.lane.includes_cpp(), &config.cpp_compiler),
    ] {
        if !selected {
            continue;
        }
        for compiler in c_compilers(program, cpp, config.compiler_matrix, &config.zig_compiler) {
            let language = if cpp { "cpp" } else { "c" };
            let mut arguments: Vec<_> = compiler.arguments.iter().map(String::as_str).collect();
            arguments.push("--version");
            tools.insert(
                format!("{language}-{}", compiler.name),
                compiler_lab::source_backend::tool_identity(&compiler.program, &arguments, timeout),
            );
        }
    }
    for (language, selected, flags) in [
        (
            Language::Swift,
            config.lane.includes_swift(),
            &["--version"][..],
        ),
        (
            Language::Kotlin,
            config.lane.includes_kotlin(),
            &["-version"][..],
        ),
        (Language::Go, config.lane.includes_go(), &["version"][..]),
        (
            Language::Java,
            config.lane.includes_java(),
            &["-version"][..],
        ),
        (Language::Zig, config.lane.includes_zig(), &["version"][..]),
        (
            Language::Ocaml,
            config.lane.includes_ocaml(),
            &["-version"][..],
        ),
        (
            Language::Haskell,
            config.lane.includes_haskell(),
            &["--version"][..],
        ),
        (
            Language::Javascript,
            config.lane.includes_javascript(),
            &["--version"][..],
        ),
    ] {
        if selected {
            tools.insert(
                language.name().to_owned(),
                compiler_lab::source_backend::tool_identity(
                    language_compiler(config, language),
                    flags,
                    timeout,
                ),
            );
        }
    }
    if config.lane.includes_bend() {
        tools.insert(
            "bend-compiler".to_owned(),
            compiler_lab::source_backend::tool_identity(
                &config.bend_compiler,
                &["version"],
                timeout,
            ),
        );
    }
    if config.lane.includes_rocq() {
        for (name, program, arguments) in [
            ("rocq-compiler", &config.rocq_compiler, &["--version"][..]),
            (
                "rocq-ocaml-compiler",
                &config.ocaml_compiler,
                &["-version"][..],
            ),
            (
                "ocamlfind",
                &config.ocamlfind,
                &["query", "-format", "%v", "findlib"][..],
            ),
        ] {
            tools.insert(
                name.to_owned(),
                compiler_lab::source_backend::tool_identity(program, arguments, timeout),
            );
        }
    }
    if config.lane.includes_fstar() {
        for (name, program, arguments) in [
            ("fstar-compiler", &config.fstar_compiler, &["--version"][..]),
            (
                "fstar-runtime",
                &config.fstar_compiler,
                &["--locate_ocaml"][..],
            ),
            (
                "fstar-ocaml-compiler",
                &config.ocaml_compiler,
                &["-version"][..],
            ),
            (
                "ocamlfind",
                &config.ocamlfind,
                &["query", "-format", "%v", "findlib"][..],
            ),
        ] {
            tools.insert(
                name.to_owned(),
                compiler_lab::source_backend::tool_identity(program, arguments, timeout),
            );
        }
    }
    if config.lane.includes_lean() {
        for (name, program) in [
            ("lean-compiler", &config.lean_compiler),
            ("lake", &config.lake),
            ("leanc", &config.leanc),
        ] {
            tools.insert(
                name.to_owned(),
                compiler_lab::source_backend::tool_identity(program, &["--version"], timeout),
            );
        }
    }
    if config.lane.includes_verilog() {
        for (name, program, arguments) in [
            ("iverilog", &config.iverilog, &["-V"][..]),
            ("vvp", &config.vvp, &["-V"][..]),
            ("verilator", &config.verilator, &["--version"][..]),
            ("verilog-cxx", &config.cpp_compiler, &["--version"][..]),
        ] {
            tools.insert(
                name.to_owned(),
                compiler_lab::source_backend::tool_identity(program, arguments, timeout),
            );
        }
    }
    if config.lane.includes_datalog() {
        for (name, program, arguments) in [
            ("souffle", &config.souffle, &["--version"][..]),
            ("datalog-cxx", &config.cpp_compiler, &["--version"][..]),
        ] {
            tools.insert(
                name.to_owned(),
                compiler_lab::source_backend::tool_identity(program, arguments, timeout),
            );
        }
    }
    if config.lane.includes_chicken() {
        for (name, program, args) in [
            ("csc", &config.csc, vec!["-version"]),
            ("csi", &config.csi, vec!["-version"]),
        ] {
            tools.insert(
                name.to_owned(),
                compiler_lab::source_backend::tool_identity(program, &args, timeout),
            );
        }
    }
    if config.lane.includes_prolog() {
        for (name, program) in [
            ("swipl", &config.swipl),
            ("scryer-prolog", &config.scryer),
            ("tpl", &config.tpl),
        ] {
            tools.insert(
                name.to_owned(),
                compiler_lab::source_backend::tool_identity(program, &["--version"], timeout),
            );
        }
    }
    if config.lane.includes_java() || config.lane.includes_kotlin() {
        tools.insert(
            "java-runtime".to_owned(),
            compiler_lab::source_backend::tool_identity(&config.java, &["-version"], timeout),
        );
    }
    tools
}

pub fn campaign(out: &Path, seed: u64, cases: u32, size: usize, config: RunConfig) -> Result<bool> {
    config.validate()?;
    let mask = config.mask.clone();
    reserve_directory(out)?;
    let out = fs::canonicalize(out)?;
    let work = out.join("work");
    fs::create_dir(&work)?;
    fs::create_dir(out.join("failures"))?;
    let mut rust = None;
    let mut isolated = isolated_worker::Campaign::new();
    let progress = CampaignProgress::new(cases);
    let mut journal = campaign_store::Journal::create(&out, &progress)?;
    let mut report = CampaignReport {
        schema: 1,
        lab_version: env!("CARGO_PKG_VERSION"),
        cranelift_version: cranelift_codegen::VERSION,
        host_os: std::env::consts::OS,
        wasmtime_version: wasm::WASMTIME_VERSION,
        host_arch: std::env::consts::ARCH,
        tools: tool_identities(&config),
        config,
        operation_mask: mask.clone(),
        trial_identities: BTreeMap::new(),
        seed,
        size,
        progress,
        failure_groups: BTreeMap::new(),
        failure_subgroups: BTreeMap::new(),
        failure_signatures: BTreeMap::new(),
    };
    for index in 0..cases {
        let case = operation_masks::generate(
            seed.wrapping_add(u64::from(index)),
            size,
            report.config.generation,
            mask.as_ref(),
        )?;
        if let Some(mask) = &mask {
            mask.validate_case(&case)?;
            report
                .trial_identities
                .insert(format!("case-{index:06}"), operation_masks::bind(&case, mask)?);
        }
        let result = if report.config.execution_policy.is_some() {
            case.validate()?;
            isolated.evaluate(&case, &report.config, None)?
        } else {
            evaluate(&case, &report.config, &work, &mut rust)?
        };
        let verdict = result.verdict();
        if !matches!(verdict, CaseVerdict::Pass) {
            let name = format!("case-{index:06}-seed-{}", case.seed);
            let bundle = out.join("failures").join(&name);
            fs::create_dir(&bundle)?;
            save_bundle(&bundle, &case, &report.config, Some(&result))?;
            if report.config.execution_policy.is_none() {
                extraction::preserve(&work, &bundle, &case)?;
                lean::preserve(&work, &bundle, &case)?;
            }
            write_json(&bundle.join("tools.json"), &report.tools)?;
            for observation in &result.observations {
                if observation.outcome != Outcome::Pass {
                    report
                        .failure_groups
                        .entry(fingerprint(observation))
                        .or_default()
                        .push(name.clone());
                    let (digest, signature) =
                        failure_signature(&case, &result.expected, observation);
                    report
                        .failure_subgroups
                        .entry(digest.clone())
                        .or_default()
                        .push(name.clone());
                    report.failure_signatures.entry(digest).or_insert(signature);
                }
            }
        }
        journal.commit(&result, verdict, &mut report.progress)?;
        crate::output::line(format_args!(
            "case {} seed {}: {}",
            index + 1,
            case.seed,
            verdict.outcome().label()
        ));
    }
    journal.finish(&report)?;
    crate::output::line(format_args!(
        "{}",
        cases_line(
            report.progress.passed_cases,
            report.progress.failed_cases,
            report.progress.unverified_cases
        )
    ));
    crate::output::line(format_args!(
        "Report: {}",
        out.join("campaign.json").display()
    ));
    Ok(report.progress.outcome == Outcome::Pass)
}

pub(crate) fn replay_compilations(
    bundle: &Path,
    case: &Case,
    config: &RunConfig,
) -> Result<BTreeMap<String, CompilationEvidence>> {
    ensure!(config.execution_policy.is_none() && !isolated_worker::has_receipt(bundle),
        "This command does not support isolated worker evidence. Use replay.");
    let path = bundle.join("report.json");
    let checked = config.clif_profiles.contains(&CompilationProfile::Checked);
    if !path.exists() && !checked {
        return Ok(BTreeMap::new());
    }
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(_) if !checked => return Ok(BTreeMap::new()),
        Err(error) => return Err(error).context("Checked replay needs the original report"),
    };
    let value: serde_json::Value = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(_) if !checked => return Ok(BTreeMap::new()),
        Err(error) => return Err(error).context("Read the original checked report"),
    };
    ensure!(value.get("isolation").is_none(), "An isolated bundle cannot run with a trusted configuration");
    let compilations: BTreeMap<String, CompilationEvidence> = value
        .get("compilations")
        .map(|records| serde_json::from_value(records.clone()))
        .transpose()?
        .unwrap_or_default();
    if checked {
        for optimization in ["none", "speed", "speed_and_size"] {
            let backend = format!("clif-{}", CompilationProfile::Checked.mode(optimization)?);
            ensure!(
                compilations.contains_key(&backend),
                "Checked replay needs original evidence for {backend}"
            );
        }
    }
    for (backend, evidence) in &compilations {
        let mode = backend
            .strip_prefix("clif-")
            .context("Invalid compilation backend")?;
        let (profile, _) = CompilationProfile::from_mode(mode)?;
        ensure!(
            config.lane.includes_clif() && config.clif_profiles.contains(&profile),
            "The saved compilation profile differs from the replay configuration"
        );
        evidence.validate_for_case(case, mode)?;
        let record_path = bundle.join("compilations").join(format!("{backend}.json"));
        let retained_evidence: CompilationEvidence = serde_json::from_slice(
            &fs::read(record_path).context("Read retained compilation evidence")?,
        )?;
        ensure!(
            &retained_evidence == evidence,
            "The retained compilation record differs from the case report"
        );
        let retained = bundle.join("compilations").join(format!("{backend}.clif"));
        ensure!(
            fs::read_to_string(&retained).context("Read retained compilation CLIF")?
                == evidence.clif,
            "The retained CLIF differs from its compilation evidence"
        );
    }
    if checked || !compilations.is_empty() {
        ensure!(
            fs::read_to_string(bundle.join("case.clif")).context("Read retained case CLIF")?
                == case.to_clif()?,
            "The retained case CLIF differs from the replay subject"
        );
    }
    Ok(compilations)
}

pub(crate) fn compare_compilations(
    previous: &BTreeMap<String, CompilationEvidence>,
    current: &CaseReport,
) -> Result<()> {
    for (backend, old) in previous {
        let new = current.compilations.get(backend).with_context(|| {
            format!("Replay did not produce compilation evidence for {backend}")
        })?;
        new.compatible_with(old)
            .with_context(|| format!("Replay needs new evidence for {backend}"))?;
    }
    Ok(())
}

pub fn replay(bundle: &Path, out: &Path) -> Result<bool> {
    if bundle.exists() {
        ensure!(
            bundle.is_dir(),
            "The replay bundle is not a directory at {}",
            bundle.display()
        );
    }
    let case_path = bundle.join("case.json");
    ensure!(
        !case_path.exists() || case_path.is_file(),
        "The replay bundle case.json is not a file at {}",
        case_path.display()
    );
    let case_bytes = fs::read(&case_path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            anyhow::anyhow!(
                "The replay bundle needs case.json at {}",
                case_path.display()
            )
        } else {
            anyhow::Error::new(error).context(format!(
                "The replay bundle cannot read case.json at {}",
                case_path.display()
            ))
        }
    })?;
    let case: Case = serde_json::from_slice(&case_bytes)
        .with_context(|| format!("The case schema does not decode at {}", case_path.display()))?;
    let config_path = bundle.join("config.json");
    ensure!(
        !config_path.exists() || config_path.is_file(),
        "The replay bundle config.json is not a file at {}",
        config_path.display()
    );
    let config_bytes = fs::read(&config_path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            anyhow::anyhow!(
                "The replay bundle needs config.json at {}",
                config_path.display()
            )
        } else {
            anyhow::Error::new(error).context(format!(
                "The replay bundle cannot read config.json at {}",
                config_path.display()
            ))
        }
    })?;
    let config: RunConfig = serde_json::from_slice(&config_bytes)
        .with_context(|| format!("Read the replay configuration at {}", config_path.display()))?;
    case.validate()
        .with_context(|| format!("Validate the case at {}", case_path.display()))?;
    config.validate().with_context(|| {
        format!(
            "Validate the replay configuration at {}",
            config_path.display()
        )
    })?;
    operation_masks::validate(bundle, &case, config.mask.as_ref())
        .context("Validate the replay operation mask identity")?;
    let isolation = isolated_worker::retained(bundle, &case_bytes, &config_bytes, &config)?;
    let (previous, retained) = if isolation.is_some() {
        (BTreeMap::new(), None)
    } else {
        (replay_compilations(bundle, &case, &config)?, retained_verilog_module(bundle, &case, &config)?)
    };
    reserve_directory(out)?;
    let out = fs::canonicalize(out)?;
    let work = out.join("work");
    fs::create_dir(&work)?;
    let mut result = match (&isolation, &retained) {
        (Some(evidence), _) => isolated_worker::Campaign::new().evaluate(&case, &config, Some(evidence))?,
        (None, Some(module)) => evaluate_retained_verilog(&case, &config, &work, module)?,
        (None, None) => evaluate(&case, &config, &work, &mut None)?,
    };
    let identity = compare_compilations(&previous, &result);
    if let Err(error) = &identity {
        result.observations.push(Observation {
            backend: "clif-replay-identity".to_owned(),
            phase: "evidence_validation".to_owned(),
            outcome: Outcome::Unverified,
            values: None,
            note: format!("{error:#}"),
            process: None,
            compile_process: None,
            rust_run: None,
        });
    }
    save_bundle(&out, &case, &config, Some(&result))?;
    if let Some(module) = retained {
        fs::write(out.join(compiler_lab::verilog::MODULE_FILE), module)?;
    }
    identity?;
    if isolation.is_none() {
        extraction::preserve(&work, &out, &case)?;
        lean::preserve(&work, &out, &case)?;
    }
    write_json(&out.join("tools.json"), &tool_identities(&config))?;
    if !coverage_runtime::is_collecting() {
        crate::output::line(format_args!(
            "Replay seed {}: {}",
            case.seed,
            result.verdict().outcome().label()
        ));
        if config.lane.includes_wasm() && !cfg!(feature = "spacewasm") {
            crate::output::line(format_args!(
                "SpaceWasm is not compiled. Build with --features spacewasm to replay that strategy."
            ));
        }
        crate::output::line(format_args!(
            "Report: {}",
            out.join("report.json").display()
        ));
    }
    Ok(result.passed())
}

/// A campaign detail names its counts and the outcome from the selected class.
fn campaign_detail(requested: u32, passed: usize, outcome: Outcome) -> Option<String> {
    let requested = requested as usize;
    if requested == 0 {
        return None;
    }
    if outcome == Outcome::Pass {
        let detail = if requested == 1 {
            "The requested case passed".to_owned()
        } else {
            let cases = counted(requested, "requested case", "requested cases");
            format!("Every one of the {cases} passed")
        };
        return Some(compiler_lab::validation::sentence(detail));
    }
    let open = requested.saturating_sub(passed);
    Some(compiler_lab::validation::sentence(format!(
        "The campaign ended with {}, and {open} of {requested} cases did not pass.",
        outcome.label()
    )))
}

#[derive(Serialize)]
struct CaseSummary<'a> {
    #[serde(flatten)]
    report: &'a CaseReport,
    outcome: Outcome,
    passed: bool,
    detail: Cow<'static, str>,
}

impl CaseVerdict<'_> {
    fn summary(self, report: &CaseReport) -> CaseSummary<'_> {
        let outcome = self.outcome();
        let detail = match self {
            Self::Pass => Cow::Borrowed("Every observation matched its expected result."),
            Self::Unverified(None) => Cow::Borrowed("The case lacks complete execution evidence."),
            Self::Unverified(Some(cause)) | Self::Failed(cause) => {
                format!("The {} case ended with {}.", cause.backend, outcome.label()).into()
            }
        };
        CaseSummary {
            report,
            outcome,
            passed: matches!(self, Self::Pass),
            detail,
        }
    }
}

/// A replay report names its status, its verdict, and its first cause.
#[test]
fn a_replay_report_names_its_status() {
    let report = CaseReport {
        schema: 1,
        seed: 7,
        expected: vec![1],
        observations: vec![Observation {
            backend: "clif".to_owned(),
            phase: "execute".to_owned(),
            outcome: Outcome::Timeout,
            values: None,
            note: "The compiler timed out".to_owned(),
            process: None,
            compile_process: None,
            rust_run: None,
        }],
        semantic: None,
        isolation: None,
        compilations: BTreeMap::new(),
    };
    let value = serde_json::to_value(report.verdict().summary(&report)).unwrap();
    assert_eq!(value["outcome"], "timeout");
    assert_eq!(value["passed"], false);
    assert_eq!(value["detail"], "The clif case ended with timeout.");
    assert_eq!(value["observations"].as_array().map(Vec::len), Some(1));
    let report = CaseReport {
        schema: 1,
        seed: 7,
        expected: vec![1],
        observations: vec![Observation {
            backend: "clif".to_owned(),
            phase: "execute".to_owned(),
            outcome: Outcome::Pass,
            values: Some(vec![1]),
            note: String::new(),
            process: None,
            compile_process: None,
            rust_run: None,
        }],
        semantic: None,
        isolation: None,
        compilations: BTreeMap::new(),
    };
    let passed = serde_json::to_value(report.verdict().summary(&report)).unwrap();
    assert_eq!(passed["outcome"], "pass");
    assert_eq!(
        passed["detail"],
        "Every observation matched its expected result."
    );
}

/// One count with the noun that agrees with it.
pub(crate) fn counted(count: usize, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {plural}")
    }
}

fn cases_line(passed: usize, failed: usize, unverified: usize) -> String {
    if unverified == 0 {
        format!("Cases: {passed} pass, {failed} fail")
    } else {
        format!("Cases: {passed} pass, {failed} fail, {unverified} unverified")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_configuration_decodes_without_an_operation_mask() {
        let mut value = serde_json::to_value(RunConfig::default()).unwrap();
        value.as_object_mut().unwrap().remove("mask");
        let config: RunConfig = serde_json::from_value(value).unwrap();
        assert!(config.mask.is_none());
        assert_eq!(
            serde_json::to_value(RunConfig::default()).unwrap().get("mask"),
            None
        );
    }

    #[test]
    fn a_recorded_mask_round_trips_and_needs_scalar_v2() {
        let mask = OperationMask::from_names(["xor", "add"]).unwrap();
        let config = RunConfig {
            generation: GenerationProfile::ScalarV2,
            mask: Some(mask.clone()),
            ..RunConfig::default()
        };
        config.validate().unwrap();
        let bytes = serde_json::to_vec(&config).unwrap();
        let restored: RunConfig = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(restored.mask, Some(mask));
        let wrong = RunConfig {
            generation: GenerationProfile::Scalar,
            mask: Some(OperationMask::from_names(["xor"]).unwrap()),
            ..RunConfig::default()
        };
        assert!(wrong.validate().is_err());
    }

    mod campaign_classification {
        use super::*;

        fn report(rows: &[(&str, Outcome)]) -> CaseReport {
            CaseReport {
                schema: 1,
                seed: 1,
                expected: vec![1],
                compilations: BTreeMap::new(),
                semantic: None,
                isolation: None,
                observations: rows
                    .iter()
                    .map(|&(backend, outcome)| Observation {
                        backend: backend.into(),
                        phase: "execute".into(),
                        outcome,
                        values: (outcome == Outcome::Pass).then(|| vec![1]),
                        note: String::new(),
                        process: None,
                        compile_process: None,
                        rust_run: None,
                    })
                    .collect(),
            }
        }

        // r[verify campaigns.case_classification]
        #[test]
        fn first_failure_supplies_the_count_and_diagnostic_in_either_order() {
            let failed = ("failed-cc", Outcome::CompilerFailure);
            let absent = ("absent-cc", Outcome::Unavailable);
            for pair in [[absent, failed], [failed, absent]] {
                let case = report(&[pair[0], pair[1], ("slow-cc", Outcome::Timeout)]);
                let summary = serde_json::to_value(case.verdict().summary(&case)).unwrap();
                assert_eq!(summary["outcome"], "compiler_failure");
                assert_eq!(summary["passed"], false);
                assert!(summary["detail"].as_str().unwrap().contains("failed-cc"));
                let mut progress = CampaignProgress::new(1);
                progress.record(case.verdict());
                assert_eq!((progress.failed_cases, progress.unverified_cases), (1, 0));
                assert_eq!(progress.outcome, Outcome::CompilerFailure);
            }
        }

        #[test]
        fn later_failed_case_supersedes_unresolved_but_not_an_earlier_failure() {
            let mut progress = CampaignProgress::new(4);
            progress.record(report(&[("ok", Outcome::Pass)]).verdict());
            assert_eq!(progress.outcome, Outcome::Unverified); // The campaign is incomplete.
            progress.record(
                report(&[("ok", Outcome::Pass), ("absent", Outcome::Unavailable)]).verdict(),
            );
            assert_eq!(progress.outcome, Outcome::Unavailable);
            progress.record(report(&[("slow", Outcome::Timeout)]).verdict());
            progress.record(report(&[("wrong", Outcome::Mismatch)]).verdict());
            assert_eq!(progress.outcome, Outcome::Timeout);
            assert_eq!(
                (
                    progress.completed_cases,
                    progress.passed_cases,
                    progress.failed_cases,
                    progress.unverified_cases
                ),
                (4, 1, 2, 1)
            );
        }

        #[test]
        fn pass_needs_execution_and_any_requested_compilation_checks() {
            let mut frontend = report(&[("frontend", Outcome::Pass)]);
            frontend.observations[0].values = None;
            for incomplete in [
                report(&[]),
                frontend,
                report(&[("clif-checked-speed", Outcome::Pass)]),
            ] {
                let mut progress = CampaignProgress::new(1);
                progress.record(incomplete.verdict());
                assert_eq!(
                    (progress.outcome, progress.unverified_cases),
                    (Outcome::Unverified, 1)
                );
                let summary =
                    serde_json::to_value(incomplete.verdict().summary(&incomplete)).unwrap();
                assert_eq!(summary["passed"], false);
            }
            let mut progress = CampaignProgress::new(1);
            progress.record(report(&[("ok", Outcome::Pass)]).verdict());
            assert_eq!(
                (progress.outcome, progress.passed_cases),
                (Outcome::Pass, 1)
            );
        }
    }

    #[test]
    fn a_campaign_detail_names_its_counts_or_its_first_cause() {
        let passed = campaign_detail(2, 2, Outcome::Pass).expect("A pass names its counts");
        assert!(passed.contains("2 requested cases"), "{passed}");
        assert!(passed.ends_with('.'), "{passed}");
        assert_eq!(passed.matches('.').count(), 1, "{passed}");
        let single = campaign_detail(1, 1, Outcome::Pass).expect("One case names itself");
        assert_eq!(single, "The requested case passed.");
        let stopped = campaign_detail(2, 1, Outcome::Timeout).expect("A stop names its cause");
        assert!(stopped.contains("ended with timeout"), "{stopped}");
        assert!(stopped.contains("1 of 2 cases"), "{stopped}");
        assert!(stopped.ends_with('.'), "{stopped}");
        assert_eq!(campaign_detail(0, 0, Outcome::Unverified), None);
    }

    /// The documented Python snippet indexes these four counts by name.
    #[test]
    fn a_campaign_report_holds_the_documented_case_counts() {
        let root = tempfile::tempdir().unwrap();
        let out = root.path().join("campaign");
        let config = RunConfig {
            lane: Lane::Clif,
            ..RunConfig::default()
        };
        // The run outcome does not matter here. Only the recorded keys must remain.
        campaign(&out, 1, 1, 3, config).unwrap();
        let text = fs::read_to_string(out.join("campaign.json")).unwrap();
        let report: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(report["requested_cases"], 1);
        assert_eq!(report["completed_cases"], 1);
        let passed = report["passed_cases"].as_u64().unwrap();
        let failed = report["failed_cases"].as_u64().unwrap();
        assert_eq!(passed + failed, 1, "The outcome counts stay complete");
        // A failed observation must carry its reason, so triage reads a cause.
        if failed == 1 {
            let failed_note = report["results"][0]["observations"]
                .as_array()
                .expect("The campaign lists observations")
                .iter()
                .filter(|observation| observation["outcome"] != "pass")
                .all(|observation| {
                    observation["note"]
                        .as_str()
                        .is_some_and(|note| !note.is_empty())
                });
            assert!(failed_note, "A failed observation records its reason");
        }
    }

    #[test]
    #[cfg(unix)]
    fn compiler_execution_timeout_and_output_failures_remain_distinct() {
        let root = tempfile::tempdir().unwrap();
        let case = c_fixture();
        let compiler = wrapper(root.path(), "exec cc --compiler-lab-invalid \"$@\"");
        let failed =
            c_observation(root.path(), &case, &compiler, 0, Duration::from_secs(30)).unwrap();
        assert_eq!(failed.outcome, Outcome::CompilerFailure);
        assert_eq!(failed.phase, "compile");
        assert_eq!(failed.backend, "c-o0");
        assert!(failed.values.is_none());
        assert!(failed.note.contains(&compiler));
        assert_eq!(
            failed.process.as_ref().unwrap().status,
            ProcessStatus::Failure
        );
        assert!(!failed.process.as_ref().unwrap().stderr.is_empty());
        let compiler = wrapper(root.path(), "exec sleep 60");
        let timeout =
            c_observation(root.path(), &case, &compiler, 0, Duration::from_millis(10)).unwrap();
        assert_eq!(timeout.outcome, Outcome::Timeout);
        assert_eq!(timeout.backend, "c-o0");
        assert_eq!(timeout.phase, "compile");
        assert!(timeout.values.is_none());
        assert!(timeout.note.contains(&compiler));
        assert_eq!(
            timeout.process.as_ref().unwrap().status,
            ProcessStatus::Timeout
        );
        let absent = c_observation(
            root.path(),
            &case,
            root.path().join("absent").to_str().unwrap(),
            0,
            Duration::from_secs(30),
        )
        .unwrap();
        assert_eq!(absent.outcome, Outcome::Unavailable);
        assert_eq!(absent.phase, "launch");
        assert!(absent.values.is_none());
        assert!(absent.process.is_none());
        for (source, outcome) in [
            (
                "#include <stdio.h>\nint main(void) { puts(\"invalid\"); return 0; }\n",
                Outcome::InvalidOutput,
            ),
            (
                "#include <stdio.h>\nint main(void) { puts(\"0\"); return 0; }\n",
                Outcome::InvalidOutput,
            ),
            ("int main(void) { return 7; }\n", Outcome::ExecutionFailure),
        ] {
            fs::write(root.path().join("replacement.c"), source).unwrap();
            let compiler = wrapper(
                root.path(),
                "output=\nprevious=\nfor argument in \"$@\"; do\n    if [ \"$previous\" = \"-o\" ]; then output=\"$argument\"; fi\n    previous=\"$argument\"\ndone\nexec cc \"${0%/*}/replacement.c\" -o \"$output\"",
            );
            let result =
                c_observation(root.path(), &case, &compiler, 0, Duration::from_secs(30)).unwrap();
            assert_eq!(result.outcome, outcome);
            assert_eq!(result.phase, "execute");
            assert_eq!(result.backend, "c-o0");
            assert!(result.values.is_none());
            assert!(result.process.is_some());
            assert_eq!(
                result.compile_process.unwrap().status,
                ProcessStatus::Success
            );
        }
    }

    pub(super) fn c_fixture() -> Case {
        Case {
            buffers: None,
            contract: None,
            schema: compiler_lab::case::SCHEMA,
            seed: 19,
            inputs: vec![[0, 0], [1 << 63, 63], [u64::MAX, 64]],
            steps: vec![compiler_lab::evaluator::Step::scalar(
                compiler_lab::integer::Op::SignedShr,
                0,
            )],
        }
    }

    #[cfg(unix)]
    pub(super) fn wrapper(root: &Path, body: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        let path = root.join("compiler.sh");
        let shell = compiler_lab::validation::find_tool("sh").unwrap();
        fs::write(&path, format!("#!{}\n{body}\n", shell.display())).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path.to_str().unwrap().to_owned()
    }

    #[cfg(unix)]
    pub(super) fn assert_failed_process(
        observation: &Observation,
        backend: &str,
        phase: &str,
        outcome: Outcome,
        status: ProcessStatus,
    ) {
        assert_eq!(observation.backend, backend);
        assert_eq!(observation.phase, phase);
        assert_eq!(observation.outcome, outcome, "{}", observation.note);
        assert!(observation.values.is_none());
        let process = observation.process.as_ref().unwrap();
        assert_eq!(process.status, status);
        assert!(process.stderr.contains("selected tool control"));
    }

    #[test]
    #[cfg(unix)]
    fn cpp_compiler_failure_timeout_and_absent_tool_reject_values() {
        for (body, outcome, status) in [
            (
                "printf 'selected tool control\\n' >&2\nexit 29",
                Outcome::CompilerFailure,
                ProcessStatus::Failure,
            ),
            (
                "printf 'selected tool control\\n' >&2\nexec sleep 60",
                Outcome::Timeout,
                ProcessStatus::Timeout,
            ),
        ] {
            let root = tempfile::tempdir().unwrap();
            let compiler = wrapper(root.path(), body);
            let config = RunConfig {
                lane: Lane::Cpp,
                cpp_compiler: compiler.clone(),
                timeout_ms: 10_000,
                semantic_budget: 0,
                ..RunConfig::default()
            };
            let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
            assert_eq!(report.observations.len(), 1);
            let observation = &report.observations[0];
            assert_failed_process(observation, "cpp-o0", "compile", outcome, status);
            assert!(observation.note.contains(&compiler));
            assert!(observation.compile_process.is_none());
        }
        let root = tempfile::tempdir().unwrap();
        let compiler = root.path().join("absent-cpp");
        let config = RunConfig {
            lane: Lane::Cpp,
            cpp_compiler: compiler.to_str().unwrap().to_owned(),
            ..RunConfig::default()
        };
        let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
        assert_eq!(report.observations.len(), 1);
        let observation = &report.observations[0];
        assert_eq!(observation.backend, "cpp-o0");
        assert_eq!(observation.phase, "launch");
        assert_eq!(observation.outcome, Outcome::Unavailable);
        assert!(observation.values.is_none());
        assert!(observation.process.is_none());
        assert!(observation.compile_process.is_none());
        assert!(observation.note.contains(compiler.to_str().unwrap()));
    }

    #[test]
    #[cfg(unix)]
    fn cpp_execution_failure_and_timeout_keep_compiler_evidence() {
        for (body, outcome, status) in [
            (
                "#include <stdio.h>\nint main(void) { fputs(\"selected tool control\\n\", stderr); return 17; }\n",
                Outcome::ExecutionFailure,
                ProcessStatus::Failure,
            ),
            (
                "#include <stdio.h>\nint main(void) { fputs(\"selected tool control\\n\", stderr); fflush(stderr); for (;;) {} }\n",
                Outcome::Timeout,
                ProcessStatus::Timeout,
            ),
        ] {
            let root = tempfile::tempdir().unwrap();
            fs::write(root.path().join("replacement.cpp"), body).unwrap();
            let compiler = wrapper(
                root.path(),
                "output=\nprevious=\nfor argument in \"$@\"; do\n    if [ \"$previous\" = \"-o\" ]; then output=\"$argument\"; fi\n    previous=\"$argument\"\ndone\nexec c++ \"${0%/*}/replacement.cpp\" -o \"$output\"",
            );
            let config = RunConfig {
                lane: Lane::Cpp,
                cpp_compiler: compiler.clone(),
                timeout_ms: 10_000,
                semantic_budget: 0,
                ..RunConfig::default()
            };
            let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
            assert_eq!(report.observations.len(), 1);
            let observation = &report.observations[0];
            assert_failed_process(observation, "cpp-o0", "execute", outcome, status);
            assert_eq!(
                observation.compile_process.as_ref().unwrap().status,
                ProcessStatus::Success
            );
            assert!(observation.note.contains(&compiler));
        }
    }

    #[test]
    #[cfg(unix)]
    fn zig_debug_and_release_safe_match_the_model() {
        for case in [c_fixture(), compiler_lab::case::generate(7, 4)] {
            let root = tempfile::tempdir().unwrap();
            let config = RunConfig {
                lane: Lane::Zig,
                timeout_ms: 120_000,
                ..RunConfig::default()
            };
            let report = evaluate(&case, &config, root.path(), &mut None).unwrap();
            let outcomes = report
                .observations
                .iter()
                .map(|observation| (observation.backend.as_str(), observation.outcome))
                .collect::<Vec<_>>();
            assert_eq!(
                outcomes,
                [
                    ("zig-Debug", Outcome::Pass),
                    ("zig-ReleaseSafe", Outcome::Pass)
                ]
            );
            for observation in &report.observations {
                assert_eq!(observation.values, Some(case.expected()));
            }
        }
    }

    #[test]
    #[cfg(unix)]
    fn zig_malformed_output_and_absent_tool_reject_values() {
        let root = tempfile::tempdir().unwrap();
        let compiler = wrapper(
            root.path(),
            r#"output=
for argument in "$@"; do
    case "$argument" in
        -femit-bin=*) output="${argument#-femit-bin=}" ;;
    esac
done
printf '#include <stdio.h>\nint main(void) { fputs("not a number", stdout); return 0; }\n' > "$0.bad.c"
exec cc -std=c11 "$0.bad.c" -o "$output""#,
        );
        let config = RunConfig {
            lane: Lane::Zig,
            zig_compiler: compiler.clone(),
            timeout_ms: 120_000,
            ..RunConfig::default()
        };
        let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
        assert_eq!(report.observations.len(), 1);
        let observation = &report.observations[0];
        assert_eq!(observation.backend, "zig-Debug");
        assert_eq!(observation.phase, "execute");
        assert_eq!(observation.outcome, Outcome::InvalidOutput);
        assert!(observation.values.is_none());
        assert_eq!(
            observation.process.as_ref().unwrap().status,
            ProcessStatus::Success
        );
        let absent = root.path().join("absent-zig");
        let config = RunConfig {
            lane: Lane::Zig,
            zig_compiler: absent.to_str().unwrap().to_owned(),
            ..RunConfig::default()
        };
        let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
        assert_eq!(report.observations.len(), 1);
        let observation = &report.observations[0];
        assert_eq!(observation.backend, "zig-Debug");
        assert_eq!(observation.phase, "launch");
        assert_eq!(observation.outcome, Outcome::Unavailable);
        assert!(observation.values.is_none());
        assert!(observation.process.is_none());
    }

    #[test]
    #[cfg(unix)]
    fn haskell_baseline_and_optimized_match_the_model() {
        for case in [c_fixture(), compiler_lab::case::generate(29, 4)] {
            let root = tempfile::tempdir().unwrap();
            let config = RunConfig {
                lane: Lane::Haskell,
                timeout_ms: 120_000,
                ..RunConfig::default()
            };
            let report = evaluate(&case, &config, root.path(), &mut None).unwrap();
            let outcomes = report
                .observations
                .iter()
                .map(|observation| (observation.backend.as_str(), observation.outcome))
                .collect::<Vec<_>>();
            assert_eq!(
                outcomes,
                [("haskell-O0", Outcome::Pass), ("haskell-O2", Outcome::Pass)]
            );
            for observation in &report.observations {
                assert_eq!(observation.values, Some(case.expected()));
            }
        }
    }

    #[test]
    #[cfg(unix)]
    fn haskell_malformed_output_and_absent_tool_reject_values() {
        let root = tempfile::tempdir().unwrap();
        let compiler = wrapper(
            root.path(),
            r#"output=
previous=
for argument in "$@"; do
    if [ "$previous" = "-o" ]; then output="$argument"; fi
    previous="$argument"
done
printf '#include <stdio.h>\nint main(void) { fputs("not a number", stdout); return 0; }\n' > "${output%/*}/bad.c"
exec cc -std=c11 "${output%/*}/bad.c" -o "$output""#,
        );
        let config = RunConfig {
            lane: Lane::Haskell,
            haskell_compiler: compiler.clone(),
            timeout_ms: 120_000,
            ..RunConfig::default()
        };
        let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
        assert_eq!(report.observations.len(), 1);
        let observation = &report.observations[0];
        assert_eq!(observation.backend, "haskell-O0");
        assert_eq!(observation.phase, "execute");
        assert_eq!(observation.outcome, Outcome::InvalidOutput);
        assert!(observation.values.is_none());
        let absent = root.path().join("absent-ghc");
        let config = RunConfig {
            lane: Lane::Haskell,
            haskell_compiler: absent.to_str().unwrap().to_owned(),
            ..RunConfig::default()
        };
        let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
        assert_eq!(report.observations.len(), 1);
        assert_eq!(report.observations[0].phase, "launch");
        assert_eq!(report.observations[0].outcome, Outcome::Unavailable);
        assert!(report.observations[0].process.is_none());
    }

    #[test]
    #[cfg(unix)]
    fn javascript_bigint_output_matches_the_model() {
        for case in [c_fixture(), compiler_lab::case::generate(37, 4)] {
            let root = tempfile::tempdir().unwrap();
            fs::write(
                root.path().join(Language::Javascript.source_name()),
                Language::Javascript.source(&case),
            )
            .unwrap();
            let config = RunConfig {
                timeout_ms: 120_000,
                ..RunConfig::default()
            };
            let observation = source_observation(
                root.path(),
                case.output_word_count(),
                &config,
                Language::Javascript,
                false,
            )
            .unwrap();
            assert_eq!(observation.backend, "javascript-node");
            assert_eq!(observation.outcome, Outcome::Pass);
            assert_eq!(observation.values, Some(case.expected()));
            assert!(observation.compile_process.is_none());
            assert_eq!(observation.phase, "execute");
        }
    }

    #[test]
    #[cfg(unix)]
    fn javascript_malformed_output_and_absent_runtime_reject_values() {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join(Language::Javascript.source_name()),
            "console.log('not a number');\n",
        )
        .unwrap();
        let config = RunConfig {
            timeout_ms: 120_000,
            ..RunConfig::default()
        };
        let observation =
            source_observation(root.path(), 1, &config, Language::Javascript, false).unwrap();
        assert_eq!(observation.phase, "execute");
        assert_eq!(observation.outcome, Outcome::InvalidOutput);
        assert!(observation.values.is_none());
        let absent = root.path().join("absent-node");
        let config = RunConfig {
            node: absent.to_str().unwrap().to_owned(),
            timeout_ms: 120_000,
            ..RunConfig::default()
        };
        let observation =
            source_observation(root.path(), 1, &config, Language::Javascript, false).unwrap();
        assert_eq!(observation.phase, "launch");
        assert_eq!(observation.outcome, Outcome::Unavailable);
        assert!(observation.process.is_none());
    }

    #[test]
    #[cfg(unix)]
    fn swift_and_ocaml_baseline_and_optimized_match_the_model() {
        for (lane, backends) in [
            (Lane::Swift, ["swift-Onone", "swift-O"]),
            (Lane::Ocaml, ["ocaml-classic", "ocaml-O3"]),
        ] {
            for case in [c_fixture(), compiler_lab::case::generate(23, 4)] {
                let root = tempfile::tempdir().unwrap();
                let config = RunConfig {
                    lane,
                    timeout_ms: 120_000,
                    ..RunConfig::default()
                };
                let report = evaluate(&case, &config, root.path(), &mut None).unwrap();
                let outcomes = report
                    .observations
                    .iter()
                    .map(|observation| (observation.backend.as_str(), observation.outcome))
                    .collect::<Vec<_>>();
                assert_eq!(
                    outcomes,
                    [(backends[0], Outcome::Pass), (backends[1], Outcome::Pass)]
                );
                for observation in &report.observations {
                    assert_eq!(observation.values, Some(case.expected()));
                }
            }
        }
    }

    #[test]
    #[cfg(unix)]
    fn swift_and_ocaml_malformed_output_and_absent_tool_reject_values() {
        for (lane, backend, setting) in [
            (Lane::Swift, "swift-Onone", "absent-swiftc"),
            (Lane::Ocaml, "ocaml-classic", "absent-ocamlopt"),
        ] {
            let root = tempfile::tempdir().unwrap();
            let compiler = wrapper(
                root.path(),
                r#"output=
previous=
for argument in "$@"; do
    if [ "$previous" = "-o" ]; then output="$argument"; fi
    previous="$argument"
done
printf '#include <stdio.h>\nint main(void) { fputs("not a number", stdout); return 0; }\n' > "${output%/*}/bad.c"
exec cc -std=c11 "${output%/*}/bad.c" -o "$output""#,
            );
            let mut config = RunConfig {
                lane,
                timeout_ms: 120_000,
                ..RunConfig::default()
            };
            match lane {
                Lane::Swift => config.swift_compiler = compiler.clone(),
                Lane::Ocaml => config.ocaml_compiler = compiler.clone(),
                _ => unreachable!(),
            }
            let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
            assert_eq!(report.observations.len(), 1);
            let observation = &report.observations[0];
            assert_eq!(observation.backend, backend);
            assert_eq!(observation.phase, "execute");
            assert_eq!(observation.outcome, Outcome::InvalidOutput);
            assert!(observation.values.is_none());
            let absent = root.path().join(setting);
            let mut config = RunConfig {
                lane,
                timeout_ms: 120_000,
                ..RunConfig::default()
            };
            match lane {
                Lane::Swift => config.swift_compiler = absent.to_str().unwrap().to_owned(),
                Lane::Ocaml => config.ocaml_compiler = absent.to_str().unwrap().to_owned(),
                _ => unreachable!(),
            }
            let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
            assert_eq!(report.observations.len(), 1);
            assert_eq!(report.observations[0].backend, backend);
            assert_eq!(report.observations[0].phase, "launch");
            assert_eq!(report.observations[0].outcome, Outcome::Unavailable);
            assert!(report.observations[0].process.is_none());
        }
    }

    #[test]
    #[cfg(unix)]
    fn java_baseline_and_optimized_match_the_model() {
        for case in [c_fixture(), compiler_lab::case::generate(17, 4)] {
            let root = tempfile::tempdir().unwrap();
            let config = RunConfig {
                lane: Lane::Java,
                timeout_ms: 120_000,
                ..RunConfig::default()
            };
            let report = evaluate(&case, &config, root.path(), &mut None).unwrap();
            let outcomes = report
                .observations
                .iter()
                .map(|observation| (observation.backend.as_str(), observation.outcome))
                .collect::<Vec<_>>();
            assert_eq!(
                outcomes,
                [
                    ("java-interpreted", Outcome::Pass),
                    ("java-default", Outcome::Pass)
                ]
            );
            for observation in &report.observations {
                assert_eq!(observation.values, Some(case.expected()));
            }
        }
    }

    #[test]
    #[cfg(unix)]
    fn java_malformed_output_and_absent_tools_reject_values() {
        let root = tempfile::tempdir().unwrap();
        let compiler = wrapper(
            root.path(),
            r#"output=
previous=
for argument in "$@"; do
    if [ "$previous" = "-d" ]; then output="$argument"; fi
    previous="$argument"
done
printf 'public class Case { public static void main(String[] arguments) { System.out.println("not a number"); } }\n' > "${output%/*}/Case.java"
exec javac -d "$output" "${output%/*}/Case.java""#,
        );
        let config = RunConfig {
            lane: Lane::Java,
            javac: compiler.clone(),
            timeout_ms: 120_000,
            ..RunConfig::default()
        };
        let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
        assert_eq!(report.observations.len(), 1);
        let observation = &report.observations[0];
        assert_eq!(observation.backend, "java-interpreted");
        assert_eq!(observation.phase, "execute");
        assert_eq!(observation.outcome, Outcome::InvalidOutput);
        assert!(observation.values.is_none());
        assert_eq!(
            observation.process.as_ref().unwrap().status,
            ProcessStatus::Success
        );
        let absent_compiler = root.path().join("absent-javac");
        let config = RunConfig {
            lane: Lane::Java,
            javac: absent_compiler.to_str().unwrap().to_owned(),
            ..RunConfig::default()
        };
        let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
        assert_eq!(report.observations.len(), 1);
        assert_eq!(report.observations[0].phase, "launch");
        assert_eq!(report.observations[0].outcome, Outcome::Unavailable);
        let absent_runtime = root.path().join("absent-java");
        let config = RunConfig {
            lane: Lane::Java,
            java: absent_runtime.to_str().unwrap().to_owned(),
            timeout_ms: 120_000,
            ..RunConfig::default()
        };
        let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
        assert_eq!(report.observations.len(), 1);
        assert_eq!(report.observations[0].phase, "launch");
        assert_eq!(report.observations[0].outcome, Outcome::Unavailable);
        assert!(report.observations[0].process.is_none());
    }

    #[test]
    #[cfg(unix)]
    fn go_baseline_and_optimized_match_the_model() {
        for case in [c_fixture(), compiler_lab::case::generate(13, 4)] {
            let root = tempfile::tempdir().unwrap();
            let config = RunConfig {
                lane: Lane::Go,
                timeout_ms: 120_000,
                ..RunConfig::default()
            };
            let report = evaluate(&case, &config, root.path(), &mut None).unwrap();
            let outcomes = report
                .observations
                .iter()
                .map(|observation| (observation.backend.as_str(), observation.outcome))
                .collect::<Vec<_>>();
            assert_eq!(
                outcomes,
                [("go-debug", Outcome::Pass), ("go-release", Outcome::Pass)]
            );
            for observation in &report.observations {
                assert_eq!(observation.values, Some(case.expected()));
            }
        }
    }

    #[test]
    #[cfg(unix)]
    fn go_malformed_output_and_absent_tool_reject_values() {
        let root = tempfile::tempdir().unwrap();
        let compiler = wrapper(
            root.path(),
            r#"output=
previous=
for argument in "$@"; do
    if [ "$previous" = "-o" ]; then output="$argument"; fi
    previous="$argument"
done
printf '#include <stdio.h>\nint main(void) { fputs("not a number", stdout); return 0; }\n' > "$0.bad.c"
exec cc -std=c11 "$0.bad.c" -o "$output""#,
        );
        let config = RunConfig {
            lane: Lane::Go,
            go_compiler: compiler.clone(),
            timeout_ms: 120_000,
            ..RunConfig::default()
        };
        let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
        assert_eq!(report.observations.len(), 1);
        let observation = &report.observations[0];
        assert_eq!(observation.backend, "go-debug");
        assert_eq!(observation.phase, "execute");
        assert_eq!(observation.outcome, Outcome::InvalidOutput);
        assert!(observation.values.is_none());
        assert_eq!(
            observation.process.as_ref().unwrap().status,
            ProcessStatus::Success
        );
        let absent = root.path().join("absent-go");
        let config = RunConfig {
            lane: Lane::Go,
            go_compiler: absent.to_str().unwrap().to_owned(),
            ..RunConfig::default()
        };
        let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
        assert_eq!(report.observations.len(), 1);
        let observation = &report.observations[0];
        assert_eq!(observation.backend, "go-debug");
        assert_eq!(observation.phase, "launch");
        assert_eq!(observation.outcome, Outcome::Unavailable);
        assert!(observation.process.is_none());
    }

    #[test]
    #[cfg(unix)]
    fn language_compiler_failures_retain_selected_tool_evidence() {
        for (lane, language) in [
            (Lane::Zig, Language::Zig),
            (Lane::Go, Language::Go),
            (Lane::Java, Language::Java),
        ] {
            let root = tempfile::tempdir().unwrap();
            let compiler = wrapper(
                root.path(),
                "printf 'selected tool control\\n' >&2\nexit 29",
            );
            let mut config = RunConfig {
                lane,
                // A loaded host must not turn a wrapper failure into a timeout.
                timeout_ms: 120_000,
                ..RunConfig::default()
            };
            match language {
                Language::Zig => config.zig_compiler = compiler.clone(),
                Language::Go => config.go_compiler = compiler.clone(),
                Language::Java => config.javac = compiler.clone(),
                _ => unreachable!(),
            }
            let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
            assert_eq!(report.observations.len(), 1);
            let observation = &report.observations[0];
            assert_failed_process(
                observation,
                language.backend(false),
                "compile",
                Outcome::CompilerFailure,
                ProcessStatus::Failure,
            );
            assert_eq!(observation.process.as_ref().unwrap().exit_code, Some(29));
            assert!(observation.compile_process.is_none());
            assert!(observation.note.contains(&compiler));
        }
    }

    #[test]
    #[cfg(unix)]
    fn language_compiler_timeouts_retain_selected_tool_evidence() {
        for (lane, language) in [
            (Lane::Go, Language::Go),
            (Lane::Java, Language::Java),
            (Lane::Ocaml, Language::Ocaml),
            (Lane::Haskell, Language::Haskell),
        ] {
            let root = tempfile::tempdir().unwrap();
            let compiler = wrapper(
                root.path(),
                "printf 'selected tool control\\n' >&2\nexec sleep 60",
            );
            let mut config = RunConfig {
                lane,
                // The wrapper needs time to start before the timeout stops it.
                timeout_ms: 10_000,
                semantic_budget: 0,
                ..RunConfig::default()
            };
            match language {
                Language::Go => config.go_compiler = compiler.clone(),
                Language::Java => config.javac = compiler.clone(),
                Language::Ocaml => config.ocaml_compiler = compiler.clone(),
                Language::Haskell => config.haskell_compiler = compiler.clone(),
                _ => unreachable!(),
            }
            let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
            assert_eq!(report.observations.len(), 1);
            let observation = &report.observations[0];
            assert_failed_process(
                observation,
                language.backend(false),
                "compile",
                Outcome::Timeout,
                ProcessStatus::Timeout,
            );
            assert!(observation.compile_process.is_none());
            assert!(observation.note.contains(&compiler));
        }
    }

    #[test]
    #[cfg(unix)]
    fn javascript_runtime_failure_and_timeout_reject_values() {
        for (source, outcome, status) in [
            (
                "process.stderr.write('selected tool control\\n'); throw new Error('runtime control');",
                Outcome::ExecutionFailure,
                ProcessStatus::Failure,
            ),
            (
                "process.stderr.write('selected tool control\\n'); for (;;) {}",
                Outcome::Timeout,
                ProcessStatus::Timeout,
            ),
        ] {
            let root = tempfile::tempdir().unwrap();
            let language = Language::Javascript;
            fs::write(root.path().join(language.source_name()), source).unwrap();
            let config = RunConfig {
                timeout_ms: 5_000,
                ..RunConfig::default()
            };
            let observation = source_observation(root.path(), 1, &config, language, false).unwrap();
            assert_failed_process(&observation, "javascript-node", "execute", outcome, status);
            assert!(observation.compile_process.is_none());
            assert!(observation.note.contains("Runtime command:"));
            assert!(observation.note.contains(&config.node));
            assert!(!observation.note.contains("Compiler command:"));
        }
    }

    #[test]
    #[cfg(unix)]
    fn c_artifact_failures_retain_build_evidence_without_execution() {
        for body in [
            "exit 0",
            "output=\nprevious=\nfor argument in \"$@\"; do\n    if [ \"$previous\" = \"-o\" ]; then output=\"$argument\"; fi\n    previous=\"$argument\"\ndone\n: > \"$output\"\nchmod +x \"$output\"",
            "output=\nprevious=\nfor argument in \"$@\"; do\n    if [ \"$previous\" = \"-o\" ]; then output=\"$argument\"; fi\n    previous=\"$argument\"\ndone\nprintf 'not executable\\n' > \"$output\"\nchmod 644 \"$output\"",
        ] {
            let root = tempfile::tempdir().unwrap();
            let compiler = wrapper(root.path(), body);
            let config = RunConfig {
                lane: Lane::C,
                c_compiler: compiler.clone(),
                ..RunConfig::default()
            };
            let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
            assert_eq!(report.observations.len(), 1);
            let observation = &report.observations[0];
            assert_eq!(observation.backend, "c-o0");
            assert_eq!(observation.phase, "artifact");
            assert_eq!(observation.outcome, Outcome::CompilerFailure);
            assert!(observation.values.is_none());
            assert_eq!(
                observation.process.as_ref().unwrap().status,
                ProcessStatus::Success
            );
            assert!(observation.compile_process.is_none());
            assert!(observation.note.contains(&compiler));
            assert!(observation.note.contains("without an eligible artifact"));
        }
    }

    #[test]
    #[cfg(unix)]
    fn c_malformed_executable_is_not_an_eligible_artifact() {
        let root = tempfile::tempdir().unwrap();
        let compiler = wrapper(
            root.path(),
            "output=\nprevious=\nfor argument in \"$@\"; do\n    if [ \"$previous\" = \"-o\" ]; then output=\"$argument\"; fi\n    previous=\"$argument\"\ndone\nprintf '\\177ELF\\001\\002\\003\\004' > \"$output\"\nchmod +x \"$output\"",
        );
        let config = RunConfig {
            lane: Lane::C,
            c_compiler: compiler.clone(),
            ..RunConfig::default()
        };
        let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
        assert_eq!(report.observations.len(), 1);
        let observation = &report.observations[0];
        assert_eq!(observation.backend, "c-o0");
        assert_eq!(observation.phase, "artifact");
        assert_eq!(observation.outcome, Outcome::CompilerFailure);
        assert!(observation.values.is_none());
        assert_eq!(
            observation.process.as_ref().unwrap().status,
            ProcessStatus::Success
        );
        assert!(observation.compile_process.is_none());
        assert!(observation.note.contains(&compiler));
        assert!(observation.note.contains("without an eligible artifact"));
    }

    #[test]
    #[cfg(unix)]
    fn c_lane_does_not_reuse_a_stale_executable_for_the_next_optimization() {
        let root = tempfile::tempdir().unwrap();
        let compiler = wrapper(
            root.path(),
            "output=\noptimization=\nprevious=\nfor argument in \"$@\"; do\n    if [ \"$previous\" = \"-o\" ]; then output=\"$argument\"; fi\n    case \"$argument\" in -O*) optimization=\"$argument\" ;; esac\n    previous=\"$argument\"\ndone\nif [ \"$optimization\" = \"-O2\" ]; then exit 0; fi\nexec cc \"$@\"",
        );
        let config = RunConfig {
            lane: Lane::C,
            c_compiler: compiler,
            // A loaded host must not turn a disagreement into a timeout.
            timeout_ms: 120_000,
            ..RunConfig::default()
        };
        let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
        let outcomes = report
            .observations
            .iter()
            .map(|observation| (observation.backend.as_str(), observation.outcome))
            .collect::<Vec<_>>();
        assert_eq!(
            outcomes,
            [("c-o0", Outcome::Pass), ("c-o2", Outcome::CompilerFailure)]
        );
        assert!(report.observations[0].values.is_some());
        let second = &report.observations[1];
        assert_eq!(second.phase, "artifact");
        assert!(second.values.is_none());
        assert!(second.compile_process.is_none());
        assert!(second.note.contains("without an eligible artifact"));
    }

    #[test]
    #[cfg(unix)]
    fn repeated_c_invocations_in_one_workspace_need_their_own_artifact() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("count"), "").unwrap();
        let compiler = wrapper(
            root.path(),
            "output=\nprevious=\nfor argument in \"$@\"; do\n    if [ \"$previous\" = \"-o\" ]; then output=\"$argument\"; fi\n    previous=\"$argument\"\ndone\ncounter=\"${0%/*}/count\"\ncalls=$(wc -l < \"$counter\")\nprintf 'call\\n' >> \"$counter\"\nif [ \"$calls\" -gt 0 ]; then exit 0; fi\nexec cc \"$@\"",
        );
        let case = c_fixture();
        let first =
            c_observation(root.path(), &case, &compiler, 0, Duration::from_secs(30)).unwrap();
        assert_eq!(first.outcome, Outcome::Pass);
        let second =
            c_observation(root.path(), &case, &compiler, 0, Duration::from_secs(30)).unwrap();
        assert_eq!(second.phase, "artifact");
        assert_eq!(second.outcome, Outcome::CompilerFailure);
        assert!(second.values.is_none());
        assert!(second.compile_process.is_none());
        assert!(second.note.contains("without an eligible artifact"));
    }

    #[test]
    #[cfg(unix)]
    fn zero_exit_without_an_artifact_in_an_empty_location_is_not_success() {
        let root = tempfile::tempdir().unwrap();
        let compiler = wrapper(root.path(), "exit 0");
        let config = RunConfig {
            lane: Lane::C,
            c_compiler: compiler,
            ..RunConfig::default()
        };
        let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
        assert_eq!(report.observations.len(), 1);
        let observation = &report.observations[0];
        assert_eq!(observation.phase, "artifact");
        assert_eq!(observation.outcome, Outcome::CompilerFailure);
        assert!(observation.values.is_none());
        assert_eq!(
            observation.process.as_ref().unwrap().status,
            ProcessStatus::Success
        );
    }

    #[test]
    #[cfg(unix)]
    fn c_execution_timeout_retains_build_and_runtime_evidence() {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("replacement.c"),
            "#include <stdio.h>\nint main(void) { fputs(\"selected tool control\\n\", stderr); fflush(stderr); for (;;) {} }\n",
        )
        .unwrap();
        let compiler = wrapper(
            root.path(),
            "output=\nprevious=\nfor argument in \"$@\"; do\n    if [ \"$previous\" = \"-o\" ]; then output=\"$argument\"; fi\n    previous=\"$argument\"\ndone\nexec cc \"${0%/*}/replacement.c\" -o \"$output\"",
        );
        let config = RunConfig {
            lane: Lane::C,
            c_compiler: compiler.clone(),
            timeout_ms: 10_000,
            semantic_budget: 0,
            ..RunConfig::default()
        };
        let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
        assert_eq!(report.observations.len(), 1);
        let observation = &report.observations[0];
        assert_failed_process(
            observation,
            "c-o0",
            "execute",
            Outcome::Timeout,
            ProcessStatus::Timeout,
        );
        assert_eq!(
            observation.compile_process.as_ref().unwrap().status,
            ProcessStatus::Success
        );
        assert!(observation.note.contains(&compiler));
    }

    #[test]
    #[cfg(unix)]
    fn successful_compiler_cannot_reuse_an_old_optimization_artifact() {
        let root = tempfile::tempdir().unwrap();
        let compiler = wrapper(
            root.path(),
            "for argument in \"$@\"; do\n    if [ \"$argument\" = \"-O2\" ]; then exit 0; fi\ndone\nexec cc \"$@\"",
        );
        let case = c_fixture();
        let first =
            c_observation(root.path(), &case, &compiler, 0, Duration::from_secs(30)).unwrap();
        assert_eq!(first.outcome, Outcome::Pass);
        assert_eq!(first.values.as_deref(), Some(case.expected().as_slice()));
        let second =
            c_observation(root.path(), &case, &compiler, 2, Duration::from_secs(30)).unwrap();
        assert_eq!(second.outcome, Outcome::CompilerFailure);
        assert_eq!(second.phase, "artifact");
        assert!(second.values.is_none());
        assert_eq!(second.process.unwrap().status, ProcessStatus::Success);
    }

    #[test]
    #[cfg(unix)]
    fn successful_compiler_cannot_reuse_the_same_optimization_artifact() {
        let root = tempfile::tempdir().unwrap();
        let compiler = wrapper(
            root.path(),
            "if [ -f compiled-once ]; then exit 0; fi\n: > compiled-once\nexec cc \"$@\"",
        );
        let case = c_fixture();
        let first =
            c_observation(root.path(), &case, &compiler, 0, Duration::from_secs(30)).unwrap();
        assert_eq!(first.values, Some(case.expected()));
        let second =
            c_observation(root.path(), &case, &compiler, 0, Duration::from_secs(30)).unwrap();
        assert_eq!(second.outcome, Outcome::CompilerFailure);
        assert_eq!(second.phase, "artifact");
        assert!(second.values.is_none());
    }

    #[test]
    #[cfg(unix)]
    fn an_empty_output_location_does_not_authorize_execution() {
        let root = tempfile::tempdir().unwrap();
        let compiler = wrapper(root.path(), "exit 0");
        let observation = c_observation(
            root.path(),
            &c_fixture(),
            &compiler,
            0,
            Duration::from_secs(30),
        )
        .unwrap();
        assert_eq!(observation.outcome, Outcome::CompilerFailure);
        assert_eq!(observation.phase, "artifact");
        assert!(observation.values.is_none());
    }

    #[test]
    #[cfg(unix)]
    fn identical_c_artifacts_remain_valid_and_cpp_matches_the_model() {
        let root = tempfile::tempdir().unwrap();
        let compiler = wrapper(root.path(), "exec cc \"$@\" -O0");
        for case in [c_fixture(), compiler_lab::case::generate(11, 4)] {
            let first =
                c_observation(root.path(), &case, &compiler, 0, Duration::from_secs(30)).unwrap();
            assert_eq!(first.values, Some(case.expected()));
            let binary = root
                .path()
                .join("c")
                .join(format!("{:016x}", case.seed))
                .join("selected/program");
            let first_bytes = fs::read(&binary).unwrap();
            let second =
                c_observation(root.path(), &case, &compiler, 2, Duration::from_secs(30)).unwrap();
            assert_eq!(second.outcome, Outcome::Pass);
            assert_eq!(second.values, Some(case.expected()));
            assert_eq!(fs::read(&binary).unwrap(), first_bytes);
            let mut values = Vec::new();
            for optimization in [0, 2] {
                let cpp = cpp_observation(
                    root.path(),
                    &case,
                    "c++",
                    optimization,
                    Duration::from_secs(30),
                )
                .unwrap();
                assert_eq!(cpp.outcome, Outcome::Pass);
                assert_eq!(cpp.values, Some(case.expected()));
                values.push(cpp.values.unwrap());
            }
            assert_eq!(values[0], values[1]);
            assert_eq!(values[0], first.values.unwrap());
        }
    }

    fn successful(values: Vec<u64>) -> Observation {
        Observation {
            backend: "candidate".to_owned(),
            phase: "execute".to_owned(),
            outcome: Outcome::Pass,
            values: Some(values),
            note: String::new(),
            process: None,
            compile_process: None,
            rust_run: None,
        }
    }

    /// A wrong load or store word cannot pass the buffer-aware comparison.
    #[test]
    fn a_wrong_buffer_emitter_is_detected() {
        let case = compiler_lab::case::generate_with_profile(
            1,
            8,
            compiler_lab::case::GenerationProfile::BoundedBuffers,
        );
        let expected = case.expected();
        let stride = case.output_stride();
        assert!(stride > 1, "The case has output words");
        for word in [0, 1] {
            let mut values = expected.clone();
            values[word] ^= 1;
            let mut observation = successful(values);
            compare(&mut observation, &expected, false, stride);
            assert_eq!(observation.outcome, Outcome::Mismatch, "word {word} passed");
        }
        let mut observation = successful(expected);
        compare(&mut observation, &case.expected(), false, stride);
        assert_eq!(observation.outcome, Outcome::Pass);
    }

    #[test]
    fn mismatches_do_not_hide_reference_disagreement() {
        let mut reference = successful(vec![0, u64::MAX]);
        compare(&mut reference, &[0, 1], true, 1);
        assert_eq!(reference.outcome, Outcome::OracleDisagreement);
        let mut candidate = successful(vec![0, 1]);
        compare(&mut candidate, &[0, u64::MAX], false, 1);
        assert_eq!(candidate.outcome, Outcome::Mismatch);
    }

    #[test]
    #[cfg(unix)]
    fn wrong_baseline_cannot_authorize_optimized_model_agreement() {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("replacement.c"),
            "#include <stdio.h>\nint main(void) { puts(\"0\\n0\\n0\"); return 0; }\n",
        )
        .unwrap();
        let compiler = wrapper(
            root.path(),
            "output=\nprevious=\nfor argument in \"$@\"; do\n    if [ \"$previous\" = \"-o\" ]; then output=\"$argument\"; fi\n    previous=\"$argument\"\ndone\nexec cc \"${0%/*}/replacement.c\" -o \"$output\"",
        );
        let config = RunConfig {
            lane: Lane::C,
            c_compiler: compiler,
            ..RunConfig::default()
        };
        let report = evaluate(&c_fixture(), &config, root.path(), &mut None).unwrap();
        assert!(
            report
                .observations
                .iter()
                .map(|item| item.outcome)
                .eq([Outcome::OracleDisagreement, Outcome::OracleDisagreement,])
        );
    }

    #[test]
    fn unavailable_and_unverified_candidates_cannot_pass() {
        let mut candidate = successful(vec![7]);
        candidate.outcome = Outcome::Unverified;
        compare(&mut candidate, &[7], false, 1);
        let report = CaseReport {
            schema: 1,
            seed: 1,
            expected: vec![7],
            observations: vec![candidate],
            compilations: BTreeMap::new(),
            semantic: None,
            isolation: None,
        };
        assert!(!report.passed());
    }

    #[cfg(unix)]
    #[test]
    fn checked_compilation_survives_a_signal_with_an_incomplete_worker_report() {
        let case = compiler_lab::case::generate(17, 24);
        let (_program, evidence) =
            compiler_lab::engine::NativeProgram::compile_with_evidence(&case, "checked-speed")
                .unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("compilation.json");
        write_json(&path, &evidence).unwrap();
        let process = run_command(
            Command::new("sh").args(["-c", "printf '{\"values\":['; kill -TERM $$"]),
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(process.status, ProcessStatus::Failure);
        assert_eq!(process.exit_code, None);
        let retained = checked_compilation(&path, &case, "checked-speed", &process).unwrap();
        assert_eq!(retained.ir_verification, CheckStatus::Pass);
        assert_eq!(retained.allocation_checking, CheckStatus::Pass);
        let mut changed = case.clone();
        changed.inputs[0][0] ^= 1;
        assert!(checked_compilation(&path, &changed, "checked-speed", &process).is_err());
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

    fn failed_observation(
        backend: &str,
        phase: &str,
        outcome: Outcome,
        exit: Option<i32>,
        stderr: &str,
        values: Option<Vec<u64>>,
    ) -> Observation {
        Observation {
            backend: backend.to_owned(),
            phase: phase.to_owned(),
            outcome,
            values,
            note: String::new(),
            process: Some(ProcessOutput {
                termination: compiler_lab::process::ProcessTermination::unknown(
                    compiler_lab::process::UnknownTermination::Unavailable,
                ),
                status: ProcessStatus::Failure,
                exit_code: exit,
                stdout_utf8: Some(true),
                stderr_utf8: Some(true),
                stdout_raw: None,
                stderr_raw: None,
                stdout: String::new(),
                stderr: stderr.to_owned(),
                peak_group_rss_bytes: None,
                elapsed_ms: 0,
            }),
            compile_process: None,
            rust_run: None,
        }
    }

    fn buffered_case() -> Case {
        Case {
            schema: 1,
            seed: 1,
            inputs: vec![[1, 2], [3, 4]],
            steps: Vec::new(),
            buffers: Some(compiler_lab::case::Buffers {
                input: vec![5],
                output_len: 2,
            }),
            contract: None,
        }
    }

    /// Different diagnostics with one backend, phase, and exit status stay apart.
    #[test]
    fn different_diagnostics_separate_a_failure_signature() {
        let case = compiler_lab::case::generate(1, 8);
        let first = failed_observation(
            "c-o0",
            "compile",
            Outcome::CompilerFailure,
            Some(1),
            "error: expected expression",
            None,
        );
        let second = failed_observation(
            "c-o0",
            "compile",
            Outcome::CompilerFailure,
            Some(1),
            "error: unknown type name",
            None,
        );
        assert_eq!(
            fingerprint(&first),
            fingerprint(&second),
            "The broad category stays available for compatibility"
        );
        let (first_digest, first_signature) = failure_signature(&case, &[], &first);
        let (second_digest, second_signature) = failure_signature(&case, &[], &second);
        assert_eq!(first_signature.schema, FAILURE_SIGNATURE_SCHEMA);
        assert_eq!(first_digest.len(), 16);
        assert_ne!(first_digest, second_digest, "The diagnostics stay apart");
        assert_eq!(
            first_signature.diagnostic.as_ref().unwrap().text,
            "error: expected expression"
        );
        assert_eq!(
            second_signature.diagnostic.as_ref().unwrap().text,
            "error: unknown type name"
        );
        assert_eq!(
            first_signature.process,
            ProcessIdentity {
                status: Some(ProcessStatus::Failure),
                exit_code: Some(1),
                build_status: None,
                build_exit_code: None,
            }
        );
    }

    /// A volatile panic thread identifier cannot split one diagnostic.
    #[test]
    fn a_volatile_thread_id_keeps_one_failure_signature() {
        let case = compiler_lab::case::generate(1, 8);
        let first = failed_observation(
            "rustc-O0",
            "execute",
            Outcome::ExecutionFailure,
            Some(101),
            "thread '1234' panicked at src/main.rs:7:5:\nboom",
            None,
        );
        let second = failed_observation(
            "rustc-O0",
            "execute",
            Outcome::ExecutionFailure,
            Some(101),
            "thread '99' panicked at src/main.rs:7:5:\nboom",
            None,
        );
        let (first_digest, first_signature) = failure_signature(&case, &[], &first);
        let (second_digest, second_signature) = failure_signature(&case, &[], &second);
        assert_eq!(first_digest, second_digest, "The thread id is volatile");
        assert_eq!(
            first_signature.diagnostic.unwrap().text,
            "thread '<id>' panicked at src/main.rs:7:5:\nboom"
        );
        assert_eq!(
            second_signature.diagnostic.unwrap().normalized,
            ["thread_id"]
        );
        assert_eq!(
            fingerprint(&first),
            fingerprint(&second),
            "The broad category keeps its compatibility rule"
        );
    }

    /// Mismatch witnesses retain the input and its buffer output words.
    #[test]
    fn mismatch_witnesses_separate_and_retain_the_exact_input() {
        let case = buffered_case();
        let expected = case.expected();
        let mut first_values = expected.clone();
        first_values[1] ^= 1;
        let mut second_values = expected.clone();
        second_values[4] ^= 1;
        let first = failed_observation(
            "c-o2",
            "execute",
            Outcome::Mismatch,
            Some(0),
            "",
            Some(first_values),
        );
        let second = failed_observation(
            "c-o2",
            "execute",
            Outcome::Mismatch,
            Some(0),
            "",
            Some(second_values),
        );
        assert_eq!(fingerprint(&first), fingerprint(&second));
        let (first_digest, first_signature) = failure_signature(&case, &expected, &first);
        let (second_digest, second_signature) = failure_signature(&case, &expected, &second);
        assert_ne!(first_digest, second_digest, "The witnesses differ");
        let first_witness = first_signature.witness.unwrap();
        assert_eq!(first_witness.input_index, Some(0));
        assert_eq!(first_witness.input, Some([1, 2]));
        assert_eq!(first_witness.output_stride, 3);
        assert_eq!(first_witness.expected_window.len(), 3);
        assert_eq!(first_witness.mismatched_words, [1]);
        let second_witness = second_signature.witness.unwrap();
        assert_eq!(second_witness.input_index, Some(1));
        assert_eq!(second_witness.input, Some([3, 4]));
        assert_eq!(second_witness.mismatched_words, [4]);
        assert_ne!(first_witness.actual_window, second_witness.actual_window);
    }

    /// One mismatch behavior groups across seeds, because a seed cannot split it.
    #[test]
    fn one_mismatch_behavior_groups_across_seeds() {
        let case = buffered_case();
        let expected = case.expected();
        let mut values = expected.clone();
        values[0] ^= 1;
        let observation = failed_observation(
            "clif-interpreter",
            "compile_and_execute",
            Outcome::Mismatch,
            Some(0),
            "",
            Some(values),
        );
        let (first_digest, _) = failure_signature(&case, &expected, &observation);
        let mut second_case = case.clone();
        second_case.seed = 77;
        let (second_digest, _) = failure_signature(&second_case, &expected, &observation);
        assert_eq!(
            first_digest, second_digest,
            "A seed alone cannot split one group"
        );
    }

    /// A truncated output keeps the length evidence and the first mismatch word.
    #[test]
    fn a_truncated_mismatch_keeps_its_length_evidence() {
        let case = buffered_case();
        let expected = case.expected();
        let truncated = vec![expected[0], expected[1]];
        let observation = failed_observation(
            "c-o0",
            "execute",
            Outcome::Mismatch,
            Some(0),
            "",
            Some(truncated),
        );
        let (_, signature) = failure_signature(&case, &expected, &observation);
        let witness = signature.witness.unwrap();
        assert_eq!(witness.expected_len, expected.len());
        assert_eq!(witness.actual_len, 2);
        assert_eq!(witness.first_mismatch_word, 2);
        assert_eq!(witness.input_index, Some(0));
        assert_eq!(witness.input, Some([1, 2]));
        assert_eq!(witness.mismatched_words, [2, 3, 4, 5]);
    }
}
