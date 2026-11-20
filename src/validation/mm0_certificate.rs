//! Admission of caller-frozen MM0 certificates with the pinned parser-enabled `mm0-c` checker.
//!
//! The caller freezes the flattened specification, theorem inventory, definitions, axiom
//! declarations, subject identities, and checker profile before any proof producer runs.
//! This lane authenticates the pinned checker closure, re-derives the expected claim from the
//! exact subject bytes, runs the checker as a bounded subprocess, and runs required controls.
//! The producer never runs here. An accepted certificate is experimental model-level evidence.

mod checker;
mod controls;
mod spec;
mod subject;
#[cfg(test)]
mod tests;

use super::{CommonOptions, Outcome, Session, sentence};
use anyhow::{Context, Result, ensure};
use checker::{CheckerVerdict, Executable, RunRecord, Tools, sha256_bytes};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use spec::{Kind, MathTerm, Statement};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use subject::Model;

const SCHEMA: u64 = 1;
const REQUEST_KIND: &str = "compiler-lab-mm0-certificate-request";
const REPORT_KIND: &str = "compiler-lab-mm0-certificate-report";
/// The claim and representation profile of the first certificate family.
pub(crate) const OBLIGATION_PROFILE: &str = "ngraph-i64-wrapping-v1";
const MAX_PROOF_BYTES: u64 = 512 << 20;
const MAX_REQUEST_BYTES: u64 = 4 << 20;
const MODULUS: u128 = 1 << 64;
/// Declarations of the pinned base theory that the arithmetic interpretation reads.
const ANCHORS: [(&str, &str); 12] = [
    ("d0", "term d0: nat;"),
    ("suc", "term suc (n: nat): nat;"),
    ("add", "term add (a b: nat): nat;"),
    ("mul", "term mul (a b: nat): nat;"),
    ("h2n", "term h2n: hex > nat;"),
    ("eq", "term eq (a b: nat): wff;"),
    ("eq notation", "infixl eq: $=$ prec 50;"),
    ("cons", "def cons (a b: nat): nat = $ suc (a, b) $;"),
    ("cons notation", "infixr cons: $:$ prec 91;"),
    ("mod", "def mod (a b: nat): nat;"),
    (
        "divmod",
        "theorem divmod (a b: nat): $ b * (a // b) + a % b = a $;",
    ),
    (
        "modlt",
        "theorem modlt (a b: nat): $ b != 0 -> a % b < b $;",
    ),
];
const AUTHORITY: &str = "An accepted MM0 certificate is experimental model-level evidence for the reconstructed claim only. It grants no Lean admission, no other evidence family's authority, no deployment gate, and no promotion.";

#[derive(clap::Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Pinned MM0 checker closure from nix/setup-mm0-certificate.py
    #[arg(long)]
    pub tools_root: Option<PathBuf>,
    /// Caller-frozen certificate request JSON
    #[arg(long)]
    pub request: Option<PathBuf>,
    /// Replay a retained admission without the proof producer
    #[arg(long)]
    pub replay: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    schema: u64,
    kind: String,
    frozen: Frozen,
    presented: Presented,
}

