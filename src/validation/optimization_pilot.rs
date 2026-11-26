//! A retained optimization pilot over producer graphs, certificates, and LLVM modules.
//!
//! A frozen contract binds the original graphs, interface, target, backend, workload,
//! evidence policy, decision rule, and controls before the pilot reads any candidate.
//! The producer bundle supplies candidate graphs, certificates, emitted modules, and its own claims.
//! The pilot replays certificates, evaluates graphs, submits each module pair to the `llvm-pair`
//! lane, checks LLVM relations with the pinned Alive2, and measures pinned native artifacts.
//! Each claim edge keeps its own semantic and concrete status. No edge inherits another edge's result.

mod graph;
mod native;

use super::llvm_pair::boundary_pairs;
use super::{CommonOptions, Outcome, Session, safe_relative, sentence};
use anyhow::{Context, Result, ensure};
use graph::{Binding, Graph, Refusal, hex_word, word};
use native::{AliveRun, Artifact, Backend, Settings, SideBuild, Tool, Toolset};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

const SCHEMA: u64 = 1;
const CONTRACT_KIND: &str = "compiler-lab-optimization-pilot-contract";
const REPORT_KIND: &str = "compiler-lab-optimization-pilot-report";
const PROFILE: &str = "optimization-pilot-v1";
const PAIR_KIND: &str = "compiler-lab-llvm-pair-request";
const PINS: &str = include_str!("llvm_translation/pins.json");
/// The claim edges, in the producer bundle's stage vocabulary where one exists.
const EDGES: [&str; 5] = [
    "graph-rewrite",
    "graph-to-llvm-lowering",
    "llvm-pair",
    "llvm-optimisation",
    "native-artifact",
];
const TRUST: [&str; 6] = [
    "The producer's graph-to-LLVM claims are consumed, not rechecked. Compiler-lab cannot run the producer's Rust validator or its Lean kernel check. Compiler-lab binds each consumed claim to exact bytes through its own SHA-256 digests.",
    "The certificate replay and the soundness of the fold rule are trusted compiler-lab code. No theorem binds them to the producer checker or its Lean model.",
    "Alive2 at the pinned revision checks LLVM refinement for every concrete u64 input pair, with undef and poison inputs excluded. Its LLVM encoding and its SMT solver stay trusted.",
    "LLVM code generation, the linker, and the host processor stay trusted. Native results are concrete observations on the frozen workload, not a machine-code proof.",
    "Kernel samples come from one host and one process for each side. They establish no performance on another host or processor.",
    "The llvm-pair lane observes 16 standard boundary input pairs. Its agreement is concrete evidence and never a universal relation.",
];

#[derive(clap::Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Frozen pilot contract JSON.
    #[arg(long)]
    pub contract: Option<PathBuf>,
    /// Producer bundle JSON. Its file paths resolve against the bundle directory.
    #[arg(long)]
    pub bundle: Option<PathBuf>,
    /// Replay a retained pilot run from its retained files, without the producer.
    #[arg(long)]
    pub replay: Option<PathBuf>,
    /// Alive2 for LLVM relations. The command searches PATH when this option is absent.
    #[arg(long)]
    pub alive_tv: Option<PathBuf>,
    /// LLVM opt for the frozen optimization pipeline.
    #[arg(long)]
    pub opt: Option<PathBuf>,
    /// LLVM llc for native code generation.
    #[arg(long)]
    pub llc: Option<PathBuf>,
    /// Clang for the shared harness, links, witness replay, and the llvm-pair lane.
    #[arg(long)]
    pub clang: Option<PathBuf>,
}

/// The evidence class of one claim edge or one check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Status {
    SemanticValidation,
    ConcreteAgreement,
    Refuted,
    Unknown,
    Unsupported,
    Timeout,
    NotRun,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Self::SemanticValidation => "semantic-validation",
            Self::ConcreteAgreement => "concrete-agreement",
            Self::Refuted => "refuted",
            Self::Unknown => "unknown",
            Self::Unsupported => "unsupported",
            Self::Timeout => "timeout",
            Self::NotRun => "not-run",
        }
    }
}

/// One evidence item: a universal check, a consumed claim, or a concrete observation.
#[derive(Debug, Clone, Serialize)]
struct Check {
    status: Status,
    method: String,
    detail: String,
    #[serde(skip_serializing_if = "Value::is_null")]
    evidence: Value,
}

impl Check {
    fn new(status: Status, method: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            status,
            method: method.into(),
            detail: sentence(detail.into()),
            evidence: Value::Null,
        }
    }

    fn with(mut self, evidence: Value) -> Self {
        self.evidence = evidence;
        self
    }
}

/// One claim edge with separate semantic and concrete evidence.
#[derive(Debug, Clone, Serialize)]
struct Edge {
    edge: &'static str,
    side: &'static str,
    relation: &'static str,
    from: String,
    to: String,
    status: Status,
    semantic: Check,
    concrete: Check,
}

impl Edge {
    fn new(
        edge: &'static str,
        side: &'static str,
        relation: &'static str,
        from: &str,
        to: &str,
        semantic: Check,
        concrete: Check,
    ) -> Self {
        Self {
            edge,
            side,
            relation,
            from: from.to_owned(),
            to: to.to_owned(),
            status: summarize(semantic.status, concrete.status),
            semantic,
            concrete,
        }
    }
}

