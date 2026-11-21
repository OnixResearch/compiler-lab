//! Versioned hardware contracts and evidence admission.
//!
//! The envelope keeps a caller-owned contract apart from supplied evidence.
//! This command validates records and decides admission.
//! It never executes a simulator, solver, checker, or device.
//! Every report states that trust boundary.

use super::{CommonOptions, Outcome};
use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub const SCHEMA: u32 = 1;
/// Version of the frozen manifest binding.
///
/// Version 2 binds the complete required assertion collection.
/// Version 3 also admits only a complete expected inventory.
/// A receipt that names an earlier version is never admitted.
pub const BINDING_VERSION: u32 = 3;
pub const MANIFEST_KIND: &str = "compiler-lab-hardware-manifest";
pub const RECEIPT_KIND: &str = "compiler-lab-hardware-receipt";
pub const EVIDENCE_PROFILE: &str = "hardware-evidence-v1";
pub const COMBINATIONAL_PROFILE: &str = "combinational-bitvector-v1";
pub const TENSOR_PROFILE: &str = "i32-tensor-device-v1";

const TRUST: &str = concat!(
    "The manifest and receipt are supplied records. ",
    "This command did not execute a simulator, solver, checker, device, or measurement flow. ",
    "A device identity in a receipt is not remote attestation."
);

#[derive(Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Hardware manifest JSON.
    #[arg(long)]
    pub manifest: PathBuf,
    /// Hardware receipt JSON. Omit for inspection only.
    #[arg(long)]
    pub receipt: Option<PathBuf>,
    /// Evidence claims that admission needs. The default comes from the manifest policy.
    #[arg(long, value_delimiter = ',')]
    pub require: Vec<ClaimId>,
    /// Admit only a receipt that declares a fresh checker route.
    #[arg(long)]
    pub require_fresh: bool,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, clap::ValueEnum,
)]
#[serde(rename_all = "kebab-case")]
pub enum ClaimId {
    SimulationAgreement,
    BoundedChecking,
    SolverEquivalence,
    InductiveProof,
    KernelCheckedProof,
    PhysicalDeviceConformance,
    ImplementationMeasurement,
}