/// Everything that the caller fixes before a proof producer runs.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Frozen {
    checker: CheckerRequest,
    obligation_profile: String,
    specification: FrozenSpecification,
    approved_axioms: Vec<String>,
    definitions: Vec<String>,
    interpretation: Interpretation,
    obligations: Vec<Obligation>,
    subjects: Vec<FrozenSubject>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct CheckerRequest {
    profile: String,
    build: String,
    flags: Vec<String>,
    defines: Vec<String>,
    parser_enabled: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct FrozenSpecification {
    theory_sha256: String,
    imports: Vec<String>,
    flattened_sha256: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Interpretation {
    modulus: String,
    add: String,
    mul: String,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Role {
    /// Equality of every ordered output of the original and rewritten graphs, for all inputs.
    EndpointEquivalence,
    /// The wrapping sum of one certified fold step.
    FoldFact,
    /// A frozen declaration without a subject reconstruction.
    Lemma,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Obligation {
    role: Role,
    declaration: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    step: Option<usize>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct FrozenSubject {
    name: String,
    representation: String,
    certificate_format: String,
    before_sha256: String,
    after_sha256: String,
    certificate_sha256: String,
}

/// Paths of the presented artifacts, relative to the request file.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Presented {
    theory: PathBuf,
    specification: PathBuf,
    proof: PathBuf,
    subjects: BTreeMap<String, PresentedSubject>,
    /// An optional untrusted producer receipt, retained verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    generator: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PresentedSubject {
    before: PathBuf,
    after: PathBuf,
    certificate: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SubjectBytes {
    before: Vec<u8>,
    after: Vec<u8>,
    certificate: Vec<u8>,
}

/// One submission: the frozen request and the presented bytes.
#[derive(Debug, Clone)]
pub(crate) struct Material {
    frozen: Frozen,
    theory: Vec<u8>,
    specification: Vec<u8>,
    subjects: BTreeMap<String, SubjectBytes>,
    /// The checked files. Their bytes are the presented specification and proof.
    specification_path: PathBuf,
    proof_path: PathBuf,
}

/// Admission stages in report order. Semantic stages precede digest identities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Stage {
    Request,
    CheckerProfile,
    CheckerIdentity,
    SpecificationParse,
    AssumptionPolicy,
    Definitions,
    Interpretation,
    Obligations,
    ClaimReconstruction,
    TheoryAuthentication,
    SpecificationIdentity,
    SubjectIdentity,
    LogicalCheck,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Verdict {
    Passed,
    Refused,
    Unsupported,
    Unavailable,
    Timeout,
    ResourceExhausted,
    StorageLimit,
    ToolFailure,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Check {
    stage: Stage,
    verdict: Verdict,
    detail: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    findings: Vec<String>,
}

impl Check {
    fn new(stage: Stage, findings: Vec<String>, passed: &str) -> Self {
        let verdict = if findings.is_empty() {
            Verdict::Passed
        } else {
            Verdict::Refused
        };
        let detail = if findings.is_empty() {
            sentence(passed.to_owned())
        } else {
            sentence(findings[0].clone())
        };
        Self {
            stage,
            verdict,
            detail,
            findings,
        }
    }

    fn with(stage: Stage, verdict: Verdict, detail: impl Into<String>) -> Self {
        Self {
            stage,
            verdict,
            detail: sentence(detail.into()),
            findings: Vec::new(),
        }
    }
}

/// The admission class. Every class except `accepted` is nonaccepting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Admission {
    Accepted,
    Refused,
    Unsupported,
    Unavailable,
    Timeout,
    ResourceExhausted,
    StorageLimit,
    ToolFailure,
    CheckerDisagreement,
    InvalidControlFailure,
}

impl Admission {
    fn outcome(self) -> Outcome {
        match self {
            Self::Accepted => Outcome::Pass,
            Self::Refused => Outcome::Fail,
            Self::Unsupported => Outcome::Unsupported,
            Self::Unavailable => Outcome::Unavailable,
            Self::Timeout => Outcome::Timeout,
            Self::StorageLimit => Outcome::StorageLimit,
            Self::ToolFailure => Outcome::HarnessError,
            Self::ResourceExhausted | Self::CheckerDisagreement | Self::InvalidControlFailure => {
                Outcome::Unverified
            }
        }
    }
}

/// The result of one evaluation of a submission.
#[derive(Debug, Clone)]
pub(crate) struct Evaluation {
    checks: Vec<Check>,
    claims: Vec<Value>,
    inventory: Value,
    run: Option<RunRecord>,
}

impl Evaluation {
    fn check(&self, stage: Stage) -> Option<&Check> {
        self.checks.iter().find(|check| check.stage == stage)
    }

    /// The first stage, in report order, with the given verdict.
    fn first(&self, verdict: Verdict) -> Option<Stage> {
        let mut stages: Vec<&Check> = self.checks.iter().collect();
        stages.sort_by_key(|check| check.stage);
        stages
            .into_iter()
            .find(|check| check.verdict == verdict)
            .map(|check| check.stage)
    }
}

/// Combine stage verdicts, the replay comparison, and the control result into one class.
pub(crate) fn admission(
    evaluation: &Evaluation,
    controls_passed: bool,
    disagreement: bool,
) -> (Admission, Option<Stage>) {
    if disagreement {
        return (Admission::CheckerDisagreement, Some(Stage::LogicalCheck));
    }
    for (verdict, class) in [
        (Verdict::Refused, Admission::Refused),
        (Verdict::Unsupported, Admission::Unsupported),
        (Verdict::Timeout, Admission::Timeout),
        (Verdict::StorageLimit, Admission::StorageLimit),
        (Verdict::Unavailable, Admission::Unavailable),
        (Verdict::ResourceExhausted, Admission::ResourceExhausted),
        (Verdict::ToolFailure, Admission::ToolFailure),
    ] {
        if let Some(stage) = evaluation.first(verdict) {
            return (class, Some(stage));
        }
    }
    let complete = [
        Stage::Request,
        Stage::CheckerProfile,
        Stage::CheckerIdentity,
        Stage::SpecificationParse,
        Stage::AssumptionPolicy,
        Stage::Definitions,
        Stage::Interpretation,
        Stage::Obligations,
        Stage::ClaimReconstruction,
        Stage::TheoryAuthentication,
        Stage::SpecificationIdentity,
        Stage::SubjectIdentity,
        Stage::LogicalCheck,
    ]
    .iter()
    .all(|stage| {
        evaluation
            .check(*stage)
            .is_some_and(|check| check.verdict == Verdict::Passed)
    });
    if !complete {
        return (Admission::Unavailable, None);
    }
    if !controls_passed {
        return (Admission::InvalidControlFailure, None);
    }
    (Admission::Accepted, None)
}

/// The tools and pins that every evaluation shares.
pub(crate) struct Shared<'a> {
    pins: &'a checker::Pins,
    tools: std::result::Result<&'a Tools, &'a Check>,
}

impl Shared<'_> {
    fn base(&self) -> Option<&BTreeMap<String, String>> {
        self.tools.ok().map(|tools| &tools.base)
    }
}

/// Which pinned executable checks the submission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CheckerChoice {
    Qualified,
    Negative,
}

fn is_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn safe_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn canonical_set(texts: &[String], kind: Kind, findings: &mut Vec<String>) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    for text in texts {
        match spec::declaration(text) {
            Ok(statement) if statement.kind == kind => {
                if !set.insert(statement.canonical()) {
                    findings.push(format!(
                        "The frozen {} {} repeats",
                        kind.label(),
                        statement.name.unwrap_or_default()
                    ));
                }
            }
            Ok(statement) => findings.push(format!(
                "The frozen entry {} is a {}, not a {}",
                statement.name.unwrap_or_default(),
                statement.kind.label(),
                kind.label()
            )),
            Err(error) => findings.push(format!(
                "A frozen {} does not parse: {error:#}",
                kind.label()
            )),
        }
    }
    set
}

/// Structural checks of the frozen request that need no specification.
fn request_check(material: &Material, pins: &checker::Pins) -> Check {
    let frozen = &material.frozen;
    let mut findings = Vec::new();
    let mut unsupported = Vec::new();
    if frozen.obligation_profile != OBLIGATION_PROFILE {
        unsupported.push(format!(
            "The obligation profile {} is not {OBLIGATION_PROFILE}",
            frozen.obligation_profile
        ));
    }
    for digest in [
        &frozen.specification.theory_sha256,
        &frozen.specification.flattened_sha256,
    ] {
        if !is_digest(digest) {
            findings.push(format!("The frozen digest {digest} is not a SHA-256 value"));
        }
    }
    if frozen.specification.imports.is_empty() {
        findings.push("The frozen specification names no base theory import".into());
    }
    for import in &frozen.specification.imports {
        if !pins.mm0.base_theory.contains_key(import) {
            findings.push(format!(
                "The frozen import {import} is not a pinned base theory file"
            ));
        }
    }
    if frozen.obligations.is_empty() {
        findings.push("The frozen theorem inventory is empty".into());
    }
    if !frozen
        .obligations
        .iter()
        .any(|obligation| obligation.role == Role::EndpointEquivalence)
    {
        findings.push("The frozen inventory has no endpoint-equivalence obligation".into());
    }
    let subjects: BTreeSet<&str> = frozen
        .subjects
        .iter()
        .map(|item| item.name.as_str())
        .collect();
    if subjects.len() != frozen.subjects.len() {
        findings.push("A frozen subject name repeats".into());
    }
    for item in &frozen.subjects {
        if !safe_name(&item.name) {
            findings.push(format!("The subject name {} is not a safe name", item.name));
        }
        if item.representation != subject::REPRESENTATION {
            unsupported.push(format!(
                "The subject representation {} is not {}",
                item.representation,
                subject::REPRESENTATION
            ));
        }
        if item.certificate_format != subject::CERTIFICATE {
            unsupported.push(format!(
                "The certificate format {} is not {}",
                item.certificate_format,
                subject::CERTIFICATE
            ));
        }
        for digest in [
            &item.before_sha256,
            &item.after_sha256,
            &item.certificate_sha256,
        ] {
            if !is_digest(digest) {
                findings.push(format!("The frozen digest {digest} is not a SHA-256 value"));
            }
        }
    }
    let presented: BTreeSet<&str> = material.subjects.keys().map(String::as_str).collect();
    if presented != subjects {
        findings.push("The presented subjects differ from the frozen subjects".into());
    }
    let mut names = BTreeSet::new();
    for obligation in &frozen.obligations {
        match spec::declaration(&obligation.declaration) {
            Ok(statement) if statement.kind == Kind::Theorem => {
                let name = statement.name.clone().unwrap_or_default();
                if !names.insert(name.clone()) {
                    findings.push(format!("The obligation theorem {name} repeats"));
                }
            }
            Ok(statement) => findings.push(format!(
                "The obligation {} is a {}, not a theorem",
                statement.name.unwrap_or_default(),
                statement.kind.label()
            )),
            Err(error) => findings.push(format!("An obligation does not parse: {error:#}")),
        }
        match (obligation.role, &obligation.subject) {
            (Role::Lemma, None) => {}
            (Role::Lemma, Some(_)) => findings.push("A lemma obligation names a subject".into()),
            (_, Some(name)) if subjects.contains(name.as_str()) => {}
            (_, _) => findings.push(format!(
                "A {:?} obligation names no frozen subject",
                obligation.role
            )),
        }
        if obligation.step.is_some() && obligation.role != Role::FoldFact {
            findings.push("Only a fold-fact obligation can name a certificate step".into());
        }
    }
    let mut set_findings = Vec::new();
    canonical_set(&frozen.approved_axioms, Kind::Axiom, &mut set_findings);
    canonical_set(&frozen.definitions, Kind::Def, &mut set_findings);
    findings.extend(set_findings);
    if !findings.is_empty() {
        return Check::new(Stage::Request, findings, "");
    }
    if !unsupported.is_empty() {
        let mut check = Check::with(Stage::Request, Verdict::Unsupported, unsupported[0].clone());
        check.findings = unsupported;
        return check;
    }
    Check::new(
        Stage::Request,
        Vec::new(),
        "The frozen request names one supported profile, a nonempty inventory, and exact digests",
    )
}

fn checker_profile_check(frozen: &CheckerRequest, pins: &checker::Pins) -> Check {
    let mut findings = Vec::new();
    if frozen.profile != pins.profile {
        findings.push(format!(
            "The requested checker profile {} is not {}",
            frozen.profile, pins.profile
        ));
    }
    if frozen.build != pins.checker.build {
        findings.push(format!(
            "The requested build {} differs from the qualified build {}",
            frozen.build, pins.checker.build
        ));
    }
    if frozen.flags != pins.checker.flags {
        findings.push(format!(
            "The requested flags {:?} differ from the qualified flags {:?}",
            frozen.flags, pins.checker.flags
        ));
    }
    if frozen.defines != pins.checker.defines {
        findings.push(format!(
            "The requested defines {:?} differ from the qualified defines {:?}",
            frozen.defines, pins.checker.defines
        ));
    }
    for define in &frozen.defines {
        if pins.checker.prohibited_defines.contains(define) {
            findings.push(format!("The define {define} is prohibited in this profile"));
        }
    }
    if !frozen.parser_enabled {
        findings
            .push("A checker without the specification parser cannot satisfy this profile".into());
    }
    Check::new(
        Stage::CheckerProfile,
        findings,
        "The frozen checker settings equal the qualified parser-enabled profile",
    )
}

fn checker_identity_check(context: &Shared<'_>, choice: CheckerChoice) -> Check {
    let tools = match context.tools {
        Ok(tools) => tools,
        Err(check) => return check.clone(),
    };
    let executable = match choice {
        CheckerChoice::Qualified => &tools.checker,
        CheckerChoice::Negative => &tools.negative,
    };
    let system = checker::host_system();
    if tools.checker.pinned_sha256.is_none() || tools.time.pinned_sha256.is_none() {
        return Check::with(
            Stage::CheckerIdentity,
            Verdict::Unsupported,
            format!("The profile qualifies no checker binary for host system {system}"),
        );
    }
    let mut findings = Vec::new();
    if choice == CheckerChoice::Negative || !executable.parser_enabled {
        findings.push(format!(
            "The executable {} is the NO_PARSER build, not the qualified checker",
            executable.path.display()
        ));
    }
    if executable.sha256 != tools.checker.pinned_sha256.clone().unwrap_or_default() {
        findings.push(format!(
            "The checker digest {} differs from the qualified digest",
            executable.sha256
        ));
    }
    if !tools.time.qualified() {
        findings.push("The measurement wrapper differs from its pinned digest".into());
    }
    Check::new(
        Stage::CheckerIdentity,
        findings,
        "The closure is the canonical pinned derivation and the checker binary is qualified",
    )
}

/// Parsed facts of the presented specification.
struct Parsed {
    statements: Vec<Statement>,
}

impl Parsed {
    fn named(&self, kind: Kind, name: &str) -> Option<(usize, &Statement)> {
        self.statements.iter().enumerate().find(|(_, statement)| {
            statement.kind == kind && statement.name.as_deref() == Some(name)
        })
    }
}

/// Canonical declarations of the authenticated base library by kind.
fn base_declarations(base: &BTreeMap<String, String>) -> Result<BTreeMap<String, Kind>> {
    let mut declarations = BTreeMap::new();
    for text in base.values() {
        for statement in spec::statements(text)? {
            if statement.kind != Kind::Import {
                declarations.insert(statement.canonical(), statement.kind);
            }
        }
    }
    Ok(declarations)
}

fn assumption_check(
    parsed: &Parsed,
    frozen: &Frozen,
    base: Option<&BTreeMap<String, Kind>>,
) -> Check {
    let mut findings = Vec::new();
    let approved = canonical_set(&frozen.approved_axioms, Kind::Axiom, &mut findings);
    let mut presented = BTreeSet::new();
    for statement in parsed
        .statements
        .iter()
        .filter(|item| item.kind == Kind::Axiom)
    {
        let canonical = statement.canonical();
        let name = statement.name.clone().unwrap_or_default();
        if spec::arbitrary_proposition(statement) {
            findings.push(format!(
                "The axiom {name} concludes an arbitrary proposition: {canonical}"
            ));
        } else if !approved.contains(&canonical) {
            findings.push(format!(
                "The axiom {name} is not an approved declaration: {canonical}"
            ));
        }
        if !presented.insert(canonical) {
            findings.push(format!("The axiom declaration {name} repeats"));
        }
    }
    for missing in approved.difference(&presented) {
        findings.push(format!(
            "The approved axiom is absent from the specification: {missing}"
        ));
    }
    match base {
        Some(base) => {
            for axiom in &approved {
                if base.get(axiom) != Some(&Kind::Axiom) {
                    findings.push(format!(
                        "The approved axiom is not a pinned base-theory declaration: {axiom}"
                    ));
                }
            }
        }
        None => {
            return Check::with(
                Stage::AssumptionPolicy,
                if findings.is_empty() {
                    Verdict::Unavailable
                } else {
                    Verdict::Refused
                },
                findings
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "The pinned base theory is unavailable".into()),
            );
        }
    }
    Check::new(
        Stage::AssumptionPolicy,
        findings,
        "Every axiom is an approved pinned base-theory declaration, and none proves an arbitrary proposition",
    )
}