/// The strongest established class. A refutation from either check dominates.
fn summarize(semantic: Status, concrete: Status) -> Status {
    if semantic == Status::Refuted || concrete == Status::Refuted {
        Status::Refuted
    } else if semantic == Status::SemanticValidation {
        Status::SemanticValidation
    } else if concrete == Status::ConcreteAgreement {
        Status::ConcreteAgreement
    } else if semantic != Status::NotRun {
        semantic
    } else {
        concrete
    }
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Contract {
    schema: u64,
    kind: String,
    profile: String,
    name: String,
    producer: ProducerTerms,
    graphs: Vec<FrozenGraph>,
    interface: Interface,
    target: Target,
    backend: BackendTerms,
    workload: Workload,
    measurement: MeasurementTerms,
    policy: Policy,
    decision: DecisionRule,
    controls: Vec<ControlSpec>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ProducerTerms {
    bundle_schema: String,
    lowering_profile: String,
    certificate_schema: String,
    revisions: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct FrozenGraph {
    name: String,
    sha256: String,
    purpose: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Interface {
    function: String,
    definition: String,
    parameters: Vec<String>,
    arguments: Vec<String>,
    result: String,
    calling_convention: String,
    attributes: Vec<String>,
    input_domain: String,
    poison_policy: String,
    observation: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Target {
    triple: String,
    data_layout: String,
    cpu: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct BackendTerms {
    llvm_version: String,
    opt_passes: String,
    artifact_llc: Vec<String>,
    observation_llc: Vec<String>,
    harness_clang: Vec<String>,
    smt_timeout_ms: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Workload {
    boundary_words: Vec<String>,
    interior_pairs: Vec<[String; 2]>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct MeasurementTerms {
    warmups: u32,
    samples: u32,
    repetitions: u32,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    name: String,
    requirements: BTreeMap<String, Status>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DecisionRule {
    #[serde(rename = "continue")]
    continue_when: String,
    stop: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum ControlKind {
    /// Replace text in the producer's rewritten module.
    Module,
    /// Replace text in the producer's rewritten graph.
    Graph,
    /// Replace text in the producer's certificate.
    Certificate,
    /// Pair the subject's graph with one exported producer control module.
    ProducerControl,
    /// Withhold the LLVM relation checker for the producer pair.
    Withheld,
    /// Change one producer bundle field before admission.
    Bundle,
    /// Replace text in one frozen original graph before admission.
    FrozenGraph,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ControlSpec {
    name: String,
    kind: ControlKind,
    subject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replace: Option<[String; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pointer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    value: Option<Value>,
    expect: Expectation,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Expectation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    eligible: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    admission: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    statuses: BTreeMap<String, Status>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    witness: Option<String>,
}

/// Check the contract terms that later stages rely on.
fn validate_contract(contract: &Contract) -> Result<()> {
    ensure!(
        contract.schema == SCHEMA,
        "The contract names schema {}, and this lane needs {SCHEMA}",
        contract.schema
    );
    ensure!(
        contract.kind == CONTRACT_KIND,
        "The contract kind is {}, and this lane needs {CONTRACT_KIND}",
        contract.kind
    );
    ensure!(
        contract.profile == PROFILE,
        "The contract profile is {}, and this lane needs {PROFILE}",
        contract.profile
    );
    ensure!(!contract.graphs.is_empty(), "The contract freezes no graph");
    let mut names = BTreeSet::new();
    for frozen in &contract.graphs {
        ensure!(
            names.insert(frozen.name.as_str()),
            "The contract freezes the graph {} twice",
            frozen.name
        );
        ensure!(
            frozen.sha256.len() == 64
                && frozen
                    .sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()),
            "The frozen graph {} needs a lowercase SHA-256 digest",
            frozen.name
        );
    }
    ensure!(
        contract.interface.arguments == ["i64", "i64"] && contract.interface.result == "i64",
        "The pilot profile reads the two-i64-to-i64 interface only"
    );
    ensure!(
        contract.interface.input_domain == "all-u64-pairs"
            && contract.interface.poison_policy == "exclude",
        "The pilot profile checks all u64 pairs with poison and undef inputs excluded"
    );
    ensure!(
        contract.measurement.samples > 0 && contract.measurement.repetitions > 0,
        "The measurement needs at least one sample and one repetition"
    );
    ensure!(
        contract.backend.smt_timeout_ms > 0,
        "The SMT timeout must exceed zero"
    );
    for (edge, required) in &contract.policy.requirements {
        ensure!(
            EDGES.contains(&edge.as_str()),
            "The policy names the unknown edge {edge}"
        );
        ensure!(
            matches!(
                required,
                Status::SemanticValidation | Status::ConcreteAgreement
            ),
            "The policy can require semantic-validation or concrete-agreement only"
        );
    }
    let mut controls = BTreeSet::new();
    for control in &contract.controls {
        ensure!(
            controls.insert(control.name.as_str()),
            "The control {} repeats",
            control.name
        );
        let consistent = match control.kind {
            ControlKind::Module
            | ControlKind::Graph
            | ControlKind::Certificate
            | ControlKind::FrozenGraph => control.replace.is_some(),
            ControlKind::ProducerControl => control.class.is_some(),
            ControlKind::Withheld => true,
            ControlKind::Bundle => control.pointer.is_some() && control.value.is_some(),
        };
        ensure!(
            consistent,
            "The control {} lacks the fields that its kind needs",
            control.name
        );
        for key in control.expect.statuses.keys() {
            let (edge, part) = key.split_once('.').unwrap_or((key.as_str(), ""));
            ensure!(
                EDGES.contains(&edge) && matches!(part, "" | "semantic" | "concrete"),
                "The control {} expects the unknown status key {key}",
                control.name
            );
        }
    }
    Ok(())
}

/// Read the frozen workload. The standard llvm-pair boundary pairs come first.
fn workload(contract: &Contract) -> Result<Vec<[u64; 2]>> {
    let words = contract
        .workload
        .boundary_words
        .iter()
        .map(|text| hex_word(text).map_err(anyhow::Error::msg))
        .collect::<Result<Vec<_>>>()?;
    let mut pairs = Vec::new();
    for first in &words {
        for second in &words {
            pairs.push([*first, *second]);
        }
    }
    ensure!(
        pairs == boundary_pairs(),
        "The workload boundary words differ from the 16 standard llvm-pair boundary pairs"
    );
    for [first, second] in &contract.workload.interior_pairs {
        pairs.push([
            hex_word(first).map_err(anyhow::Error::msg)?,
            hex_word(second).map_err(anyhow::Error::msg)?,
        ]);
    }
    Ok(pairs)
}

#[derive(Debug, Clone, Deserialize)]
struct Bundle {
    schema: String,
    profile: String,
    identity_scheme: String,
    revisions: BTreeMap<String, String>,
    target: BundleTarget,
    pair: BundlePair,
    artifacts: Vec<BundleArtifact>,
    #[serde(default)]
    controls: Vec<BundleControl>,
    stages: Vec<BundleStage>,
}

#[derive(Debug, Clone, Deserialize)]
struct BundleTarget {
    triple: String,
    data_layout: String,
    calling_convention: String,
    function: String,
    parameters: Vec<String>,
    result: String,
    attributes: Vec<String>,
    flags: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct BundlePair {
    original: String,
    rewritten: String,
    certificate: String,
    relation: String,
    direction: String,
    request: String,
    source_module: String,
    target_module: String,
}

#[derive(Debug, Clone, Deserialize)]
struct BundleArtifact {
    name: String,
    role: String,
    graph: String,
    module: String,
    graph_identity: String,
    validator: String,
}

#[derive(Debug, Clone, Deserialize)]
struct BundleControl {
    artifact: String,
    class: String,
    refusal: String,
    stage: String,
    path: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct BundleStage {
    stage: String,
    status: String,
    evidence: String,
}

impl Bundle {
    fn artifact(&self, name: &str) -> Option<&BundleArtifact> {
        self.artifacts.iter().find(|artifact| artifact.name == name)
    }

    fn stage(&self, name: &str) -> Option<&BundleStage> {
        self.stages.iter().find(|stage| stage.stage == name)
    }
}

/// The producer bundle and every file that it names, retained under the run.
struct Producer {
    source: PathBuf,
    root: PathBuf,
    retained: PathBuf,
    bundle_sha256: String,
    raw: Value,
    bundle: Bundle,
    files: BTreeMap<String, Vec<u8>>,
}

impl Producer {
    fn open(session: &Session, path: &Path) -> Result<Self> {
        let bytes = fs::read(path)
            .with_context(|| format!("Read the producer bundle at {}", path.display()))?;
        let raw: Value = serde_json::from_slice(&bytes)
            .with_context(|| format!("Parse the producer bundle at {}", path.display()))?;
        let bundle: Bundle = serde_json::from_value(raw.clone())
            .with_context(|| format!("Read the producer bundle fields at {}", path.display()))?;
        let mut producer = Self {
            source: path.to_path_buf(),
            root: path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf(),
            retained: session.root.join("retained/bundle"),
            bundle_sha256: sha256(&bytes),
            raw,
            bundle,
            files: BTreeMap::new(),
        };
        producer.retain("bundle.json", bytes)?;
        let mut names: Vec<String> = Vec::new();
        for artifact in &producer.bundle.artifacts {
            names.push(artifact.graph.clone());
            names.push(artifact.module.clone());
        }
        for control in &producer.bundle.controls {
            names.push(control.path.clone());
        }
        let pair = &producer.bundle.pair;
        names.extend([
            pair.certificate.clone(),
            pair.request.clone(),
            pair.source_module.clone(),
            pair.target_module.clone(),
        ]);
        for name in names {
            producer.read(&name)?;
        }
        Ok(producer)
    }

    fn retain(&mut self, relative: &str, bytes: Vec<u8>) -> Result<()> {
        safe_relative(Path::new(relative))
            .with_context(|| format!("The producer bundle names the unsafe path {relative}"))?;
        let path = self.retained.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, &bytes)?;
        self.files.insert(relative.to_owned(), bytes);
        Ok(())
    }

    fn read(&mut self, relative: &str) -> Result<Vec<u8>> {
        if let Some(bytes) = self.files.get(relative) {
            return Ok(bytes.clone());
        }
        safe_relative(Path::new(relative))
            .with_context(|| format!("The producer bundle names the unsafe path {relative}"))?;
        let path = self.root.join(relative);
        let bytes = fs::read(&path)
            .with_context(|| format!("Read the producer file {relative} at {}", path.display()))?;
        self.retain(relative, bytes.clone())?;
        Ok(bytes)
    }

    fn file(&self, relative: &str) -> &[u8] {
        self.files.get(relative).map_or(&[], Vec::as_slice)
    }

    fn digest(&self, relative: &str) -> String {
        sha256(self.file(relative))
    }

    fn manifest(&self) -> Value {
        json!({
            "source": self.source,
            "files": self.files.iter().map(|(path, bytes)| json!({"path": path, "sha256": sha256(bytes)})).collect::<Vec<_>>(),
        })
    }
}

/// Refuse a producer bundle whose schema, revisions, target, or pair differ from the contract.
fn bundle_reasons(contract: &Contract, bundle: &Bundle) -> Vec<String> {
    let mut reasons = Vec::new();
    let terms = &contract.producer;
    if bundle.schema != terms.bundle_schema {
        reasons.push(format!(
            "The producer bundle schema is {}, and the contract freezes {}",
            bundle.schema, terms.bundle_schema
        ));
    }
    if bundle.profile != terms.lowering_profile {
        reasons.push(format!(
            "The producer lowering profile is {}, and the contract freezes {}",
            bundle.profile, terms.lowering_profile
        ));
    }
    for (name, frozen) in &terms.revisions {
        let named = bundle.revisions.get(name).map_or("nothing", String::as_str);
        if named != frozen {
            reasons.push(format!(
                "The producer bundle names {name} revision {named}, and the contract freezes {frozen}"
            ));
        }
    }
    let target = &bundle.target;
    let interface = &contract.interface;
    for (field, named, frozen) in [
        (
            "target triple",
            target.triple.as_str(),
            contract.target.triple.as_str(),
        ),
        (
            "data layout",
            &target.data_layout,
            &contract.target.data_layout,
        ),
        (
            "calling convention",
            &target.calling_convention,
            &interface.calling_convention,
        ),
        ("function", &target.function, &interface.function),
        ("result", &target.result, &interface.result),
    ] {
        if named != frozen {
            reasons.push(format!(
                "The producer bundle names {field} {named}, and the contract freezes {frozen}"
            ));
        }
    }
    if target.parameters != interface.parameters || target.attributes != interface.attributes {
        reasons.push(
            "The producer bundle parameters or attributes differ from the frozen interface"
                .to_owned(),
        );
    }
    if !target.flags.is_empty() {
        reasons.push(format!(
            "The producer bundle names instruction flags {:?}, and the frozen interface admits none",
            target.flags
        ));
    }
    let pair = &bundle.pair;
    if pair.relation != "equivalence" || pair.direction != "both" {
        reasons.push("The producer pair is not an equivalence in both directions".to_owned());
    }
    for (name, role) in [(&pair.original, "original"), (&pair.rewritten, "rewritten")] {
        if !bundle
            .artifact(name)
            .is_some_and(|artifact| artifact.role == role)
        {
            reasons.push(format!(
                "The producer pair names {name}, and the bundle has no {role} artifact with that name"
            ));
        }
    }
    reasons
}

/// Bind one original graph to its frozen bytes.
fn frozen_graph_reason(frozen: &FrozenGraph, bytes: &[u8]) -> Option<String> {
    let actual = sha256(bytes);
    (actual != frozen.sha256).then(|| {
        format!(
            "The {} graph text has SHA-256 {actual}, and the contract freezes {}",
            frozen.name, frozen.sha256
        )
    })
}

/// Refuse a graph that came from a source program, because this profile checks no source-to-graph edge.
fn source_boundary_reason(name: &str, graph: &Graph) -> Option<String> {
    (graph.subject_kind() != "authored").then(|| {
        format!(
            "The frozen {name} graph names subject kind {}. Only authored graphs have no source-to-graph edge, and this profile checks none",
            graph.subject_kind()
        )
    })
}

/// Refuse a producer pair request that differs from the frozen interface.
fn request_reasons(contract: &Contract, request: &Value) -> Vec<String> {
    let interface = &contract.interface;
    let target = &contract.target;
    let mut reasons = Vec::new();
    let expected = [
        ("/schema", json!(1)),
        ("/kind", json!(PAIR_KIND)),
        ("/relation", json!("equivalence")),
        ("/direction", json!("both")),
        ("/arguments", json!(interface.arguments)),
        ("/result", json!(interface.result)),
        ("/calling_convention", json!(interface.calling_convention)),
        ("/attributes", json!(interface.attributes)),
        ("/input_domain", json!(interface.input_domain)),
        ("/poison_policy", json!(interface.poison_policy)),
        ("/permitted_externals", json!([])),
        ("/triples/source", json!(target.triple)),
        ("/triples/target", json!(target.triple)),
        ("/data_layouts/source", json!(target.data_layout)),
        ("/data_layouts/target", json!(target.data_layout)),
        ("/source_module/entry", json!(interface.function)),
        ("/source_module/triple", json!(target.triple)),
        ("/source_module/data_layout", json!(target.data_layout)),
        ("/target_module/entry", json!(interface.function)),
        ("/target_module/triple", json!(target.triple)),
        ("/target_module/data_layout", json!(target.data_layout)),
    ];
    for (pointer, value) in expected {
        if request.pointer(pointer) != Some(&value) {
            reasons.push(format!(
                "The producer pair request field {pointer} is {}, and the contract freezes {value}",
                request.pointer(pointer).unwrap_or(&Value::Null)
            ));
        }
    }
    reasons
}

/// Refuse a module whose target lines or definition differ from the frozen interface text.
fn module_reasons(contract: &Contract, bytes: &[u8]) -> Vec<String> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return vec!["The module text is not UTF-8".to_owned()];
    };
    let mut reasons = Vec::new();
    for (prefix, expected) in [
        (
            "target triple = ",
            format!("target triple = \"{}\"", contract.target.triple),
        ),
        (
            "target datalayout = ",
            format!("target datalayout = \"{}\"", contract.target.data_layout),
        ),
        ("define ", contract.interface.definition.clone()),
    ] {
        let lines: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with(prefix))
            .collect();
        if lines != [expected.as_str()] {
            reasons.push(format!(
                "The module holds {lines:?} where the frozen interface needs exactly {expected:?}"
            ));
        }
    }
    reasons
}

/// One original graph, its emitted module, and its frozen reference values.
struct Subject {
    frozen: FrozenGraph,
    artifact: BundleArtifact,
    graph: Graph,
    reference: Vec<u64>,
}

/// One candidate before evaluation.
struct Plan {
    name: String,
    subject: String,
    kind: &'static str,
    origin: String,
    graph: (String, Vec<u8>),
    module: (String, Vec<u8>),
    certificate: (String, Vec<u8>),
    right: String,
    request: Option<PathBuf>,
    withhold: bool,
    control: Option<ControlSpec>,
}

fn replaced(text: &[u8], replace: &[String; 2], what: &str) -> Result<Vec<u8>> {
    let text = std::str::from_utf8(text).with_context(|| format!("The {what} is not UTF-8"))?;
    ensure!(
        text.matches(replace[0].as_str()).count() == 1,
        "The control text {:?} does not occur exactly once in the {what}",
        replace[0]
    );
    Ok(text.replacen(&replace[0], &replace[1], 1).into_bytes())
}

/// The empty derivation over identical endpoints, as the identity proposer emits it.
fn identity_certificate(revision: &str, identity: &str) -> Vec<u8> {
    serde_json::to_vec_pretty(&json!({
        "schema": graph::CERTIFICATE_SCHEMA,
        "revision": revision,
        "left": identity,
        "right": identity,
        "steps": [],
    }))
    .expect("A JSON value serializes")
}

/// The result of a submission to the llvm-pair lane.
#[derive(Debug, Clone, Serialize)]
struct LaneSubmission {
    report: String,
    outcome: Option<String>,
    detail: Option<String>,
    binding_sha256: Option<String>,
    samples: usize,
    tool: Option<String>,
    elapsed_ms: u64,
}

/// One evaluated candidate.
#[derive(Debug, Clone, Serialize)]
struct CandidateReport {
    name: String,
    subject: String,
    kind: &'static str,
    origin: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    control: Option<ControlSpec>,
    artifacts: BTreeMap<&'static str, Artifact>,
    admission: Vec<String>,
    certificate_replay: Value,
    producer_rewrite_claim: Value,
    lane: Option<LaneSubmission>,
    pair_checks: Vec<AliveRun>,
    build: Option<SideBuild>,
    edges: Vec<Edge>,
    eligible: bool,
    eligibility: Vec<String>,
    comparison: Value,
    costs_ms: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    control_result: Option<Value>,
}

/// One evaluated subject baseline.
#[derive(Debug, Clone, Serialize)]
struct SubjectReport {
    name: String,
    purpose: String,
    subject_kind: String,
    graph: Artifact,
    module: Artifact,
    nodes: usize,
    arithmetic_nodes: usize,
    reference: Vec<String>,
    admission: Vec<String>,
    build: Option<SideBuild>,
    edges: Vec<Edge>,
}

/// The run-wide state that every evaluation reads.
struct Pilot<'a> {
    contract: &'a Contract,
    inputs: Vec<[u64; 2]>,
    workload_sha256: String,
    toolset: Toolset,
    harness: Option<native::Harness>,
    timeout_ms: u64,
    min_free_mib: u64,
}

impl Pilot<'_> {
    fn settings(&self) -> Settings<'_> {
        settings(self.contract)
    }

    fn backend(&self) -> Option<Backend<'_>> {
        Some(Backend {
            opt: self.toolset.opt.as_ref().ok()?,
            llc: self.toolset.llc.as_ref().ok()?,
            clang: self.toolset.clang.as_ref().ok()?,
            alive: self.toolset.alive.as_ref().ok(),
            harness: self.harness.as_ref()?,
        })
    }

    fn backend_stop(&self) -> String {
        let mut missing = Vec::new();
        for (name, tool) in [
            ("opt", &self.toolset.opt),
            ("llc", &self.toolset.llc),
            ("clang", &self.toolset.clang),
        ] {
            if let Err(error) = tool {
                missing.push(format!("{name}: {error}"));
            }
        }
        if missing.is_empty() && self.harness.is_none() {
            missing.push("the shared harness did not compile".to_owned());
        }
        format!(
            "The native stages need the pinned backend: {}",
            missing.join("; ")
        )
    }

    fn values(&self, values: &[u64]) -> Vec<String> {
        values.iter().map(|value| word(*value)).collect()
    }
}

/// The frozen backend settings that every side build uses.
fn settings(contract: &Contract) -> Settings<'_> {
    Settings {
        function: &contract.interface.function,
        triple: &contract.target.triple,
        cpu: &contract.target.cpu,
        opt_passes: &contract.backend.opt_passes,
        artifact_llc: &contract.backend.artifact_llc,
        observation_llc: &contract.backend.observation_llc,
        harness_clang: &contract.backend.harness_clang,
        smt_timeout_ms: contract.backend.smt_timeout_ms,
        warmups: contract.measurement.warmups,
        samples: contract.measurement.samples,
        repetitions: contract.measurement.repetitions,
    }
}

/// Compare two value vectors on the frozen workload.
fn agreement(
    method: &str,
    what: &str,
    inputs: &[[u64; 2]],
    observed: Option<Vec<u64>>,
    expected: Option<&[u64]>,
    stop: Status,
    stop_detail: &str,
) -> Check {
    let (Some(observed), Some(expected)) = (observed, expected) else {
        return Check::new(stop, method, stop_detail);
    };
    match observed
        .iter()
        .zip(expected)
        .zip(inputs)
        .find(|((left, right), _)| left != right)
    {
        None if observed.len() == expected.len() => Check::new(
            Status::ConcreteAgreement,
            method,
            format!("{what} agree on all {} frozen workload inputs", inputs.len()),
        ),
        None => Check::new(Status::Unknown, method, "The observation lengths differ"),
        Some(((left, right), input)) => Check::new(
            Status::Refuted,
            method,
            format!(
                "{what} differ at input ({}, {}): {} against {}",
                word(input[0]),
                word(input[1]),
                word(*left),
                word(*right)
            ),
        )
        .with(json!({"input": [word(input[0]), word(input[1])], "observed": word(*left), "expected": word(*right)})),
    }
}

/// The producer's lowering claim for exact graph and module bytes.
fn lowering_claim(producer: &Producer, graph_sha256: &str, module_sha256: &str) -> Check {
    let bundle = &producer.bundle;
    let method = "consumed producer claim";
    let accepted = bundle.artifacts.iter().find(|artifact| {
        producer.digest(&artifact.graph) == graph_sha256
            && producer.digest(&artifact.module) == module_sha256
    });
    if let Some(artifact) = accepted {
        let lowering = bundle.stage("graph-to-llvm-lowering");
        let semantic = bundle.stage("semantic-validation");
        let evidence = json!({"artifact": artifact.name, "validator": artifact.validator,
            "lowering_stage": lowering, "semantic_stage": semantic});
        let validated = artifact.validator == "accepted"
            && lowering.is_some_and(|stage| stage.status == "validated")
            && semantic.is_some_and(|stage| stage.status == "proved");
        return if validated {
            Check::new(
                Status::SemanticValidation,
                method,
                format!(
                    "The producer validator accepted these exact bytes as the lowering of {}. The producer's Lean model theorem covers every BitVec 64 input pair. Its parser-to-model and checker-to-model links stay trusted",
                    artifact.name
                ),
            )
            .with(evidence)
        } else {
            Check::new(
                Status::Unknown,
                method,
                format!(
                    "The producer bundle lists {} without an accepted, validated, and proved lowering",
                    artifact.name
                ),
            )
            .with(evidence)
        };
    }
    let refused = bundle.controls.iter().find(|control| {
        producer.digest(&control.path) == module_sha256
            && bundle
                .artifact(&control.artifact)
                .is_some_and(|artifact| producer.digest(&artifact.graph) == graph_sha256)
    });
    match refused {
        Some(control) => Check::new(
            Status::Unknown,
            method,
            format!(
                "The producer validator refused these module bytes for {} with {} at its {} stage. A refusal is no semantic relation",
                control.artifact, control.refusal, control.stage
            ),
        )
        .with(json!({"control": control.path, "class": control.class, "refusal": control.refusal})),
        None => Check::new(
            Status::Unknown,
            method,
            "No producer lowering validation names these exact graph and module bytes",
        ),
    }
}

/// Map one Alive2 pair to its equivalence status.
fn equivalence(runs: &[AliveRun]) -> Status {
    if runs.iter().any(|run| run.status == Status::Refuted) {
        Status::Refuted
    } else if !runs.is_empty()
        && runs
            .iter()
            .all(|run| run.status == Status::SemanticValidation)
    {
        Status::SemanticValidation
    } else {
        [Status::Timeout, Status::Unsupported, Status::Unknown]
            .into_iter()
            .find(|status| runs.iter().any(|run| run.status == *status))
            .unwrap_or(Status::Unknown)
    }
}

fn witness(runs: &[AliveRun]) -> Option<String> {
    runs.iter()
        .find(|run| run.status == Status::Refuted)
        .and_then(|run| run.witness.as_ref())
        .and_then(|witness| witness["outcome"].as_str())
        .map(str::to_owned)
}

/// Map the llvm-pair lane report onto a concrete check.
fn lane_check(submission: &LaneSubmission, clang: Option<&Tool>) -> Check {
    let method = "llvm-pair lane";
    let detail = submission.detail.clone().unwrap_or_default();
    if let (Some(tool), Some(clang)) = (&submission.tool, clang) {
        let used = Path::new(tool).canonicalize().ok();
        if used.as_deref() != Some(clang.path.as_path()) {
            return Check::new(
                Status::Unknown,
                method,
                format!(
                    "The llvm-pair lane used {tool}, and the pinned Clang is {}",
                    clang.path.display()
                ),
            );
        }
    }
    let status = match submission.outcome.as_deref() {
        Some("unverified") => Status::ConcreteAgreement,
        Some("fail") => Status::Refuted,
        Some("unsupported") => Status::Unsupported,
        Some("timeout") => Status::Timeout,
        _ => Status::Unknown,
    };
    let detail = match status {
        Status::ConcreteAgreement => format!(
            "The llvm-pair lane reports agreement on {} standard boundary input pairs. {detail}",
            submission.samples
        ),
        _ => format!(
            "The llvm-pair lane reports {}. {detail}",
            submission.outcome.as_deref().unwrap_or("no report")
        ),
    };
    Check::new(status, method, detail).with(json!({"report": submission.report,
        "binding_sha256": submission.binding_sha256}))
}

/// Submit one exact module pair to the llvm-pair lane in a separate process.
fn submit_pair(
    session: &mut Session,
    context: &Pilot<'_>,
    request: &Path,
    directory: &Path,
    label: &str,
) -> Result<LaneSubmission> {
    let out = directory.join("llvm-pair");
    let mut command = Command::new(std::env::current_exe()?);
    command
        .args(["validate", "llvm-pair", "--request"])
        .arg(request)
        .arg("--out")
        .arg(&out)
        .arg("--timeout-ms")
        .arg(context.timeout_ms.to_string())
        .args(["--max-storage-mib", "256", "--min-free-mib"])
        .arg(context.min_free_mib.to_string());
    if let Ok(clang) = &context.toolset.clang
        && let Some(directory) = clang.path.parent()
    {
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let mut paths = vec![directory.to_path_buf()];
        paths.extend(std::env::split_paths(&inherited));
        command.env("PATH", std::env::join_paths(paths)?);
    }
    let output = session.run(&format!("{label}-llvm-pair"), &mut command)?;
    let report_path = out.join("report.json");
    let relative = report_path
        .strip_prefix(&session.root)
        .unwrap_or(&report_path)
        .display()
        .to_string();
    let report: Option<Value> = fs::read(&report_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    Ok(LaneSubmission {
        report: relative,
        outcome: report
            .as_ref()
            .and_then(|report| report["outcome"].as_str())
            .map(str::to_owned),
        detail: report
            .as_ref()
            .and_then(|report| report["detail"].as_str())
            .map(str::to_owned),
        binding_sha256: report
            .as_ref()
            .and_then(|report| report["binding_sha256"].as_str())
            .map(str::to_owned),
        samples: report
            .as_ref()
            .and_then(|report| report["replay"]["samples"].as_array())
            .map_or(0, Vec::len),
        tool: report
            .as_ref()
            .and_then(|report| report["replay"]["tool"].as_str())
            .map(str::to_owned),
        elapsed_ms: output.elapsed_ms,
    })
}

/// Build the edges that one built side supports.
fn side_edges(
    context: &Pilot<'_>,
    producer: &Producer,
    side: &'static str,
    graph: (&Graph, &str),
    module_sha256: &str,
    admission: &[String],
    build: Option<&SideBuild>,
) -> Vec<Edge> {
    let reference: Vec<u64> = context
        .inputs
        .iter()
        .map(|input| graph.0.evaluate(*input))
        .collect();
    let stopped = if admission.is_empty() {
        context.backend_stop()
    } else {
        format!(
            "The module is outside the frozen interface: {}",
            admission.join("; ")
        )
    };
    let lowering = Edge::new(
        "graph-to-llvm-lowering",
        side,
        "the module returns the graph output for every u64 input pair",
        graph.1,
        module_sha256,
        lowering_claim(producer, graph.1, module_sha256),
        agreement(
            "unoptimized native observation",
            "The unoptimized module and the graph reference",
            &context.inputs,
            build.and_then(|build| build.observation.words()),
            Some(&reference),
            if build.is_some() {
                Status::Unknown
            } else {
                Status::NotRun
            },
            build.map_or(stopped.as_str(), |build| build.observation.detail.as_str()),
        ),
    );
    let optimized = build
        .and_then(|build| build.optimized.as_ref())
        .map_or(String::new(), |artifact| artifact.sha256.clone());
    let optimisation_semantic = match build {
        None => Check::new(Status::NotRun, "pinned Alive2", &stopped),
        Some(build) => match (&build.optimized, &build.optimisation_check) {
            (None, _) => Check::new(
                Status::NotRun,
                "pinned Alive2",
                build
                    .stops
                    .first()
                    .map_or("The optimizer stopped", String::as_str),
            ),
            (Some(_), None) => Check::new(
                Status::Unknown,
                "pinned Alive2",
                format!(
                    "The LLVM relation checker is unavailable: {}",
                    context
                        .toolset
                        .alive
                        .as_ref()
                        .err()
                        .map_or("", String::as_str)
                ),
            ),
            (Some(_), Some(run)) => {
                Check::new(run.status, "pinned Alive2", &run.detail).with(json!(run))
            }
        },
    };
    let optimisation = Edge::new(
        "llvm-optimisation",
        side,
        "the optimized module refines the module for every u64 input pair",
        module_sha256,
        &optimized,
        optimisation_semantic,
        agreement(
            "native observation",
            "The optimized artifact and the unoptimized module",
            &context.inputs,
            build.and_then(|build| build.artifact.words()),
            build.and_then(|build| build.observation.words()).as_deref(),
            if build.is_some() {
                Status::Unknown
            } else {
                Status::NotRun
            },
            "One of the two native observations did not complete",
        ),
    );
    let code = build
        .and_then(|build| build.machine_code.as_ref())
        .map_or(String::new(), |code| code.sha256.clone());
    let native = Edge::new(
        "native-artifact",
        side,
        "the machine code returns the graph output on the frozen workload",
        &optimized,
        &code,
        Check::new(
            Status::NotRun,
            "none",
            "No machine-code checker runs in this profile. Code generation stays trusted",
        ),
        agreement(
            "native execution",
            "The optimized native artifact and the graph reference",
            &context.inputs,
            build.and_then(|build| build.artifact.words()),
            Some(&reference),
            if build.is_some() {
                Status::Unknown
            } else {
                Status::NotRun
            },
            build.map_or(stopped.as_str(), |build| build.artifact.detail.as_str()),
        ),
    );
    vec![lowering, optimisation, native]
}

/// Build one side when the backend and the module admission allow it.
fn build(
    session: &mut Session,
    context: &Pilot<'_>,
    directory: &Path,
    module: &[u8],
    admission: &[String],
) -> Result<Option<SideBuild>> {
    if !admission.is_empty() {
        return Ok(None);
    }
    let Some(backend) = context.backend() else {
        return Ok(None);
    };
    let settings = context.settings();
    native::build_side(
        session,
        &backend,
        &settings,
        directory,
        module,
        context.inputs.len(),
        &context.workload_sha256,
    )
    .map(Some)
}

fn evaluate_subject(
    session: &mut Session,
    context: &Pilot<'_>,
    producer: &Producer,
    subject: &Subject,
) -> Result<SubjectReport> {
    let module = producer.file(&subject.artifact.module).to_vec();
    let admission = module_reasons(context.contract, &module);
    let build = build(
        session,
        context,
        &session.root.join("subjects").join(&subject.frozen.name),
        &module,
        &admission,
    )?;
    let graph_sha256 = producer.digest(&subject.artifact.graph);
    let module_sha256 = sha256(&module);
    let edges = side_edges(
        context,
        producer,
        "baseline",
        (&subject.graph, &graph_sha256),
        &module_sha256,
        &admission,
        build.as_ref(),
    );
    Ok(SubjectReport {
        name: subject.frozen.name.clone(),
        purpose: subject.frozen.purpose.clone(),
        subject_kind: subject.graph.subject_kind().to_owned(),
        graph: Artifact {
            path: format!("retained/bundle/{}", subject.artifact.graph),
            sha256: graph_sha256,
        },
        module: Artifact {
            path: format!("retained/bundle/{}", subject.artifact.module),
            sha256: module_sha256,
        },
        nodes: subject.graph.nodes.len(),
        arithmetic_nodes: subject.graph.arithmetic_nodes(),
        reference: context.values(&subject.reference),
        admission,
        build,
        edges,
    })
}

fn evaluate_candidate(
    session: &mut Session,
    context: &Pilot<'_>,
    producer: &Producer,
    subject: &Subject,
    baseline: &SubjectReport,
    plan: Plan,
) -> Result<CandidateReport> {
    let directory = session.root.join("candidates").join(&plan.name);
    let inputs = directory.join("inputs");
    fs::create_dir_all(&inputs)?;
    fs::write(inputs.join("graph.txt"), &plan.graph.1)?;
    fs::write(inputs.join("module.ll"), &plan.module.1)?;
    fs::write(inputs.join("certificate.json"), &plan.certificate.1)?;
    let mut artifacts = BTreeMap::new();
    for (role, (source, bytes)) in [
        ("graph", &plan.graph),
        ("module", &plan.module),
        ("certificate", &plan.certificate),
    ] {
        artifacts.insert(
            role,
            Artifact {
                path: source.clone(),
                sha256: sha256(bytes),
            },
        );
    }
    let graph_sha256 = sha256(&plan.graph.1);
    let module_sha256 = sha256(&plan.module.1);
    let label = format!("candidate-{}", plan.name);

    // The rewrite edge: an independent replay and a concrete graph comparison.
    let started = Instant::now();
    let parsed = Graph::parse(&plan.graph.1);
    let replay = parsed.as_ref().map(|candidate| {
        graph::replay_certificate(
            &subject.graph,
            candidate,
            &plan.certificate.1,
            &Binding {
                revision: context
                    .contract
                    .producer
                    .revisions
                    .get("rewrite_certificate")
                    .map_or("", String::as_str),
                left: &subject.artifact.graph_identity,
                right: &plan.right,
            },
        )
    });
    let replay_ms = started.elapsed().as_secs_f64() * 1000.0;
    let method = "compiler-lab certificate replay";
    let rewrite_semantic = match &replay {
        Err(reason) => Check::new(
            Status::Unsupported,
            method,
            format!("The candidate graph is outside the admitted subset: {reason}"),
        ),
        Ok(Ok(replayed)) => Check::new(
            Status::SemanticValidation,
            method,
            format!(
                "The independent replay of {} fold steps reconstructs the candidate graph exactly. Each fold replaces an addition of two constants by their wrapping sum for every input pair",
                replayed.steps
            ),
        )
        .with(json!(replayed)),
        Ok(Err(Refusal::Unsupported(detail))) => {
            Check::new(Status::Unsupported, method, detail.clone())
        }
        Ok(Err(refusal)) => Check::new(
            Status::Unknown,
            method,
            format!(
                "The certificate does not establish the rewrite: {}",
                refusal.detail()
            ),
        ),
    };
    let candidate_values = parsed.as_ref().ok().map(|candidate| {
        context
            .inputs
            .iter()
            .map(|input| candidate.evaluate(*input))
            .collect::<Vec<_>>()
    });
    let rewrite_concrete = agreement(
        "compiler-lab graph evaluation",
        "The candidate graph and the original graph",
        &context.inputs,
        candidate_values.clone(),
        Some(&subject.reference),
        Status::Unsupported,
        "The candidate graph is outside the admitted subset",
    );
    let original_graph = producer.digest(&subject.artifact.graph);
    let rewrite = Edge::new(
        "graph-rewrite",
        "pair",
        "the candidate graph returns the original output for every u64 input pair",
        &original_graph,
        &graph_sha256,
        rewrite_semantic,
        rewrite_concrete,
    );
    let pair = &producer.bundle.pair;
    let producer_rewrite_claim = if plan.kind == "producer"
        && sha256(&plan.certificate.1) == producer.digest(&pair.certificate)
        && graph_sha256
            == producer
                .bundle
                .artifact(&pair.rewritten)
                .map_or(String::new(), |artifact| producer.digest(&artifact.graph))
    {
        json!({"stage": producer.bundle.stage("graph-rewrite"),
            "note": "The producer's checker verdict is retained as producer evidence. The edge status comes from the independent replay."})
    } else {
        Value::Null
    };

    // The pair edge: the llvm-pair lane and Alive2 in both directions.
    let admission = module_reasons(context.contract, &plan.module.1);
    let pair_directory = directory.join("pair");
    fs::create_dir_all(&pair_directory)?;
    let baseline_module = producer.file(&subject.artifact.module).to_vec();
    fs::write(pair_directory.join("source.ll"), &baseline_module)?;
    fs::write(pair_directory.join("target.ll"), &plan.module.1)?;
    let request = match &plan.request {
        Some(request) => request.clone(),
        None => {
            let mut derived: Value = serde_json::from_slice(producer.file(&pair.request))
                .context("Parse the producer pair request")?;
            derived["source_module"]["path"] = json!("source.ll");
            derived["target_module"]["path"] = json!("target.ll");
            let path = pair_directory.join("request.json");
            fs::write(&path, serde_json::to_vec_pretty(&derived)?)?;
            path
        }
    };
    let lane = submit_pair(session, context, &request, &directory, &label)?;
    let lane_concrete = lane_check(&lane, context.toolset.clang.as_ref().ok());
    let mut pair_checks = Vec::new();
    let pair_semantic = if plan.withhold {
        Check::new(
            Status::NotRun,
            "pinned Alive2",
            "The control withholds the LLVM relation checker for this pair",
        )
    } else if !admission.is_empty() {
        Check::new(
            Status::Unsupported,
            "pinned Alive2",
            format!(
                "The candidate module is outside the frozen interface: {}",
                admission.join("; ")
            ),
        )
    } else {
        match &context.toolset.alive {
            Err(error) => Check::new(
                Status::Unknown,
                "pinned Alive2",
                format!("The LLVM relation checker is unavailable: {error}"),
            ),
            Ok(alive) => {
                let settings = context.settings();
                for (direction, source, target) in [
                    ("source-to-target", "source.ll", "target.ll"),
                    ("target-to-source", "target.ll", "source.ll"),
                ] {
                    pair_checks.push(native::check_refinement(
                        session,
                        alive,
                        context.toolset.clang.as_ref().ok(),
                        &settings,
                        &pair_directory,
                        (direction, &format!("{label}-alive2-{direction}")),
                        (Path::new(source), Path::new(target)),
                    )?);
                }
                let status = equivalence(&pair_checks);
                let detail = match status {
                    Status::SemanticValidation => {
                        "Alive2 proves refinement in both directions, so the modules are equivalent for every u64 input pair".to_owned()
                    }
                    _ => pair_checks
                        .iter()
                        .find(|run| run.status == status)
                        .map_or_else(String::new, |run| format!("{}: {}", run.direction, run.detail)),
                };
                Check::new(status, "pinned Alive2", detail)
                    .with(json!({"witness": witness(&pair_checks)}))
            }
        }
    };
    let pair_edge = Edge::new(
        "llvm-pair",
        "pair",
        "the candidate module is equivalent to the baseline module for every u64 input pair",
        &sha256(&baseline_module),
        &module_sha256,
        pair_semantic,
        lane_concrete,
    );

    // The candidate side: lowering, optimization, and native artifact.
    let build = build(
        session,
        context,
        &directory.join("candidate"),
        &plan.module.1,
        &admission,
    )?;
    let mut edges = vec![rewrite, pair_edge];
    match &parsed {
        Ok(candidate) => edges.extend(side_edges(
            context,
            producer,
            "candidate",
            (candidate, &graph_sha256),
            &module_sha256,
            &admission,
            build.as_ref(),
        )),
        Err(reason) => {
            for (edge, relation) in [
                (
                    "graph-to-llvm-lowering",
                    "the module returns the graph output for every u64 input pair",
                ),
                (
                    "llvm-optimisation",
                    "the optimized module refines the module for every u64 input pair",
                ),
                (
                    "native-artifact",
                    "the machine code returns the graph output on the frozen workload",
                ),
            ] {
                let stop = Check::new(
                    Status::Unsupported,
                    "compiler-lab graph reader",
                    format!("The candidate graph is outside the admitted subset: {reason}"),
                );
                edges.push(Edge::new(
                    edge,
                    "candidate",
                    relation,
                    &graph_sha256,
                    &module_sha256,
                    stop.clone(),
                    stop,
                ));
            }
        }
    }
    let all: Vec<&Edge> = baseline.edges.iter().chain(&edges).collect();
    let (eligible, eligibility) = eligibility(&context.contract.policy, &all);
    let comparison = compare(
        baseline.build.as_ref(),
        build.as_ref(),
        candidate_values.as_deref(),
        &subject.reference,
    );
    let costs_ms = json!({
        "certificate_replay": replay_ms,
        "llvm_pair_lane": lane.elapsed_ms,
        "pair_alive2": pair_checks.iter().map(|run| run.elapsed_ms).sum::<u64>(),
        "candidate_side": build.as_ref().map(|build| build.costs_ms.clone()),
    });
    let control_result = plan.control.as_ref().map(|control| {
        let observed = witness(&pair_checks);
        let mismatches = mismatches(&control.expect, eligible, &edges, observed.as_deref(), &[]);
        json!({"met": mismatches.is_empty(), "mismatches": mismatches})
    });
    Ok(CandidateReport {
        name: plan.name,
        subject: plan.subject,
        kind: plan.kind,
        origin: plan.origin,
        control: plan.control,
        artifacts,
        admission,
        certificate_replay: match &replay {
            Ok(Ok(replayed)) => json!({"accepted": true, "replay": replayed}),
            Ok(Err(refusal)) => {
                json!({"accepted": false, "unsupported": matches!(refusal, Refusal::Unsupported(_)),
                "reason": refusal.detail()})
            }
            Err(reason) => json!({"accepted": false, "reason": reason}),
        },
        producer_rewrite_claim,
        lane: Some(lane),
        pair_checks,
        build,
        edges,
        eligible,
        eligibility,
        comparison,
        costs_ms,
        control_result,
    })
}

/// Apply the frozen policy to every edge that a candidate's claim needs.
fn eligibility(policy: &Policy, edges: &[&Edge]) -> (bool, Vec<String>) {
    let mut reasons = Vec::new();
    for (name, required) in &policy.requirements {
        let instances: Vec<&&Edge> = edges.iter().filter(|edge| edge.edge == name).collect();
        if instances.is_empty() {
            reasons.push(format!(
                "The {name} edge is missing, and the policy requires {}",
                required.label()
            ));
        }
        for edge in instances {
            if !satisfies(edge.status, *required) {
                let detail = if edge.semantic.status != Status::SemanticValidation
                    && *required == Status::SemanticValidation
                {
                    &edge.semantic.detail
                } else {
                    &edge.concrete.detail
                };
                reasons.push(format!(
                    "The {} {} edge is {}, and the policy requires {}: {detail}",
                    edge.side,
                    edge.edge,
                    edge.status.label(),
                    required.label()
                ));
            }
        }
    }
    (reasons.is_empty(), reasons)
}

/// A semantic requirement needs a semantic result. A concrete requirement accepts either class.
fn satisfies(status: Status, required: Status) -> bool {
    match required {
        Status::SemanticValidation => status == Status::SemanticValidation,
        _ => matches!(
            status,
            Status::SemanticValidation | Status::ConcreteAgreement
        ),
    }
}

/// Compare a control's declared expectation with its observed result.
fn mismatches(
    expect: &Expectation,
    eligible: bool,
    edges: &[Edge],
    witness: Option<&str>,
    admission: &[String],
) -> Vec<String> {
    let mut mismatches = Vec::new();
    if let Some(expected) = expect.eligible
        && expected != eligible
    {
        mismatches.push(format!(
            "The control expects eligible={expected}, and the policy reports {eligible}"
        ));
    }
    if let Some(fragment) = &expect.admission
        && !admission
            .iter()
            .any(|reason| reason.contains(fragment.as_str()))
    {
        mismatches.push(format!(
            "The control expects an admission refusal that names {fragment:?}, and the refusals are {admission:?}"
        ));
    }
    for (key, expected) in &expect.statuses {
        let (name, part) = key.split_once('.').unwrap_or((key.as_str(), ""));
        let observed = edges
            .iter()
            .find(|edge| edge.edge == name)
            .map(|edge| match part {
                "semantic" => edge.semantic.status,
                "concrete" => edge.concrete.status,
                _ => edge.status,
            });
        if observed != Some(*expected) {
            mismatches.push(format!(
                "The control expects {key} {}, and the run reports {}",
                expected.label(),
                observed.map_or("no edge", Status::label)
            ));
        }
    }
    if let Some(expected) = &expect.witness
        && witness != Some(expected.as_str())
    {
        mismatches.push(format!(
            "The control expects the {expected} witness, and the run reports {}",
            witness.unwrap_or("none")
        ));
    }
    mismatches
}

fn per_call(build: Option<&SideBuild>, field: &str) -> Option<f64> {
    build
        .and_then(|build| build.artifact.per_call_ns.as_ref())
        .and_then(|summary| summary[field].as_f64())
}

/// Compare a candidate artifact with its baseline under one comparability key.
fn compare(
    baseline: Option<&SideBuild>,
    candidate: Option<&SideBuild>,
    candidate_values: Option<&[u64]>,
    reference: &[u64],
) -> Value {
    let (Some(base), Some(cand)) = (baseline, candidate) else {
        return json!({"settings": "not-built", "kernel": "not-measured",
            "detail": "One side has no native artifact, so no measurement comparison exists."});
    };
    let settings = if base.settings_sha256 == cand.settings_sha256 {
        "matched"
    } else {
        "incomparable"
    };
    let identical = match (&base.machine_code, &cand.machine_code) {
        (Some(left), Some(right)) => Some(left.sha256 == right.sha256),
        _ => None,
    };
    let kernel = if settings != "matched" {
        "incomparable"
    } else if identical == Some(true) {
        "identical-machine-code"
    } else {
        match (
            per_call(baseline, "minimum"),
            per_call(baseline, "maximum"),
            per_call(candidate, "minimum"),
            per_call(candidate, "maximum"),
        ) {
            (Some(base_min), _, _, Some(cand_max)) if cand_max < base_min => {
                "faster-in-every-sample"
            }
            (_, Some(base_max), Some(cand_min), _) if cand_min > base_max => {
                "slower-in-every-sample"
            }
            (Some(_), Some(_), Some(_), Some(_)) => "overlapping",
            _ => "not-measured",
        }
    };
    json!({
        "settings": settings,
        "settings_sha256": {"baseline": base.settings_sha256, "candidate": cand.settings_sha256},
        "machine_code": match identical { Some(true) => "identical", Some(false) => "different", None => "unavailable" },
        "code_bytes": {"baseline": base.machine_code.as_ref().map(|code| code.bytes),
            "candidate": cand.machine_code.as_ref().map(|code| code.bytes)},
        "kernel": kernel,
        "median_ns_per_call": {"baseline": per_call(baseline, "median"), "candidate": per_call(candidate, "median")},
        "contract_function": candidate_values.map(|values| values == reference),
        "detail": match kernel {
            "identical-machine-code" => "The candidate machine code equals the baseline machine code. Identical code supplies no runtime improvement.",
            "faster-in-every-sample" => "Every candidate kernel sample is faster than every baseline kernel sample on this host.",
            "slower-in-every-sample" => "Every candidate kernel sample is slower than every baseline kernel sample on this host.",
            "overlapping" => "The candidate and baseline kernel samples overlap. No timing difference is claimed.",
            _ => "No matched kernel comparison exists.",
        },
    })
}

/// Apply the frozen decision rule to the measured nonidentity candidates.
fn decide(contract: &Contract, candidates: &[CandidateReport]) -> Value {
    let mut reasons = Vec::new();
    let mut continue_with = Vec::new();
    let nonidentity: Vec<&CandidateReport> = candidates
        .iter()
        .filter(|candidate| candidate.kind == "producer")
        .collect();
    if nonidentity.is_empty() {
        reasons.push("The producer bundle supplies no nonidentity candidate.".to_owned());
    }
    for candidate in nonidentity {
        if !candidate.eligible {
            reasons.push(format!(
                "{} is not eligible under the {} policy.",
                candidate.name, contract.policy.name
            ));
            continue;
        }
        match candidate.comparison["kernel"].as_str() {
            Some("faster-in-every-sample") => continue_with.push(candidate.name.clone()),
            Some("identical-machine-code") => reasons.push(format!(
                "{} is eligible, and its machine code equals the baseline machine code under the frozen backend. The graph rewrite supplies no native improvement.",
                candidate.name
            )),
            Some(other) => reasons.push(format!(
                "{} is eligible, and its kernel comparison is {other}. No speedup is claimed.",
                candidate.name
            )),
            None => reasons.push(format!("{} has no kernel comparison.", candidate.name)),
        }
    }
    let recommendation = if continue_with.is_empty() {
        "stop"
    } else {
        "continue"
    };
    json!({
        "recommendation": recommendation,
        "rule": {"continue": contract.decision.continue_when, "stop": contract.decision.stop},
        "continue_with": continue_with,
        "reasons": reasons,
    })
}

/// Flatten every edge status for replay comparison and report consumers.
fn claims(subjects: &[SubjectReport], candidates: &[CandidateReport]) -> Vec<Value> {
    let mut claims = Vec::new();
    for (owner, edges) in subjects
        .iter()
        .map(|subject| (format!("subject/{}", subject.name), &subject.edges))
        .chain(
            candidates
                .iter()
                .map(|candidate| (format!("candidate/{}", candidate.name), &candidate.edges)),
        )
    {
        for edge in edges {
            claims.push(json!({
                "owner": owner, "edge": edge.edge, "side": edge.side,
                "status": edge.status, "semantic": edge.semantic.status, "concrete": edge.concrete.status,
                "from": edge.from, "to": edge.to,
            }));
        }
    }
    for candidate in candidates {
        claims.push(json!({
            "owner": format!("candidate/{}", candidate.name), "edge": "eligibility", "side": "policy",
            "status": candidate.eligible,
            "witness": witness(&candidate.pair_checks),
            "control": candidate.control_result.as_ref().map(|result| result["met"].clone()),
        }));
    }
    claims
}

fn build_identities(owner: &str, build: Option<&SideBuild>, identities: &mut Vec<Value>) {
    let Some(build) = build else {
        return;
    };
    for (artifact, sha256) in [
        ("module", Some(build.module_sha256.clone())),
        (
            "optimized",
            build
                .optimized
                .as_ref()
                .map(|artifact| artifact.sha256.clone()),
        ),
        (
            "object",
            build
                .artifact_object
                .as_ref()
                .map(|artifact| artifact.sha256.clone()),
        ),
        (
            "machine-code",
            build.machine_code.as_ref().map(|code| code.sha256.clone()),
        ),
    ] {
        identities.push(json!({"owner": owner, "artifact": artifact, "sha256": sha256}));
    }
}

/// List every artifact identity that a fresh replay must reconstruct.
fn identities(subjects: &[SubjectReport], candidates: &[CandidateReport]) -> Vec<Value> {
    let mut identities = Vec::new();
    for subject in subjects {
        let owner = format!("subject/{}", subject.name);
        identities
            .push(json!({"owner": owner, "artifact": "graph", "sha256": subject.graph.sha256}));
        build_identities(&owner, subject.build.as_ref(), &mut identities);
    }
    for candidate in candidates {
        let owner = format!("candidate/{}", candidate.name);
        for (role, artifact) in &candidate.artifacts {
            identities.push(json!({"owner": owner, "artifact": role, "sha256": artifact.sha256}));
        }
        build_identities(&owner, candidate.build.as_ref(), &mut identities);
    }
    identities
}

/// Name every claim, identity, eligibility, or decision that a replay did not reconstruct.
fn replay_differences(previous: &Value, current: &Value) -> Vec<String> {
    let mut differences = Vec::new();
    for (field, keys) in [
        ("claims", &["owner", "edge", "side"][..]),
        ("identities", &["owner", "artifact"][..]),
        ("admission_controls", &["name"][..]),
    ] {
        let index = |report: &Value| -> BTreeMap<String, Value> {
            report[field]
                .as_array()
                .into_iter()
                .flatten()
                .map(|entry| {
                    let key = keys
                        .iter()
                        .map(|key| entry[*key].as_str().unwrap_or("").to_owned())
                        .collect::<Vec<_>>()
                        .join(" ");
                    (key, entry.clone())
                })
                .collect()
        };
        let before = index(previous);
        let after = index(current);
        for (key, entry) in &before {
            match after.get(key) {
                None => differences.push(format!("The replay has no {field} entry {key}.")),
                Some(now) if now != entry => differences.push(format!(
                    "The replay changed the {field} entry {key}: {entry} became {now}."
                )),
                Some(_) => {}
            }
        }
        for key in after.keys().filter(|key| !before.contains_key(*key)) {
            differences.push(format!("The replay adds the {field} entry {key}."));
        }
    }
    for pointer in [
        "/admission",
        "/decision/recommendation",
        "/target/reported_data_layout",
    ] {
        if previous.pointer(pointer) != current.pointer(pointer) {
            differences.push(format!("The replay changed {pointer}."));
        }
    }
    differences
}

/// Evaluate an admission-only control on a changed copy of the bundle or a frozen graph.
fn admission_control(contract: &Contract, producer: &Producer, control: &ControlSpec) -> Value {
    let observed: Result<Vec<String>> = (|| match control.kind {
        ControlKind::Bundle => {
            let mut raw = producer.raw.clone();
            let pointer = control.pointer.as_deref().unwrap_or("");
            let slot = raw
                .pointer_mut(pointer)
                .with_context(|| format!("The bundle has no field at {pointer}"))?;
            *slot = control.value.clone().unwrap_or(Value::Null);
            let bundle: Bundle = serde_json::from_value(raw).context("Read the changed bundle")?;
            Ok(bundle_reasons(contract, &bundle))
        }
        _ => {
            let frozen = contract
                .graphs
                .iter()
                .find(|frozen| frozen.name == control.subject)
                .with_context(|| format!("The contract freezes no graph {}", control.subject))?;
            let artifact = producer
                .bundle
                .artifact(&control.subject)
                .with_context(|| format!("The bundle has no artifact {}", control.subject))?;
            let replace = control
                .replace
                .as_ref()
                .context("The control has no text")?;
            let changed = replaced(producer.file(&artifact.graph), replace, "frozen graph")?;
            Ok(frozen_graph_reason(frozen, &changed).into_iter().collect())
        }
    })();
    let (reasons, error) = match observed {
        Ok(reasons) => (reasons, None),
        Err(error) => (Vec::new(), Some(format!("{error:#}"))),
    };
    let mut mismatches = mismatches(&control.expect, false, &[], None, &reasons);
    if let Some(error) = &error {
        mismatches.push(error.clone());
    }
    json!({
        "name": control.name, "kind": control.kind, "subject": control.subject,
        "pointer": control.pointer, "value": control.value, "replace": control.replace,
        "refusals": reasons, "met": mismatches.is_empty(), "mismatches": mismatches,
    })
}

/// Assemble the candidate plans: identities, the producer pair, and the declared controls.
fn plans(
    contract: &Contract,
    producer: &Producer,
    subjects: &[Subject],
    retained_request: &Path,
) -> Result<Vec<Plan>> {
    let revision = contract
        .producer
        .revisions
        .get("rewrite_certificate")
        .cloned()
        .unwrap_or_default();
    let bundle = &producer.bundle;
    let pair = &bundle.pair;
    let identity = |subject: &Subject,
                    name: String,
                    module: (String, Vec<u8>),
                    control: Option<ControlSpec>,
                    origin: String| Plan {
        name,
        subject: subject.frozen.name.clone(),
        kind: if control.is_some() {
            "control"
        } else {
            "identity"
        },
        origin,
        graph: (
            format!("retained/bundle/{}", subject.artifact.graph),
            producer.file(&subject.artifact.graph).to_vec(),
        ),
        module,
        certificate: (
            "compiler-lab identity proposer".to_owned(),
            identity_certificate(&revision, &subject.artifact.graph_identity),
        ),
        right: subject.artifact.graph_identity.clone(),
        request: None,
        withhold: false,
        control,
    };
    let mut plans = Vec::new();
    for subject in subjects {
        plans.push(identity(
            subject,
            format!("{}-identity", subject.frozen.name),
            (
                format!("retained/bundle/{}", subject.artifact.module),
                producer.file(&subject.artifact.module).to_vec(),
            ),
            None,
            "The identity proposer: the empty derivation over identical endpoints, and the subject's own emitted module".to_owned(),
        ));
    }
    let rewritten = bundle
        .artifact(&pair.rewritten)
        .context("The producer pair names no rewritten artifact")?;
    let producer_plan = |name: String, kind: &'static str, control: Option<ControlSpec>| Plan {
        name,
        subject: pair.original.clone(),
        kind,
        origin:
            "The producer pair: its rewritten graph, its certificate, and its emitted target module"
                .to_owned(),
        graph: (
            format!("retained/bundle/{}", rewritten.graph),
            producer.file(&rewritten.graph).to_vec(),
        ),
        module: (
            format!("retained/bundle/{}", pair.target_module),
            producer.file(&pair.target_module).to_vec(),
        ),
        certificate: (
            format!("retained/bundle/{}", pair.certificate),
            producer.file(&pair.certificate).to_vec(),
        ),
        right: rewritten.graph_identity.clone(),
        request: None,
        withhold: false,
        control,
    };
    if subjects
        .iter()
        .any(|subject| subject.frozen.name == pair.original)
    {
        let mut plan = producer_plan(format!("{}-producer", pair.original), "producer", None);
        plan.request = Some(retained_request.to_path_buf());
        plans.push(plan);
    }
    for control in &contract.controls {
        let name = format!("control-{}", control.name);
        let origin = format!("The injected {} control", control.name);
        match control.kind {
            ControlKind::Bundle | ControlKind::FrozenGraph => {}
            ControlKind::Module
            | ControlKind::Graph
            | ControlKind::Certificate
            | ControlKind::Withheld => {
                ensure!(
                    control.subject == pair.original,
                    "The control {} must name the producer pair subject {}",
                    control.name,
                    pair.original
                );
                let mut plan = producer_plan(name, "control", Some(control.clone()));
                plan.origin = origin;
                let change = |(source, bytes): &(String, Vec<u8>),
                              what: &str|
                 -> Result<(String, Vec<u8>)> {
                    let replace = control
                        .replace
                        .as_ref()
                        .context("The control has no text")?;
                    Ok((
                        format!("{source} changed by control {}", control.name),
                        replaced(bytes, replace, what)?,
                    ))
                };
                match control.kind {
                    ControlKind::Module => plan.module = change(&plan.module, "producer module")?,
                    ControlKind::Graph => plan.graph = change(&plan.graph, "producer graph")?,
                    ControlKind::Certificate => {
                        plan.certificate = change(&plan.certificate, "producer certificate")?
                    }
                    _ => plan.withhold = true,
                }
                plans.push(plan);
            }
            ControlKind::ProducerControl => {
                let subject = subjects
                    .iter()
                    .find(|subject| subject.frozen.name == control.subject)
                    .with_context(|| {
                        format!("The control {} names no frozen subject", control.name)
                    })?;
                let class = control.class.as_deref().unwrap_or("");
                let exported = bundle
                    .controls
                    .iter()
                    .find(|exported| {
                        exported.artifact == control.subject && exported.class == class
                    })
                    .with_context(|| {
                        format!(
                            "The producer bundle exports no {class} control for {}",
                            control.subject
                        )
                    })?;
                plans.push(identity(
                    subject,
                    name,
                    (
                        format!("retained/bundle/{}", exported.path),
                        producer.file(&exported.path).to_vec(),
                    ),
                    Some(control.clone()),
                    format!(
                        "The producer's exported {class} control module, paired with the frozen {} graph",
                        control.subject
                    ),
                ));
            }
        }
    }
    Ok(plans)
}

fn verify_retained(run: &Path) -> Result<(PathBuf, PathBuf, Value)> {
    let manifest_path = run.join("retained/manifest.json");
    let manifest: Value = serde_json::from_slice(&fs::read(&manifest_path).with_context(|| {
        format!(
            "Cannot read the retained manifest {}",
            manifest_path.display()
        )
    })?)
    .context("Parse the retained manifest")?;
    let contract = run.join("retained/contract.json");
    let contract_bytes = fs::read(&contract)
        .with_context(|| format!("Cannot read the retained contract {}", contract.display()))?;
    ensure!(
        manifest["contract"]["sha256"].as_str() == Some(sha256(&contract_bytes).as_str()),
        "The retained contract differs from its manifest digest"
    );
    for file in manifest["producer"]["files"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let relative = file["path"]
            .as_str()
            .context("A retained file has no path")?;
        safe_relative(Path::new(relative))?;
        let bytes = fs::read(run.join("retained/bundle").join(relative))
            .with_context(|| format!("Cannot read the retained producer file {relative}"))?;
        ensure!(
            file["sha256"].as_str() == Some(sha256(&bytes).as_str()),
            "The retained producer file {relative} differs from its manifest digest"
        );
    }
    let report_path = run.join("report.json");
    let previous: Value =
        serde_json::from_slice(&fs::read(&report_path).with_context(|| {
            format!("Cannot read the retained report {}", report_path.display())
        })?)
        .context("Parse the retained report")?;
    Ok((contract, run.join("retained/bundle/bundle.json"), previous))
}

pub fn run(options: Options) -> Result<bool> {
    ensure!(
        options.replay.is_some() != (options.contract.is_some() || options.bundle.is_some()),
        "Name either --replay or both --contract and --bundle"
    );
    let (contract_path, bundle_path, previous) = match &options.replay {
        Some(run) => {
            let (contract, bundle, previous) = verify_retained(run)?;
            (contract, bundle, Some(previous))
        }
        None => (
            options.contract.clone().context("Name --contract")?,
            options.bundle.clone().context("Name --bundle")?,
            None,
        ),
    };
    let contract_bytes = fs::read(&contract_path)
        .with_context(|| format!("Read the pilot contract at {}", contract_path.display()))?;
    let contract: Contract = serde_json::from_slice(&contract_bytes)
        .with_context(|| format!("Parse the pilot contract at {}", contract_path.display()))?;
    validate_contract(&contract)
        .with_context(|| format!("Validate the pilot contract at {}", contract_path.display()))?;
    let inputs = workload(&contract)?;
    let mut session = options.common.session()?;
    session.write("options.json", &options)?;
    fs::create_dir_all(session.root.join("retained"))?;
    fs::write(session.root.join("retained/contract.json"), &contract_bytes)?;
    let producer = Producer::open(&session, &bundle_path)?;
    let workload_values: Vec<[String; 2]> = inputs
        .iter()
        .map(|pair| [word(pair[0]), word(pair[1])])
        .collect();
    let workload_sha256 = sha256(serde_json::to_string(&workload_values)?.as_bytes());

    // Admission binds the producer bundle and every original graph before any candidate.
    let mut admission = bundle_reasons(&contract, &producer.bundle);
    let request: Value = serde_json::from_slice(producer.file(&producer.bundle.pair.request))
        .context("Parse the producer pair request")?;
    admission.extend(request_reasons(&contract, &request));
    let pair = &producer.bundle.pair;
    if let (Some(original), Some(rewritten)) = (
        producer.bundle.artifact(&pair.original),
        producer.bundle.artifact(&pair.rewritten),
    ) {
        for (side, module, artifact) in [
            ("source", &pair.source_module, original),
            ("target", &pair.target_module, rewritten),
        ] {
            if producer.digest(module) != producer.digest(&artifact.module) {
                admission.push(format!(
                    "The producer pair {side} module differs from the {} artifact module",
                    artifact.name
                ));
            }
        }
    }
    let mut subjects = Vec::new();
    for frozen in &contract.graphs {
        let Some(artifact) = producer.bundle.artifact(&frozen.name) else {
            admission.push(format!(
                "The producer bundle has no artifact for the frozen graph {}",
                frozen.name
            ));
            continue;
        };
        let bytes = producer.file(&artifact.graph);
        if let Some(reason) = frozen_graph_reason(frozen, bytes) {
            admission.push(reason);
            continue;
        }
        match Graph::parse(bytes) {
            Ok(graph) => {
                if let Some(reason) = source_boundary_reason(&frozen.name, &graph) {
                    admission.push(reason);
                    continue;
                }
                let reference = inputs.iter().map(|input| graph.evaluate(*input)).collect();
                subjects.push(Subject {
                    frozen: frozen.clone(),
                    artifact: artifact.clone(),
                    graph,
                    reference,
                });
            }
            Err(reason) => admission.push(format!(
                "The frozen {} graph is outside the admitted subset: {reason}",
                frozen.name
            )),
        }
    }

    // One frozen toolset serves every side, check, and lane submission.
    let mut identify = |explicit: Option<&Path>, name: &'static str| -> Result<Tool, String> {
        native::identify(&mut session, explicit, name)
            .map_err(|error| format!("{error:#}"))
            .and_then(|tool| {
                if tool.llvm_version.as_deref() == Some(contract.backend.llvm_version.as_str()) {
                    Ok(tool)
                } else {
                    Err(format!(
                        "The {name} binary at {} reports LLVM version {}, and the contract freezes {}",
                        tool.path.display(),
                        tool.llvm_version.as_deref().unwrap_or("nothing"),
                        contract.backend.llvm_version
                    ))
                }
            })
    };
    let toolset = Toolset {
        alive: identify(options.alive_tv.as_deref(), "alive-tv"),
        opt: identify(options.opt.as_deref(), "opt"),
        llc: identify(options.llc.as_deref(), "llc"),
        clang: identify(options.clang.as_deref(), "clang"),
    };
    let mut target = json!({"triple": contract.target.triple, "data_layout": contract.target.data_layout,
        "cpu": contract.target.cpu});
    let mut harness = None;
    if let Ok(clang) = &toolset.clang {
        let reported = native::reported_data_layout(&mut session, clang, &contract.target.triple)?;
        target["reported_data_layout"] = json!(reported.as_ref().ok());
        target["data_layout_confirmed"] =
            json!(reported.as_ref().ok() == Some(&contract.target.data_layout));
        match &reported {
            Ok(layout) if *layout != contract.target.data_layout => admission.push(format!(
                "The pinned Clang reports data layout {layout} for {}, and the contract freezes {}",
                contract.target.triple, contract.target.data_layout
            )),
            Ok(_) => {}
            Err(error) => target["probe_error"] = json!(error),
        }
        match native::build_harness(&mut session, clang, &settings(&contract), &inputs)? {
            Ok(built) => harness = Some(built),
            Err(check) => target["harness_error"] = json!(check),
        }
    }
    let harness_report = harness
        .as_ref()
        .map(|harness| json!({"source": harness.source, "object": harness.artifact}));
    let context = Pilot {
        contract: &contract,
        inputs,
        workload_sha256: workload_sha256.clone(),
        toolset,
        harness,
        timeout_ms: options.common.timeout_ms,
        min_free_mib: options.common.min_free_mib,
    };

    let mut subject_reports = Vec::new();
    let mut candidates = Vec::new();
    let mut admission_controls = Vec::new();
    if admission.is_empty() {
        for subject in &subjects {
            subject_reports.push(evaluate_subject(
                &mut session,
                &context,
                &producer,
                subject,
            )?);
        }
        let retained_request = session.root.join("retained/bundle").join(&pair.request);
        for plan in plans(&contract, &producer, &subjects, &retained_request)? {
            let index = subjects
                .iter()
                .position(|subject| subject.frozen.name == plan.subject)
                .context("A plan names no subject")?;
            candidates.push(evaluate_candidate(
                &mut session,
                &context,
                &producer,
                &subjects[index],
                &subject_reports[index],
                plan,
            )?);
        }
        for control in contract.controls.iter().filter(|control| {
            matches!(control.kind, ControlKind::Bundle | ControlKind::FrozenGraph)
        }) {
            admission_controls.push(admission_control(&contract, &producer, control));
        }
    }

    let tools_missing: Vec<String> = [
        ("alive-tv", &context.toolset.alive),
        ("opt", &context.toolset.opt),
        ("llc", &context.toolset.llc),
        ("clang", &context.toolset.clang),
    ]
    .into_iter()
    .filter_map(|(name, tool)| tool.as_ref().err().map(|error| format!("{name}: {error}")))
    .collect();
    let controls_unmet: Vec<String> = candidates
        .iter()
        .filter(|candidate| {
            candidate
                .control_result
                .as_ref()
                .is_some_and(|result| result["met"] == false)
        })
        .map(|candidate| candidate.name.clone())
        .chain(
            admission_controls
                .iter()
                .filter(|control| control["met"] == false)
                .map(|control| format!("control-{}", control["name"].as_str().unwrap_or(""))),
        )
        .collect();
    let decision = decide(&contract, &candidates);
    let producers: Vec<&CandidateReport> = candidates
        .iter()
        .filter(|candidate| candidate.kind == "producer")
        .collect();
    let identities_eligible = candidates
        .iter()
        .filter(|candidate| candidate.kind == "identity")
        .all(|candidate| candidate.eligible);
    let producer_refuted = producers.iter().any(|candidate| {
        candidate
            .edges
            .iter()
            .any(|edge| edge.status == Status::Refuted)
    });
    let producer_timeout = producers.iter().any(|candidate| {
        candidate
            .edges
            .iter()
            .any(|edge| edge.status == Status::Timeout || edge.semantic.status == Status::Timeout)
    });
    let complete = !producers.is_empty()
        && producers.iter().all(|candidate| candidate.eligible)
        && identities_eligible;

    let attempted = candidates.len();
    let mut refused_by: BTreeMap<String, usize> = BTreeMap::new();
    for candidate in candidates.iter().filter(|candidate| !candidate.eligible) {
        let all: BTreeSet<&str> = candidate
            .edges
            .iter()
            .filter(|edge| {
                context
                    .contract
                    .policy
                    .requirements
                    .get(edge.edge)
                    .is_some_and(|required| !satisfies(edge.status, *required))
            })
            .map(|edge| edge.edge)
            .collect();
        for edge in all {
            *refused_by.entry(edge.to_owned()).or_default() += 1;
        }
    }
    let controls_met = candidates
        .iter()
        .filter(|candidate| {
            candidate
                .control_result
                .as_ref()
                .is_some_and(|result| result["met"] == true)
        })
        .count()
        + admission_controls
            .iter()
            .filter(|control| control["met"] == true)
            .count();
    let total = |field: &str| -> f64 {
        let side = |build: Option<&SideBuild>| -> f64 {
            build
                .and_then(|build| build.costs_ms.as_object())
                .map_or(0.0, |costs| {
                    costs
                        .iter()
                        .filter(|(name, _)| name.contains(field))
                        .filter_map(|(_, value)| value.as_f64())
                        .sum()
                })
        };
        subject_reports
            .iter()
            .map(|subject| side(subject.build.as_ref()))
            .chain(
                candidates
                    .iter()
                    .map(|candidate| side(candidate.build.as_ref())),
            )
            .sum()
    };
    let checking: f64 = candidates
        .iter()
        .map(|candidate| {
            candidate.costs_ms["certificate_replay"]
                .as_f64()
                .unwrap_or(0.0)
                + candidate.costs_ms["llvm_pair_lane"].as_f64().unwrap_or(0.0)
                + candidate.costs_ms["pair_alive2"].as_f64().unwrap_or(0.0)
        })
        .sum::<f64>()
        + total("alive2");
    let costs = json!({
        "proposal_ms": null,
        "proposal_detail": "The producer bundle records no proposal, emission, or validation cost.",
        "checking_ms": checking,
        "optimizer_ms": total("opt"),
        "code_generation_ms": total("llc"),
        "link_ms": total("link"),
        "execution_ms": total("execute"),
        "scope": "Every subject and every attempted candidate, including refused candidates and controls. Process times include process launch.",
    });
    let coverage = json!({
        "subjects": subject_reports.len(),
        "attempted_candidates": attempted,
        "eligible_candidates": candidates.iter().filter(|candidate| candidate.eligible).count(),
        "nonidentity": {"attempted": producers.len(), "eligible": producers.iter().filter(|candidate| candidate.eligible).count()},
        "controls": {"declared": contract.controls.len(), "met": controls_met},
        "refused_by_edge": refused_by,
    });
    let stage_report: Vec<Value> = producers
        .iter()
        .map(|candidate| {
            let subject = subject_reports
                .iter()
                .find(|subject| subject.name == candidate.subject);
            let mut ordered: Vec<&Edge> = subject
                .into_iter()
                .flat_map(|subject| subject.edges.iter())
                .chain(&candidate.edges)
                .collect();
            ordered.sort_by_key(|edge| {
                (
                    EDGES.iter().position(|name| *name == edge.edge),
                    edge.side != "baseline",
                )
            });
            let stages: Vec<Value> = ordered
                .into_iter()
                .map(|edge| {
                    json!({"stage": edge.edge, "side": edge.side, "status": edge.status,
                    "semantic": edge.semantic.status, "concrete": edge.concrete.status,
                    "method": edge.semantic.method, "detail": edge.semantic.detail,
                    "concrete_detail": edge.concrete.detail})
                })
                .collect();
            json!({"candidate": candidate.name, "original": producer.bundle.pair.original,
                "rewritten": producer.bundle.pair.rewritten, "eligible": candidate.eligible,
                "stages": stages, "comparison": candidate.comparison})
        })
        .collect();

    let claims = claims(&subject_reports, &candidates);
    let mut identities = identities(&subject_reports, &candidates);
    if let Some(harness) = &context.harness {
        for (artifact, identity) in [
            ("harness-source", &harness.source),
            ("harness-object", &harness.artifact),
        ] {
            identities
                .push(json!({"owner": "run", "artifact": artifact, "sha256": identity.sha256}));
        }
    }
    let mut report = json!({
        "schema": SCHEMA,
        "kind": REPORT_KIND,
        "profile": PROFILE,
        "outcome": Outcome::Pass,
        "detail": "",
        "contract": {"name": contract.name, "path": "retained/contract.json",
            "sha256": sha256(&contract_bytes), "policy": contract.policy, "source": contract_path},
        "producer": {"bundle": "retained/bundle/bundle.json", "bundle_sha256": producer.bundle_sha256,
            "source": producer.source, "schema": producer.bundle.schema, "profile": producer.bundle.profile,
            "identity_scheme": producer.bundle.identity_scheme, "revisions": producer.bundle.revisions,
            "stages": producer.bundle.stages,
            "identity_note": "The producer identities use its own logical scheme. Compiler-lab cannot recompute them, so it binds every consumed file by SHA-256."},
        "admission": admission,
        "tools": context.toolset.report(),
        "pins": serde_json::from_str::<Value>(PINS)?,
        "target": target,
        "workload": {"inputs": workload_values, "sha256": workload_sha256,
            "boundary_pairs": 16, "interior_pairs": contract.workload.interior_pairs.len()},
        "measurement": {"protocol": native::PROTOCOL, "clock": "CLOCK_MONOTONIC_RAW",
            "warmups": contract.measurement.warmups, "samples": contract.measurement.samples,
            "repetitions": contract.measurement.repetitions, "harness": harness_report,
            "timed_region": "One clock pair surrounds the repeated calls over the whole workload. Value output occurs outside the timed region."},
        "subjects": subject_reports,
        "candidates": candidates,
        "admission_controls": admission_controls,
        "stage_report": stage_report,
        "claims": claims,
        "identities": identities,
        "coverage": coverage,
        "costs_ms": costs,
        "decision": decision,
        "trust_boundaries": TRUST,
        "producer_gaps": [
            "The producer identities are not cryptographic, so a consumer cannot recompute the certificate endpoint bindings. Compiler-lab binds the endpoint graphs by SHA-256 and replays the certificate.",
            "The bundle records no proposal, emission, or validation cost.",
            "The bundle exports one nonidentity candidate and no chained certificate candidate.",
            "Producer verdicts are exporter-authored fields without retained checker process records.",
        ],
    });
    let mut differences = Vec::new();
    if let Some(previous) = &previous {
        differences = replay_differences(previous, &report);
        report["replay_of"] = json!(options.replay);
        report["replay"] = json!({"matches": differences.is_empty(), "differences": differences,
            "scope": "The replay reads only retained files, reruns every check and build, and compares claim statuses, eligibility, control results, artifact identities, and the decision. Timing samples are fresh measurements."});
    }
    let (outcome, detail) = if !report["admission"].as_array().is_none_or(Vec::is_empty) {
        (
            Outcome::Unsupported,
            format!(
                "The pilot refused the producer bundle: {}",
                report["admission"][0].as_str().unwrap_or("")
            ),
        )
    } else if !differences.is_empty() {
        (
            Outcome::Fail,
            format!(
                "The replay did not reconstruct the retained run: {}",
                differences[0]
            ),
        )
    } else if !tools_missing.is_empty() {
        (
            Outcome::Unavailable,
            format!(
                "The pilot needs the pinned tools: {}",
                tools_missing.join("; ")
            ),
        )
    } else if !controls_unmet.is_empty() {
        (
            Outcome::Fail,
            format!(
                "The controls {} did not meet their declared outcomes",
                controls_unmet.join(", ")
            ),
        )
    } else if producer_refuted {
        (
            Outcome::Fail,
            "A producer candidate edge is refuted".to_owned(),
        )
    } else if producer_timeout {
        (
            Outcome::Timeout,
            "A producer candidate check reached its timeout".to_owned(),
        )
    } else if !complete {
        (
            Outcome::Unverified,
            "A producer or identity candidate is not eligible under the policy".to_owned(),
        )
    } else {
        (
            Outcome::Pass,
            format!(
                "Every control met its declared outcome, and the eligible candidates carry complete evidence. The decision is {}",
                report["decision"]["recommendation"].as_str().unwrap_or("")
            ),
        )
    };
    report["outcome"] = json!(outcome);
    report["detail"] = json!(sentence(detail));
    session.write(
        "retained/manifest.json",
        &json!({"contract": {"path": "retained/contract.json", "sha256": sha256(&contract_bytes)},
            "producer": producer.manifest()}),
    )?;
    session.finish(&report, outcome == Outcome::Pass)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTRACT: &str = include_str!("optimization_pilot/noble-i64.json");

    fn fixture(relative: &str) -> Vec<u8> {
        fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/optimization-pilot/noble")
                .join(relative),
        )
        .unwrap()
    }

    fn contract() -> Contract {
        serde_json::from_str(CONTRACT).unwrap()
    }

    fn producer() -> Producer {
        let raw: Value = serde_json::from_slice(&fixture("bundle.json")).unwrap();
        let bundle: Bundle = serde_json::from_value(raw.clone()).unwrap();
        let mut files = BTreeMap::new();
        let mut names = vec![
            bundle.pair.certificate.clone(),
            bundle.pair.request.clone(),
            bundle.pair.source_module.clone(),
            bundle.pair.target_module.clone(),
        ];
        for artifact in &bundle.artifacts {
            names.extend([artifact.graph.clone(), artifact.module.clone()]);
        }
        names.extend(bundle.controls.iter().map(|control| control.path.clone()));
        for name in names {
            files.insert(name.clone(), fixture(&name));
        }
        Producer {
            source: PathBuf::from("bundle.json"),
            root: PathBuf::new(),
            retained: PathBuf::new(),
            bundle_sha256: String::new(),
            raw,
            bundle,
            files,
        }
    }

    fn check(status: Status) -> Check {
        Check::new(status, "test", "detail")
    }

    fn edge(name: &'static str, side: &'static str, semantic: Status, concrete: Status) -> Edge {
        Edge::new(
            name,
            side,
            "relation",
            "a",
            "b",
            check(semantic),
            check(concrete),
        )
    }

    #[test]
    fn the_contract_fixture_freezes_the_standard_boundary_pairs_first() {
        let contract = contract();
        validate_contract(&contract).unwrap();
        let inputs = workload(&contract).unwrap();
        assert_eq!(inputs[..16], boundary_pairs()[..]);
        assert_eq!(inputs.len(), 16 + contract.workload.interior_pairs.len());
        assert_eq!(contract.controls.len(), 20);
        let producer = producer();
        for frozen in &contract.graphs {
            let artifact = producer.bundle.artifact(&frozen.name).unwrap();
            assert_eq!(
                frozen_graph_reason(frozen, producer.file(&artifact.graph)),
                None
            );
            let graph = Graph::parse(producer.file(&artifact.graph)).unwrap();
            assert_eq!(source_boundary_reason(&frozen.name, &graph), None);
        }
    }

    #[test]
    fn a_graph_from_a_source_program_needs_a_source_edge() {
        let producer = producer();
        for kind in ["extracted", "captured", "authored-nickel"] {
            let text = String::from_utf8(producer.file("artifacts/foldable.graph").to_vec())
                .unwrap()
                .replacen("subject authored ", &format!("subject {kind} "), 1);
            let graph = Graph::parse(text.as_bytes()).unwrap();
            let reason = source_boundary_reason("foldable", &graph).expect(kind);
            assert!(
                reason.contains(kind) && reason.contains("source-to-graph"),
                "{reason}"
            );
        }
    }

    #[test]
    fn inconsistent_contract_terms_refuse_before_any_run() {
        for (pointer, value, expected) in [
            (
                "/policy/requirements/llvm-pair",
                json!("refuted"),
                "can require",
            ),
            (
                "/policy/requirements/machine-proof",
                json!("semantic-validation"),
                "unknown edge",
            ),
            ("/controls/0/replace", Value::Null, "lacks the fields"),
            ("/controls/1/name", json!("changed-arithmetic"), "repeats"),
            (
                "/controls/0/expect/statuses/llvm-pair.native",
                json!("refuted"),
                "unknown status key",
            ),
            ("/graphs/0/sha256", json!("ABC"), "lowercase SHA-256"),
            (
                "/interface/poison_policy",
                json!("preserve-symbolic"),
                "poison",
            ),
            ("/measurement/samples", json!(0), "at least one sample"),
            ("/profile", json!("optimization-pilot-v2"), "profile"),
        ] {
            let mut raw: Value = serde_json::from_str(CONTRACT).unwrap();
            let (parent, field) = pointer.rsplit_once('/').unwrap();
            raw.pointer_mut(parent).unwrap()[field] = value;
            let error = serde_json::from_value::<Contract>(raw)
                .map_err(anyhow::Error::from)
                .and_then(|contract| validate_contract(&contract));
            let message = format!("{:#}", error.expect_err(pointer));
            assert!(message.contains(expected), "{pointer}: {message}");
        }
        let mut changed = contract();
        changed.workload.boundary_words[2] = "0x7FFFFFFFFFFFFFFF".to_owned();
        let error = workload(&changed).unwrap_err();
        assert!(format!("{error:#}").contains("16 standard"), "{error:#}");
    }

    #[test]
    fn no_check_hides_a_refutation_or_inherits_another_class() {
        use Status::*;
        assert_eq!(
            summarize(SemanticValidation, ConcreteAgreement),
            SemanticValidation
        );
        assert_eq!(summarize(SemanticValidation, Refuted), Refuted);
        assert_eq!(summarize(Refuted, ConcreteAgreement), Refuted);
        assert_eq!(summarize(Timeout, ConcreteAgreement), ConcreteAgreement);
        assert_eq!(summarize(Timeout, Unknown), Timeout);
        assert_eq!(summarize(Unsupported, NotRun), Unsupported);
        assert_eq!(summarize(NotRun, Unsupported), Unsupported);
        assert_eq!(summarize(NotRun, NotRun), NotRun);
    }

    #[test]
    fn the_policy_refuses_a_missing_edge_even_when_samples_agree() {
        let policy = contract().policy;
        let complete = [
            edge(
                "graph-rewrite",
                "pair",
                Status::SemanticValidation,
                Status::ConcreteAgreement,
            ),
            edge(
                "graph-to-llvm-lowering",
                "candidate",
                Status::SemanticValidation,
                Status::ConcreteAgreement,
            ),
            edge(
                "llvm-pair",
                "pair",
                Status::SemanticValidation,
                Status::ConcreteAgreement,
            ),
            edge(
                "llvm-optimisation",
                "candidate",
                Status::SemanticValidation,
                Status::ConcreteAgreement,
            ),
            edge(
                "native-artifact",
                "candidate",
                Status::NotRun,
                Status::ConcreteAgreement,
            ),
        ];
        let all: Vec<&Edge> = complete.iter().collect();
        assert_eq!(eligibility(&policy, &all), (true, Vec::new()));
        for (index, semantic) in [
            (1, Status::Unknown),
            (2, Status::NotRun),
            (2, Status::Timeout),
            (3, Status::Unsupported),
        ] {
            let mut edges = complete.clone();
            edges[index] = edge(
                edges[index].edge,
                edges[index].side,
                semantic,
                Status::ConcreteAgreement,
            );
            let all: Vec<&Edge> = edges.iter().collect();
            let (eligible, reasons) = eligibility(&policy, &all);
            assert!(!eligible, "{semantic:?}");
            assert!(
                reasons[0].contains(edges[index].edge) && reasons[0].contains("concrete-agreement"),
                "{reasons:?}"
            );
        }
        let missing: Vec<&Edge> = complete
            .iter()
            .filter(|edge| edge.edge != "llvm-pair")
            .collect();
        let (eligible, reasons) = eligibility(&policy, &missing);
        assert!(!eligible);
        assert!(
            reasons
                .iter()
                .any(|reason| reason.contains("llvm-pair edge is missing")),
            "{reasons:?}"
        );
        let mut refuted = complete.clone();
        refuted[4] = edge(
            "native-artifact",
            "candidate",
            Status::NotRun,
            Status::Refuted,
        );
        let all: Vec<&Edge> = refuted.iter().collect();
        assert!(!eligibility(&policy, &all).0);
    }

    #[test]
    fn bundle_admission_names_stale_revisions_targets_and_pairs() {
        let contract = contract();
        let producer = producer();
        assert_eq!(
            bundle_reasons(&contract, &producer.bundle),
            Vec::<String>::new()
        );
        for (pointer, value, expected) in [
            (
                "/revisions/semantic",
                json!("ngraph-sem/1"),
                "semantic revision ngraph-sem/1",
            ),
            (
                "/revisions/rewrite_certificate",
                json!("ngraph-cert/2"),
                "rewrite_certificate revision",
            ),
            (
                "/schema",
                json!("noble-llvm-lowering-bundle/v2"),
                "bundle schema",
            ),
            (
                "/target/triple",
                json!("aarch64-unknown-linux-gnu"),
                "target triple",
            ),
            ("/target/data_layout", json!("e"), "data layout"),
            ("/target/parameters/1", json!("i64 %a1"), "parameters"),
            ("/target/flags", json!(["nsw"]), "instruction flags"),
            (
                "/pair/direction",
                json!("source-to-target"),
                "both directions",
            ),
            (
                "/pair/rewritten",
                json!("negative"),
                "no rewritten artifact",
            ),
        ] {
            let mut raw = producer.raw.clone();
            *raw.pointer_mut(pointer).unwrap() = value;
            let bundle: Bundle = serde_json::from_value(raw).unwrap();
            let reasons = bundle_reasons(&contract, &bundle);
            assert!(
                reasons.iter().any(|reason| reason.contains(expected)),
                "{pointer}: {reasons:?}"
            );
        }
    }

    #[test]
    fn the_pair_request_and_modules_must_match_the_frozen_interface() {
        let contract = contract();
        let producer = producer();
        let request: Value = serde_json::from_slice(producer.file("request.json")).unwrap();
        assert_eq!(request_reasons(&contract, &request), Vec::<String>::new());
        for (pointer, value) in [
            ("/relation", json!("refinement")),
            ("/poison_policy", json!("preserve-symbolic")),
            ("/permitted_externals", json!(["llvm.trap"])),
            ("/target_module/triple", json!("aarch64-unknown-linux-gnu")),
            ("/source_module/entry", json!("other")),
        ] {
            let mut changed = request.clone();
            *changed.pointer_mut(pointer).unwrap() = value;
            let reasons = request_reasons(&contract, &changed);
            assert!(
                reasons.iter().any(|reason| reason.contains(pointer)),
                "{pointer}: {reasons:?}"
            );
        }
        let module = producer.file("artifacts/wrapping.ll");
        assert_eq!(module_reasons(&contract, module), Vec::<String>::new());
        for control in [
            "controls/wrapping-triple-changed.ll",
            "controls/wrapping-datalayout-changed.ll",
            "controls/wrapping-attribute-dropped.ll",
            "controls/wrapping-convention-named.ll",
        ] {
            assert_eq!(
                module_reasons(&contract, producer.file(control)).len(),
                1,
                "{control}"
            );
        }
        let duplicated = [module, b"target triple = \"x86_64-unknown-linux-gnu\"\n"].concat();
        assert_eq!(module_reasons(&contract, &duplicated).len(), 1);
        assert!(
            module_reasons(&contract, b"\xff").contains(&"The module text is not UTF-8".to_owned())
        );
    }

    #[test]
    fn a_consumed_lowering_claim_binds_exact_graph_and_module_bytes() {
        let producer = producer();
        let digest = |path: &str| producer.digest(path);
        let accepted = lowering_claim(
            &producer,
            &digest("artifacts/foldable.graph"),
            &digest("artifacts/foldable.ll"),
        );
        assert_eq!(accepted.status, Status::SemanticValidation);
        let refused = lowering_claim(
            &producer,
            &digest("artifacts/foldable.graph"),
            &digest("controls/foldable-artifact-substituted.ll"),
        );
        assert_eq!(refused.status, Status::Unknown);
        assert!(refused.detail.contains("L-NODEMAP"), "{}", refused.detail);
        let crossed = lowering_claim(
            &producer,
            &digest("artifacts/negative.graph"),
            &digest("artifacts/foldable.ll"),
        );
        assert_eq!(crossed.status, Status::Unknown);
        assert!(
            crossed.detail.contains("No producer lowering validation"),
            "{}",
            crossed.detail
        );
        let mut unproved = producer;
        unproved
            .bundle
            .stages
            .retain(|stage| stage.stage != "semantic-validation");
        let digest = |path: &str| unproved.digest(path);
        let claim = lowering_claim(
            &unproved,
            &digest("artifacts/foldable.graph"),
            &digest("artifacts/foldable.ll"),
        );
        assert_eq!(claim.status, Status::Unknown);
    }

    fn run(status: Status, witness: Option<&str>) -> AliveRun {
        AliveRun {
            direction: "source-to-target".to_owned(),
            command: "test".to_owned(),
            status,
            classification: String::new(),
            detail: String::new(),
            elapsed_ms: 1,
            counterexample: None,
            witness: witness.map(|outcome| json!({"outcome": outcome})),
        }
    }

    #[test]
    fn equivalence_needs_a_proof_in_both_directions() {
        use Status::*;
        assert_eq!(
            equivalence(&[run(SemanticValidation, None), run(SemanticValidation, None)]),
            SemanticValidation
        );
        assert_eq!(
            equivalence(&[run(SemanticValidation, None)]),
            SemanticValidation
        );
        assert_eq!(equivalence(&[]), Unknown);
        assert_eq!(
            equivalence(&[run(SemanticValidation, None), run(Timeout, None)]),
            Timeout
        );
        assert_eq!(
            equivalence(&[run(Unknown, None), run(Unsupported, None)]),
            Unsupported
        );
        let refuted = [
            run(SemanticValidation, None),
            run(Refuted, Some("not-reproduced")),
        ];
        assert_eq!(equivalence(&refuted), Refuted);
        assert_eq!(witness(&refuted).as_deref(), Some("not-reproduced"));
    }

    #[test]
    fn lane_outcomes_keep_their_concrete_classes() {
        let submission = |outcome: Option<&str>| LaneSubmission {
            report: "llvm-pair/report.json".to_owned(),
            outcome: outcome.map(str::to_owned),
            detail: Some("detail".to_owned()),
            binding_sha256: None,
            samples: 16,
            tool: None,
            elapsed_ms: 1,
        };
        for (outcome, expected) in [
            (Some("unverified"), Status::ConcreteAgreement),
            (Some("fail"), Status::Refuted),
            (Some("unsupported"), Status::Unsupported),
            (Some("timeout"), Status::Timeout),
            (Some("harness_error"), Status::Unknown),
            (Some("pass"), Status::Unknown),
            (None, Status::Unknown),
        ] {
            assert_eq!(
                lane_check(&submission(outcome), None).status,
                expected,
                "{outcome:?}"
            );
        }
        let agreement = lane_check(&submission(Some("unverified")), None);
        assert!(
            agreement.detail.contains("16 standard boundary"),
            "{}",
            agreement.detail
        );
    }

    #[test]
    fn control_expectations_compare_each_named_status() {
        let edges = [
            edge(
                "graph-rewrite",
                "pair",
                Status::Unknown,
                Status::ConcreteAgreement,
            ),
            edge(
                "llvm-pair",
                "pair",
                Status::Refuted,
                Status::ConcreteAgreement,
            ),
        ];
        let expect = Expectation {
            eligible: Some(false),
            admission: None,
            statuses: BTreeMap::from([
                ("graph-rewrite".to_owned(), Status::ConcreteAgreement),
                ("graph-rewrite.semantic".to_owned(), Status::Unknown),
                ("llvm-pair.concrete".to_owned(), Status::ConcreteAgreement),
                ("llvm-pair".to_owned(), Status::Refuted),
            ]),
            witness: Some("reproduced".to_owned()),
        };
        assert_eq!(
            mismatches(&expect, false, &edges, Some("reproduced"), &[]),
            Vec::<String>::new()
        );
        assert_eq!(
            mismatches(&expect, true, &edges, Some("reproduced"), &[]).len(),
            1
        );
        assert_eq!(
            mismatches(&expect, false, &edges, Some("not-reproduced"), &[]).len(),
            1
        );
        assert_eq!(
            mismatches(&expect, false, &edges[..1], Some("reproduced"), &[]).len(),
            2
        );
        let admission = Expectation {
            admission: Some("semantic revision".to_owned()),
            ..Expectation::default()
        };
        assert!(
            mismatches(
                &admission,
                false,
                &[],
                None,
                &["The bundle names semantic revision x".to_owned()]
            )
            .is_empty()
        );
        assert_eq!(mismatches(&admission, false, &[], None, &[]).len(), 1);
    }

    fn side(settings: &str, code: &str, samples: [f64; 2]) -> SideBuild {
        SideBuild {
            module_sha256: String::new(),
            observation: native::Observed::default(),
            optimized: None,
            optimisation_check: None,
            artifact_object: None,
            machine_code: Some(native::MachineCode {
                sha256: code.to_owned(),
                bytes: 9,
                hex: String::new(),
                section: ".text".to_owned(),
                relocations: 0,
            }),
            artifact: native::Observed {
                per_call_ns: Some(
                    json!({"minimum": samples[0], "median": (samples[0] + samples[1]) / 2.0, "maximum": samples[1]}),
                ),
                ..native::Observed::default()
            },
            settings_sha256: settings.to_owned(),
            costs_ms: Value::Null,
            stops: Vec::new(),
        }
    }

    #[test]
    fn identical_code_and_overlapping_samples_are_no_speedup() {
        let base = side("key", "code", [2.0, 3.0]);
        for (candidate, expected) in [
            (side("key", "code", [0.5, 0.6]), "identical-machine-code"),
            (side("key", "other", [0.5, 1.9]), "faster-in-every-sample"),
            (side("key", "other", [3.1, 4.0]), "slower-in-every-sample"),
            (side("key", "other", [1.0, 2.5]), "overlapping"),
            (side("changed", "other", [0.5, 0.6]), "incomparable"),
        ] {
            let comparison = compare(Some(&base), Some(&candidate), None, &[]);
            assert_eq!(comparison["kernel"], expected, "{comparison}");
        }
        assert_eq!(
            compare(Some(&base), None, None, &[])["kernel"],
            "not-measured"
        );

        let contract = contract();
        let candidate =
            |name: &str, kind: &'static str, eligible: bool, kernel: &str| CandidateReport {
                name: name.to_owned(),
                subject: "foldable".to_owned(),
                kind,
                origin: String::new(),
                control: None,
                artifacts: BTreeMap::new(),
                admission: Vec::new(),
                certificate_replay: Value::Null,
                producer_rewrite_claim: Value::Null,
                lane: None,
                pair_checks: Vec::new(),
                build: None,
                edges: Vec::new(),
                eligible,
                eligibility: Vec::new(),
                comparison: json!({"kernel": kernel}),
                costs_ms: Value::Null,
                control_result: None,
            };
        for (candidates, expected) in [
            (
                vec![candidate("p", "producer", true, "identical-machine-code")],
                "stop",
            ),
            (
                vec![candidate("p", "producer", true, "overlapping")],
                "stop",
            ),
            (
                vec![candidate("p", "producer", false, "faster-in-every-sample")],
                "stop",
            ),
            (
                vec![candidate("i", "identity", true, "faster-in-every-sample")],
                "stop",
            ),
            (
                vec![candidate("p", "producer", true, "faster-in-every-sample")],
                "continue",
            ),
        ] {
            assert_eq!(
                decide(&contract, &candidates)["recommendation"],
                expected,
                "{expected}"
            );
        }
    }

    #[test]
    fn a_replay_names_every_changed_claim_identity_and_decision() {
        let report = json!({
            "claims": [{"owner": "candidate/x", "edge": "llvm-pair", "side": "pair", "status": "semantic-validation"}],
            "identities": [{"owner": "candidate/x", "artifact": "machine-code", "sha256": "a"}],
            "admission_controls": [{"name": "stale", "met": true}],
            "admission": [],
            "decision": {"recommendation": "stop"},
        });
        assert_eq!(
            replay_differences(&report, &report.clone()),
            Vec::<String>::new()
        );
        for (pointer, value, expected) in [
            (
                "/claims/0/status",
                json!("timeout"),
                "changed the claims entry candidate/x llvm-pair pair",
            ),
            (
                "/identities/0/sha256",
                json!("b"),
                "changed the identities entry candidate/x machine-code",
            ),
            (
                "/admission_controls/0/met",
                json!(false),
                "admission_controls entry stale",
            ),
            (
                "/decision/recommendation",
                json!("continue"),
                "/decision/recommendation",
            ),
            (
                "/claims/0/owner",
                json!("candidate/y"),
                "has no claims entry candidate/x",
            ),
        ] {
            let mut changed = report.clone();
            *changed.pointer_mut(pointer).unwrap() = value;
            let differences = replay_differences(&report, &changed);
            assert!(
                differences
                    .iter()
                    .any(|difference| difference.contains(expected)),
                "{pointer}: {differences:?}"
            );
        }
    }

    #[test]
    fn admission_controls_mutate_only_their_copy() {
        let contract = contract();
        let producer = producer();
        for control in contract.controls.iter().filter(|control| {
            matches!(control.kind, ControlKind::Bundle | ControlKind::FrozenGraph)
        }) {
            let result = admission_control(&contract, &producer, control);
            assert_eq!(result["met"], true, "{result}");
        }
        assert_eq!(
            bundle_reasons(&contract, &producer.bundle),
            Vec::<String>::new()
        );
        let mut wrong = contract.controls[17].clone();
        wrong.expect.admission = Some("target triple".to_owned());
        assert_eq!(
            admission_control(&contract, &producer, &wrong)["met"],
            false
        );
    }

    #[test]
    fn every_declared_candidate_control_has_a_plan() {
        let contract = contract();
        let producer = producer();
        let subjects: Vec<Subject> = contract
            .graphs
            .iter()
            .map(|frozen| {
                let artifact = producer.bundle.artifact(&frozen.name).unwrap().clone();
                let graph = Graph::parse(producer.file(&artifact.graph)).unwrap();
                Subject {
                    frozen: frozen.clone(),
                    artifact,
                    graph,
                    reference: Vec::new(),
                }
            })
            .collect();
        let plans = plans(&contract, &producer, &subjects, Path::new("request.json")).unwrap();
        let candidate_controls = contract
            .controls
            .iter()
            .filter(|control| {
                !matches!(control.kind, ControlKind::Bundle | ControlKind::FrozenGraph)
            })
            .count();
        assert_eq!(plans.len(), subjects.len() + 1 + candidate_controls);
        let producer_plan = plans.iter().find(|plan| plan.kind == "producer").unwrap();
        assert_eq!(
            producer_plan.request.as_deref(),
            Some(Path::new("request.json"))
        );
        assert_eq!(
            sha256(&producer_plan.module.1),
            producer.digest("pair/target.ll")
        );
        let identity = plans
            .iter()
            .find(|plan| plan.name == "foldable-identity")
            .unwrap();
        let certificate: Value = serde_json::from_slice(&identity.certificate.1).unwrap();
        assert_eq!(certificate["left"], certificate["right"]);
        assert_eq!(certificate["steps"], json!([]));
        let changed = plans
            .iter()
            .find(|plan| plan.name == "control-changed-arithmetic")
            .unwrap();
        assert_ne!(changed.module.1, producer_plan.module.1);
        assert_eq!(changed.graph.1, producer_plan.graph.1);
        let withheld = plans
            .iter()
            .find(|plan| plan.name == "control-withheld-llvm-relation")
            .unwrap();
        assert!(withheld.withhold);
        let mut absent = contract.clone();
        absent.controls[0].replace = Some(["absent text".to_owned(), "x".to_owned()]);
        let error = plans_error(&absent, &producer, &subjects);
        assert!(error.contains("exactly once"), "{error}");
    }

    fn plans_error(contract: &Contract, producer: &Producer, subjects: &[Subject]) -> String {
        match plans(contract, producer, subjects, Path::new("request.json")) {
            Ok(_) => String::new(),
            Err(error) => format!("{error:#}"),
        }
    }
}
