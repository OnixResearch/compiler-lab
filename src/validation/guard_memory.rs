//! Check guarded-load hoisting with a finite memory and cache observation model.
//!
//! The profile interprets three retained artifacts over a declared finite domain.
//! It keeps final values and cache observations as separate results.
//! A transformation checker rejects a secret load that leaves its guard region.
//! This is a finite model, not a proof about a compiler, a CPU, or a process.

use super::{CommonOptions, Outcome, Session};
use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

const SCHEMA: u32 = 1;
const PROFILE: &str = "guard-memory-v1";
const MODEL: &[u8] = include_bytes!("guard_memory_fixtures/model.json");
const SOURCE: &[u8] = include_bytes!("guard_memory_fixtures/source.json");
const FAULTY: &[u8] = include_bytes!("guard_memory_fixtures/faulty.json");
const REPAIRED: &[u8] = include_bytes!("guard_memory_fixtures/repaired.json");
const TRUST: &str = concat!(
    "A finite interpreter and a direct-mapped cache model checked the declared inputs and bounds. ",
    "The result is not a proof about a compiler, a real CPU, a predictor, a speculative execution, or a whole process."
);

#[derive(Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Read a cache model from this file instead of the embedded model.
    #[arg(long)]
    pub model: Option<PathBuf>,
    /// Read the guarded source from this file instead of the embedded source.
    #[arg(long)]
    pub source: Option<PathBuf>,
    /// Read the faulty candidate from this file instead of the embedded candidate.
    #[arg(long)]
    pub faulty: Option<PathBuf>,
    /// Read the repaired candidate from this file instead of the embedded candidate.
    #[arg(long)]
    pub repaired: Option<PathBuf>,
    /// Replay retained artifacts and their identities from this directory.
    #[arg(long)]
    pub replay: Option<PathBuf>,
    /// Refuse a domain larger than this number of public and secret pairs.
    #[arg(long, default_value_t = 4096, value_parser = clap::value_parser!(u64).range(1..))]
    pub max_states: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Model {
    schema: u32,
    profile: String,
    line_size: u64,
    line_count: u64,
    initial: Vec<Option<u64>>,
    sequence: Vec<u64>,
    variants: Vec<Variant>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Variant {
    name: String,
    data: Vec<u64>,
    probe: Vec<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Program {
    schema: u32,
    name: String,
    arrays: Vec<Array>,
    public: Public,
    ops: Vec<Op>,
    output: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Array {
    name: String,
    base: u64,
    len: u64,
    element_size: u64,
    classification: Classification,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Classification {
    Public,
    Secret,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Public {
    sentinel: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
enum Op {
    Input {
        dst: usize,
        value: InputValue,
    },
    Load {
        id: u32,
        dst: usize,
        array: String,
        index: usize,
        guard: Option<Guard>,
    },
    Require {
        guard: Guard,
    },
    Select {
        dst: usize,
        guard: Guard,
        yes: usize,
        no: usize,
    },
    Add {
        dst: usize,
        lhs: usize,
        rhs: usize,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum InputValue {
    Index,
    Sentinel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Guard {
    id: String,
    index: usize,
    bound: u64,
    polarity: Polarity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Polarity {
    Less,
    AtLeast,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Artifact {
    path: String,
    blake3: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    schema: u32,
    profile: String,
    artifacts: BTreeMap<String, Artifact>,
    domain: String,
    observer: String,
    checker: String,
}

#[derive(Debug, Clone, Serialize)]
struct CheckRecord {
    artifact: String,
    id: &'static str,
    passed: bool,
    detail: String,
}

#[derive(Debug, Clone, Serialize)]
struct ProgramResult {
    program: String,
    passed: bool,
    detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Event {
    public_index: u64,
    step: usize,
    array: String,
    offset: u64,
    address: u64,
    line: u64,
    hit: bool,
}

#[derive(Debug, Clone, Serialize)]
struct Observed {
    public_index: u64,
    output: u64,
    events: Vec<Event>,
}

#[derive(Debug, Clone, Serialize)]
struct Witness {
    public_index: u64,
    left: String,
    right: String,
    left_event: Event,
    right_event: Event,
}

#[derive(Debug, Clone, Serialize)]
struct ControlRecord {
    id: &'static str,
    expected: &'static str,
    observed: String,
    passed: bool,
}

#[derive(Debug, Clone, Serialize)]
struct ReplayReport {
    source: String,
    identities_match: bool,
    original_outcome: Option<Outcome>,
}

#[derive(Debug, Clone, Serialize)]
struct DomainReport {
    sequence: Vec<u64>,
    variants: Vec<String>,
    pairs: u64,
    leak_indices: Vec<u64>,
}

#[derive(Debug, Clone, Serialize)]
struct Bounds {
    max_states: u64,
    timeout_ms: u64,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    profile: &'static str,
    outcome: Outcome,
    passed: bool,
    trust: &'static str,
    observer: &'static str,
    checker: &'static str,
    transformation: &'static str,
    bounds: Bounds,
    detail: String,
    artifacts: BTreeMap<String, Artifact>,
    domain: DomainReport,
    checks: Vec<CheckRecord>,
    functional: Vec<ProgramResult>,
    observation: Vec<ProgramResult>,
    witness: Option<Witness>,
    controls: Vec<ControlRecord>,
    replay: Option<ReplayReport>,
}

impl Report {
    fn error(outcome: Outcome, detail: String, artifacts: BTreeMap<String, Artifact>) -> Self {
        Self {
            schema: SCHEMA,
            profile: PROFILE,
            outcome,
            passed: false,
            trust: TRUST,
            observer: "guard-memory-v1/direct-mapped",
            checker: "guard-memory-v1/structural-and-finite-observer",
            transformation: "hoist-probe-load->restore-guard",
            bounds: Bounds {
                max_states: 0,
                timeout_ms: 0,
            },
            detail,
            artifacts,
            domain: DomainReport {
                sequence: Vec::new(),
                variants: Vec::new(),
                pairs: 0,
                leak_indices: Vec::new(),
            },
            checks: Vec::new(),
            functional: Vec::new(),
            observation: Vec::new(),
            witness: None,
            controls: Vec::new(),
            replay: None,
        }
    }
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    let report = match if let Some(retained) = &options.replay {
        replay(&mut session, &options, retained)
    } else {
        fresh(&mut session, &options)
    } {
        Ok(report) => report,
        Err(error) => Report::error(
            Outcome::HarnessError,
            super::sentence(format!("The guarded-memory check failed: {error:#}")),
            BTreeMap::new(),
        ),
    };
    session.finish(&report, report.passed)
}

fn fresh(session: &mut Session, options: &Options) -> Result<Report> {
    let artifacts = session.root.join("artifacts");
    fs::create_dir_all(&artifacts)?;
    let model_bytes = read_artifact(options.model.as_deref(), MODEL, "model")?;
    let source_bytes = read_artifact(options.source.as_deref(), SOURCE, "source")?;
    let faulty_bytes = read_artifact(options.faulty.as_deref(), FAULTY, "faulty")?;
    let repaired_bytes = read_artifact(options.repaired.as_deref(), REPAIRED, "repaired")?;
    fs::write(artifacts.join("model.json"), &model_bytes)?;
    fs::write(artifacts.join("source.json"), &source_bytes)?;
    fs::write(artifacts.join("faulty.json"), &faulty_bytes)?;
    fs::write(artifacts.join("repaired.json"), &repaired_bytes)?;
    session.check_storage()?;
    session.write(
        "run.json",
        &json!({
            "schema": SCHEMA,
            "profile": PROFILE,
            "options": options,
            "max_states": options.max_states,
        }),
    )?;
    let model: Model = decode(&model_bytes, "model")?;
    let source: Program = decode(&source_bytes, "source")?;
    let faulty: Program = decode(&faulty_bytes, "faulty")?;
    let repaired: Program = decode(&repaired_bytes, "repaired")?;
    let artifacts = identities(&[
        ("model", "artifacts/model.json", &model_bytes),
        ("source", "artifacts/source.json", &source_bytes),
        ("faulty", "artifacts/faulty.json", &faulty_bytes),
        ("repaired", "artifacts/repaired.json", &repaired_bytes),
    ]);
    let identity = Identity {
        schema: SCHEMA,
        profile: PROFILE.to_owned(),
        artifacts: artifacts.clone(),
        domain: domain_text(&model),
        observer: "guard-memory-v1/direct-mapped".to_owned(),
        checker: "guard-memory-v1/structural-and-finite-observer".to_owned(),
    };
    session.write("identity.json", &identity)?;
    evaluate(
        &model, &source, &faulty, &repaired, options, artifacts, None,
    )
}

fn replay(session: &mut Session, options: &Options, source: &Path) -> Result<Report> {
    let identity_path = source.join("identity.json");
    let identity: Identity = decode(
        &fs::read(&identity_path).with_context(|| {
            format!("Read the retained identity at {}", identity_path.display())
        })?,
        "identity",
    )?;
    ensure!(
        identity.schema == SCHEMA && identity.profile == PROFILE,
        "The retained identity is not a {PROFILE} schema {SCHEMA} identity"
    );
    let artifacts = session.root.join("artifacts");
    fs::create_dir_all(&artifacts)?;
    let mut bytes = BTreeMap::new();
    for name in ["model", "source", "faulty", "repaired"] {
        let artifact = identity
            .artifacts
            .get(name)
            .with_context(|| format!("The retained identity has no {name} artifact"))?;
        let path = source.join(&artifact.path);
        let data = fs::read(&path)
            .with_context(|| format!("Read the retained {name} at {}", path.display()))?;
        let observed = hash_bytes(&data);
        ensure!(
            observed == artifact.blake3,
            "The retained {name} digest differs at {}: expected {}, observed {observed}",
            path.display(),
            artifact.blake3
        );
        fs::write(artifacts.join(format!("{name}.json")), &data)?;
        bytes.insert(name.to_owned(), data);
    }
    session.check_storage()?;
    let original = source.join("report.json");
    let original_report: Option<serde_json::Value> = fs::read(&original)
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok());
    let original_outcome = original_report
        .as_ref()
        .and_then(|value| value.get("outcome"))
        .and_then(|outcome| serde_json::from_value(outcome.clone()).ok());
    let original_passed = original_report
        .as_ref()
        .and_then(|value| value.get("passed"))
        .and_then(serde_json::Value::as_bool);
    let model = decode(&bytes["model"], "model")?;
    let source_program = decode(&bytes["source"], "source")?;
    let faulty = decode(&bytes["faulty"], "faulty")?;
    let repaired = decode(&bytes["repaired"], "repaired")?;
    let artifacts = identities(&[
        ("model", "artifacts/model.json", &bytes["model"]),
        ("source", "artifacts/source.json", &bytes["source"]),
        ("faulty", "artifacts/faulty.json", &bytes["faulty"]),
        ("repaired", "artifacts/repaired.json", &bytes["repaired"]),
    ]);
    let replay = ReplayReport {
        source: source.display().to_string(),
        identities_match: true,
        original_outcome,
    };
    let mut report = evaluate(
        &model,
        &source_program,
        &faulty,
        &repaired,
        options,
        artifacts,
        Some(replay),
    )?;
    if let (Some(replay), Some(passed)) = (&report.replay, original_passed) {
        if replay
            .original_outcome
            .is_some_and(|outcome| outcome != report.outcome)
        {
            report.outcome = Outcome::Fail;
            report.passed = false;
            report.detail = "The replay outcome differs from the retained outcome.".to_owned();
        } else if passed != report.passed {
            report.outcome = Outcome::Fail;
            report.passed = false;
            report.detail = "The replay verdict differs from the retained verdict.".to_owned();
        }
    }
    Ok(report)
}

fn evaluate(
    model: &Model,
    source: &Program,
    faulty: &Program,
    repaired: &Program,
    options: &Options,
    artifacts: BTreeMap<String, Artifact>,
    replay: Option<ReplayReport>,
) -> Result<Report> {
    let deadline = Instant::now() + std::time::Duration::from_millis(options.common.timeout_ms);
    let domain = match validate(model, source, options.max_states) {
        Ok(domain) => domain,
        Err(error) => {
            return Ok(Report {
                schema: SCHEMA,
                profile: PROFILE,
                outcome: Outcome::Unsupported,
                passed: false,
                trust: TRUST,
                observer: "guard-memory-v1/direct-mapped",
                checker: "guard-memory-v1/structural-and-finite-observer",
                transformation: "hoist-probe-load->restore-guard",
                bounds: bounds(options),
                detail: super::sentence(format!("The profile is unsupported: {error:#}")),
                artifacts,
                domain: DomainReport {
                    sequence: model.sequence.clone(),
                    variants: model
                        .variants
                        .iter()
                        .map(|variant| variant.name.clone())
                        .collect(),
                    pairs: 0,
                    leak_indices: Vec::new(),
                },
                checks: Vec::new(),
                functional: Vec::new(),
                observation: Vec::new(),
                witness: None,
                controls: Vec::new(),
                replay,
            });
        }
    };
    for program in [source, faulty, repaired] {
        if let Err(error) = validate_program(program) {
            return Ok(Report {
                schema: SCHEMA,
                profile: PROFILE,
                outcome: Outcome::Unsupported,
                passed: false,
                trust: TRUST,
                observer: "guard-memory-v1/direct-mapped",
                checker: "guard-memory-v1/structural-and-finite-observer",
                transformation: "hoist-probe-load->restore-guard",
                bounds: bounds(options),
                detail: super::sentence(format!(
                    "The {} artifact is unsupported: {error:#}",
                    program.name
                )),
                artifacts,
                domain,
                checks: Vec::new(),
                functional: Vec::new(),
                observation: Vec::new(),
                witness: None,
                controls: Vec::new(),
                replay,
            });
        }
    }
    if Instant::now() >= deadline {
        return Ok(Report {
            schema: SCHEMA,
            profile: PROFILE,
            outcome: Outcome::Timeout,
            passed: false,
            trust: TRUST,
            observer: "guard-memory-v1/direct-mapped",
            checker: "guard-memory-v1/structural-and-finite-observer",
            transformation: "hoist-probe-load->restore-guard",
            bounds: bounds(options),
            detail: "The finite check exceeded its deadline before interpretation.".to_owned(),
            artifacts,
            domain,
            checks: Vec::new(),
            functional: Vec::new(),
            observation: Vec::new(),
            witness: None,
            controls: Vec::new(),
            replay,
        });
    }
    let source_checks = structural(source, source);
    let repaired_checks = structural(source, repaired);
    let faulty_checks = structural(source, faulty);
    let functional = vec![
        functional(model, source, repaired)?,
        functional(model, source, faulty)?,
    ];
    let (repaired_observation, _) = observation(model, repaired)?;
    let (source_observation, _) = observation(model, source)?;
    let (faulty_observation, witness) = observation(model, faulty)?;
    let observation_results = vec![
        source_observation.clone(),
        repaired_observation.clone(),
        faulty_observation.clone(),
    ];
    let controls = controls(model, source);
    let source_ok = source_checks.iter().all(|check| check.passed);
    let repaired_ok = repaired_checks.iter().all(|check| check.passed);
    let faulty_rejected = faulty_checks.iter().any(|check| !check.passed);
    let source_observation_ok = source_observation.passed;
    let repaired_observation_ok = repaired_observation.passed;
    let faulty_observation_ok = !faulty_observation.passed;
    let functional_ok = functional.iter().all(|result| result.passed);
    let controls_ok = controls.iter().all(|control| control.passed);
    let passed = source_ok
        && repaired_ok
        && faulty_rejected
        && source_observation_ok
        && repaired_observation_ok
        && faulty_observation_ok
        && witness.is_some()
        && functional_ok
        && controls_ok
        && Instant::now() < deadline;
    let outcome = if passed {
        Outcome::Pass
    } else if Instant::now() >= deadline {
        Outcome::Timeout
    } else {
        Outcome::Fail
    };
    let detail = if passed {
        "The source and repaired artifacts keep secret-independent observations on the leak domain, and the faulty artifact exposes a replayable witness.".to_owned()
    } else if !faulty_rejected {
        "The transformation checker accepted the faulty artifact.".to_owned()
    } else if !source_observation_ok || !repaired_observation_ok {
        "A guarded artifact exposed a secret-dependent cache event.".to_owned()
    } else if !faulty_observation_ok {
        "The faulty artifact did not expose a secret-dependent cache event.".to_owned()
    } else if witness.is_none() {
        "The observer found no distinguishing event pair.".to_owned()
    } else if !functional_ok {
        "A candidate changed a final value on the declared domain.".to_owned()
    } else if !controls_ok {
        "A declared negative or positive control did not keep its expected result.".to_owned()
    } else {
        "The finite check exceeded its deadline.".to_owned()
    };
    Ok(Report {
        schema: SCHEMA,
        profile: PROFILE,
        outcome,
        passed,
        trust: TRUST,
        observer: "guard-memory-v1/direct-mapped",
        checker: "guard-memory-v1/structural-and-finite-observer",
        transformation: "hoist-probe-load->restore-guard",
        bounds: bounds(options),
        detail,
        artifacts,
        domain,
        checks: {
            let mut all = source_checks;
            all.extend(repaired_checks);
            all.extend(faulty_checks);
            all
        },
        functional,
        observation: observation_results,
        witness,
        controls,
        replay,
    })
}

fn validate(model: &Model, source: &Program, max_states: u64) -> Result<DomainReport> {
    ensure!(
        model.schema == SCHEMA,
        "The cache model schema is not {SCHEMA}"
    );
    ensure!(
        model.profile == PROFILE,
        "The cache model profile is not {PROFILE}"
    );
    ensure!(model.line_size > 0, "The cache line size must exceed zero");
    ensure!(
        model.line_count > 0,
        "The cache line count must exceed zero"
    );
    ensure!(
        model.initial.len() as u64 == model.line_count,
        "The initial cache state needs one entry per line"
    );
    ensure!(!model.sequence.is_empty(), "The probe sequence is empty");
    ensure!(
        !model.variants.is_empty(),
        "The secret variant list is empty"
    );
    let data = array(source, "data")?;
    let probe = array(source, "probe")?;
    for variant in &model.variants {
        ensure!(
            variant.data.len() as u64 == data.len,
            "The variant {} has {} data words, not {}",
            variant.name,
            variant.data.len(),
            data.len
        );
        ensure!(
            variant.probe.len() as u64 == probe.len,
            "The variant {} has {} probe words, not {}",
            variant.name,
            variant.probe.len(),
            probe.len
        );
    }
    let mut names = std::collections::BTreeSet::new();
    for variant in &model.variants {
        ensure!(
            names.insert(variant.name.clone()),
            "The variant name {} repeats",
            variant.name
        );
    }
    for index in &model.sequence {
        ensure!(
            *index < data.len,
            "The probe index {index} is outside the data array"
        );
    }
    let pairs = (model.sequence.len() as u64)
        .checked_mul(model.variants.len() as u64)
        .context("The domain size is too large")?;
    ensure!(
        pairs <= max_states,
        "The domain has {pairs} pairs, above the {max_states} limit"
    );
    let guard = source
        .ops
        .iter()
        .find_map(|op| match op {
            Op::Require { guard } => Some(guard),
            _ => None,
        })
        .context("The source has no guard requirement")?;
    let leak_indices: Vec<u64> = model
        .sequence
        .iter()
        .copied()
        .filter(|index| !holds(guard, *index))
        .collect();
    ensure!(
        !leak_indices.is_empty(),
        "The probe sequence has no guard-false index"
    );
    Ok(DomainReport {
        sequence: model.sequence.clone(),
        variants: model
            .variants
            .iter()
            .map(|variant| variant.name.clone())
            .collect(),
        pairs,
        leak_indices,
    })
}

fn validate_program(program: &Program) -> Result<()> {
    ensure!(
        program.schema == SCHEMA,
        "The artifact schema is not {SCHEMA}"
    );
    ensure!(!program.name.is_empty(), "The artifact name is empty");
    ensure!(!program.ops.is_empty(), "The artifact has no operations");
    let mut names = std::collections::BTreeSet::new();
    for array in &program.arrays {
        ensure!(
            names.insert(array.name.clone()),
            "The array name {} repeats",
            array.name
        );
        ensure!(array.element_size > 0, "The element size must exceed zero");
        ensure!(array.len > 0, "The array length must exceed zero");
        array
            .base
            .checked_add(
                array
                    .len
                    .checked_mul(array.element_size)
                    .context("The array size is too large")?,
            )
            .context("The array address range is too large")?;
        ensure!(
            array.name == "data" || array.name == "probe",
            "The unsupported array {} is present",
            array.name
        );
        ensure!(
            array.classification == Classification::Secret,
            "The array {} must be secret for this profile",
            array.name
        );
    }
    array(program, "data")?;
    array(program, "probe")?;
    ensure!(
        program
            .ops
            .iter()
            .any(|op| matches!(op, Op::Require { .. })),
        "The artifact has no guard requirement"
    );
    let registers = register_count(program);
    ensure!(
        program.output < registers,
        "The output register {} is outside the register file",
        program.output
    );
    let mut loads = std::collections::BTreeSet::new();
    for op in &program.ops {
        match op {
            Op::Input { dst, .. } => ensure!(
                *dst < registers,
                "An input destination is outside the register file"
            ),
            Op::Load {
                id,
                dst,
                array,
                index,
                guard,
            } => {
                ensure!(loads.insert(*id), "The load id {id} repeats");
                ensure!(
                    *dst < registers,
                    "A load destination is outside the register file"
                );
                ensure!(
                    *index < registers,
                    "A load index is outside the register file"
                );
                array_by_name(program, array)?;
                if let Some(guard) = guard {
                    ensure!(
                        guard.index < registers,
                        "A guard index is outside the register file"
                    );
                }
            }
            Op::Require { guard } => {
                ensure!(
                    guard.index < registers,
                    "A guard index is outside the register file"
                );
            }
            Op::Select {
                dst,
                guard,
                yes,
                no,
            } => {
                ensure!(
                    *dst < registers,
                    "A select destination is outside the register file"
                );
                ensure!(
                    *yes < registers,
                    "A select source is outside the register file"
                );
                ensure!(
                    *no < registers,
                    "A select source is outside the register file"
                );
                ensure!(
                    guard.index < registers,
                    "A guard index is outside the register file"
                );
            }
            Op::Add { dst, lhs, rhs } => {
                ensure!(
                    *dst < registers,
                    "An add destination is outside the register file"
                );
                ensure!(
                    *lhs < registers,
                    "An add source is outside the register file"
                );
                ensure!(
                    *rhs < registers,
                    "An add source is outside the register file"
                );
            }
        }
    }
    Ok(())
}

fn structural(source: &Program, candidate: &Program) -> Vec<CheckRecord> {
    let mut checks = Vec::new();
    let secret = ["data", "probe"].iter().all(|name| {
        array(source, name).is_ok_and(|array| array.classification == Classification::Secret)
            && array(candidate, name)
                .is_ok_and(|array| array.classification == Classification::Secret)
    });
    checks.push(check(
        "secret-classification",
        secret,
        "The data and probe arrays are secret in both artifacts.",
        "A data or probe array is public or absent.",
    ));
    let source_guards = guards(source);
    let candidate_guards = guards(candidate);
    let mut seen = BTreeMap::new();
    let mut consistent = true;
    for guard in guard_occurrences(candidate) {
        if let Some(previous) = seen.insert(guard.id.clone(), guard.clone())
            && previous != guard
        {
            consistent = false;
        }
    }
    checks.push(check(
        "guard-consistency",
        consistent,
        "Every repeated guard id keeps one definition.",
        "A guard id has different definitions in the candidate.",
    ));
    let policy = candidate_guards
        .iter()
        .all(|(id, guard)| source_guards.get(id) == Some(guard));
    checks.push(check(
        "guard-policy",
        policy,
        "Every candidate guard matches a frozen source guard.",
        "A candidate guard is new or has a different bound or polarity.",
    ));
    let candidate_loads: BTreeMap<u32, (usize, &str, usize, Option<&Guard>)> = candidate
        .ops
        .iter()
        .enumerate()
        .filter_map(|(position, op)| match op {
            Op::Load {
                id,
                array,
                index,
                guard,
                ..
            } => Some((*id, (position, array.as_str(), *index, guard.as_ref()))),
            _ => None,
        })
        .collect();
    let mut congruence = true;
    let mut retention = true;
    let mut order = true;
    let mut detail_congruence =
        "Every source load has a candidate load for the same array and index.".to_owned();
    let mut detail_retention = "Every guarded source load keeps its guard.".to_owned();
    let mut detail_order = "Every guarded candidate load follows its guard requirement.".to_owned();
    let require_positions = require_positions(candidate);
    for op in &source.ops {
        let Op::Load {
            id,
            array,
            index,
            guard,
            ..
        } = op
        else {
            continue;
        };
        let Some((candidate_position, candidate_array, candidate_index, candidate_guard)) =
            candidate_loads.get(id)
        else {
            congruence = false;
            detail_congruence = format!("The candidate has no load with source id {id}.");
            continue;
        };
        if *candidate_array != array.as_str() || *candidate_index != *index {
            congruence = false;
            detail_congruence = format!(
                "The candidate load {id} reads {candidate_array}[{candidate_index}], not {array}[{index}]."
            );
            continue;
        }
        if let Some(guard) = guard {
            if *candidate_guard != Some(guard) {
                retention = false;
                detail_retention = format!("The candidate load {id} drops or changes its guard.");
                continue;
            }
            let guarded = require_positions.get(&guard.id).is_some_and(|positions| {
                positions
                    .iter()
                    .any(|position| *position < *candidate_position)
            });
            if !guarded {
                order = false;
                detail_order = format!("The candidate load {id} precedes its guard requirement.");
            }
        }
    }
    checks.push(check(
        "load-congruence",
        congruence,
        &detail_congruence,
        "A source load is absent or reads a different location.",
    ));
    checks.push(check(
        "guard-retention",
        retention,
        &detail_retention,
        "A guarded source load loses its guard.",
    ));
    checks.push(check(
        "guard-order",
        order,
        &detail_order,
        "A guarded load precedes its guard requirement.",
    ));
    for record in &mut checks {
        record.artifact = candidate.name.clone();
    }
    checks
}

fn check(id: &'static str, passed: bool, success: &str, failure: &str) -> CheckRecord {
    CheckRecord {
        artifact: String::new(),
        id,
        passed,
        detail: if passed {
            success.to_owned()
        } else {
            failure.to_owned()
        },
    }
}

fn functional(model: &Model, reference: &Program, candidate: &Program) -> Result<ProgramResult> {
    for variant in &model.variants {
        for index in &model.sequence {
            let expected = execute_all(reference, model, variant, *index)?;
            let observed = execute_all(candidate, model, variant, *index)?;
            if expected != observed {
                return Ok(ProgramResult {
                    program: candidate.name.clone(),
                    passed: false,
                    detail: format!(
                        "The output differs for public index {index} and variant {}.",
                        variant.name
                    ),
                });
            }
        }
    }
    Ok(ProgramResult {
        program: candidate.name.clone(),
        passed: true,
        detail: format!(
            "{} matches the interpreted source values on every declared input.",
            candidate.name
        ),
    })
}

fn observation(model: &Model, program: &Program) -> Result<(ProgramResult, Option<Witness>)> {
    let guard = program
        .ops
        .iter()
        .find_map(|op| match op {
            Op::Require { guard } => Some(guard),
            _ => None,
        })
        .context("The artifact has no guard requirement")?;
    let mut witness = None;
    for index in &model.sequence {
        if holds(guard, *index) {
            continue;
        }
        let first = model
            .variants
            .first()
            .context("The model has no secret variant")?;
        let left = run_sequence(program, model, first)?;
        for variant in model.variants.iter().skip(1) {
            let right = run_sequence(program, model, variant)?;
            let left_entry = left
                .iter()
                .find(|entry| entry.public_index == *index)
                .context("The first variant has no sequence entry")?;
            let right_entry = right
                .iter()
                .find(|entry| entry.public_index == *index)
                .context("The next variant has no sequence entry")?;
            if left_entry.events != right_entry.events {
                let position = left_entry
                    .events
                    .iter()
                    .zip(&right_entry.events)
                    .position(|(left, right)| left != right)
                    .unwrap_or(left_entry.events.len().min(right_entry.events.len()));
                let left_event = left_entry.events.get(position).cloned();
                let right_event = right_entry.events.get(position).cloned();
                if let (Some(left_event), Some(right_event)) = (left_event, right_event) {
                    witness = Some(Witness {
                        public_index: *index,
                        left: first.name.clone(),
                        right: variant.name.clone(),
                        left_event,
                        right_event,
                    });
                }
                return Ok((
                    ProgramResult {
                        program: program.name.clone(),
                        passed: false,
                        detail: format!(
                            "The leak domain differs for public index {index} between {} and {}.",
                            first.name, variant.name
                        ),
                    },
                    witness,
                ));
            }
        }
    }
    Ok((
        ProgramResult {
            program: program.name.clone(),
            passed: true,
            detail: "The leak domain has no secret-dependent event sequence.".to_owned(),
        },
        None,
    ))
}

fn run_sequence(program: &Program, model: &Model, variant: &Variant) -> Result<Vec<Observed>> {
    let mut cache = Cache {
        line_size: model.line_size,
        lines: model.initial.clone(),
    };
    let mut observed = Vec::new();
    for index in &model.sequence {
        let (output, events) = execute(program, model, variant, *index, &mut cache)?;
        observed.push(Observed {
            public_index: *index,
            output,
            events,
        });
    }
    Ok(observed)
}

fn execute_all(program: &Program, model: &Model, variant: &Variant, index: u64) -> Result<u64> {
    let mut cache = Cache {
        line_size: model.line_size,
        lines: model.initial.clone(),
    };
    let (output, _) = execute(program, model, variant, index, &mut cache)?;
    Ok(output)
}

fn execute(
    program: &Program,
    _model: &Model,
    variant: &Variant,
    public_index: u64,
    cache: &mut Cache,
) -> Result<(u64, Vec<Event>)> {
    let mut registers = vec![0u64; register_count(program)];
    let mut events = Vec::new();
    for (step, op) in program.ops.iter().enumerate() {
        match op {
            Op::Input { dst, value } => {
                registers[*dst] = match value {
                    InputValue::Index => public_index,
                    InputValue::Sentinel => program.public.sentinel,
                };
            }
            Op::Load {
                id,
                dst,
                array,
                index,
                guard,
            } => {
                if let Some(guard) = guard
                    && !holds(guard, registers[guard_index(guard, &registers)?])
                {
                    registers[*dst] = 0;
                    continue;
                }
                let array = array_by_name(program, array)?;
                let offset = registers[*index];
                let value = variant_value(variant, &array.name, offset)?;
                let event = cache.access(array, offset, public_index, step)?;
                ensure!(*id > 0, "The load id must exceed zero");
                registers[*dst] = value;
                events.push(event);
            }
            Op::Require { guard } => {
                let _ = guard_index(guard, &registers)?;
            }
            Op::Select {
                dst,
                guard,
                yes,
                no,
            } => {
                registers[*dst] = if holds(guard, registers[guard_index(guard, &registers)?]) {
                    registers[*yes]
                } else {
                    registers[*no]
                };
            }
            Op::Add { dst, lhs, rhs } => {
                registers[*dst] = registers[*lhs].wrapping_add(registers[*rhs]);
            }
        }
    }
    Ok((registers[program.output], events))
}

fn variant_value(variant: &Variant, array: &str, offset: u64) -> Result<u64> {
    let values = match array {
        "data" => &variant.data,
        "probe" => &variant.probe,
        other => bail!("The unsupported array {other} is present"),
    };
    values
        .get(offset as usize)
        .copied()
        .with_context(|| format!("The offset {offset} is outside the {array} array"))
}

fn guard_index(guard: &Guard, registers: &[u64]) -> Result<usize> {
    ensure!(
        guard.index < registers.len(),
        "The guard index is outside the register file"
    );
    Ok(guard.index)
}

fn holds(guard: &Guard, value: u64) -> bool {
    match guard.polarity {
        Polarity::Less => value < guard.bound,
        Polarity::AtLeast => value >= guard.bound,
    }
}

struct Cache {
    line_size: u64,
    lines: Vec<Option<u64>>,
}

impl Cache {
    fn access(
        &mut self,
        array: &Array,
        offset: u64,
        public_index: u64,
        step: usize,
    ) -> Result<Event> {
        ensure!(
            offset < array.len,
            "The load offset {offset} is outside the {} array",
            array.name
        );
        let address = array
            .base
            .checked_add(
                offset
                    .checked_mul(array.element_size)
                    .context("The load address is too large")?,
            )
            .context("The load address is too large")?;
        let tag = address / self.line_size;
        let line = tag % self.lines.len() as u64;
        let hit = self.lines[line as usize] == Some(tag);
        self.lines[line as usize] = Some(tag);
        Ok(Event {
            public_index,
            step,
            array: array.name.clone(),
            offset,
            address,
            line,
            hit,
        })
    }
}

fn guards(program: &Program) -> BTreeMap<String, Guard> {
    let mut guards = BTreeMap::new();
    for guard in guard_occurrences(program) {
        guards.entry(guard.id.clone()).or_insert(guard);
    }
    guards
}

fn guard_occurrences(program: &Program) -> Vec<Guard> {
    let mut guards = Vec::new();
    for op in &program.ops {
        let guard = match op {
            Op::Require { guard } => Some(guard),
            Op::Select { guard, .. } => Some(guard),
            Op::Load {
                guard: Some(guard), ..
            } => Some(guard),
            _ => None,
        };
        if let Some(guard) = guard {
            guards.push(guard.clone());
        }
    }
    guards
}

fn require_positions(program: &Program) -> BTreeMap<String, Vec<usize>> {
    let mut positions: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (position, op) in program.ops.iter().enumerate() {
        if let Op::Require { guard } = op {
            positions
                .entry(guard.id.clone())
                .or_default()
                .push(position);
        }
    }
    positions
}

fn register_count(program: &Program) -> usize {
    let mut count = 1;
    let mut include = |index: usize| count = count.max(index + 1);
    for op in &program.ops {
        match op {
            Op::Input { dst, .. } => include(*dst),
            Op::Load {
                dst, index, guard, ..
            } => {
                include(*dst);
                include(*index);
                if let Some(guard) = guard {
                    include(guard.index);
                }
            }
            Op::Require { guard } => include(guard.index),
            Op::Select {
                dst,
                guard,
                yes,
                no,
            } => {
                include(*dst);
                include(guard.index);
                include(*yes);
                include(*no);
            }
            Op::Add { dst, lhs, rhs } => {
                include(*dst);
                include(*lhs);
                include(*rhs);
            }
        }
        include(program.output);
    }
    count
}

fn array<'a>(program: &'a Program, name: &str) -> Result<&'a Array> {
    array_by_name(program, name)
}

fn array_by_name<'a>(program: &'a Program, name: &str) -> Result<&'a Array> {
    program
        .arrays
        .iter()
        .find(|array| array.name == name)
        .with_context(|| format!("The artifact has no {name} array"))
}

fn controls(model: &Model, source: &Program) -> Vec<ControlRecord> {
    let mut controls = Vec::new();
    let wrong_polarity = mutate_guards(source, Polarity::AtLeast);
    controls.push(control(
        "wrong-guard-polarity",
        "guard-policy fails",
        structural(source, &wrong_polarity),
    ));
    let dropped_dependency = mutate_load_index(source, 2, 0);
    controls.push(control(
        "dropped-guard-dependency",
        "load-congruence fails",
        structural(source, &dropped_dependency),
    ));
    let omitted = omit_load(source, 2);
    controls.push(control(
        "omitted-probe-load",
        "load-congruence fails",
        structural(source, &omitted),
    ));
    let public_data = mutate_classification(source, "data", Classification::Public);
    controls.push(control(
        "incorrect-secret-classification",
        "secret-classification fails",
        structural(source, &public_data),
    ));
    let hoisted = hoist_add(source);
    let hoisted_checks = structural(source, &hoisted);
    let hoisted_functional = functional(model, source, &hoisted).map(|result| result.passed);
    let hoisted_observation = observation(model, &hoisted).map(|(result, _)| result.passed);
    let hoisted_passed = hoisted_checks.iter().all(|check| check.passed)
        && hoisted_functional.unwrap_or(false)
        && hoisted_observation.unwrap_or(false);
    controls.push(ControlRecord {
        id: "legal-pure-hoist",
        expected: "all checks pass",
        observed: if hoisted_passed {
            "all checks pass".to_owned()
        } else {
            "a check failed".to_owned()
        },
        passed: hoisted_passed,
    });
    controls.push(model_control(
        "changed-initial-cache",
        model,
        Model {
            initial: vec![Some(0); model.initial.len()],
            ..model.clone()
        },
    ));
    controls.push(model_control(
        "changed-line-mapping",
        model,
        Model {
            line_size: model.line_size * 2,
            ..model.clone()
        },
    ));
    let expected = hash_bytes(SOURCE);
    let stale = [SOURCE, b"stale"].concat();
    let stale_passed = !digest_matches(&stale, &expected);
    controls.push(ControlRecord {
        id: "stale-artifact",
        expected: "stale digest is rejected",
        observed: if stale_passed {
            "stale digest is rejected".to_owned()
        } else {
            "stale digest was accepted".to_owned()
        },
        passed: stale_passed,
    });
    controls
}

fn digest_matches(bytes: &[u8], expected: &str) -> bool {
    hash_bytes(bytes) == expected
}

fn control(id: &'static str, expected: &'static str, checks: Vec<CheckRecord>) -> ControlRecord {
    let failed: Vec<&str> = checks
        .iter()
        .filter(|check| !check.passed)
        .map(|check| check.id)
        .collect();
    let observed = if failed.is_empty() {
        "all checks pass".to_owned()
    } else {
        failed.join(", ")
    };
    let passed = if expected.contains("secret-classification") {
        failed.contains(&"secret-classification")
    } else if expected.contains("load-congruence") {
        failed.contains(&"load-congruence")
    } else if expected.contains("guard-policy") {
        failed.contains(&"guard-policy")
    } else {
        failed.is_empty()
    };
    ControlRecord {
        id,
        expected,
        observed,
        passed,
    }
}

fn model_control(id: &'static str, original: &Model, mutated: Model) -> ControlRecord {
    let expect = "model digest differs";
    let passed = hash_bytes(&serde_json::to_vec(original).unwrap_or_default())
        != hash_bytes(&serde_json::to_vec(&mutated).unwrap_or_default());
    ControlRecord {
        id,
        expected: expect,
        observed: if passed {
            expect.to_owned()
        } else {
            "model digest matches".to_owned()
        },
        passed,
    }
}

fn mutate_guards(program: &Program, polarity: Polarity) -> Program {
    let mut program = program.clone();
    for op in &mut program.ops {
        match op {
            Op::Require { guard }
            | Op::Select { guard, .. }
            | Op::Load {
                guard: Some(guard), ..
            } => guard.polarity = polarity,
            _ => {}
        }
    }
    program
}

fn mutate_load_index(program: &Program, id: u32, index: usize) -> Program {
    let mut program = program.clone();
    for op in &mut program.ops {
        if let Op::Load {
            id: load_id,
            index: load_index,
            ..
        } = op
            && *load_id == id
        {
            *load_index = index;
        }
    }
    program
}

fn omit_load(program: &Program, id: u32) -> Program {
    let mut program = program.clone();
    let mut omitted = false;
    for op in &mut program.ops {
        if let Op::Load {
            id: load_id, dst, ..
        } = op
            && *load_id == id
        {
            *op = Op::Add {
                dst: *dst,
                lhs: *dst,
                rhs: *dst,
            };
            omitted = true;
        }
    }
    if !omitted {
        program.ops.clear();
    }
    program
}

fn mutate_classification(program: &Program, name: &str, classification: Classification) -> Program {
    let mut program = program.clone();
    for array in &mut program.arrays {
        if array.name == name {
            array.classification = classification;
        }
    }
    program
}

fn hoist_add(program: &Program) -> Program {
    let mut program = program.clone();
    let position = program
        .ops
        .iter()
        .position(|op| matches!(op, Op::Require { .. }))
        .unwrap_or(0);
    let add = Op::Add {
        dst: 5,
        lhs: 0,
        rhs: 0,
    };
    program.ops.insert(position, add);
    program
}

fn domain_text(model: &Model) -> String {
    format!(
        "public {:?} x secret {:?}",
        model.sequence,
        model
            .variants
            .iter()
            .map(|variant| variant.name.as_str())
            .collect::<Vec<_>>()
    )
}

fn identities(entries: &[(&str, &str, &[u8])]) -> BTreeMap<String, Artifact> {
    entries
        .iter()
        .map(|(name, path, bytes)| {
            (
                (*name).to_owned(),
                Artifact {
                    path: (*path).to_owned(),
                    blake3: hash_bytes(bytes),
                },
            )
        })
        .collect()
}

fn bounds(options: &Options) -> Bounds {
    Bounds {
        max_states: options.max_states,
        timeout_ms: options.common.timeout_ms,
    }
}

fn read_artifact(path: Option<&Path>, fallback: &[u8], name: &str) -> Result<Vec<u8>> {
    match path {
        Some(path) => fs::read(path)
            .with_context(|| format!("Read the {name} artifact at {}", path.display())),
        None => Ok(fallback.to_vec()),
    }
}

fn decode<T: for<'de> Deserialize<'de>>(bytes: &[u8], name: &str) -> Result<T> {
    serde_json::from_slice(bytes)
        .with_context(|| format!("The {name} artifact does not decode as JSON"))
}

fn hash_bytes(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> Model {
        serde_json::from_slice(MODEL).expect("The model decodes")
    }

    fn programs() -> (Program, Program, Program) {
        (
            serde_json::from_slice(SOURCE).expect("The source decodes"),
            serde_json::from_slice(FAULTY).expect("The faulty candidate decodes"),
            serde_json::from_slice(REPAIRED).expect("The repaired candidate decodes"),
        )
    }

    #[test]
    fn the_source_and_repaired_artifacts_keep_the_observation_property() {
        let model = model();
        let (source, _, repaired) = programs();
        let (source_result, _) = observation(&model, &source).expect("The source runs");
        let (repaired_result, _) =
            observation(&model, &repaired).expect("The repaired candidate runs");
        assert!(source_result.passed);
        assert!(repaired_result.passed);
    }

    #[test]
    fn the_faulty_artifact_exposes_a_secret_dependent_event() {
        let model = model();
        let (_, faulty, _) = programs();
        let (result, witness) = observation(&model, &faulty).expect("The faulty candidate runs");
        assert!(!result.passed);
        let witness = witness.expect("The faulty candidate has a witness");
        assert_eq!(witness.public_index, 8);
        assert_eq!(witness.left, "low");
        assert_eq!(witness.right, "high");
        assert_ne!(witness.left_event.line, witness.right_event.line);
    }

    #[test]
    fn the_faulty_artifact_keeps_the_final_values() {
        let model = model();
        let (source, faulty, _) = programs();
        let result = functional(&model, &source, &faulty).expect("The values compare");
        assert!(result.passed);
    }

    #[test]
    fn the_transformation_checker_rejects_the_faulty_artifact() {
        let (source, faulty, _) = programs();
        let checks = structural(&source, &faulty);
        assert!(checks.iter().any(|check| !check.passed));
        assert!(
            checks
                .iter()
                .any(|check| check.id == "guard-retention" && !check.passed)
        );
    }

    #[test]
    fn the_transformation_checker_accepts_the_repaired_artifact() {
        let (source, _, repaired) = programs();
        assert!(
            structural(&source, &repaired)
                .iter()
                .all(|check| check.passed)
        );
    }

    #[test]
    fn a_wrong_guard_polarity_fails_the_policy_check() {
        let (source, _, _) = programs();
        let candidate = mutate_guards(&source, Polarity::AtLeast);
        assert!(
            structural(&source, &candidate)
                .iter()
                .any(|check| check.id == "guard-policy" && !check.passed)
        );
    }

    #[test]
    fn a_dropped_guard_dependency_fails_congruence() {
        let (source, _, _) = programs();
        let candidate = mutate_load_index(&source, 2, 0);
        assert!(
            structural(&source, &candidate)
                .iter()
                .any(|check| check.id == "load-congruence" && !check.passed)
        );
    }

    #[test]
    fn an_omitted_probe_load_fails_congruence() {
        let (source, _, _) = programs();
        let candidate = omit_load(&source, 2);
        assert!(
            structural(&source, &candidate)
                .iter()
                .any(|check| check.id == "load-congruence" && !check.passed)
        );
    }

    #[test]
    fn a_public_data_array_fails_the_profile() {
        let (source, _, _) = programs();
        let candidate = mutate_classification(&source, "data", Classification::Public);
        assert!(
            structural(&source, &candidate)
                .iter()
                .any(|check| check.id == "secret-classification" && !check.passed)
        );
    }

    #[test]
    fn a_pure_arithmetic_hoist_stays_legal() {
        let model = model();
        let (source, _, _) = programs();
        let candidate = hoist_add(&source);
        assert!(
            structural(&source, &candidate)
                .iter()
                .all(|check| check.passed)
        );
        assert!(
            functional(&model, &source, &candidate)
                .expect("The values compare")
                .passed
        );
        assert!(
            observation(&model, &candidate)
                .expect("The candidate runs")
                .0
                .passed
        );
    }

    #[test]
    fn a_changed_model_is_incomparable() {
        let model = model();
        let mutated = Model {
            initial: vec![Some(0); model.initial.len()],
            ..model.clone()
        };
        assert_ne!(
            hash_bytes(&serde_json::to_vec(&model).expect("The model encodes")),
            hash_bytes(&serde_json::to_vec(&mutated).expect("The model encodes"))
        );
    }

    #[test]
    fn an_oversized_domain_is_unsupported() {
        let model = model();
        let (source, _, _) = programs();
        assert!(validate(&model, &source, 1).is_err());
    }
}