/// Caller definitions are the definitions outside the pinned base library.
fn caller_statements<'a>(
    parsed: &'a Parsed,
    base: &BTreeMap<String, Kind>,
    kind: Kind,
) -> Vec<&'a Statement> {
    parsed
        .statements
        .iter()
        .filter(|statement| statement.kind == kind && !base.contains_key(&statement.canonical()))
        .collect()
}

fn definitions_check(
    parsed: &Parsed,
    frozen: &Frozen,
    base: Option<&BTreeMap<String, Kind>>,
) -> Check {
    let Some(base) = base else {
        return Check::with(
            Stage::Definitions,
            Verdict::Unavailable,
            "The pinned base theory is unavailable",
        );
    };
    let mut findings = Vec::new();
    let expected = canonical_set(&frozen.definitions, Kind::Def, &mut findings);
    let mut presented = BTreeSet::new();
    for statement in caller_statements(parsed, base, Kind::Def) {
        let name = statement.name.clone().unwrap_or_default();
        if statement.body.is_none() {
            findings.push(format!(
                "The caller definition {name} is abstract, so the proof file would choose its meaning"
            ));
        }
        if !expected.contains(&statement.canonical()) {
            findings.push(format!(
                "The definition {name} differs from the frozen definitions: {}",
                statement.canonical()
            ));
        }
        presented.insert(statement.canonical());
    }
    for missing in expected.difference(&presented) {
        findings.push(format!("The frozen definition is absent: {missing}"));
    }
    Check::new(
        Stage::Definitions,
        findings,
        "The caller definitions equal the frozen definitions",
    )
}

fn template(text: &str) -> String {
    spec::declaration(text)
        .map(|statement| statement.canonical())
        .unwrap_or_default()
}