impl ClaimId {
    fn label(self) -> &'static str {
        match self {
            Self::SimulationAgreement => "simulation-agreement",
            Self::BoundedChecking => "bounded-checking",
            Self::SolverEquivalence => "solver-equivalence",
            Self::InductiveProof => "inductive-proof",
            Self::KernelCheckedProof => "kernel-checked-proof",
            Self::PhysicalDeviceConformance => "physical-device-conformance",
            Self::ImplementationMeasurement => "implementation-measurement",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PolicyState {
    Required,
    Advisory,
    Inspection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PartitionState {
    Pass,
    Fail,
    Timeout,
    Unsupported,
    Missing,
    Unchecked,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExecutionMode {
    Simulation,
    Emulator,
    Device,
    Hosted,
    Static,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CheckState {
    Fresh,
    Historical,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub role: String,
    pub identity: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    pub id: String,
    pub identity: String,
    pub trust_boundary: String,
}

/// One claim of the expected partition inventory.
///
/// The expected set is invariant for one binding.
/// An optional partition can accompany the expected set but never replaces it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimInventory {
    pub claim: ClaimId,
    pub partitions: Vec<String>,
    #[serde(default)]
    pub optional_partitions: Vec<String>,
}

/// One required mapping from an assertion to its imported property identity.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropertyInventory {
    pub assertion: String,
    pub imported_property: String,
}

/// The profile-specific expected inventory that admission needs.
///
/// The caller declares this inventory before candidate execution.
/// A provider completion marker cannot redefine it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inventory {
    pub strategy: String,
    pub claims: Vec<ClaimInventory>,
    #[serde(default)]
    pub properties: Vec<PropertyInventory>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcceptancePolicy {
    pub required_claims: Vec<ClaimId>,
    pub freshness: PolicyState,
    pub coverage: PolicyState,
    #[serde(default)]
    pub min_bounded_depth: Option<u64>,
    #[serde(default)]
    pub replay_prerequisites: Vec<String>,
    /// Expected results that admission needs for every required claim.
    /// An absent inventory keeps a record inspectable but blocks admission.
    #[serde(default)]
    pub inventory: Option<Inventory>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Combinational {
    pub width: u32,
    pub signedness: String,
    pub overflow: String,
    pub input_count: u32,
    pub output_count: u32,
    pub output_order: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tensor {
    pub element: String,
    pub shape: Vec<u64>,
    pub layout: String,
    pub broadcasting: String,
    pub overflow: String,
    pub output_order: String,
    pub initialization: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub id: String,
    pub reference: Reference,
    pub assumptions: Vec<String>,
    pub required_behaviors: Vec<String>,
    pub acceptance: AcceptancePolicy,
    #[serde(default)]
    pub combinational: Option<Combinational>,
    #[serde(default)]
    pub tensor: Option<Tensor>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceFile {
    pub path: String,
    pub identity: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceClosure {
    pub top: String,
    pub files: Vec<SourceFile>,
    #[serde(default)]
    pub includes: Vec<String>,
    #[serde(default)]
    pub defines: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    pub id: String,
    pub profile: String,
    pub clocks: Vec<String>,
    pub reset: String,
    pub x_z_interpretation: String,
    pub assertion_import: String,
    #[serde(default)]
    pub unsupported: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequiredAssertion {
    pub id: String,
    pub location: String,
    pub statement: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub kind: String,
    pub profile: String,
    pub evidence_profile: String,
    pub contract: Contract,
    #[serde(default)]
    pub required_assertions: Vec<RequiredAssertion>,
    pub artifacts: Vec<Artifact>,
    pub source_closure: SourceClosure,
    pub parameters: BTreeMap<String, u64>,
    #[serde(default)]
    pub provider: Option<Provider>,
    /// Informational. It cannot change the frozen binding.
    #[serde(default)]
    pub provenance: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Partition {
    pub id: String,
    pub status: PartitionState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimEvidence {
    pub claim: ClaimId,
    pub scope: String,
    pub partitions: Vec<Partition>,
    #[serde(default)]
    pub bounded_depth: Option<u64>,
    #[serde(default)]
    pub trusted_components: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Omission {
    pub location: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssertionCoverage {
    pub id: String,
    /// The frozen statement that this entry covers.
    /// It must equal the manifest statement for the same identity.
    #[serde(default)]
    pub statement: String,
    #[serde(default)]
    pub imported_property: Option<String>,
    #[serde(default)]
    pub omission: Option<Omission>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Coverage {
    pub assertions: Vec<AssertionCoverage>,
    /// Informational. A completion marker cannot replace an expected result.
    #[serde(default)]
    pub completion: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceObservation {
    pub identity: String,
    pub attested: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Execution {
    pub mode: ExecutionMode,
    pub host: String,
    #[serde(default)]
    pub runtime: Option<String>,
    #[serde(default)]
    pub firmware: Option<String>,
    #[serde(default)]
    pub initial_data_identity: Option<String>,
    #[serde(default)]
    pub instruction_stream: Option<String>,
    #[serde(default)]
    pub decoder: Option<String>,
    #[serde(default)]
    pub device_observation: Option<DeviceObservation>,
    pub host_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub state: CheckState,
    pub checker_identity: String,
    #[serde(default)]
    pub replay_prerequisites: Vec<String>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subject {
    pub contract_id: String,
    /// Frozen binding semantics that the digest uses.
    /// An absent field decodes as version 0 and never admits.
    #[serde(default)]
    pub binding_version: u32,
    pub binding_sha256: String,
    pub artifact_identities: BTreeMap<String, String>,
    pub parameters: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub schema: u32,
    pub kind: String,
    pub profile: String,
    pub evidence_profile: String,
    pub subject: Subject,
    pub execution: Execution,
    pub evidence: Vec<ClaimEvidence>,
    pub coverage: Coverage,
    pub check: Check,
    #[serde(default)]
    pub observed_values: BTreeMap<String, u64>,
}

#[derive(Debug, Serialize)]
struct ClaimSummary {
    claim: ClaimId,
    state: &'static str,
    reason: String,
    partitions: usize,
    bounded_depth: Option<u64>,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    profile: String,
    binding_version: u32,
    binding_sha256: String,
    required_claims: Vec<ClaimId>,
    inspection: Value,
    admission: Value,
    claims: Vec<ClaimSummary>,
    coverage_gaps: Vec<String>,
    freshness: Value,
    trust_boundary: &'static str,
    detail: String,
}

/// Return the canonical required assertion collection of one supplied manifest.
///
/// The canonical form keeps only the identity, location, and statement of each entry.
/// It orders entries by identity.
/// A repeated identity, an absent field, or a non-object entry is an error.
fn canonical_required_assertions(value: Option<&Value>) -> Result<Vec<Value>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if value.is_null() {
        return Ok(Vec::new());
    }
    let entries = value
        .as_array()
        .context("The required assertion collection is not an array")?;
    let mut assertions = Vec::with_capacity(entries.len());
    for entry in entries {
        let object = entry
            .as_object()
            .context("A required assertion is not an object")?;
        let field = |name: &str| -> Result<&str> {
            let text = object
                .get(name)
                .and_then(Value::as_str)
                .with_context(|| format!("A required assertion lacks its {name}"))?;
            ensure!(!text.is_empty(), "A required assertion has an empty {name}");
            Ok(text)
        };
        assertions.push(json!({
            "id": field("id")?,
            "location": field("location")?,
            "statement": field("statement")?,
        }));
    }
    assertions.sort_by(|left, right| left["id"].as_str().cmp(&right["id"].as_str()));
    for pair in assertions.windows(2) {
        ensure!(
            pair[0]["id"] != pair[1]["id"],
            "The required assertion identity {} repeats",
            pair[0]["id"]
        );
    }
    Ok(assertions)
}

/// Return the canonical binding document for one supplied manifest.
///
/// Candidate provenance stays outside this document.
/// The document keeps the supplied bytes of every frozen field.
/// The required assertion collection is canonical, not supplied order.
pub fn binding_document(manifest: &Value) -> Result<Value> {
    let object = manifest
        .as_object()
        .context("The hardware manifest root is not an object")?;
    Ok(json!({
        "artifacts": object.get("artifacts").cloned().unwrap_or(Value::Null),
        "binding_version": BINDING_VERSION,
        "contract": object.get("contract").cloned().unwrap_or(Value::Null),
        "parameters": object.get("parameters").cloned().unwrap_or(Value::Null),
        "profile": object.get("profile").cloned().unwrap_or(Value::Null),
        "provider": object.get("provider").cloned().unwrap_or(Value::Null),
        "required_assertions": canonical_required_assertions(object.get("required_assertions"))?,
        "source_closure": object.get("source_closure").cloned().unwrap_or(Value::Null),
    }))
}

pub fn binding_sha256(manifest: &Value) -> Result<String> {
    let bytes = serde_json::to_vec(&binding_document(manifest)?)?;
    Ok(Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn read<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    ensure!(
        path.is_file(),
        "The hardware record is not a file at {}",
        path.display()
    );
    let raw = fs::read(path)
        .with_context(|| format!("The hardware record is unreadable at {}", path.display()))?;
    serde_json::from_slice(&raw)
        .with_context(|| format!("The hardware record does not decode at {}", path.display()))
}

fn hex_digest(value: &str) -> bool {
    value.len() == 64 && value.chars().all(|character| character.is_ascii_hexdigit())
}

fn validate_manifest(manifest: &Manifest) -> Result<Vec<String>> {
    ensure!(
        manifest.schema == SCHEMA,
        "The hardware manifest holds schema {}, not {SCHEMA}",
        manifest.schema
    );
    ensure!(
        manifest.kind == MANIFEST_KIND,
        "The hardware manifest kind is {}, not {MANIFEST_KIND}",
        manifest.kind
    );
    ensure!(
        manifest.evidence_profile == EVIDENCE_PROFILE,
        "The hardware manifest evidence profile is {}, not {EVIDENCE_PROFILE}",
        manifest.evidence_profile
    );
    ensure!(
        !manifest.contract.id.is_empty() && !manifest.contract.assumptions.is_empty(),
        "The contract identity or assumptions are absent"
    );
    ensure!(
        !manifest.contract.reference.id.is_empty()
            && !manifest.contract.reference.identity.is_empty()
            && !manifest.contract.reference.trust_boundary.is_empty(),
        "The reference identity or trust boundary is absent"
    );
    ensure!(
        !manifest.contract.acceptance.required_claims.is_empty(),
        "The acceptance policy requires no claim"
    );
    ensure!(
        manifest.contract.acceptance.required_claims.len()
            == manifest
                .contract
                .acceptance
                .required_claims
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
        "The required claim list repeats"
    );
    ensure!(!manifest.artifacts.is_empty(), "The artifacts are absent");
    let mut roles = std::collections::BTreeSet::new();
    for artifact in &manifest.artifacts {
        ensure!(
            roles.insert(&artifact.role),
            "The artifact role {} repeats",
            artifact.role
        );
        ensure!(
            !artifact.identity.is_empty(),
            "The artifact role {} carries an empty identity",
            artifact.role
        );
    }
    ensure!(
        !manifest.source_closure.top.is_empty() && !manifest.source_closure.files.is_empty(),
        "The source closure is absent"
    );
    let mut assertion_ids = std::collections::BTreeSet::new();
    for assertion in &manifest.required_assertions {
        ensure!(
            !assertion.id.is_empty()
                && !assertion.location.is_empty()
                && !assertion.statement.is_empty(),
            "A required assertion lacks its identity, location, or statement"
        );
        ensure!(
            assertion_ids.insert(&assertion.id),
            "The required assertion identity {} repeats",
            assertion.id
        );
    }
    if let Some(inventory) = &manifest.contract.acceptance.inventory {
        ensure!(
            !inventory.strategy.is_empty(),
            "The inventory strategy is absent"
        );
        let mut claims = std::collections::BTreeSet::new();
        for entry in &inventory.claims {
            ensure!(
                claims.insert(entry.claim),
                "The inventory claim {} repeats",
                entry.claim.label()
            );
            ensure!(
                !entry.partitions.is_empty(),
                "The inventory claim {} lists no expected partition",
                entry.claim.label()
            );
            let mut ids = std::collections::BTreeSet::new();
            for id in &entry.partitions {
                ensure!(
                    !id.is_empty(),
                    "The inventory claim {} holds an empty expected partition identity",
                    entry.claim.label()
                );
                ensure!(
                    ids.insert(id),
                    "The inventory claim {} repeats the partition {id}",
                    entry.claim.label()
                );
            }
            for id in &entry.optional_partitions {
                ensure!(
                    !id.is_empty(),
                    "The inventory claim {} holds an empty optional partition identity",
                    entry.claim.label()
                );
                ensure!(
                    !ids.contains(id),
                    "The inventory claim {} lists the partition {id} as expected and optional",
                    entry.claim.label()
                );
            }
        }
        let mut properties = std::collections::BTreeSet::new();
        for property in &inventory.properties {
            ensure!(
                properties.insert(&property.assertion),
                "The inventory assertion {} repeats",
                property.assertion
            );
            ensure!(
                !property.imported_property.is_empty(),
                "The inventory assertion {} lacks an imported property",
                property.assertion
            );
            ensure!(
                manifest
                    .required_assertions
                    .iter()
                    .any(|assertion| assertion.id == property.assertion),
                "The inventory assertion {} is not a required assertion",
                property.assertion
            );
        }
    }
    let mut unsupported = Vec::new();
    match manifest.profile.as_str() {
        COMBINATIONAL_PROFILE => {
            ensure!(
                manifest.contract.tensor.is_none(),
                "A combinational manifest carries tensor fields"
            );
            let combinational = manifest
                .contract
                .combinational
                .as_ref()
                .context("A combinational manifest needs its profile fields")?;
            if !matches!(combinational.width, 8 | 16 | 32 | 64) {
                unsupported.push(format!(
                    "The combinational width {} is unsupported",
                    combinational.width
                ));
            }
            ensure!(
                matches!(combinational.signedness.as_str(), "signed" | "unsigned"),
                "The signedness {} is not signed or unsigned",
                combinational.signedness
            );
            ensure!(
                combinational.overflow == "wrapping",
                "The overflow rule {} is not wrapping",
                combinational.overflow
            );
            ensure!(
                combinational.output_order.len() == combinational.output_count as usize,
                "The output order has {} entries and the count says {}",
                combinational.output_order.len(),
                combinational.output_count
            );
        }
        TENSOR_PROFILE => {
            ensure!(
                manifest.contract.combinational.is_none(),
                "An I32 tensor manifest carries word fields"
            );
            let tensor = manifest
                .contract
                .tensor
                .as_ref()
                .context("An I32 tensor manifest needs its profile fields")?;
            ensure!(
                tensor.element == "i32",
                "The tensor element {} is not i32",
                tensor.element
            );
            ensure!(
                tensor.overflow == "wrapping-mod-2^32",
                "The tensor overflow rule {} is not wrapping-mod-2^32",
                tensor.overflow
            );
            ensure!(!tensor.shape.is_empty(), "The tensor shape is absent");
            ensure!(
                tensor.shape.iter().all(|dimension| *dimension > 0),
                "The tensor shape {:?} holds a zero dimension",
                tensor.shape
            );
        }
        other => bail!("The hardware profile {other} is unknown"),
    }
    if let Some(provider) = &manifest.provider {
        ensure!(
            !provider.id.is_empty() && !provider.profile.is_empty(),
            "The provider identity is absent"
        );
        ensure!(
            !provider.clock_supported_by_profile(),
            "The provider profile makes an unsupported clock claim"
        );
        for behavior in &manifest.contract.required_behaviors {
            if provider.unsupported.contains(behavior) {
                unsupported.push(format!(
                    "The provider {} does not support the required behavior {behavior}",
                    provider.id
                ));
            }
        }
    }
    Ok(unsupported)
}

impl Provider {
    fn clock_supported_by_profile(&self) -> bool {
        self.clocks
            .iter()
            .any(|clock| !matches!(clock.as_str(), "single" | "gated" | "independent"))
    }
}

/// Return the coverage gaps between the manifest obligations and the receipt.
///
/// A matching identity or imported property cannot substitute for the frozen statement.
fn coverage_gaps(manifest: &Manifest, receipt: &Receipt) -> Vec<String> {
    let mut gaps = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for entry in &receipt.coverage.assertions {
        if !seen.insert(entry.id.as_str()) {
            gaps.push(format!("The coverage entry {} repeats", entry.id));
        }
    }
    for required in &manifest.required_assertions {
        let Some(entry) = receipt
            .coverage
            .assertions
            .iter()
            .find(|entry| entry.id == required.id)
        else {
            gaps.push(format!("The assertion {} is unmapped", required.id));
            continue;
        };
        if entry.statement != required.statement {
            gaps.push(format!(
                "The assertion {} binds a different statement",
                required.id
            ));
        }
        if entry.imported_property.as_deref().is_none_or(str::is_empty) {
            gaps.push(format!("The assertion {} imports no property", required.id));
        }
        if let Some(omission) = &entry.omission {
            gaps.push(format!(
                "The assertion {} is omitted at {}: {}",
                required.id, omission.location, omission.reason
            ));
        }
    }
    gaps.into_iter().map(super::sentence).collect()
}

/// Return the completeness gaps of the expected inventory against one receipt.
///
/// An expected result is invariant for one binding.
/// A completion marker, an optional result, or a supplied result cannot replace it.
fn inventory_gaps(manifest: &Manifest, receipt: &Receipt, required: &[ClaimId]) -> Vec<String> {
    let mut gaps = Vec::new();
    let Some(inventory) = manifest.contract.acceptance.inventory.as_ref() else {
        gaps.push(
            "The manifest declares no expected inventory, so completeness is unestablished"
                .to_owned(),
        );
        return gaps.into_iter().map(super::sentence).collect();
    };
    if inventory.strategy.is_empty() {
        gaps.push("The inventory strategy is absent".to_owned());
    }
    for claim in required {
        let entries: Vec<&ClaimInventory> = inventory
            .claims
            .iter()
            .filter(|entry| entry.claim == *claim)
            .collect();
        if entries.len() != 1 {
            gaps.push(format!(
                "The inventory states {} entries for the claim {}",
                entries.len(),
                claim.label()
            ));
            continue;
        }
        let expected = &entries[0].partitions;
        let optional = &entries[0].optional_partitions;
        let supplied: Vec<&str> = receipt
            .evidence
            .iter()
            .filter(|entry| entry.claim == *claim)
            .flat_map(|entry| {
                entry
                    .partitions
                    .iter()
                    .map(|partition| partition.id.as_str())
            })
            .collect();
        let mut seen = std::collections::BTreeSet::new();
        for id in &supplied {
            if !seen.insert(*id) {
                gaps.push(format!(
                    "The claim {} repeats the partition {id}",
                    claim.label()
                ));
            }
        }
        for id in expected {
            if !supplied.contains(&id.as_str()) {
                gaps.push(format!(
                    "The claim {} lacks the expected partition {id}",
                    claim.label()
                ));
            }
        }
        for id in &supplied {
            if !expected.iter().any(|expected| expected == id)
                && !optional.iter().any(|optional| optional == id)
            {
                gaps.push(format!(
                    "The claim {} supplies the unexpected partition {id}",
                    claim.label()
                ));
            }
        }
    }
    for property in &inventory.properties {
        let Some(entry) = receipt
            .coverage
            .assertions
            .iter()
            .find(|entry| entry.id == property.assertion)
        else {
            gaps.push(format!("The assertion {} is unmapped", property.assertion));
            continue;
        };
        if entry.imported_property.as_deref() != Some(property.imported_property.as_str()) {
            gaps.push(format!(
                "The assertion {} must import the property {}",
                property.assertion, property.imported_property
            ));
        }
    }
    gaps.into_iter().map(super::sentence).collect()
}

pub(crate) fn partition_label(state: PartitionState) -> &'static str {
    match state {
        PartitionState::Pass => "pass",
        PartitionState::Fail => "fail",
        PartitionState::Timeout => "timeout",
        PartitionState::Unsupported => "unsupported",
        PartitionState::Missing => "missing",
        PartitionState::Unchecked => "unchecked",
        PartitionState::Unknown => "unknown",
    }
}

/// A joined refusal reads as separate sentences.
/// Name the claim count and the contract, so a pass names what it admits.
fn satisfied_detail(required: usize, contract: &str) -> String {
    match required {
        1 => format!(
            "The supplied receipt satisfies the required claim and binding on {contract}."
        ),
        count => format!(
            "The supplied receipt satisfies every one of the {count} required claims and bindings on {contract}."
        ),
    }
}

fn reasons_detail(reasons: &[String]) -> String {
    let joined = reasons
        .iter()
        .map(|reason| reason.trim().trim_end_matches('.'))
        .collect::<Vec<_>>()
        .join(". ");
    if joined.is_empty() {
        joined
    } else {
        format!("{joined}.")
    }
}

/// A counted claim list names its number, its noun, and its verb.
fn claim_count_detail(claims: &[&str], singular: &str, plural: &str) -> String {
    if claims.len() == 1 {
        format!("1 claim {singular}: {}.", claims[0])
    } else {
        format!("{} claims {plural}: {}.", claims.len(), claims.join(", "))
    }
}

/// A rejected claim that the request does not require stays visible.
fn rejected_detail(claims: &[&str]) -> String {
    if claims.is_empty() {
        return String::new();
    }
    format!(
        " The supplied evidence rejects {}, which this request does not require.",
        claims.join(", ")
    )
}

/// A contract claim that this request does not require reads so.
fn unrequired_detail(claims: &[&str]) -> String {
    let names = claims.join(", ");
    if claims.len() == 1 {
        format!("The contract declares {names}, and this request does not require it.")
    } else {
        format!("The contract declares {names}, and this request does not require them.")
    }
}

/// A counted claim names its absence or its repeat.
fn missing_claim_detail(claim: &str, count: usize) -> String {
    if count == 0 {
        return format!("The required claim {claim} is absent");
    }
    format!("The required claim {claim} occurs {count} times")
}

/// A joined refusal reads as separate sentences, and an absent claim reads so.
#[test]
fn a_joined_hardware_refusal_reads_as_sentences() {
    let reasons = vec![
        "The required claim a is absent".to_owned(),
        "The required claim b is absent".to_owned(),
    ];
    assert_eq!(
        reasons_detail(&reasons),
        "The required claim a is absent. The required claim b is absent."
    );
    assert_eq!(
        missing_claim_detail("a", 0),
        "The required claim a is absent"
    );
    assert_eq!(
        missing_claim_detail("a", 2),
        "The required claim a occurs 2 times"
    );
}

fn claim_state(
    claim: ClaimId,
    evidence: &ClaimEvidence,
    policy: &AcceptancePolicy,
) -> ClaimSummary {
    let mut reason = String::new();
    let state = if evidence.partitions.is_empty() {
        reason = "The claim lists no partition".to_owned();
        "missing"
    } else if let Some(partition) = evidence
        .partitions
        .iter()
        .find(|partition| partition.status != PartitionState::Pass)
    {
        reason = format!(
            "The partition {} reports {}",
            partition.id,
            partition_label(partition.status)
        );
        "rejected"
    } else if claim == ClaimId::BoundedChecking
        && policy
            .min_bounded_depth
            .is_some_and(|minimum| evidence.bounded_depth.is_none_or(|depth| depth < minimum))
    {
        reason = "The bounded depth is absent or below the policy minimum".to_owned();
        "rejected"
    } else {
        "accepted"
    };
    ClaimSummary {
        claim,
        state,
        reason: super::sentence(reason),
        partitions: evidence.partitions.len(),
        bounded_depth: evidence.bounded_depth,
    }
}

fn decide(
    manifest: &Manifest,
    receipt: Option<&Receipt>,
    options: &Options,
    binding: &str,
) -> (
    Outcome,
    Value,
    Value,
    Vec<ClaimSummary>,
    Vec<String>,
    Value,
    String,
) {
    let policy = &manifest.contract.acceptance;
    let required: Vec<ClaimId> = if options.require.is_empty() {
        policy.required_claims.clone()
    } else {
        options.require.clone()
    };
    let required_json = serde_json::to_value(&required).unwrap_or(Value::Null);
    let Some(receipt) = receipt else {
        return (
            Outcome::Unverified,
            json!({"manifest": "valid", "receipt": "absent"}),
            json!({
                "state": "inspection_only",
                "required_claims": required_json,
                "reasons": ["No receipt was supplied. Inspection is not admission."],
            }),
            Vec::new(),
            Vec::new(),
            json!({"state": "absent"}),
            "The command inspected the manifest only. Supply a receipt for admission.".to_owned(),
        );
    };
    let mut reasons = Vec::new();
    let receipt_well_formed = receipt.schema == SCHEMA
        && receipt.kind == RECEIPT_KIND
        && receipt.evidence_profile == EVIDENCE_PROFILE;
    if receipt.schema != SCHEMA {
        reasons.push(format!(
            "The receipt holds schema {}, not {SCHEMA}",
            receipt.schema
        ));
    }
    if receipt.kind != RECEIPT_KIND {
        reasons.push(format!(
            "The receipt kind is {}, not {RECEIPT_KIND}",
            receipt.kind
        ));
    }
    if receipt.evidence_profile != EVIDENCE_PROFILE {
        reasons.push(format!(
            "The receipt evidence profile is {}, not {EVIDENCE_PROFILE}",
            receipt.evidence_profile
        ));
    }
    if receipt.profile != manifest.profile {
        reasons.push(format!(
            "The receipt profile is {}, not {}",
            receipt.profile, manifest.profile
        ));
    }
    if receipt.subject.binding_version != BINDING_VERSION {
        reasons.push(format!(
            "The receipt binds frozen identity version {} instead of version {BINDING_VERSION}",
            receipt.subject.binding_version
        ));
    }
    if receipt.subject.binding_sha256 != binding {
        reasons.push(format!(
            "The receipt binds frozen manifest {} instead of {binding}",
            receipt.subject.binding_sha256
        ));
    }
    if receipt.subject.contract_id != manifest.contract.id {
        reasons.push(format!(
            "The receipt names contract {} instead of {}",
            receipt.subject.contract_id, manifest.contract.id
        ));
    }
    for artifact in &manifest.artifacts {
        if receipt.subject.artifact_identities.get(&artifact.role) != Some(&artifact.identity) {
            let stored = receipt
                .subject
                .artifact_identities
                .get(&artifact.role)
                .map_or("absent", String::as_str);
            reasons.push(format!(
                "The receipt artifact identity for {} is {stored}, not {}",
                artifact.role, artifact.identity
            ));
        }
    }
    if receipt.subject.artifact_identities.len() != manifest.artifacts.len() {
        let stored = receipt.subject.artifact_identities.len();
        let noun = if stored == 1 { "role" } else { "roles" };
        reasons.push(format!(
            "The receipt holds {stored} artifact {noun}, not {}",
            manifest.artifacts.len()
        ));
    }
    if receipt.subject.parameters != manifest.parameters {
        reasons.push(format!(
            "The receipt parameters are {:?}, not {:?}",
            receipt.subject.parameters, manifest.parameters
        ));
    }
    if receipt.check.state == CheckState::Historical {
        reasons.push("The receipt is a historical success marker".to_owned());
    } else if receipt.check.checker_identity.is_empty() {
        reasons.push("The receipt checker identity is absent".to_owned());
    }
    let fresh = receipt.check.state == CheckState::Fresh;
    if options.require_fresh && !fresh {
        reasons.push("The caller requires a fresh checker route".to_owned());
    }
    let mut claims = Vec::new();
    for claim in &required {
        let entries: Vec<&ClaimEvidence> = receipt
            .evidence
            .iter()
            .filter(|entry| entry.claim == *claim)
            .collect();
        if entries.len() != 1 {
            reasons.push(missing_claim_detail(claim.label(), entries.len()));
            claims.push(ClaimSummary {
                claim: *claim,
                state: "missing",
                reason: super::sentence("The required claim is absent or repeated".to_owned()),
                partitions: 0,
                bounded_depth: None,
            });
            continue;
        }
        let summary = claim_state(*claim, entries[0], policy);
        if summary.state != "accepted" {
            reasons.push(format!(
                "The required claim {} is {}: {}",
                claim.label(),
                summary.state,
                summary.reason
            ));
        }
        claims.push(summary);
    }
    let gaps = coverage_gaps(manifest, receipt);
    if policy.coverage == PolicyState::Required && !gaps.is_empty() {
        reasons.extend(gaps.iter().cloned());
    }
    reasons.extend(inventory_gaps(manifest, receipt, &required));
    if manifest.contract.required_behaviors.iter().any(|behavior| {
        behavior == "device-execution"
            && (receipt.execution.mode != ExecutionMode::Device
                || receipt.execution.host_only
                || receipt.execution.device_observation.is_none())
    }) {
        reasons.push("The device-execution requirement lacks a device observation".to_owned());
    }
    if receipt.execution.mode == ExecutionMode::Device {
        for (name, present) in [
            ("firmware", receipt.execution.firmware.is_some()),
            ("runtime", receipt.execution.runtime.is_some()),
            (
                "initial data",
                receipt.execution.initial_data_identity.is_some(),
            ),
            ("decoder", receipt.execution.decoder.is_some()),
        ] {
            if !present {
                reasons.push(format!("The device receipt lacks its {name} identity"));
            }
        }
        if receipt
            .execution
            .device_observation
            .as_ref()
            .is_some_and(|observation| observation.attested)
        {
            reasons.push("A supplied device identity cannot be attested".to_owned());
        }
    }
    if required.contains(&ClaimId::PhysicalDeviceConformance)
        && receipt.execution.mode != ExecutionMode::Device
    {
        reasons.push("A physical conformance claim needs device execution".to_owned());
    }
    let outcome = if reasons.is_empty() {
        Outcome::Pass
    } else {
        Outcome::Fail
    };
    let state = if reasons.is_empty() {
        "accepted"
    } else {
        "rejected"
    };
    let declared: std::collections::BTreeSet<&str> = policy
        .required_claims
        .iter()
        .map(|claim| claim.label())
        .collect();
    let labels: std::collections::BTreeSet<&str> = receipt
        .evidence
        .iter()
        .map(|entry| entry.claim.label())
        .collect();
    let wanted: std::collections::BTreeSet<&str> =
        required.iter().map(|claim| claim.label()).collect();
    let unused: Vec<&str> = labels
        .iter()
        .filter(|label| !declared.contains(*label))
        .copied()
        .collect();
    let unrequired: Vec<&str> = labels
        .iter()
        .filter(|label| declared.contains(*label) && !wanted.contains(*label))
        .copied()
        .collect();
    let rejected_unrequired: Vec<&str> = receipt
        .evidence
        .iter()
        .filter(|entry| unrequired.contains(&entry.claim.label()))
        .filter(|entry| claim_state(entry.claim, entry, policy).state != "accepted")
        .map(|entry| entry.claim.label())
        .collect();
    let reasons: Vec<String> = reasons.into_iter().map(super::sentence).collect();
    let admission = json!({
        "state": state,
        "required_claims": required_json,
        "unused_claims": unused,
        "unrequired_claims": unrequired,
        "rejected_unrequired_claims": rejected_unrequired,
        "reasons": reasons,
    });
    let freshness = json!({
        "state": if fresh { "fresh" } else { "historical" },
        "policy": policy.freshness,
        "checker_identity": receipt.check.checker_identity,
        "replay_prerequisites": receipt.check.replay_prerequisites,
        "note": receipt.check.note,
    });
    let satisfied = satisfied_detail(required.len(), &manifest.contract.id);
    let detail = if !reasons.is_empty() {
        reasons_detail(&reasons)
    } else if unused.is_empty() && unrequired.is_empty() {
        satisfied
    } else if unused.is_empty() {
        format!(
            "{satisfied} {}{}",
            unrequired_detail(&unrequired),
            rejected_detail(&rejected_unrequired)
        )
    } else {
        format!(
            "{satisfied} {}{}",
            claim_count_detail(
                &unused,
                "falls outside the contract",
                "fall outside the contract"
            ),
            if unrequired.is_empty() {
                String::new()
            } else {
                format!(
                    " {}{}",
                    unrequired_detail(&unrequired),
                    rejected_detail(&rejected_unrequired)
                )
            }
        )
    };
    (
        outcome,
        json!({
            "manifest": "valid",
            "receipt": if receipt_well_formed { "valid" } else { "invalid" },
        }),
        admission,
        claims,
        gaps,
        freshness,
        detail,
    )
}

pub fn run(options: Options) -> Result<bool> {
    let raw_manifest: Value = read(&options.manifest)?;
    let manifest: Manifest = serde_json::from_value(raw_manifest.clone())
        .with_context(|| format!("Decode {}", options.manifest.display()))?;
    let unsupported = validate_manifest(&manifest).with_context(|| {
        format!(
            "Validate the hardware manifest at {}",
            options.manifest.display()
        )
    })?;
    let binding = binding_sha256(&raw_manifest)?;
    ensure!(hex_digest(&binding), "The binding digest is malformed");
    let receipt = match &options.receipt {
        Some(path) => Some(read::<Receipt>(path)?),
        None => None,
    };
    let session = options.common.session()?;
    session.write(
        "request.json",
        &json!({
            "schema": 1,
            "manifest": options.manifest,
            "receipt": options.receipt,
            "require": options.require,
            "require_fresh": options.require_fresh,
            "binding_version": BINDING_VERSION,
            "binding_sha256": binding,
        }),
    )?;
    session.write(
        "manifest.json",
        &serde_json::to_value(&manifest).expect("The manifest serializes"),
    )?;
    if let Some(receipt) = &receipt {
        session.write(
            "receipt.json",
            &serde_json::to_value(receipt).expect("The receipt serializes"),
        )?;
    }
    let (outcome, inspection, admission, claims, gaps, freshness, detail) =
        if unsupported.is_empty() {
            decide(&manifest, receipt.as_ref(), &options, &binding)
        } else {
            (
                Outcome::Unsupported,
                json!({"manifest": "unsupported"}),
                json!({
                    "state": "unsupported",
                    "required_claims": manifest.contract.acceptance.required_claims,
                    "reasons": unsupported,
                }),
                Vec::new(),
                Vec::new(),
                json!({"state": "not_admitted"}),
                reasons_detail(&unsupported),
            )
        };
    let report = Report {
        schema: SCHEMA,
        outcome,
        profile: manifest.profile.clone(),
        binding_version: BINDING_VERSION,
        binding_sha256: binding,
        required_claims: if options.require.is_empty() {
            manifest.contract.acceptance.required_claims.clone()
        } else {
            options.require.clone()
        },
        inspection,
        admission,
        claims,
        coverage_gaps: gaps,
        freshness,
        trust_boundary: TRUST,
        detail,
    };
    let passed = outcome == Outcome::Pass;
    session.finish(&report, passed)
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    fn fixture(name: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/validation/hardware/fixtures")
            .join(name);
        fs::read_to_string(&path).expect("The fixture reads")
    }

    fn manifest(name: &str) -> Manifest {
        serde_json::from_str(&fixture(name)).expect("The fixture manifest decodes")
    }

    fn manifest_binding(name: &str) -> String {
        let value: Value = serde_json::from_str(&fixture(name)).unwrap();
        binding_sha256(&value).unwrap()
    }

    fn receipt(name: &str) -> Receipt {
        serde_json::from_str(&fixture(name)).expect("The fixture receipt decodes")
    }

    fn options(manifest_path: &str) -> Options {
        Options {
            common: CommonOptions {
                out: PathBuf::from("unused"),
                toolchain: crate::PINNED_RUST.to_owned(),
                timeout_ms: 30_000,
                max_storage_mib: 2048,
                min_free_mib: 1024,
                check_lifecycle: false,
            },
            manifest: PathBuf::from(manifest_path),
            receipt: None,
            require: Vec::new(),
            require_fresh: false,
        }
    }

    fn decision(manifest_name: &str, receipt_name: &str) -> (Outcome, Value, Vec<String>) {
        let manifest = manifest(manifest_name);
        let receipt = receipt(receipt_name);
        let binding = manifest_binding(manifest_name);
        let (outcome, _, admission, _, gaps, _, _) =
            decide(&manifest, Some(&receipt), &options(manifest_name), &binding);
        let reasons: Vec<String> = admission["reasons"]
            .as_array()
            .unwrap()
            .iter()
            .map(|reason| reason.as_str().unwrap().to_owned())
            .collect();
        (
            outcome,
            admission,
            reasons.into_iter().chain(gaps).collect(),
        )
    }

    fn rewrite(name: &str, edit: impl Fn(&mut Value)) -> Receipt {
        let mut value: Value = serde_json::from_str(&fixture(name)).unwrap();
        edit(&mut value);
        serde_json::from_value(value).unwrap()
    }

    /// A claim outside the contract stays visible and unused.
    /// A zero tensor dimension and an unknown signedness name their values.
    #[test]
    fn profile_refusals_name_their_values() {
        let mut tensor_manifest = manifest("i32-tensor.manifest.json");
        let tensor = tensor_manifest
            .contract
            .tensor
            .as_mut()
            .expect("The tensor profile");
        tensor.shape = vec![4, 0];
        let error = validate_manifest(&tensor_manifest).unwrap_err();
        assert_eq!(
            error.to_string(),
            "The tensor shape [4, 0] holds a zero dimension"
        );
        let mut word_manifest = manifest("combinational.manifest.json");
        let combinational = word_manifest
            .contract
            .combinational
            .as_mut()
            .expect("The combinational profile");
        combinational.signedness = "unknown-sign".to_owned();
        let error = validate_manifest(&word_manifest).unwrap_err();
        assert_eq!(
            error.to_string(),
            "The signedness unknown-sign is not signed or unsigned"
        );
    }

    #[test]
    fn a_claim_outside_the_contract_is_named() {
        let receipt = rewrite("combinational.receipt.json", |value| {
            value["evidence"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::json!({
                    "claim": "kernel-checked-proof",
                    "scope": "an extra claim",
                    "partitions": [{"id": "extra", "status": "pass"}],
                    "trusted_components": ["nobody"],
                }));
        });
        let manifest = manifest("combinational.manifest.json");
        let binding = manifest_binding("combinational.manifest.json");
        let (outcome, _, admission, claims, _, _, detail) = decide(
            &manifest,
            Some(&receipt),
            &options("combinational.manifest.json"),
            &binding,
        );
        assert_eq!(outcome, Outcome::Pass);
        assert_eq!(
            admission["unused_claims"],
            serde_json::json!(["kernel-checked-proof"])
        );
        assert!(
            detail.contains("falls outside the contract: kernel-checked-proof"),
            "The detail names the unused claim: {detail}"
        );
        assert_eq!(admission["unrequired_claims"], serde_json::json!([]));
        let labels: Vec<&str> = claims.iter().map(|claim| claim.claim.label()).collect();
        assert_eq!(labels, ["simulation-agreement", "bounded-checking"]);
    }

    /// A rejected claim that the request does not require stays visible.
    #[test]
    fn a_rejected_unrequired_claim_stays_visible() {
        let receipt = rewrite("combinational.receipt.json", |value| {
            for entry in value["evidence"].as_array_mut().unwrap() {
                if entry["claim"] == "bounded-checking" {
                    entry["partitions"][0]["status"] = "fail".into();
                }
            }
        });
        let manifest = manifest("combinational.manifest.json");
        let binding = manifest_binding("combinational.manifest.json");
        let mut narrowed = options("combinational.manifest.json");
        narrowed.require = vec![ClaimId::SimulationAgreement];
        let (outcome, _, admission, _, _, _, detail) =
            decide(&manifest, Some(&receipt), &narrowed, &binding);
        assert_eq!(outcome, Outcome::Pass);
        assert_eq!(
            admission["rejected_unrequired_claims"],
            serde_json::json!(["bounded-checking"])
        );
        assert!(
            detail.contains("The supplied evidence rejects bounded-checking"),
            "{detail}"
        );
    }

    /// A joined refusal holds no doubled period.
    #[test]
    fn a_joined_refusal_keeps_one_period() {
        let reasons = vec![
            "The provider did not import this SVA assertion.".to_owned(),
            "The assertion must import the property".to_owned(),
        ];
        assert_eq!(
            reasons_detail(&reasons),
            "The provider did not import this SVA assertion. The assertion must import the property."
        );
    }

    /// A narrowed requirement names the contract claim it skips.
    #[test]
    fn a_narrowed_requirement_names_the_claim_it_skips() {
        let receipt = receipt("combinational.receipt.json");
        let manifest = manifest("combinational.manifest.json");
        let binding = manifest_binding("combinational.manifest.json");
        let mut narrowed = options("combinational.manifest.json");
        narrowed.require = vec![ClaimId::SimulationAgreement];
        let (outcome, _, admission, _, _, _, detail) =
            decide(&manifest, Some(&receipt), &narrowed, &binding);
        assert_eq!(outcome, Outcome::Pass);
        assert_eq!(admission["unused_claims"], serde_json::json!([]));
        assert_eq!(
            admission["unrequired_claims"],
            serde_json::json!(["bounded-checking"])
        );
        assert!(
            detail.contains(
                "The contract declares bounded-checking, and this request does not require it."
            ),
            "{detail}"
        );
    }

    /// Every hardware fixture appears in the inventory with one decision.
    #[test]
    fn the_fixture_inventory_matches_its_decisions() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/validation/hardware/fixtures");
        let inventory: Value =
            serde_json::from_slice(&std::fs::read(root.join("inventory.json")).unwrap()).unwrap();
        let cases = inventory["cases"].as_array().unwrap();
        let mut named = Vec::new();
        for entry in cases {
            let manifest_name = entry["manifest"].as_str().unwrap();
            let receipt_name = entry["receipt"].as_str();
            let expected = entry["decision"].as_str().unwrap();
            let actual = match receipt_name {
                Some(name) => decision(manifest_name, name).0,
                None => {
                    let manifest = manifest(manifest_name);
                    let binding = manifest_binding(manifest_name);
                    let unsupported = validate_manifest(&manifest).unwrap();
                    if unsupported.is_empty() {
                        decide(&manifest, None, &options(manifest_name), &binding).0
                    } else {
                        Outcome::Unsupported
                    }
                }
            };
            let label = match actual {
                Outcome::Pass => "accepted",
                Outcome::Fail => "rejected",
                Outcome::Unsupported => "unsupported",
                _ => "other",
            };
            assert_eq!(
                expected, label,
                "The inventory decision for {manifest_name}"
            );
            named.push(manifest_name.to_owned());
        }
        let mut on_disk = Vec::new();
        for entry in std::fs::read_dir(&root).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            if name.ends_with(".manifest.json") {
                on_disk.push(name);
            }
        }
        on_disk.sort();
        named.sort();
        assert_eq!(named, on_disk, "The inventory names every fixture once");
    }

    /// Both initial profiles round-trip their complete receipts.
    #[test]
    fn the_initial_profiles_admit_complete_receipts() {
        for (manifest_name, receipt_name) in [
            ("combinational.manifest.json", "combinational.receipt.json"),
            ("i32-tensor.manifest.json", "i32-tensor.receipt.json"),
        ] {
            let (outcome, admission, reasons) = decision(manifest_name, receipt_name);
            assert_eq!(outcome, Outcome::Pass, "{manifest_name}: {reasons:?}");
            assert_eq!(admission["state"], "accepted");
            assert_eq!(reasons, Vec::<String>::new());
            assert_eq!(
                self::receipt(receipt_name).subject.binding_version,
                BINDING_VERSION
            );
        }
    }

    /// Exact integers above 2^53 keep their decimal value in both directions.
    #[test]
    fn exact_integers_above_two_to_the_fifty_three_round_trip() {
        let receipt = receipt("combinational.receipt.json");
        assert_eq!(receipt.observed_values["int64_max"], u64::MAX);
        assert_eq!(receipt.observed_values["above_2_53"], (1 << 53) + 1);
        let encoded = serde_json::to_string(&receipt).unwrap();
        assert!(encoded.contains("18446744073709551615"));
        assert!(encoded.contains("9007199254740993"));
        let decoded: Receipt = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.observed_values, receipt.observed_values);
    }

    /// An unsupported width stays an explicit unsupported result.
    #[test]
    fn an_unsupported_width_reports_unsupported() {
        let manifest = manifest("unsupported-width.manifest.json");
        let unsupported = validate_manifest(&manifest).unwrap();
        assert_eq!(unsupported.len(), 1, "{unsupported:?}");
        assert!(unsupported[0].contains("width 48 is unsupported"));
    }

    /// Candidate provenance cannot alter the frozen binding.
    #[test]
    fn provenance_stays_outside_the_frozen_binding() {
        let first = manifest("combinational.manifest.json");
        let first_value: Value =
            serde_json::from_str(&fixture("combinational.manifest.json")).unwrap();
        let mut second_value = first_value.clone();
        second_value["provenance"]["candidate_id"] = Value::String("another-generator".to_owned());
        assert_eq!(
            binding_sha256(&first_value).unwrap(),
            binding_sha256(&second_value).unwrap()
        );
        let receipt = receipt("combinational.receipt.json");
        let binding = manifest_binding("combinational.manifest.json");
        let (outcome, _, admission, _, _, _, _) = decide(
            &first,
            Some(&receipt),
            &options("combinational.manifest.json"),
            &binding,
        );
        assert_eq!(outcome, Outcome::Pass, "{admission}");
    }

    /// Changed frozen fields, parameters, artifacts, or bounds reject reuse.
    #[test]
    fn changed_frozen_fields_reject_evidence_reuse() {
        let receipt = receipt("combinational.receipt.json");
        for (name, edit) in [
            (
                "contract",
                Box::new(|value: &mut Value| {
                    value["contract"]["reference"]["identity"] =
                        Value::String("sha256:other-reference".to_owned());
                }) as Box<dyn Fn(&mut Value)>,
            ),
            (
                "assumptions",
                Box::new(|value: &mut Value| {
                    value["contract"]["assumptions"]
                        .as_array_mut()
                        .unwrap()
                        .pop();
                }),
            ),
            (
                "artifact",
                Box::new(|value: &mut Value| {
                    value["artifacts"][0]["identity"] =
                        Value::String("sha256:other-rtl".to_owned());
                }),
            ),
            (
                "parameter",
                Box::new(|value: &mut Value| {
                    value["parameters"]["WIDTH"] = Value::from(32);
                }),
            ),
            (
                "source",
                Box::new(|value: &mut Value| {
                    value["source_closure"]["files"][0]["identity"] =
                        Value::String("sha256:other-source".to_owned());
                }),
            ),
            (
                "behavior",
                Box::new(|value: &mut Value| {
                    value["contract"]["required_behaviors"] = json!(["device-execution"]);
                }),
            ),
        ] {
            let mut changed: Value =
                serde_json::from_str(&fixture("combinational.manifest.json")).unwrap();
            edit(&mut changed);
            let changed_binding = binding_sha256(&changed).unwrap();
            let changed: Manifest = serde_json::from_value(changed).unwrap();
            let (outcome, _, admission, _, _, _, _) = decide(
                &changed,
                Some(&receipt),
                &options("changed"),
                &changed_binding,
            );
            assert_eq!(outcome, Outcome::Fail, "{name} did not reject");
            assert!(
                admission["reasons"]
                    .as_array()
                    .is_some_and(|reasons| !reasons.is_empty()),
                "{name} has no reason"
            );
        }
    }

    /// A weaker, stale, bounded, or incomplete claim cannot satisfy a stronger one.
    #[test]
    fn weaker_evidence_cannot_satisfy_a_required_claim() {
        let manifest = manifest("combinational.manifest.json");
        let binding = manifest_binding("combinational.manifest.json");
        let mut selected = options("combinational.manifest.json");
        selected.require = vec![ClaimId::KernelCheckedProof];
        let receipt = receipt("combinational.receipt.json");
        let (outcome, _, admission, _, _, _, _) =
            decide(&manifest, Some(&receipt), &selected, &binding);
        assert_eq!(outcome, Outcome::Fail);
        assert!(
            admission["reasons"][0]
                .as_str()
                .unwrap()
                .contains("kernel-checked-proof")
        );
        let stale = rewrite("combinational.receipt.json", |value| {
            value["check"]["state"] = Value::String("historical".to_owned());
        });
        let (outcome, _, admission, _, _, _, _) = decide(
            &manifest,
            Some(&stale),
            &options("combinational.manifest.json"),
            &binding,
        );
        assert_eq!(outcome, Outcome::Fail);
        assert!(
            admission["reasons"][0]
                .as_str()
                .unwrap()
                .contains("historical")
        );
        let shallow = rewrite("combinational.receipt.json", |value| {
            for entry in value["evidence"].as_array_mut().unwrap() {
                if entry["claim"] == "bounded-checking" {
                    entry["bounded_depth"] = Value::from(4);
                }
            }
        });
        let (outcome, _, admission, _, _, _, _) = decide(
            &manifest,
            Some(&shallow),
            &options("combinational.manifest.json"),
            &binding,
        );
        assert_eq!(outcome, Outcome::Fail);
        assert!(
            admission["reasons"][0]
                .as_str()
                .unwrap()
                .contains("bounded depth")
        );
        let timeout = rewrite("combinational.receipt.json", |value| {
            value["evidence"][0]["partitions"][0]["status"] = Value::String("timeout".to_owned());
        });
        let (outcome, _, admission, _, _, _, _) = decide(
            &manifest,
            Some(&timeout),
            &options("combinational.manifest.json"),
            &binding,
        );
        assert_eq!(outcome, Outcome::Fail);
        assert!(
            admission["reasons"][0]
                .as_str()
                .unwrap()
                .contains("timeout")
        );
    }

    /// An omitted required assertion stays a coverage gap.
    #[test]
    fn an_omitted_assertion_rejects_coverage() {
        let (outcome, _, reasons) = decision("hosted.manifest.json", "hosted.receipt.json");
        assert_eq!(outcome, Outcome::Fail);
        assert!(
            reasons
                .iter()
                .any(|reason| reason.contains("omitted at spec/tb.v:40")),
            "{reasons:?}"
        );
    }

    /// A read-only inspection never counts as admission.
    #[test]
    fn inspection_alone_stays_unverified() {
        let manifest = manifest("combinational.manifest.json");
        let binding = manifest_binding("combinational.manifest.json");
        let (outcome, inspection, admission, _, _, freshness, _) = decide(
            &manifest,
            None,
            &options("combinational.manifest.json"),
            &binding,
        );
        assert_eq!(outcome, Outcome::Unverified);
        assert_eq!(inspection["receipt"], "absent");
        assert_eq!(admission["state"], "inspection_only");
        assert_eq!(freshness["state"], "absent");
    }

    /// The Python consumer derives the same decisions from the fixture bytes.
    #[test]
    fn the_python_consumer_agrees_on_the_fixture_decisions() {
        let output = Command::new("python3")
            .args([
                "examples/hardware.py",
                "decisions",
                "src/validation/hardware/fixtures",
            ])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("The Python consumer runs");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let decisions: Vec<Value> = serde_json::from_slice(&output.stdout).unwrap();
        let outcomes: Vec<(&str, &str)> = decisions
            .iter()
            .map(|decision| {
                (
                    decision["manifest"].as_str().unwrap(),
                    decision["outcome"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            outcomes,
            [
                ("combinational.manifest.json", "accepted"),
                ("combinational-strategy.manifest.json", "accepted"),
                ("i32-tensor.manifest.json", "accepted"),
                ("hosted.manifest.json", "rejected"),
                ("unsupported-width.manifest.json", "unsupported"),
            ]
        );
    }

    /// A historical success marker never admits evidence.
    #[test]
    fn a_historical_check_state_rejects() {
        let receipt = rewrite("combinational.receipt.json", |value| {
            value["check"]["state"] = Value::String("historical".to_owned());
        });
        let (outcome, _, admission, _, _, _, _) = decide(
            &manifest("combinational.manifest.json"),
            Some(&receipt),
            &options("combinational.manifest.json"),
            &manifest_binding("combinational.manifest.json"),
        );
        assert_eq!(outcome, Outcome::Fail);
        assert!(
            admission["reasons"][0]
                .as_str()
                .unwrap()
                .contains("historical")
        );
    }

    /// A shallow bounded partition rejects a stronger bounded policy.
    #[test]
    fn a_shallow_bounded_depth_rejects() {
        let receipt = rewrite("combinational.receipt.json", |value| {
            value["evidence"][1]["bounded_depth"] = Value::from(4);
        });
        let (outcome, _, admission, _, _, _, _) = decide(
            &manifest("combinational.manifest.json"),
            Some(&receipt),
            &options("combinational.manifest.json"),
            &manifest_binding("combinational.manifest.json"),
        );
        assert_eq!(outcome, Outcome::Fail);
        assert!(
            admission["reasons"][0]
                .as_str()
                .unwrap()
                .contains("bounded depth")
        );
    }

    /// A timed-out partition rejects the claim that contains it.
    #[test]
    fn a_timed_out_partition_rejects() {
        let receipt = rewrite("combinational.receipt.json", |value| {
            value["evidence"][0]["partitions"][0]["status"] = Value::String("timeout".to_owned());
        });
        let (outcome, _, admission, _, _, _, _) = decide(
            &manifest("combinational.manifest.json"),
            Some(&receipt),
            &options("combinational.manifest.json"),
            &manifest_binding("combinational.manifest.json"),
        );
        assert_eq!(outcome, Outcome::Fail);
        assert!(
            admission["reasons"][0]
                .as_str()
                .unwrap()
                .contains("timeout")
        );
    }

    /// A device receipt needs its firmware and runtime identities.
    #[test]
    fn a_device_receipt_needs_firmware_and_runtime() {
        let receipt = rewrite("i32-tensor.receipt.json", |value| {
            value["execution"]["firmware"] = Value::Null;
        });
        let (outcome, _, admission, _, _, _, _) = decide(
            &manifest("i32-tensor.manifest.json"),
            Some(&receipt),
            &options("i32-tensor.manifest.json"),
            &manifest_binding("i32-tensor.manifest.json"),
        );
        assert_eq!(outcome, Outcome::Fail);
        assert!(
            admission["reasons"][0]
                .as_str()
                .unwrap()
                .contains("firmware")
        );
    }

    /// The manifest records a device observation as unattested.
    #[test]
    fn a_device_identity_is_never_attested() {
        let receipt = receipt("i32-tensor.receipt.json");
        let observation = receipt.execution.device_observation.unwrap();
        assert_eq!(observation.identity, "p150-serial-0042");
        assert!(!observation.attested);
        assert_eq!(receipt.execution.mode, ExecutionMode::Device);
        assert!(receipt.execution.instruction_stream.is_none());
    }

    /// Every required assertion field joins the frozen binding in every form.
    #[test]
    fn required_assertions_join_the_frozen_binding() {
        let original: Value =
            serde_json::from_str(&fixture("combinational.manifest.json")).unwrap();
        let original_binding = binding_sha256(&original).unwrap();
        let mut statement = original.clone();
        statement["required_assertions"][0]["statement"] =
            Value::String("signed x >> rhs".to_owned());
        let mut location = original.clone();
        location["required_assertions"][0]["location"] = Value::String("spec/shr.v:13".to_owned());
        let mut removed = original.clone();
        removed["required_assertions"] = json!([]);
        let mut added = original.clone();
        added["required_assertions"]
            .as_array_mut()
            .unwrap()
            .push(json!({
                "id": "exact-result",
                "location": "spec/shr.v:20",
                "statement": "the result is exact",
            }));
        let mut substituted = original.clone();
        substituted["required_assertions"][0]["id"] = Value::String("unsigned-shr".to_owned());
        let receipt = receipt("combinational.receipt.json");
        for (name, changed) in [
            ("statement", &statement),
            ("location", &location),
            ("removal", &removed),
            ("addition", &added),
            ("identity", &substituted),
        ] {
            let changed_binding = binding_sha256(changed).unwrap();
            assert_ne!(original_binding, changed_binding, "{name} kept the binding");
            let changed: Manifest = serde_json::from_value(changed.clone()).unwrap();
            let (outcome, _, admission, _, _, _, _) = decide(
                &changed,
                Some(&receipt),
                &options("changed"),
                &changed_binding,
            );
            assert_eq!(outcome, Outcome::Fail, "{name} admitted evidence");
            assert!(
                admission["reasons"]
                    .as_array()
                    .is_some_and(|reasons| !reasons.is_empty()),
                "{name} has no reason"
            );
        }
        let reversed: Value = serde_json::from_str(&fixture("hosted.manifest.json")).unwrap();
        let mut reordered = reversed.clone();
        reordered["required_assertions"]
            .as_array_mut()
            .unwrap()
            .reverse();
        assert_eq!(
            binding_sha256(&reversed).unwrap(),
            binding_sha256(&reordered).unwrap()
        );
    }

    /// A repeated, absent, or non-object assertion never joins the binding.
    #[test]
    fn a_malformed_required_assertion_never_binds() {
        let original: Value =
            serde_json::from_str(&fixture("combinational.manifest.json")).unwrap();
        let mut duplicated = original.clone();
        let repeated = duplicated["required_assertions"][0].clone();
        duplicated["required_assertions"]
            .as_array_mut()
            .unwrap()
            .push(repeated);
        assert!(binding_sha256(&duplicated).is_err());
        let decoded: Manifest = serde_json::from_value(duplicated).unwrap();
        assert!(validate_manifest(&decoded).is_err());
        for name in ["id", "location", "statement"] {
            let mut blank = original.clone();
            blank["required_assertions"][0][name] = Value::String(String::new());
            assert!(binding_sha256(&blank).is_err(), "{name} stayed bindable");
            let decoded: Manifest = serde_json::from_value(blank).unwrap();
            assert!(
                validate_manifest(&decoded).is_err(),
                "{name} passed validation"
            );
            let mut absent = original.clone();
            absent["required_assertions"][0]
                .as_object_mut()
                .unwrap()
                .remove(name);
            assert!(binding_sha256(&absent).is_err(), "{name} stayed bindable");
        }
        let mut scalar = original.clone();
        scalar["required_assertions"] = json!(["signed x >>> rhs"]);
        assert!(binding_sha256(&scalar).is_err());
        let mut object = original;
        object["required_assertions"] = json!({"id": "signed-shr"});
        assert!(binding_sha256(&object).is_err());
    }

    /// Coverage must bind the frozen statement, not only the identity or property.
    #[test]
    fn coverage_must_bind_the_required_statement() {
        let manifest = manifest("combinational.manifest.json");
        let binding = manifest_binding("combinational.manifest.json");
        let statement = rewrite("combinational.receipt.json", |value| {
            value["coverage"]["assertions"][0]["statement"] =
                Value::String("signed x >> rhs".to_owned());
        });
        let substituted = rewrite("combinational.receipt.json", |value| {
            value["coverage"]["assertions"][0]["id"] = Value::String("unsigned-shr".to_owned());
        });
        let blank = rewrite("combinational.receipt.json", |value| {
            value["coverage"]["assertions"][0]["statement"] = Value::String(String::new());
        });
        let duplicated = rewrite("combinational.receipt.json", |value| {
            let entry = value["coverage"]["assertions"][0].clone();
            value["coverage"]["assertions"]
                .as_array_mut()
                .unwrap()
                .push(entry);
        });
        for (name, receipt, gap) in [
            ("statement", &statement, "binds a different statement"),
            ("substituted", &substituted, "is unmapped"),
            ("blank", &blank, "binds a different statement"),
            ("duplicated", &duplicated, "repeats"),
        ] {
            let (outcome, _, _, _, gaps, _, _) = decide(
                &manifest,
                Some(receipt),
                &options("combinational.manifest.json"),
                &binding,
            );
            assert_eq!(outcome, Outcome::Fail, "{name} admitted coverage");
            assert!(
                gaps.iter().any(|entry| entry.contains(gap)),
                "{name}: {gaps:?}"
            );
        }
    }

    /// An earlier or absent binding version never admits evidence.
    #[test]
    fn an_earlier_binding_version_rejects() {
        let manifest = manifest("combinational.manifest.json");
        let binding = manifest_binding("combinational.manifest.json");
        let earlier = rewrite("combinational.receipt.json", |value| {
            value["subject"]["binding_version"] = Value::from(1);
        });
        let absent = rewrite("combinational.receipt.json", |value| {
            value["subject"]
                .as_object_mut()
                .unwrap()
                .remove("binding_version");
        });
        for (name, receipt) in [("earlier", &earlier), ("absent", &absent)] {
            let (outcome, _, admission, _, _, _, _) = decide(
                &manifest,
                Some(receipt),
                &options("combinational.manifest.json"),
                &binding,
            );
            assert_eq!(outcome, Outcome::Fail, "{name} admitted evidence");
            assert!(
                admission["reasons"]
                    .as_array()
                    .is_some_and(|reasons| reasons.iter().any(|reason| reason
                        .as_str()
                        .unwrap()
                        .contains("frozen identity version"))),
                "{name}: {admission}"
            );
        }
    }

    /// The Python consumer derives the same canonical digest for every manifest.
    #[test]
    fn the_python_consumer_agrees_on_the_frozen_digests() {
        for name in [
            "combinational.manifest.json",
            "combinational-strategy.manifest.json",
            "i32-tensor.manifest.json",
            "hosted.manifest.json",
            "unsupported-width.manifest.json",
        ] {
            let path = format!("src/validation/hardware/fixtures/{name}");
            let output = Command::new("python3")
                .args(["examples/hardware.py", "inspect", "manifest", &path])
                .current_dir(env!("CARGO_MANIFEST_DIR"))
                .output()
                .expect("The Python consumer runs");
            assert!(
                output.status.success(),
                "{name}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let report: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(report["binding_version"], BINDING_VERSION, "{name}");
            assert_eq!(
                report["binding_sha256"].as_str().unwrap(),
                manifest_binding(name),
                "{name}"
            );
        }
    }

    /// An expected partition is invariant for one binding.
    #[test]
    fn an_omitted_partition_lacks_the_expected_inventory() {
        let manifest = manifest("i32-tensor.manifest.json");
        let binding = manifest_binding("i32-tensor.manifest.json");
        let pruned = rewrite("i32-tensor.receipt.json", |value| {
            value["evidence"][0]["partitions"]
                .as_array_mut()
                .unwrap()
                .pop();
        });
        let duplicated = rewrite("i32-tensor.receipt.json", |value| {
            let partition = value["evidence"][0]["partitions"][0].clone();
            value["evidence"][0]["partitions"]
                .as_array_mut()
                .unwrap()
                .push(partition);
        });
        let substituted = rewrite("i32-tensor.receipt.json", |value| {
            value["evidence"][0]["partitions"][1]["id"] = Value::String("row-2".to_owned());
        });
        let unchecked = rewrite("i32-tensor.receipt.json", |value| {
            value["evidence"][0]["partitions"][0]["status"] = Value::String("unchecked".to_owned());
        });
        let completed = rewrite("i32-tensor.receipt.json", |value| {
            value["evidence"][0]["partitions"]
                .as_array_mut()
                .unwrap()
                .pop();
            value["coverage"]["completion"] =
                Value::String("provider-declared-complete".to_owned());
        });
        for (name, receipt, expected) in [
            ("pruned", &pruned, "lacks the expected partition row-1"),
            ("duplicated", &duplicated, "repeats the partition row-0"),
            (
                "substituted",
                &substituted,
                "lacks the expected partition row-1",
            ),
            ("unchecked", &unchecked, "reports unchecked"),
            (
                "completed",
                &completed,
                "lacks the expected partition row-1",
            ),
        ] {
            let (outcome, _, admission, _, _, _, _) = decide(
                &manifest,
                Some(receipt),
                &options("i32-tensor.manifest.json"),
                &binding,
            );
            assert_eq!(outcome, Outcome::Fail, "{name} admitted evidence");
            assert!(
                admission["reasons"]
                    .as_array()
                    .is_some_and(|reasons| reasons
                        .iter()
                        .any(|reason| reason.as_str().unwrap().contains(expected))),
                "{name}: {admission}"
            );
        }
        let unexpected = rewrite("i32-tensor.receipt.json", |value| {
            let partition = value["evidence"][0]["partitions"][0].clone();
            value["evidence"][0]["partitions"]
                .as_array_mut()
                .unwrap()
                .push(Value::Object({
                    let mut object = partition.as_object().unwrap().clone();
                    object.insert("id".to_owned(), Value::String("row-9".to_owned()));
                    object
                }));
        });
        let (outcome, _, admission, _, _, _, _) = decide(
            &manifest,
            Some(&unexpected),
            &options("i32-tensor.manifest.json"),
            &binding,
        );
        assert_eq!(outcome, Outcome::Fail);
        assert!(
            admission["reasons"]
                .as_array()
                .is_some_and(|reasons| reasons.iter().any(|reason| reason
                    .as_str()
                    .unwrap()
                    .contains("unexpected partition row-9"))),
            "{admission}"
        );
    }

    /// The frozen inventory binds admission, and an absent one never establishes completeness.
    #[test]
    fn the_expected_inventory_binds_admission() {
        let mut changed: Value =
            serde_json::from_str(&fixture("i32-tensor.manifest.json")).unwrap();
        changed["contract"]["acceptance"]["inventory"]["claims"][0]["partitions"][1] =
            Value::String("row-2".to_owned());
        let changed_binding = binding_sha256(&changed).unwrap();
        let changed: Manifest = serde_json::from_value(changed).unwrap();
        let receipt = receipt("i32-tensor.receipt.json");
        let (outcome, _, admission, _, _, _, _) = decide(
            &changed,
            Some(&receipt),
            &options("changed"),
            &changed_binding,
        );
        assert_eq!(outcome, Outcome::Fail);
        assert!(
            admission["reasons"]
                .as_array()
                .is_some_and(|reasons| reasons.iter().any(|reason| reason
                    .as_str()
                    .unwrap()
                    .contains("binds frozen manifest"))),
            "{admission}"
        );
        let mut strategy: Value =
            serde_json::from_str(&fixture("i32-tensor.manifest.json")).unwrap();
        strategy["contract"]["acceptance"]["inventory"]["strategy"] =
            Value::String("by-kernel".to_owned());
        assert_ne!(
            manifest_binding("i32-tensor.manifest.json"),
            binding_sha256(&strategy).unwrap()
        );
        let mut legacy: Value = serde_json::from_str(&fixture("i32-tensor.manifest.json")).unwrap();
        legacy["contract"]["acceptance"]
            .as_object_mut()
            .unwrap()
            .remove("inventory");
        let legacy_binding = binding_sha256(&legacy).unwrap();
        let legacy: Manifest = serde_json::from_value(legacy).unwrap();
        let (outcome, _, admission, _, _, _, _) =
            decide(&legacy, Some(&receipt), &options("legacy"), &legacy_binding);
        assert_eq!(outcome, Outcome::Fail);
        assert!(
            admission["reasons"]
                .as_array()
                .is_some_and(|reasons| reasons.iter().any(|reason| reason
                    .as_str()
                    .unwrap()
                    .contains("declares no expected inventory"))),
            "{admission}"
        );
        let mut property: Value =
            serde_json::from_str(&fixture("i32-tensor.manifest.json")).unwrap();
        property["contract"]["acceptance"]["inventory"]["properties"][0]["imported_property"] =
            Value::String("prop_other".to_owned());
        let property_binding = binding_sha256(&property).unwrap();
        let property: Manifest = serde_json::from_value(property).unwrap();
        let (outcome, _, admission, _, _, _, _) = decide(
            &property,
            Some(&receipt),
            &options("property"),
            &property_binding,
        );
        assert_eq!(outcome, Outcome::Fail);
        assert!(
            admission["reasons"]
                .as_array()
                .is_some_and(|reasons| reasons.iter().any(|reason| reason
                    .as_str()
                    .unwrap()
                    .contains("must import the property prop_other"))),
            "{admission}"
        );
    }

    /// A declared alternative strategy admits only its own evidence.
    #[test]
    fn an_alternative_partition_strategy_admits_under_its_own_binding() {
        let (outcome, admission, reasons) = decision(
            "combinational-strategy.manifest.json",
            "combinational-strategy.receipt.json",
        );
        assert_eq!(outcome, Outcome::Pass, "{reasons:?}");
        assert_eq!(admission["state"], "accepted");
        let (outcome, _, admission, _, _, _, _) = decide(
            &manifest("combinational-strategy.manifest.json"),
            Some(&receipt("combinational.receipt.json")),
            &options("combinational-strategy.manifest.json"),
            &manifest_binding("combinational-strategy.manifest.json"),
        );
        assert_eq!(outcome, Outcome::Fail);
        assert!(
            admission["reasons"]
                .as_array()
                .is_some_and(|reasons| reasons.iter().any(|reason| reason
                    .as_str()
                    .unwrap()
                    .contains("binds frozen manifest"))),
            "{admission}"
        );
        let (outcome, _, admission, _, _, _, _) = decide(
            &manifest("combinational.manifest.json"),
            Some(&receipt("combinational-strategy.receipt.json")),
            &options("combinational.manifest.json"),
            &manifest_binding("combinational.manifest.json"),
        );
        assert_eq!(outcome, Outcome::Fail);
        assert!(
            admission["reasons"]
                .as_array()
                .is_some_and(|reasons| reasons.iter().any(|reason| reason
                    .as_str()
                    .unwrap()
                    .contains("binds frozen manifest"))),
            "{admission}"
        );
    }

    /// A malformed inventory refuses manifest validation.
    #[test]
    fn a_malformed_inventory_refuses_validation() {
        let original: Value = serde_json::from_str(&fixture("i32-tensor.manifest.json")).unwrap();
        for (name, edit) in [
            (
                "duplicate claim",
                Box::new(|value: &mut Value| {
                    let entry = value["contract"]["acceptance"]["inventory"]["claims"][0].clone();
                    value["contract"]["acceptance"]["inventory"]["claims"]
                        .as_array_mut()
                        .unwrap()
                        .push(entry);
                }) as Box<dyn Fn(&mut Value)>,
            ),
            (
                "duplicate partition",
                Box::new(|value: &mut Value| {
                    let entry =
                        value["contract"]["acceptance"]["inventory"]["claims"][0]["partitions"][0]
                            .clone();
                    value["contract"]["acceptance"]["inventory"]["claims"][0]["partitions"]
                        .as_array_mut()
                        .unwrap()
                        .push(entry);
                }),
            ),
            (
                "empty strategy",
                Box::new(|value: &mut Value| {
                    value["contract"]["acceptance"]["inventory"]["strategy"] =
                        Value::String(String::new());
                }),
            ),
            (
                "unknown assertion",
                Box::new(|value: &mut Value| {
                    value["contract"]["acceptance"]["inventory"]["properties"][0]["assertion"] =
                        Value::String("absent-assertion".to_owned());
                }),
            ),
            (
                "empty property",
                Box::new(|value: &mut Value| {
                    value["contract"]["acceptance"]["inventory"]["properties"][0]["imported_property"] =
                        Value::String(String::new());
                }),
            ),
        ] {
            let mut changed = original.clone();
            edit(&mut changed);
            let changed: Manifest = serde_json::from_value(changed).unwrap();
            assert!(
                validate_manifest(&changed).is_err(),
                "{name} passed validation"
            );
        }
    }
}