fn interpretation_check(parsed: &Parsed, frozen: &Frozen) -> Check {
    let mut findings = Vec::new();
    let names = &frozen.interpretation;
    for (label, text) in ANCHORS {
        let anchor = template(text);
        if !parsed
            .statements
            .iter()
            .any(|statement| statement.canonical() == anchor)
        {
            findings.push(format!(
                "The interpretation anchor {label} is absent: {text}"
            ));
        }
    }
    for digit in 0..16u32 {
        let digit = char::from_digit(digit, 16).unwrap_or('0');
        let value = digit.to_digit(16).unwrap_or(0);
        let anchor = template(&format!("axiom h2n{digit}: $ x{digit} = {value} $;"));
        if !parsed
            .statements
            .iter()
            .any(|statement| statement.canonical() == anchor)
        {
            findings.push(format!("The hexadecimal digit axiom h2n{digit} is absent"));
        }
    }
    let environment = spec::Environment::new(&parsed.statements);
    match (&environment, parsed.named(Kind::Def, &names.modulus)) {
        (Ok(environment), Some((index, statement)))
            if statement.binders.is_empty() && statement.body.is_some() =>
        {
            let value = statement.body.as_ref().and_then(|body| {
                environment
                    .parse(body, &BTreeSet::new(), index)
                    .ok()
                    .and_then(|term| spec::numeral(environment, &term, index))
            });
            if value != Some(MODULUS) {
                findings.push(format!(
                    "The modulus {} does not denote 2^64",
                    names.modulus
                ));
            }
        }
        (Err(error), _) => findings.push(format!("The notations do not parse: {error:#}")),
        _ => findings.push(format!(
            "The modulus definition {} is absent or has arguments",
            names.modulus
        )),
    }
    for (name, operation) in [(&names.add, "+"), (&names.mul, "*")] {
        let expected = template(&format!(
            "def {name} (a b: nat): nat = $ (a {operation} b) % {} $;",
            names.modulus
        ));
        match parsed.named(Kind::Def, name) {
            Some((_, statement)) if statement.canonical() == expected => {}
            Some((_, statement)) => findings.push(format!(
                "The interpretation operation {name} is not 64-bit wrapping {operation}: {}",
                statement.canonical()
            )),
            None => findings.push(format!("The interpretation operation {name} is absent")),
        }
    }
    Check::new(
        Stage::Interpretation,
        findings,
        "The interpretation reads wrapping I64 add and mul as Peano operations modulo 2^64",
    )
}

fn obligations_check(
    parsed: &Parsed,
    frozen: &Frozen,
    base: Option<&BTreeMap<String, Kind>>,
) -> Check {
    let mut findings = Vec::new();
    let mut expected = BTreeSet::new();
    let mut conclusions = BTreeSet::new();
    for obligation in &frozen.obligations {
        let Ok(declaration) = spec::declaration(&obligation.declaration) else {
            findings.push("An obligation declaration does not parse".into());
            continue;
        };
        let name = declaration.name.clone().unwrap_or_default();
        expected.insert(declaration.canonical());
        if let Some(conclusion) = declaration.conclusion() {
            conclusions.insert(conclusion.to_owned());
        }
        match parsed.named(Kind::Theorem, &name) {
            Some((_, statement)) if statement.canonical() == declaration.canonical() => {}
            Some((_, statement)) => findings.push(format!(
                "The theorem {name} differs from its frozen obligation: {}",
                statement.canonical()
            )),
            None => findings.push(format!("The required theorem {name} is missing")),
        }
    }
    for statement in parsed
        .statements
        .iter()
        .filter(|item| item.kind == Kind::Axiom)
    {
        if statement
            .conclusion()
            .is_some_and(|conclusion| conclusions.contains(conclusion))
        {
            findings.push(format!(
                "The axiom {} declares a required conclusion",
                statement.name.clone().unwrap_or_default()
            ));
        }
    }
    if let Some(base) = base {
        for statement in caller_statements(parsed, base, Kind::Theorem) {
            if !expected.contains(&statement.canonical()) {
                findings.push(format!(
                    "The caller theorem {} is not in the frozen inventory",
                    statement.name.clone().unwrap_or_default()
                ));
            }
        }
    }
    Check::new(
        Stage::Obligations,
        findings,
        "Every frozen theorem is present exactly, and no axiom states one",
    )
}

/// Read MM0 output terms of the interpretation from one parsed formula side.
fn model(
    environment: &spec::Environment<'_>,
    term: &MathTerm,
    names: &Interpretation,
    variables: &[String],
    upto: usize,
) -> Result<Model> {
    match term {
        MathTerm::Variable(name) => variables
            .iter()
            .position(|variable| variable == name)
            .map(Model::Input)
            .with_context(|| format!("The variable {name} is not an input binder")),
        MathTerm::Apply(name, arguments) if arguments.len() == 2 && *name == names.add => {
            Ok(Model::Add(
                Box::new(model(environment, &arguments[0], names, variables, upto)?),
                Box::new(model(environment, &arguments[1], names, variables, upto)?),
            ))
        }
        MathTerm::Apply(name, arguments) if arguments.len() == 2 && *name == names.mul => {
            Ok(Model::Mul(
                Box::new(model(environment, &arguments[0], names, variables, upto)?),
                Box::new(model(environment, &arguments[1], names, variables, upto)?),
            ))
        }
        MathTerm::Apply(name, _) => spec::numeral(environment, term, upto)
            .map(Model::Constant)
            .with_context(|| {
                format!("The term {name} is neither an interpretation operation nor a numeral")
            }),
    }
}

fn output_list(
    environment: &spec::Environment<'_>,
    mut term: &MathTerm,
    names: &Interpretation,
    variables: &[String],
    upto: usize,
) -> Result<Vec<Model>> {
    let mut items = Vec::new();
    loop {
        match term {
            MathTerm::Apply(name, arguments) if name == "cons" && arguments.len() == 2 => {
                items.push(model(environment, &arguments[0], names, variables, upto)?);
                term = &arguments[1];
            }
            _ => {
                ensure!(
                    spec::numeral(environment, term, upto) == Some(0),
                    "An endpoint side is not a cons list of ordered outputs that ends in 0"
                );
                return Ok(items);
            }
        }
    }
}

fn equation(term: &MathTerm) -> Result<(&MathTerm, &MathTerm)> {
    match term {
        MathTerm::Apply(name, arguments) if name == "eq" && arguments.len() == 2 => {
            Ok((&arguments[0], &arguments[1]))
        }
        _ => anyhow::bail!("The conclusion is not one natural-number equation"),
    }
}

/// Input binders: every binder is one regular `nat` variable, with no hypothesis.
fn input_binders(statement: &Statement) -> Result<Vec<String>> {
    ensure!(
        statement.hypotheses() == 0 && statement.arrows.len() == 1,
        "The theorem has a hypothesis or an anonymous argument, so it states a stronger precondition"
    );
    let mut names = Vec::new();
    for binder in &statement.binders {
        ensure!(!binder.bound, "The theorem binds a bound variable");
        match &binder.kind {
            spec::BinderType::Sort { sort, dependencies }
                if sort == "nat" && dependencies.is_empty() => {}
            _ => anyhow::bail!("A theorem binder is not a nat input"),
        }
        for name in &binder.names {
            ensure!(name.name != "_", "A theorem binder is anonymous");
            names.push(name.name.clone());
        }
    }
    let unique: BTreeSet<&String> = names.iter().collect();
    ensure!(unique.len() == names.len(), "A theorem binder repeats");
    Ok(names)
}

fn describe(models: &[Model]) -> Vec<String> {
    models.iter().map(Model::describe).collect()
}

fn claim_check(parsed: Option<&Parsed>, material: &Material) -> (Check, Vec<Value>) {
    let frozen = &material.frozen;
    let mut findings = Vec::new();
    let mut unsupported = Vec::new();
    let mut claims = Vec::new();
    let mut decoded = BTreeMap::new();
    for item in &frozen.subjects {
        let Some(bytes) = material.subjects.get(&item.name) else {
            findings.push(format!("The subject {} is not presented", item.name));
            continue;
        };
        let result = (|| -> Result<_> {
            let before = subject::graph(&bytes.before).context("Decode the original graph")?;
            let after = subject::graph(&bytes.after).context("Decode the rewritten graph")?;
            let steps =
                subject::certificate(&bytes.certificate).context("Decode the certificate")?;
            let left = subject::outputs(&before)?;
            let right = subject::outputs(&after)?;
            ensure!(
                left.iter().chain(&right).all(subject::canonical_constants),
                "An output constant is not a 64-bit residue"
            );
            Ok((before, after, steps, left, right))
        })();
        match result {
            Ok(value) => {
                // A failed replay is a refusal, but the stated claims are still compared.
                if value.0.subject != value.1.subject {
                    findings.push(format!(
                        "The subject {} graphs name different subject identities",
                        item.name
                    ));
                }
                if let Err(error) = subject::replay(&value.0, &value.1, &value.2) {
                    findings.push(format!(
                        "The subject {} certificate does not replay: {error:#}",
                        item.name
                    ));
                }
                decoded.insert(item.name.clone(), value);
            }
            Err(error) => {
                let detail = format!("The subject {} does not decode: {error:#}", item.name);
                if error.chain().any(|cause| {
                    cause
                        .downcast_ref::<subject::DecodeError>()
                        .is_some_and(|error| error.unsupported)
                }) {
                    unsupported.push(detail);
                } else {
                    findings.push(detail);
                }
            }
        }
    }
    let Some(parsed) = parsed else {
        let mut check = Check::with(
            Stage::ClaimReconstruction,
            if findings.is_empty() {
                Verdict::Unavailable
            } else {
                Verdict::Refused
            },
            findings
                .first()
                .cloned()
                .unwrap_or_else(|| "The specification notations are unavailable".into()),
        );
        check.findings = findings;
        return (check, claims);
    };
    let environment = match spec::Environment::new(&parsed.statements) {
        Ok(environment) => environment,
        Err(error) => {
            findings.push(format!(
                "The specification notations do not parse: {error:#}"
            ));
            return (Check::new(Stage::ClaimReconstruction, findings, ""), claims);
        }
    };
    for obligation in &frozen.obligations {
        if obligation.role == Role::Lemma {
            continue;
        }
        let Ok(declaration) = spec::declaration(&obligation.declaration) else {
            continue;
        };
        let name = declaration.name.clone().unwrap_or_default();
        let upto = parsed
            .named(Kind::Theorem, &name)
            .map_or(parsed.statements.len(), |(index, _)| index);
        let subject_name = obligation.subject.clone().unwrap_or_default();
        let Some((_, _, steps, left, right)) = decoded.get(&subject_name) else {
            continue;
        };
        let result = (|| -> Result<Value> {
            let variables = match obligation.role {
                Role::EndpointEquivalence => input_binders(&declaration)?,
                _ => {
                    ensure!(
                        declaration.binders.is_empty() && declaration.arrows.len() == 1,
                        "A fold fact has binders or hypotheses"
                    );
                    Vec::new()
                }
            };
            let conclusion = declaration
                .conclusion()
                .context("The obligation has no formula")?;
            let scope: BTreeSet<String> = variables.iter().cloned().collect();
            let term = environment
                .parse(conclusion, &scope, upto)
                .context("Parse the frozen conclusion")?;
            let (lhs, rhs) = equation(&term)?;
            match obligation.role {
                Role::EndpointEquivalence => {
                    let slots = decoded[&subject_name].0.slots;
                    ensure!(
                        variables.len() == slots,
                        "The theorem binds {} inputs, and the graph declares {slots} slots",
                        variables.len()
                    );
                    let stated_left =
                        output_list(&environment, lhs, &frozen.interpretation, &variables, upto)?;
                    let stated_right =
                        output_list(&environment, rhs, &frozen.interpretation, &variables, upto)?;
                    ensure!(
                        stated_left == *left && stated_right == *right,
                        "The stated endpoints {:?} = {:?} differ from the subject endpoints {:?} = {:?}",
                        describe(&stated_left),
                        describe(&stated_right),
                        describe(left),
                        describe(right)
                    );
                    Ok(
                        json!({"obligation": name, "role": obligation.role, "subject": subject_name,
                        "inputs": variables, "original_outputs": describe(left),
                        "rewritten_outputs": describe(right), "matched": true}),
                    )
                }
                _ => {
                    let index = obligation.step.unwrap_or(0);
                    let step = steps
                        .get(index)
                        .with_context(|| format!("The certificate has no step {index}"))?;
                    let stated = model(&environment, lhs, &frozen.interpretation, &[], upto)?;
                    let result = model(&environment, rhs, &frozen.interpretation, &[], upto)?;
                    let expected = Model::Add(
                        Box::new(Model::Constant(u128::from(step.first_bits))),
                        Box::new(Model::Constant(u128::from(step.second_bits))),
                    );
                    ensure!(
                        stated == expected && result == Model::Constant(u128::from(step.claimed)),
                        "The stated fold {} = {} differs from the certified fold {} = {}",
                        stated.describe(),
                        result.describe(),
                        expected.describe(),
                        step.claimed
                    );
                    Ok(
                        json!({"obligation": name, "role": obligation.role, "subject": subject_name,
                        "step": index, "certified": step, "matched": true}),
                    )
                }
            }
        })();
        match result {
            Ok(claim) => claims.push(claim),
            Err(error) => {
                findings.push(format!(
                    "The obligation {name} does not state the subject claim: {error:#}"
                ));
                claims.push(json!({"obligation": name, "role": obligation.role,
                    "subject": subject_name, "matched": false, "detail": format!("{error:#}")}));
            }
        }
    }
    if findings.is_empty() && !unsupported.is_empty() {
        let mut check = Check::with(
            Stage::ClaimReconstruction,
            Verdict::Unsupported,
            unsupported[0].clone(),
        );
        check.findings = unsupported;
        return (check, claims);
    }
    findings.extend(unsupported);
    (
        Check::new(
            Stage::ClaimReconstruction,
            findings,
            "Every endpoint and fold obligation states the claim reconstructed from the exact subject bytes",
        ),
        claims,
    )
}

fn theory_check(material: &Material, base: Option<&BTreeMap<String, String>>) -> Check {
    let Some(base) = base else {
        return Check::with(
            Stage::TheoryAuthentication,
            Verdict::Unavailable,
            "The pinned base theory is unavailable",
        );
    };
    let mut findings = Vec::new();
    let theory = match std::str::from_utf8(&material.theory) {
        Ok(text) => text,
        Err(_) => {
            return Check::new(
                Stage::TheoryAuthentication,
                vec!["The caller theory is not UTF-8".into()],
                "",
            );
        }
    };
    match spec::statements(theory) {
        Ok(statements) => {
            for statement in statements {
                if !matches!(statement.kind, Kind::Def | Kind::Theorem | Kind::Import) {
                    findings.push(format!(
                        "The caller theory declares a {} {}. It may declare only definitions and theorems",
                        statement.kind.label(),
                        statement.name.unwrap_or_default()
                    ));
                }
            }
        }
        Err(error) => findings.push(format!("The caller theory does not parse: {error:#}")),
    }
    match spec::join(theory, base) {
        Ok(joined) => {
            if joined.bytes != material.specification {
                findings.push(
                    "The presented specification is not the flattening of the caller theory and the pinned base theory".into(),
                );
            }
            if joined.imports != material.frozen.specification.imports {
                findings.push(format!(
                    "The caller theory imports {:?}, and the frozen request names {:?}",
                    joined.imports, material.frozen.specification.imports
                ));
            }
        }
        Err(error) => findings.push(format!("The caller theory does not flatten: {error:#}")),
    }
    Check::new(
        Stage::TheoryAuthentication,
        findings,
        "The specification is the exact flattening of the caller theory and the pinned base theory",
    )
}

fn identity_checks(material: &Material) -> (Check, Check) {
    let frozen = &material.frozen;
    let mut findings = Vec::new();
    let theory = sha256_bytes(&material.theory);
    if theory != frozen.specification.theory_sha256 {
        findings.push(format!(
            "The caller theory digest {theory} differs from the frozen digest"
        ));
    }
    let flattened = sha256_bytes(&material.specification);
    if flattened != frozen.specification.flattened_sha256 {
        findings.push(format!(
            "The specification digest {flattened} differs from the frozen digest"
        ));
    }
    let specification = Check::new(
        Stage::SpecificationIdentity,
        findings,
        "The theory and flattened specification bytes equal the frozen digests",
    );
    let mut findings = Vec::new();
    for item in &frozen.subjects {
        let Some(bytes) = material.subjects.get(&item.name) else {
            findings.push(format!("The subject {} is not presented", item.name));
            continue;
        };
        for (role, actual, expected) in [
            ("original graph", &bytes.before, &item.before_sha256),
            ("rewritten graph", &bytes.after, &item.after_sha256),
            ("certificate", &bytes.certificate, &item.certificate_sha256),
        ] {
            let digest = sha256_bytes(actual);
            if digest != *expected {
                findings.push(format!(
                    "The {} {role} digest {digest} differs from the frozen digest",
                    item.name
                ));
            }
        }
    }
    let subjects = Check::new(
        Stage::SubjectIdentity,
        findings,
        "Every subject byte string equals its frozen digest",
    );
    (specification, subjects)
}

fn logical_check(run: Option<&RunRecord>, skipped: &str) -> Check {
    let Some(run) = run else {
        return Check::with(
            Stage::LogicalCheck,
            Verdict::Unavailable,
            skipped.to_owned(),
        );
    };
    match &run.verdict {
        CheckerVerdict::Accepted => Check::with(
            Stage::LogicalCheck,
            Verdict::Passed,
            "The pinned parser-enabled checker verified every theorem of the specification",
        ),
        CheckerVerdict::Rejected { stage, message } => {
            let mut check = Check::with(
                Stage::LogicalCheck,
                Verdict::Refused,
                format!(
                    "The checker rejected the proof at its {} stage: {message}",
                    stage.label()
                ),
            );
            check.findings = vec![format!("checker stage {}", stage.label())];
            check
        }
        CheckerVerdict::ResourceExhausted { detail } => Check::with(
            Stage::LogicalCheck,
            Verdict::ResourceExhausted,
            detail.clone(),
        ),
        CheckerVerdict::Timeout => Check::with(
            Stage::LogicalCheck,
            Verdict::Timeout,
            "The checker did not finish before the wall-clock limit",
        ),
        CheckerVerdict::StorageLimit => Check::with(
            Stage::LogicalCheck,
            Verdict::StorageLimit,
            "The run reached its storage limit",
        ),
        CheckerVerdict::ToolFailure { detail } => {
            Check::with(Stage::LogicalCheck, Verdict::ToolFailure, detail.clone())
        }
    }
}

fn inventory(parsed: &Parsed, base: Option<&BTreeMap<String, Kind>>) -> Value {
    let names = |kind: Kind, caller: Option<bool>| -> Vec<String> {
        parsed
            .statements
            .iter()
            .filter(|statement| statement.kind == kind)
            .filter(|statement| match (caller, base) {
                (Some(caller), Some(base)) => base.contains_key(&statement.canonical()) != caller,
                _ => true,
            })
            .filter_map(|statement| statement.name.clone())
            .collect()
    };
    let abstract_definitions: Vec<String> = parsed
        .statements
        .iter()
        .filter(|statement| statement.kind == Kind::Def && statement.body.is_none())
        .filter_map(|statement| statement.name.clone())
        .collect();
    json!({"statements": parsed.statements.len(), "axioms": names(Kind::Axiom, None),
        "caller_definitions": names(Kind::Def, Some(true)),
        "caller_theorems": names(Kind::Theorem, Some(true)),
        "abstract_definitions": abstract_definitions})
}

/// Evaluate one submission with the selected checker. No control runs here.
pub(crate) fn evaluate(
    session: &mut Session,
    context: &Shared<'_>,
    material: &Material,
    choice: CheckerChoice,
    label: &str,
) -> Result<Evaluation> {
    let mut checks = vec![
        request_check(material, context.pins),
        checker_profile_check(&material.frozen.checker, context.pins),
    ];
    let identity = checker_identity_check(context, choice);
    let identity_passed = identity.verdict == Verdict::Passed;
    checks.push(identity);
    let base_declarations = context
        .base()
        .map(base_declarations)
        .transpose()
        .context("The pinned base theory does not parse")?;
    let parsed = match std::str::from_utf8(&material.specification)
        .context("The specification is not UTF-8")
        .and_then(spec::statements)
    {
        Ok(statements) => {
            let unsupported: Vec<String> = statements
                .iter()
                .filter(|statement| {
                    matches!(statement.kind, Kind::Import | Kind::Input | Kind::Output)
                })
                .map(|statement| {
                    format!(
                        "The flattened specification has an {} statement",
                        statement.kind.label()
                    )
                })
                .collect();
            checks.push(Check::new(
                Stage::SpecificationParse,
                unsupported,
                "The flattened specification follows the pinned MM0 statement grammar",
            ));
            Some(Parsed { statements })
        }
        Err(error) => {
            checks.push(Check::new(
                Stage::SpecificationParse,
                vec![format!("The specification does not parse: {error:#}")],
                "",
            ));
            None
        }
    };
    let mut inventory_value = Value::Null;
    if let Some(parsed) = &parsed {
        checks.push(assumption_check(
            parsed,
            &material.frozen,
            base_declarations.as_ref(),
        ));
        checks.push(definitions_check(
            parsed,
            &material.frozen,
            base_declarations.as_ref(),
        ));
        checks.push(interpretation_check(parsed, &material.frozen));
        checks.push(obligations_check(
            parsed,
            &material.frozen,
            base_declarations.as_ref(),
        ));
        inventory_value = inventory(parsed, base_declarations.as_ref());
    } else {
        for stage in [
            Stage::AssumptionPolicy,
            Stage::Definitions,
            Stage::Interpretation,
            Stage::Obligations,
        ] {
            checks.push(Check::with(
                stage,
                Verdict::Refused,
                "The specification does not parse, so this stage cannot hold",
            ));
        }
    }
    let (claim, claims) = claim_check(parsed.as_ref(), material);
    checks.push(claim);
    checks.push(theory_check(material, context.base()));
    let (specification, subjects) = identity_checks(material);
    checks.push(specification);
    checks.push(subjects);
    let run = match (
        context.tools.ok(),
        identity_passed || choice == CheckerChoice::Negative,
    ) {
        (Some(tools), true) => {
            let program = match choice {
                CheckerChoice::Qualified => &tools.checker,
                CheckerChoice::Negative => &tools.negative,
            };
            Some(run_checker(
                session, context, tools, program, material, label,
            )?)
        }
        _ => None,
    };
    let skipped = "The checker did not run, because its identity did not authenticate";
    if choice == CheckerChoice::Qualified {
        checks.push(logical_check(run.as_ref(), skipped));
    } else {
        checks.push(Check::with(
            Stage::LogicalCheck,
            Verdict::Unavailable,
            "The NO_PARSER run is raw control evidence, not a logical check",
        ));
    }
    Ok(Evaluation {
        checks,
        claims,
        inventory: inventory_value,
        run,
    })
}

fn run_checker(
    session: &mut Session,
    context: &Shared<'_>,
    tools: &Tools,
    program: &Executable,
    material: &Material,
    label: &str,
) -> Result<RunRecord> {
    checker::run(
        session,
        checker::Run {
            label,
            program,
            time: &tools.time,
            specification: &material.specification_path,
            proof: &material.proof_path,
            limits: context.pins.limits,
            reduced_limits: false,
            blocked_input: false,
            deadline: None,
        },
    )
}

fn read_bounded(path: &Path, limit: u64, what: &str) -> Result<Vec<u8>> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .with_context(|| format!("Read the {what} at {}", path.display()))?;
    let metadata = file
        .metadata()
        .with_context(|| format!("Inspect the {what} at {}", path.display()))?;
    ensure!(
        metadata.is_file(),
        "The {what} at {} is not a regular file",
        path.display()
    );
    ensure!(
        metadata.len() <= limit,
        "The {what} at {} exceeds {limit} bytes",
        path.display()
    );
    bounded_contents(file, metadata.len() as usize, limit)
        .with_context(|| format!("Read the {what} at {}", path.display()))
}

fn bounded_contents(input: impl Read, capacity: usize, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(capacity + 1);
    input.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "Input exceeds {limit} bytes");
    Ok(bytes)
}

/// Loaded request inputs before the session copies them.
struct Loaded {
    request_bytes: Vec<u8>,
    request: Request,
    theory: Vec<u8>,
    specification: Vec<u8>,
    proof: Vec<u8>,
    subjects: BTreeMap<String, SubjectBytes>,
    generator: Option<Vec<u8>>,
}

fn load(path: &Path) -> Result<Loaded> {
    let request_bytes = read_bounded(path, MAX_REQUEST_BYTES, "certificate request")?;
    let request: Request = serde_json::from_slice(&request_bytes)
        .with_context(|| format!("Parse the certificate request at {}", path.display()))?;
    ensure!(
        request.schema == SCHEMA,
        "The certificate request names schema {}, and this lane needs {SCHEMA}",
        request.schema
    );
    ensure!(
        request.kind == REQUEST_KIND,
        "The certificate request names kind {}, and this lane needs {REQUEST_KIND}",
        request.kind
    );
    let root = path.parent().unwrap_or_else(|| Path::new("."));
    let presented = &request.presented;
    let spec_limit = spec::MAX_SPEC_BYTES as u64;
    let subject_limit = subject::MAX_SUBJECT_BYTES as u64;
    let mut subjects = BTreeMap::new();
    for (name, paths) in &presented.subjects {
        ensure!(
            safe_name(name),
            "The presented subject name {name} is not a safe name"
        );
        subjects.insert(
            name.clone(),
            SubjectBytes {
                before: read_bounded(&root.join(&paths.before), subject_limit, "original graph")?,
                after: read_bounded(&root.join(&paths.after), subject_limit, "rewritten graph")?,
                certificate: read_bounded(
                    &root.join(&paths.certificate),
                    subject_limit,
                    "certificate",
                )?,
            },
        );
    }
    Ok(Loaded {
        theory: read_bounded(&root.join(&presented.theory), spec_limit, "caller theory")?,
        specification: read_bounded(
            &root.join(&presented.specification),
            spec_limit,
            "flattened specification",
        )?,
        proof: read_bounded(&root.join(&presented.proof), MAX_PROOF_BYTES, "MMB proof")?,
        generator: presented
            .generator
            .as_ref()
            .map(|generator| read_bounded(&root.join(generator), 1 << 20, "generator receipt"))
            .transpose()?,
        subjects,
        request_bytes,
        request,
    })
}

fn write_file(session: &Session, relative: &str, bytes: &[u8]) -> Result<PathBuf> {
    let path = session.root.join(relative);
    fs::create_dir_all(path.parent().context("The retained path has no parent")?)?;
    fs::write(&path, bytes).with_context(|| format!("Write {}", path.display()))?;
    Ok(path)
}

/// Copy the submission into the run directory. The retained request reads only these copies.
fn retain(session: &Session, loaded: &Loaded) -> Result<(Material, Value)> {
    let mut files = BTreeMap::new();
    let mut keep = |relative: &str, bytes: &[u8]| -> Result<PathBuf> {
        files.insert(relative.to_owned(), sha256_bytes(bytes));
        write_file(session, &format!("submission/{relative}"), bytes)
    };
    keep("original-request.json", &loaded.request_bytes)?;
    keep("theory.mm0", &loaded.theory)?;
    let specification_path = keep("specification.mm0", &loaded.specification)?;
    let proof_path = keep("proof.mmb", &loaded.proof)?;
    let mut presented_subjects = BTreeMap::new();
    for (name, bytes) in &loaded.subjects {
        keep(&format!("subjects/{name}/before.graph"), &bytes.before)?;
        keep(&format!("subjects/{name}/after.graph"), &bytes.after)?;
        keep(
            &format!("subjects/{name}/certificate.wire"),
            &bytes.certificate,
        )?;
        presented_subjects.insert(
            name.clone(),
            PresentedSubject {
                before: format!("subjects/{name}/before.graph").into(),
                after: format!("subjects/{name}/after.graph").into(),
                certificate: format!("subjects/{name}/certificate.wire").into(),
            },
        );
    }
    let generator = match &loaded.generator {
        Some(bytes) => {
            keep("generator-receipt", bytes)?;
            Some(PathBuf::from("generator-receipt"))
        }
        None => None,
    };
    let retained = Request {
        schema: SCHEMA,
        kind: REQUEST_KIND.into(),
        frozen: loaded.request.frozen.clone(),
        presented: Presented {
            theory: "theory.mm0".into(),
            specification: "specification.mm0".into(),
            proof: "proof.mmb".into(),
            subjects: presented_subjects,
            generator,
        },
    };
    let retained_bytes = serde_json::to_vec_pretty(&retained)?;
    keep("request.json", &retained_bytes)?;
    let binding = json!({"schema": SCHEMA, "kind": "compiler-lab-mm0-certificate-binding",
        "frozen_sha256": frozen_sha256(&loaded.request.frozen)?,
        "request_sha256": sha256_bytes(&loaded.request_bytes), "files": files});
    session.write("binding.json", &binding)?;
    Ok((
        Material {
            frozen: loaded.request.frozen.clone(),
            theory: loaded.theory.clone(),
            specification: loaded.specification.clone(),
            subjects: loaded.subjects.clone(),
            specification_path,
            proof_path,
        },
        binding,
    ))
}

fn frozen_sha256(frozen: &Frozen) -> Result<String> {
    Ok(sha256_bytes(&serde_json::to_vec(frozen)?))
}

/// Compare a retained bundle with its binding before replay.
fn verify_retained(directory: &Path) -> Result<Value> {
    let binding_path = directory.join("binding.json");
    let binding: Value = serde_json::from_slice(
        &fs::read(&binding_path).with_context(|| {
            format!("Cannot read the retained binding {}", binding_path.display())
        })?,
    )
    .context("Parse the retained binding")?;
    let files = binding["files"]
        .as_object()
        .context("The retained binding names no files")?;
    for (relative, digest) in files {
        let path = directory.join("submission").join(relative);
        let bytes = fs::read(&path).with_context(|| format!("Read {}", path.display()))?;
        ensure!(
            Some(sha256_bytes(&bytes).as_str()) == digest.as_str(),
            "The retained file {relative} changed after admission"
        );
    }
    Ok(binding)
}

fn claim_descriptor(material: &Material, evaluation: &Evaluation, pins: &checker::Pins) -> Value {
    let frozen = &material.frozen;
    json!({
        "schema": 1,
        "kind": "compiler-lab-claim-descriptor",
        "evidence_kind": "fresh-mm0-c-check",
        "checker_profile": pins.profile,
        "obligation_profile": OBLIGATION_PROFILE,
        "subjects": frozen.subjects,
        "specification": {"flattened_sha256": frozen.specification.flattened_sha256,
            "theory_sha256": frozen.specification.theory_sha256,
            "base_theory": pins.mm0.base_theory, "mm0_revision": pins.mm0.revision},
        "propositions": frozen.obligations,
        "reconstructed_claims": evaluation.claims,
        "input_domain": "Every natural number for each theorem binder. Each I64 input embeds as its unsigned residue below 2^64.",
        "quantifiers": "One universally quantified nat binder per graph input slot, with no hypothesis.",
        "representation_relation": {
            "word": "I64 bits b denote the natural number b below 2^64",
            "operations": {"i64.add": frozen.interpretation.add, "i64.mul": frozen.interpretation.mul},
            "modulus": frozen.interpretation.modulus,
            "outputs": "All ordered outputs as one cons list that ends in 0",
            "sharing": "Shared graph nodes unfold into repeated subterms",
        },
        "preconditions": [],
        "observable_outputs": "Every ordered output of both graphs",
        "target": "No target or ABI. The claim concerns the graph model only.",
        "approved_axioms": frozen.approved_axioms.len(),
        "definitions": frozen.definitions,
        "abstract_definitions": evaluation.inventory["abstract_definitions"],
    })
}

fn trust() -> Value {
    json!({
        "checked": [
            "The pinned parser-enabled mm0-c checked every theorem of the flattened specification against the presented MMB proof in this run.",
            "The specification is the exact flattening of the caller theory and the pinned upstream base theory.",
            "Every axiom equals an approved declaration of the pinned base theory, and no axiom proves an arbitrary proposition.",
            "The caller definitions, the interpretation operations, and the required theorems equal their frozen declarations.",
            "The adapter decoded the exact subject bytes, replayed every certified fold, and matched each stated endpoint and fold claim.",
            "The closure is the canonical pinned Nix derivation, and the checker binary has the qualified digest.",
        ],
        "assumed": [
            "Closed numerals denote natural numbers in the standard model of the pinned Peano axioms: d0, suc, add, mul, and the h2n digit axioms.",
            "Equality of two cons lists means equality of every ordered output. Cons injectivity is not checked in this run.",
            "The abstract definitions div and mod mean Euclidean division, as the checked divmod and modlt theorems constrain them.",
            "ngraph-sem/0 reads i64.add and i64.mul as 64-bit wrapping operations and input k as slot k.",
            "The pinned mm0-c source, the pinned GCC build, glibc, the kernel, and the hardware execute the check correctly.",
        ],
        "unresolved": [
            "No checked representation argument connects this MM0 model to the Noble Lean denotation.",
            "The graph-to-term projection and the subject decoder are adapter code, not proved code.",
            "Correspondence with the Rust certificate checker, compiler lowering, emitted Wasm, and runtime remains unproved.",
        ],
    })
}

fn report_value(
    material: &Material,
    evaluation: &Evaluation,
    controls: &Value,
    context: &Shared<'_>,
    inputs: &Value,
    replay: Option<Value>,
    admission: (Admission, Option<Stage>),
) -> Value {
    let (class, stage) = admission;
    let detail = match class {
        Admission::Accepted => "The pinned checker verified the frozen specification, the reconstructed subject claims match, and every required control was refused at its expected stage.".to_owned(),
        Admission::InvalidControlFailure => "A required control did not refuse at its expected stage, so admission does not hold.".to_owned(),
        Admission::CheckerDisagreement => "The fresh checker verdict differs from the retained verdict for identical bytes.".to_owned(),
        _ => stage
            .and_then(|stage| evaluation.check(stage))
            .map(|check| check.detail.clone())
            .unwrap_or_else(|| "Admission does not hold.".to_owned()),
    };
    let checker_stage = match evaluation.run.as_ref().map(|run| &run.verdict) {
        Some(CheckerVerdict::Rejected { stage, .. }) => {
            serde_json::to_value(stage).unwrap_or_default()
        }
        _ => Value::Null,
    };
    json!({
        "schema": SCHEMA,
        "kind": REPORT_KIND,
        "profile": context.pins.profile,
        "obligation_profile": OBLIGATION_PROFILE,
        "outcome": class.outcome(),
        "detail": sentence(detail),
        "admission": {"outcome": class, "accepted": class == Admission::Accepted,
            "stage": stage, "checker_stage": checker_stage,
            "refused_stages": evaluation.checks.iter().filter(|check| check.verdict == Verdict::Refused)
                .map(|check| check.stage).collect::<Vec<_>>()},
        "binding": inputs["binding"],
        "invocation": inputs["invocation"],
        "checks": evaluation.checks,
        "logical_checking": {
            "scope": "The pinned checker derives every theorem of the flattened specification from its axioms and definitions.",
            "checker": context.tools.ok().map(|tools| json!({"executable": tools.checker, "time": tools.time})),
            "run": evaluation.run,
        },
        "exact_subject_admission": {
            "scope": "The adapter binds the exact subject bytes and reconstructs each stated claim from them.",
            "subjects": material.frozen.subjects,
            "claims": evaluation.claims,
        },
        "correspondence": {
            "scope": "Representation and runtime correspondence beyond this model are not established here.",
            "status": "unproved",
        },
        "inventory": evaluation.inventory,
        "claim_descriptor": claim_descriptor(material, evaluation, context.pins),
        "trust": trust(),
        "authority": AUTHORITY,
        "controls": controls,
        "replay": replay,
        "tools": context.tools.ok().map(|tools| &tools.identity),
        "pins": serde_json::from_str::<Value>(checker::PINS).unwrap_or_default(),
        "producer_invoked": false,
    })
}

pub fn run(options: Options) -> Result<bool> {
    ensure!(
        options.request.is_some() != options.replay.is_some(),
        "Name either --request or --replay"
    );
    let pins = checker::pins()?;
    let (loaded, retained) = match (&options.request, &options.replay) {
        (Some(request), None) => (load(request)?, None),
        (None, Some(directory)) => {
            let binding = verify_retained(directory)?;
            let report_path = directory.join("report.json");
            let report: Value = serde_json::from_slice(
                &fs::read(&report_path).with_context(|| {
                    format!("Cannot read the retained report {}", report_path.display())
                })?,
            )
            .context("Parse the retained report")?;
            (
                load(&directory.join("submission/request.json"))?,
                Some((directory.clone(), binding, report)),
            )
        }
        _ => unreachable!("The option check above admits one source"),
    };
    let mut session = options.common.session()?;
    let (material, binding) = retain(&session, &loaded)?;
    let authenticated = match &options.tools_root {
        Some(root) => checker::authenticate(&mut session, root, &pins)?,
        None => Err(Check::with(
            Stage::CheckerIdentity,
            Verdict::Unavailable,
            "The pinned MM0 checker closure is absent. Use --tools-root",
        )),
    };
    let context = Shared {
        pins: &pins,
        tools: authenticated.as_ref(),
    };
    let evaluation = evaluate(
        &mut session,
        &context,
        &material,
        CheckerChoice::Qualified,
        "submission",
    )?;
    let controls = controls::run(&mut session, &context, &material, &evaluation)?;
    let controls_passed = controls["passed"] == true;
    session.write("controls.json", &controls)?;
    let mut disagreement = false;
    let replay = retained.map(|(directory, saved, report)| {
        let retained_verdict = report["logical_checking"]["run"]["verdict"].clone();
        let fresh_verdict = evaluation
            .run
            .as_ref()
            .map(|run| serde_json::to_value(&run.verdict).unwrap_or_default())
            .unwrap_or(Value::Null);
        disagreement = !retained_verdict.is_null()
            && !fresh_verdict.is_null()
            && retained_verdict["verdict"] != fresh_verdict["verdict"];
        json!({"replay_of": directory, "retained_binding": saved,
            "retained_admission": report["admission"], "retained_checker_verdict": retained_verdict,
            "fresh_checker_verdict": fresh_verdict, "producer_invoked": false})
    });
    // Detect replacement of the checker or the retained inputs before a verdict escapes.
    if let (Ok(tools), Some(root)) = (&authenticated, &options.tools_root) {
        let current = checker::sha256_file(&tools.checker.path)?;
        ensure!(
            current == tools.checker.sha256 && root.canonicalize()? == tools.root,
            "The checker changed during admission"
        );
    }
    ensure!(
        sha256_bytes(&fs::read(&material.specification_path)?)
            == sha256_bytes(&material.specification)
            && sha256_bytes(&fs::read(&material.proof_path)?) == sha256_bytes(&loaded.proof),
        "The retained specification or proof changed during admission"
    );
    let class = admission(&evaluation, controls_passed, disagreement);
    let inputs = json!({"binding": binding, "invocation": {"tools_root": options.tools_root,
        "request": options.request, "replay": options.replay}});
    let report = report_value(
        &material,
        &evaluation,
        &controls,
        &context,
        &inputs,
        replay,
        class,
    );
    session.finish(&report, class.0 == Admission::Accepted)
}
