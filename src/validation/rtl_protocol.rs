//! Checked single-clock ready/valid and FIFO transition contracts.
//!
//! The contract owns the transition obligations, the reset epoch, and the covers.
//! The candidate RTL and the formal harness stay separate from the contract.
//! A pinned Yosys SAT engine checks one explicit bounded depth per property.
//! This command does not establish an unbounded proof, a silicon behavior, or a kernel proof.

use super::{CommonOptions, Outcome, Session, find_tool, hash_file};
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

pub const SCHEMA: u32 = 1;
pub const CONTRACT_KIND: &str = "compiler-lab-rtl-protocol-contract";
pub const EVIDENCE_PROFILE: &str = "rtl-protocol-evidence-v1";
pub const READY_VALID_PROFILE: &str = "ready-valid-v1";
pub const FIFO_PROFILE: &str = "fifo-v1";
pub const BOUNDED_SAFETY: &str = "bounded-safety";
pub const INDUCTION_UNSUPPORTED: &str = "not-supported";

const TRUST: &str = concat!(
    "A pinned Yosys SAT engine checked the declared finite bound on the supplied RTL and harness. ",
    "The initial design state is arbitrary, and the harness monitors start at zero. ",
    "This is not an unbounded proof, a Lean or HOL kernel proof, a silicon observation, or a whole-compiler claim."
);

#[derive(Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Formal transition contract JSON.
    #[arg(long, required_unless_present = "replay", conflicts_with = "replay")]
    pub contract: Option<PathBuf>,
    /// Candidate RTL source. Repeat for a complete closure.
    #[arg(long, required_unless_present = "replay", conflicts_with = "replay")]
    pub rtl: Vec<PathBuf>,
    /// Formal harness source that instantiates the candidate. Repeat for a closure.
    #[arg(long, required_unless_present = "replay", conflicts_with = "replay")]
    pub harness: Vec<PathBuf>,
    #[arg(long, default_value = "yosys")]
    pub yosys: String,
    /// Bounded model-check depth in clock cycles.
    #[arg(long, default_value_t = 8)]
    pub depth: u64,
    /// Replay a retained request and its copied sources.
    #[arg(long)]
    pub replay: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clock {
    pub name: String,
    pub edge: String,
    pub count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reset {
    pub name: String,
    pub polarity: String,
    pub timing: String,
    pub state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Data {
    pub width: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PropertyKind {
    Safety,
    Progress,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Property {
    pub id: String,
    pub kind: PropertyKind,
    /// Harness output. A safety property must stay zero through the declared bound.
    pub signal: String,
    pub description: String,
    /// Environment assumption for a progress property.
    #[serde(default)]
    pub fairness: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cover {
    pub id: String,
    /// Harness output that must become one within the declared bound.
    pub signal: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub kind: String,
    pub bound: u64,
    pub induction: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Initial {
    /// Policy for the candidate registers.
    pub design: String,
    /// Harness monitors that start at zero instead of an arbitrary value.
    pub monitors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub schema: u32,
    pub kind: String,
    pub profile: String,
    pub evidence_profile: String,
    /// Formal harness top module.
    pub top: String,
    pub clock: Clock,
    pub reset: Reset,
    pub data: Data,
    pub capacity: u64,
    /// Verilog parameters of the harness top. They enter the retained request.
    #[serde(default)]
    pub parameters: std::collections::BTreeMap<String, u64>,
    pub environment: Vec<String>,
    pub initial: Initial,
    pub evidence: Evidence,
    pub properties: Vec<Property>,
    pub covers: Vec<Cover>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BundleFile {
    role: String,
    name: String,
    sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    schema: u32,
    top: String,
    profile: String,
    contract_sha256: String,
    evidence_profile: String,
    depth: u64,
    declared_bound: u64,
    engine: String,
    rtl: Vec<BundleFile>,
    harness: Vec<BundleFile>,
}

/// A joined refusal reads as separate sentences.
/// The counterexample path and digest, so a refusal names where the trace lives.
fn counterexample_summary(path: &Path, retained: &str) -> String {
    let value: serde_json::Value =
        serde_json::from_str(retained).unwrap_or(serde_json::Value::Null);
    let digest = value
        .get("sha256")
        .and_then(|value| value.as_str())
        .unwrap_or("no digest");
    format!("{} with sha256 {digest}", path.display())
}

/// The refusal names the property, its outcome, the checked bound, and the counterexample.
fn property_reason(id: &str, outcome: &str, depth: u64, retained: Option<&str>) -> String {
    let at = match retained {
        Some(retained) => retained.to_owned(),
        None => "no counterexample".to_owned(),
    };
    super::sentence(format!(
        "The safety property {id} reports {outcome} within the checked bound of {}, at {at}",
        cycle_count(depth)
    ))
}

/// A defect is a fail. An unreached cover or a shallow bound is unverified.
fn protocol_outcome(defects: &[String], unreached: &[String], shallow: bool) -> Outcome {
    if !defects.is_empty() {
        Outcome::Fail
    } else if !unreached.is_empty() || shallow {
        Outcome::Unverified
    } else {
        Outcome::Pass
    }
}

/// A shallow bound never claims a defect, and a rejected property always does.
#[test]
fn a_shallow_bound_stays_unverified() {
    let none: Vec<String> = Vec::new();
    let cover = vec!["The required cover a reports unreached".to_owned()];
    let defect = vec!["The safety property a reports rejected".to_owned()];
    assert_eq!(protocol_outcome(&none, &none, false), Outcome::Pass);
    assert_eq!(protocol_outcome(&none, &none, true), Outcome::Unverified);
    assert_eq!(protocol_outcome(&none, &cover, true), Outcome::Unverified);
    assert_eq!(protocol_outcome(&none, &cover, false), Outcome::Unverified);
    assert_eq!(protocol_outcome(&defect, &cover, false), Outcome::Fail);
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

/// A joined protocol refusal keeps one period between reasons and at the end.
#[test]
fn a_joined_protocol_refusal_keeps_one_period() {
    let reasons = vec![
        "The safety property a reports rejected.".to_owned(),
        "The required cover b reports unreached".to_owned(),
    ];
    assert_eq!(
        reasons_detail(&reasons),
        "The safety property a reports rejected. The required cover b reports unreached."
    );
}

/// A cycle count agrees with its number.
fn cycle_count(depth: u64) -> String {
    if depth == 1 {
        "1 cycle".to_owned()
    } else {
        format!("{depth} cycles")
    }
}

/// A shallow check names the depth it reached and the bound the contract declares.
fn shallow_detail(depth: u64, declared: u64) -> String {
    format!(
        "The checked bound of {} is shallower than the declared bound of {}, so later cycles stay unverified.",
        cycle_count(depth),
        cycle_count(declared)
    )
}

/// The bound sentence agrees with its count.
fn holds_detail(depth: u64) -> String {
    format!(
        "All safety properties and required covers hold through the checked bound of {}.",
        cycle_count(depth)
    )
}

fn read<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    ensure!(
        path.is_file(),
        "The RTL protocol record is not a file at {}",
        path.display()
    );
    let raw = fs::read(path).with_context(|| format!("Read {}", path.display()))?;
    serde_json::from_slice(&raw).with_context(|| format!("Decode {}", path.display()))
}

fn source_copy(session: &Session, role: &str, paths: &[PathBuf]) -> Result<Vec<BundleFile>> {
    ensure!(!paths.is_empty(), "The {role} closure is absent");
    let directory = session.root.join("source").join(role);
    fs::create_dir_all(&directory)?;
    let mut files = Vec::with_capacity(paths.len());
    for (index, path) in paths.iter().enumerate() {
        ensure!(
            !path.as_os_str().is_empty(),
            "A {role} source path is empty"
        );
        ensure!(
            path.is_file(),
            "The {role} source is not a file at {}",
            path.display()
        );
        let name = format!("{role}-{index:04}.v");
        let bytes = fs::read(path).with_context(|| format!("Read {}", path.display()))?;
        let copy = directory.join(&name);
        fs::write(&copy, &bytes)?;
        ensure!(
            hash_file(&copy)? == hash_file(path)?,
            "The copied {role} source differs from its input"
        );
        files.push(BundleFile {
            role: role.to_owned(),
            name,
            sha256: hash_file(&copy)?,
        });
    }
    Ok(files)
}

fn contract_digest(raw: &[u8]) -> String {
    format!("{:x}", Sha256::digest(raw))
}

fn validate_contract(contract: &Contract) -> Result<Option<String>> {
    ensure!(
        contract.schema == SCHEMA,
        "The RTL protocol contract holds schema {}, not {SCHEMA}",
        contract.schema
    );
    ensure!(
        contract.kind == CONTRACT_KIND,
        "The RTL protocol contract kind is {}, not {CONTRACT_KIND}",
        contract.kind
    );
    ensure!(
        contract.evidence_profile == EVIDENCE_PROFILE,
        "The RTL protocol contract evidence profile is {}, not {EVIDENCE_PROFILE}",
        contract.evidence_profile
    );
    ensure!(!contract.top.is_empty(), "The harness top module is absent");
    ensure!(
        contract.clock.count == 1 && contract.clock.edge == "posedge",
        "The clock count {} with edge {} is not one posedge",
        contract.clock.count,
        contract.clock.edge
    );
    ensure!(
        !contract.clock.name.is_empty(),
        "The clock name is empty"
    );
    ensure!(
        !contract.reset.name.is_empty(),
        "The reset name is empty"
    );
    ensure!(
        matches!(
            contract.reset.polarity.as_str(),
            "active-high" | "active-low"
        ),
        "The reset polarity {} is not active-high or active-low",
        contract.reset.polarity
    );
    ensure!(
        contract.reset.timing == "synchronous",
        "The reset timing {} is not synchronous",
        contract.reset.timing
    );
    ensure!(
        contract.reset.state == "flushes-pending-transactions",
        "The reset state {} is not flushes-pending-transactions",
        contract.reset.state
    );
    ensure!(
        matches!(contract.data.width, 8 | 16 | 32 | 64),
        "The data width {} is not 8, 16, 32, or 64",
        contract.data.width
    );
    ensure!(contract.capacity > 0, "The capacity is zero");
    ensure!(
        !contract.properties.is_empty(),
        "The contract declares no safety property"
    );
    ensure!(
        !contract.covers.is_empty(),
        "The contract declares no required cover"
    );
    ensure!(
        !contract.environment.is_empty(),
        "The environment assumptions are absent"
    );
    ensure!(
        contract.initial.design == "arbitrary",
        "The design initial-state policy {} is not arbitrary",
        contract.initial.design
    );
    ensure!(
        !contract.initial.monitors.is_empty(),
        "The harness monitors are absent"
    );
    let mut monitors = BTreeSet::new();
    for (index, monitor) in contract.initial.monitors.iter().enumerate() {
        ensure!(
            !monitor.is_empty(),
            "The harness monitor at index {index} is empty"
        );
        ensure!(
            monitors.insert(monitor),
            "The harness monitor {monitor} repeats"
        );
    }
    if contract.evidence.induction != INDUCTION_UNSUPPORTED {
        return Ok(Some(
            "The contract asks for an induction outcome that the pinned SAT engine does not supply"
                .to_owned(),
        ));
    }
    if contract.evidence.kind != BOUNDED_SAFETY {
        return Ok(Some(format!(
            "The contract asks for the unsupported evidence kind {}",
            contract.evidence.kind
        )));
    }
    ensure!(
        contract.profile == READY_VALID_PROFILE || contract.profile == FIFO_PROFILE,
        "The RTL protocol profile {} is unknown",
        contract.profile
    );
    match contract.profile.as_str() {
        READY_VALID_PROFILE => ensure!(
            contract.capacity == 1,
            "The ready/valid profile needs a one-entry capacity"
        ),
        _ => ensure!(
            (1..=8).contains(&contract.capacity),
            "The FIFO profile bounds the capacity from one to eight entries"
        ),
    }
    let mut identities = BTreeSet::new();
    let mut signals = BTreeSet::new();
    let mut safety = 0;
    for (index, property) in contract.properties.iter().enumerate() {
        ensure!(
            !property.id.is_empty(),
            "The property at index {index} holds an empty identity"
        );
        ensure!(
            identities.insert(&property.id),
            "The property identity {} repeats",
            property.id
        );
        ensure!(
            !property.signal.is_empty(),
            "The property at index {index} holds an empty signal"
        );
        ensure!(
            signals.insert(&property.signal),
            "The property signal {} repeats",
            property.signal
        );
        if property.kind == PropertyKind::Safety {
            safety += 1;
        }
        ensure!(
            property.kind == PropertyKind::Safety
                || property
                    .fairness
                    .as_deref()
                    .is_some_and(|fairness| !fairness.is_empty()),
            "The progress property {} states no fairness assumption",
            property.id
        );
    }
    ensure!(safety > 0, "The contract states no safety property");
    for (index, cover) in contract.covers.iter().enumerate() {
        ensure!(
            !cover.id.is_empty(),
            "The cover at index {index} holds an empty identity"
        );
        ensure!(
            identities.insert(&cover.id),
            "The cover identity {} repeats",
            cover.id
        );
        ensure!(
            !cover.signal.is_empty(),
            "The cover at index {index} holds an empty signal"
        );
        ensure!(
            signals.insert(&cover.signal),
            "The cover signal {} repeats",
            cover.signal
        );
    }
    Ok(None)
}

fn reset_assert_value(polarity: &str) -> &'static str {
    match polarity {
        "active-low" => "1'b0",
        _ => "1'b1",
    }
}

fn engine_identity(session: &mut Session, program: &str) -> Result<String> {
    let path = find_tool(program).with_context(|| format!("Find the {program} tool"))?;
    let mut command = Command::new(&path);
    command.arg("-V");
    let output = session.run("yosys-identity", &mut command)?;
    ensure!(
        output.status == crate::process::ProcessStatus::Success,
        "The pinned solver did not name its version: {}",
        output.stderr.trim()
    );
    let version = output
        .stdout
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default()
        .trim()
        .to_owned();
    ensure!(!version.is_empty(), "The pinned solver version is empty");
    Ok(format!("{version} sha256:{}", &hash_file(&path)?[..16]))
}

fn script(
    contract: &Contract,
    sources: &[String],
    property: Option<&Property>,
    cover: Option<&Cover>,
    depth: u64,
    model: Option<&Path>,
) -> String {
    use std::fmt::Write;
    let mut text = String::new();
    writeln!(
        text,
        "read_verilog {}",
        sources
            .iter()
            .map(|source| format!("\"{source}\""))
            .collect::<Vec<_>>()
            .join(" ")
    )
    .unwrap();
    for (name, value) in &contract.parameters {
        writeln!(text, "chparam -set {name} {value} {}", contract.top).unwrap();
    }
    for pass in [
        format!("hierarchy -top {}", contract.top),
        "proc".to_owned(),
        "flatten".to_owned(),
        "memory".to_owned(),
        "opt_clean".to_owned(),
    ] {
        writeln!(text, "{pass}").unwrap();
    }
    let mut sat = format!("sat -seq {depth} -show-inputs -show-outputs");
    for monitor in &contract.initial.monitors {
        write!(sat, " -set-init {monitor} 0").unwrap();
    }
    write!(
        sat,
        " -set-at 1 {} {}",
        contract.reset.name,
        reset_assert_value(&contract.reset.polarity)
    )
    .unwrap();
    if let Some(property) = property {
        write!(sat, " -prove {} 0", property.signal).unwrap();
    } else if let Some(cover) = cover {
        write!(sat, " -set-at {depth} {} 1'b1", cover.signal).unwrap();
    }
    if let Some(path) = model {
        write!(sat, " -dump_json \"{}\"", path.display()).unwrap();
    }
    writeln!(text, "{sat}").unwrap();
    text
}

/// Return whether a solver log proves or refutes the query.
fn verdict(log: &str, prove: bool) -> Result<&'static str> {
    let line = log
        .lines()
        .rev()
        .find(|line| line.contains("SAT proof finished") || line.contains("SAT solving finished"))
        .context("The solver log states no proof result")?;
    if prove {
        // A proof line ends with SUCCESS! or FAIL!, never with a bare model notice.
        Ok(if line.contains("SUCCESS!") {
            "proved"
        } else {
            "rejected"
        })
    } else {
        let found = line.contains("model found:") && !line.contains("no model found");
        Ok(if found { "reached" } else { "unreached" })
    }
}

fn solver_failure(output: &crate::process::ProcessOutput) -> Option<String> {
    if output.status == crate::process::ProcessStatus::Success {
        return None;
    }
    let failure = if output.status == crate::process::ProcessStatus::Timeout {
        "The solver reached the process deadline".to_owned()
    } else if output.stderr.contains("ERROR:") {
        let message = output
            .stderr
            .lines()
            .find(|line| line.contains("ERROR:"))
            .unwrap_or_default()
            .trim()
            .to_owned();
        format!("The solver refused the construct: {message}")
    } else {
        format!(
            "The solver exited as {} without a proof result",
            output.status.label()
        )
    };
    Some(failure)
}

/// Return one solver result for a retained script.
fn check(
    session: &mut Session,
    label: &str,
    script_path: &Path,
    prove: bool,
    model: Option<&Path>,
) -> Result<(String, bool, Option<String>)> {
    let mut command = Command::new("yosys");
    command.arg("-s").arg(script_path);
    let output = session.run(label, &mut command)?;
    if let Some(failure) = solver_failure(&output) {
        return Ok(("unsupported".to_owned(), false, Some(failure)));
    }
    let log = format!("{}\n{}", output.stdout, output.stderr);
    let verdict = verdict(&log, prove)?.to_owned();
    let passed = if prove {
        verdict == "proved"
    } else {
        verdict == "reached"
    };
    let retained = model
        .filter(|_| if prove { !passed } else { passed })
        .filter(|path| path.is_file())
        .map(|path| {
            let raw = fs::read_to_string(path)?;
            let normalized = normalize_wave_json(&raw);
            if normalized != raw {
                fs::write(path, &normalized)?;
            }
            Ok::<_, anyhow::Error>(json!({
                "path": path.file_name().and_then(|name| name.to_str()).unwrap_or_default(),
                "sha256": hash_file(path)?,
                "normalized": normalized != raw,
            }))
        })
        .transpose()?
        .map(|value| value.to_string());
    Ok((verdict, passed, retained))
}

/// Yosys writes a bare backslash in a signal name. JSON needs two of them.
fn normalize_wave_json(text: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < characters.len() {
        let character = characters[index];
        if character != '\\' || index + 1 == characters.len() {
            out.push(character);
            index += 1;
            continue;
        }
        let next = characters[index + 1];
        if matches!(next, '"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't') {
            out.push(character);
            out.push(next);
            index += 2;
            continue;
        }
        let hex = index + 5 < characters.len()
            && next == 'u'
            && characters[index + 2..index + 6]
                .iter()
                .all(|digit| digit.is_ascii_hexdigit());
        if hex {
            out.extend(&characters[index..index + 6]);
            index += 6;
            continue;
        }
        out.push('\\');
        out.push('\\');
        index += 1;
    }
    out
}

#[derive(Debug, Serialize)]
struct PropertyResult {
    id: String,
    kind: PropertyKind,
    signal: String,
    description: String,
    bound: u64,
    outcome: String,
    induction: Value,
    fairness: Option<String>,
    counterexample: Option<Value>,
    detail: Option<String>,
}

#[derive(Debug, Serialize)]
struct CoverResult {
    id: String,
    signal: String,
    description: String,
    bound: u64,
    outcome: String,
    detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    witness: Option<Value>,
}

fn request_for(replay: &Path) -> Result<Request> {
    let request: Request = read(&replay.join("request.json"))?;
    ensure!(
        request.schema == SCHEMA,
        "The retained request holds schema {}, not {SCHEMA}",
        request.schema
    );
    ensure!(
        request.evidence_profile == EVIDENCE_PROFILE,
        "The retained request evidence profile is {}, not {EVIDENCE_PROFILE}",
        request.evidence_profile
    );
    ensure!(
        !request.rtl.is_empty(),
        "The retained RTL closure is absent"
    );
    ensure!(
        !request.harness.is_empty(),
        "The retained harness closure is absent"
    );
    for file in request.rtl.iter().chain(&request.harness) {
        let path = replay.join("source").join(&file.role).join(&file.name);
        ensure!(
            path.is_file(),
            "The retained {} source is absent at {}",
            file.role,
            path.display()
        );
        let digest = hash_file(&path)?;
        ensure!(
            digest == file.sha256,
            "The retained {} source {} holds {}, not {}",
            file.role,
            path.display(),
            digest,
            file.sha256
        );
    }
    Ok(request)
}

fn copy_sources(from: &Path, into: &Session, request: &Request) -> Result<()> {
    for file in request.rtl.iter().chain(&request.harness) {
        let directory = into.root.join("source").join(&file.role);
        fs::create_dir_all(&directory)?;
        fs::copy(
            from.join("source").join(&file.role).join(&file.name),
            directory.join(&file.name),
        )?;
    }
    Ok(())
}

/// The first path that repeats in one closure.
fn repeated_path(paths: &[PathBuf]) -> Option<&PathBuf> {
    let mut seen = std::collections::BTreeSet::new();
    paths.iter().find(|path| !seen.insert(path.as_path()))
}

/// A repeated input names its path rather than judging a broken closure.
#[test]
fn a_repeated_input_names_its_path() {
    assert_eq!(repeated_path(&[]), None);
    let one = PathBuf::from("/tmp/fifo.rtl.v");
    assert_eq!(repeated_path(std::slice::from_ref(&one)), None);
    let twice = vec![one.clone(), one.clone()];
    assert_eq!(repeated_path(&twice), Some(&one));
}

pub fn run(options: Options) -> Result<bool> {
    for (noun, paths) in [
        ("candidate RTL file", &options.rtl),
        ("harness file", &options.harness),
    ] {
        if let Some(path) = repeated_path(paths) {
            anyhow::bail!("A {noun} repeats: {}", path.display());
        }
    }
    let mut session = options.common.session()?;
    let (request, contract) = if let Some(replay) = &options.replay {
        let request = request_for(replay)?;
        let raw = fs::read(replay.join("contract.json"))
            .with_context(|| format!("Read {}", replay.join("contract.json").display()))?;
        let digest = contract_digest(&raw);
        ensure!(
            digest == request.contract_sha256,
            "The retained contract holds {}, not {}",
            digest,
            request.contract_sha256
        );
        let contract: Contract =
            serde_json::from_slice(&raw).context("Decode the retained contract")?;
        ensure!(
            validate_contract(&contract)?.is_none(),
            "The retained contract is unsupported"
        );
        ensure!(
            request.profile == contract.profile,
            "The retained request profile is {}, not {}",
            request.profile,
            contract.profile
        );
        ensure!(
            request.top == contract.top,
            "The retained request top module is {}, not {}",
            request.top,
            contract.top
        );
        ensure!(
            request.depth <= contract.evidence.bound,
            "The retained depth {} exceeds the contract bound {}",
            request.depth,
            contract.evidence.bound
        );
        ensure!(
            request.declared_bound == contract.evidence.bound,
            "The retained declared bound is {}, not {}",
            request.declared_bound,
            contract.evidence.bound
        );
        let engine = engine_identity(&mut session, &options.yosys)?;
        ensure!(
            engine == request.engine,
            "The pinned solver identity is {}, not {}",
            engine,
            request.engine
        );
        copy_sources(replay, &session, &request)?;
        session.write("contract.json", &contract)?;
        (request, contract)
    } else {
        let contract_path = options
            .contract
            .as_ref()
            .context("The formal transition contract is absent")?;
        ensure!(
            contract_path.is_file(),
            "The formal transition contract is not a file at {}",
            contract_path.display()
        );
        let raw = fs::read(contract_path).with_context(|| {
            format!(
                "Cannot read the formal transition contract at {}",
                contract_path.display()
            )
        })?;
        let contract: Contract = serde_json::from_slice(&raw).with_context(|| {
            format!(
                "Cannot parse the formal transition contract at {}",
                contract_path.display()
            )
        })?;
        if let Some(unsupported) = validate_contract(&contract)? {
            let report = json!({
                "schema": SCHEMA,
                "outcome": Outcome::Unsupported,
                "evidence_profile": EVIDENCE_PROFILE,
                "profile": contract.profile,
                "detail": unsupported,
                "trust_boundary": TRUST,
            });
            return session.finish(&report, false);
        }
        ensure!(options.depth > 0, "The --depth bound is zero");
        ensure!(
            options.depth <= contract.evidence.bound,
            "The requested depth {} exceeds the contract bound {}",
            options.depth,
            contract.evidence.bound
        );
        let rtl = source_copy(&session, "rtl", &options.rtl)?;
        let harness = source_copy(&session, "harness", &options.harness)?;
        let engine = engine_identity(&mut session, &options.yosys)?;
        session.write("contract.json", &contract)?;
        let retained = fs::read(session.root.join("contract.json"))?;
        let request = Request {
            schema: SCHEMA,
            top: contract.top.clone(),
            profile: contract.profile.clone(),
            contract_sha256: contract_digest(&retained),
            evidence_profile: contract.evidence_profile.clone(),
            depth: options.depth,
            declared_bound: contract.evidence.bound,
            engine,
            rtl,
            harness,
        };
        (request, contract)
    };
    session.write("request.json", &request)?;
    let sources: Vec<String> = request
        .rtl
        .iter()
        .chain(&request.harness)
        .map(|file| {
            session
                .root
                .join("source")
                .join(&file.role)
                .join(&file.name)
                .display()
                .to_string()
        })
        .collect();
    let counterexample_directory = session.root.join("counterexamples");
    fs::create_dir_all(&counterexample_directory)?;
    let script_directory = session.root.join("scripts");
    fs::create_dir_all(&script_directory)?;
    let mut safety = Vec::new();
    let mut covers = Vec::new();
    // A rejected safety property is a defect. An unreached cover names the bound.
    let mut defects: Vec<String> = Vec::new();
    let mut unreached: Vec<String> = Vec::new();
    for property in &contract.properties {
        if property.kind == PropertyKind::Progress {
            safety.push(PropertyResult {
                id: property.id.clone(),
                kind: property.kind,
                signal: property.signal.clone(),
                description: property.description.clone(),
                bound: request.depth,
                outcome: "unproved".to_owned(),
                induction: json!({
                    "state": "unsupported",
                    "reason": super::sentence(
                    "A progress obligation needs a fairness profile that this lane does not check"
                        .to_owned(),
                ),
                }),
                fairness: property.fairness.clone(),
                counterexample: None,
                detail: Some(super::sentence(
                    "A progress property never counts as safety evidence".to_owned(),
                )),
            });
            continue;
        }
        let counterexample = counterexample_directory.join(format!("{}.json", property.id));
        let path = script_directory.join(format!("{}.ys", property.id));
        fs::write(
            &path,
            script(
                &contract,
                &sources,
                Some(property),
                None,
                request.depth,
                Some(&counterexample),
            ),
        )?;
        let (outcome, admitted, retained) = check(
            &mut session,
            &format!("property-{}", property.id),
            &path,
            true,
            Some(&counterexample),
        )?;
        if !admitted {
            defects.push(property_reason(
                &property.id,
                &outcome,
                request.depth,
                retained
                    .as_deref()
                    .map(|text| counterexample_summary(&counterexample, text))
                    .as_deref(),
            ));
        }
        safety.push(PropertyResult {
            id: property.id.clone(),
            kind: property.kind,
            signal: property.signal.clone(),
            description: property.description.clone(),
            bound: request.depth,
            outcome,
            induction: json!({
                "state": "unsupported",
                "reason": super::sentence(
                    "The pinned SAT engine proves only the declared bound".to_owned(),
                ),
            }),
            fairness: None,
            counterexample: retained.map(|text| serde_json::from_str(&text).unwrap_or(Value::Null)),
            detail: None,
        });
    }
    for cover in &contract.covers {
        let path = script_directory.join(format!("cover-{}.ys", cover.id));
        let model = counterexample_directory.join(format!("cover-{}.json", cover.id));
        fs::write(
            &path,
            script(
                &contract,
                &sources,
                None,
                Some(cover),
                request.depth,
                Some(&model),
            ),
        )?;
        let (outcome, admitted, retained) = check(
            &mut session,
            &format!("cover-{}", cover.id),
            &path,
            false,
            Some(&model),
        )?;
        if !admitted {
            unreached.push(format!(
                "The required cover {} reports {outcome} within the checked bound of {}",
                cover.id,
                cycle_count(request.depth)
            ));
        }
        covers.push(CoverResult {
            id: cover.id.clone(),
            signal: cover.signal.clone(),
            description: cover.description.clone(),
            bound: request.depth,
            outcome,
            detail: None,
            witness: retained
                .filter(|_| admitted)
                .map(|text| serde_json::from_str(&text))
                .transpose()?,
        });
    }
    let shallow = request.depth < request.declared_bound;
    let outcome = protocol_outcome(&defects, &unreached, shallow);
    let report = Report {
        schema: SCHEMA,
        outcome,
        profile: request.profile.clone(),
        contract_sha256: request.contract_sha256.clone(),
        evidence_profile: EVIDENCE_PROFILE,
        subject: json!({
            "top": request.top,
            "rtl": request.rtl,
            "harness": request.harness,
            "depth": request.depth,
            "declared_bound": request.declared_bound,
            "engine": request.engine,
            "parameters": contract.parameters,
            "initial": {"design": "arbitrary", "monitors": contract.initial.monitors},
            "reset": {"asserted_at_cycle": 1, "value": reset_assert_value(&contract.reset.polarity)},
        }),
        semantics: json!({
            "clock": contract.clock,
            "reset": contract.reset,
            "data_width": contract.data.width,
            "capacity": contract.capacity,
            "environment": contract.environment,
            "x_policy": "two-valued, unknown inputs unconstrained",
        }),
        safety,
        covers,
        completeness: json!({
            "bounded": true,
            "checked_bound": request.depth,
            "declared_bound": request.declared_bound,
            "shallow": request.depth < request.declared_bound,
            "unbounded": "not-established",
            "induction": INDUCTION_UNSUPPORTED,
            "trusted": ["verilog frontend", "yosys lowering passes", "SAT engine"],
        }),
        trust_boundary: TRUST,
        detail: if !defects.is_empty() {
            reasons_detail(&defects)
        } else if !unreached.is_empty() {
            reasons_detail(&unreached)
        } else if shallow {
            shallow_detail(request.depth, request.declared_bound)
        } else {
            holds_detail(request.depth)
        },
    };
    session.finish(&report, outcome == Outcome::Pass)
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    profile: String,
    contract_sha256: String,
    evidence_profile: &'static str,
    subject: Value,
    semantics: Value,
    safety: Vec<PropertyResult>,
    covers: Vec<CoverResult>,
    completeness: Value,
    trust_boundary: &'static str,
    detail: String,
}

#[cfg(test)]
mod tests {
    /// A bare Yosys backslash becomes a JSON escape.
    #[test]
    fn a_bare_backslash_becomes_json() {
        let trace = "{\"name\": \"$\\dut.mem$q\"}";
        let normalized = normalize_wave_json(trace);
        assert_eq!(normalized, "{\"name\": \"$\\\\dut.mem$q\"}");
        assert!(
            serde_json::from_str::<Value>(&normalized).is_ok(),
            "The trace reads as JSON after normalization"
        );
    }

    /// A valid escape and a unicodo escape stay as they are.
    #[test]
    fn a_valid_escape_stays() {
        let trace = "{\"a\": \"x\\n y\", \"b\": \"\\u00e9\"}";
        assert_eq!(normalize_wave_json(trace), trace);
    }

    use super::*;
    use serde_json::Value;
    use std::path::PathBuf;
    use tempfile::TempDir;

    fn options(contract: &str, rtl: &str, out: PathBuf) -> Options {
        let fixtures =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("src/validation/rtl_protocol/fixtures");
        Options {
            common: CommonOptions {
                out,
                toolchain: crate::PINNED_RUST.to_owned(),
                timeout_ms: 120_000,
                max_storage_mib: 2048,
                min_free_mib: 1024,
                check_lifecycle: false,
            },
            contract: Some(fixtures.join(format!("{contract}.contract.json"))),
            rtl: vec![fixtures.join(format!("{rtl}.rtl.v"))],
            harness: vec![
                fixtures.join(format!("{}.formal.v", contract.trim_end_matches("-large"))),
            ],
            yosys: "yosys".to_owned(),
            depth: 8,
            replay: None,
        }
    }

    fn copy_tree(from: &Path, into: &Path) {
        fs::create_dir_all(into).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = into.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), &target).unwrap();
            }
        }
    }

    fn with_depth(mut selected: Options, depth: u64) -> Options {
        selected.depth = depth;
        selected
    }

    fn load_report(root: &Path) -> Value {
        serde_json::from_slice(&fs::read(root.join("report.json")).unwrap()).unwrap()
    }

    fn outcome_of(report: &Value, property: &str) -> Option<String> {
        report["safety"]
            .as_array()
            .unwrap()
            .iter()
            .chain(report["covers"].as_array().unwrap())
            .find(|entry| entry["id"] == property)
            .map(|entry| entry["outcome"].as_str().unwrap().to_owned())
    }

    /// Both pilots hold every safety property and required cover at the bound.
    #[test]
    fn the_two_pilots_hold_their_transition_contracts() {
        let temp = TempDir::new().unwrap();
        for (contract, rtl) in [("ready-valid", "ready-valid"), ("fifo", "fifo")] {
            let out = temp.path().join(contract);
            assert!(
                run(options(contract, rtl, out.clone())).unwrap(),
                "{contract}"
            );
            let report = load_report(&out);
            assert_eq!(report["outcome"], "pass");
            assert_eq!(report["completeness"]["bounded"], true);
            assert_eq!(report["completeness"]["unbounded"], "not-established");
            assert_eq!(report["completeness"]["induction"], INDUCTION_UNSUPPORTED);
            for property in report["safety"].as_array().unwrap() {
                let expected = if property["kind"] == "progress" {
                    "unproved"
                } else {
                    "proved"
                };
                assert_eq!(property["outcome"], expected, "{}", property["id"]);
            }
            for cover in report["covers"].as_array().unwrap() {
                assert_eq!(cover["outcome"], "reached", "{}", cover["id"]);
            }
            assert!(
                report["trust_boundary"]
                    .as_str()
                    .unwrap()
                    .contains("not an unbounded proof")
            );
        }
    }

    /// Each known defect is rejected by the property or cover that owns it.
    #[test]
    fn the_negative_controls_reject_their_own_obligation() {
        let temp = TempDir::new().unwrap();
        for (contract, rtl, obligation, expected) in [
            (
                "ready-valid",
                "ready-valid-overwrite",
                "stable-data-during-stall",
                "rejected",
            ),
            (
                "ready-valid",
                "ready-valid-duplicate",
                "no-fabricated-transfer",
                "rejected",
            ),
            (
                "ready-valid",
                "ready-valid-drop",
                "completed-transfer",
                "unreached",
            ),
            (
                "ready-valid",
                "ready-valid-broken-reset",
                "reset-flush",
                "rejected",
            ),
            ("fifo", "fifo-duplicate", "fifo-order", "rejected"),
            ("fifo", "fifo-count", "occupancy-bound", "rejected"),
            ("fifo", "fifo-order", "fifo-order", "rejected"),
            ("fifo", "fifo-simultaneous", "fifo-order", "rejected"),
            ("fifo", "fifo-drop", "completed-transfer", "unreached"),
            ("fifo", "fifo-broken-reset", "reset-flush", "rejected"),
        ] {
            let out = temp.path().join(rtl);
            assert!(!run(options(contract, rtl, out.clone())).unwrap(), "{rtl}");
            let report = load_report(&out);
            assert_eq!(report["outcome"], "fail", "{rtl}");
            assert_eq!(
                outcome_of(&report, obligation),
                Some(expected.to_owned()),
                "{rtl}: {}",
                report["detail"]
            );
            if expected == "rejected" {
                let entry = report["safety"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|entry| entry["id"] == obligation)
                    .unwrap();
                let counterexample = entry["counterexample"].as_object().unwrap();
                assert_eq!(counterexample["sha256"].as_str().unwrap().len(), 64);
                let retained = out
                    .join("counterexamples")
                    .join(counterexample["path"].as_str().unwrap());
                assert_eq!(
                    hash_file(&retained).unwrap(),
                    counterexample["sha256"].as_str().unwrap()
                );
            }
        }
    }

    /// Replay reproduces the retained verdict and refuses changed bytes.
    #[test]
    fn replay_reproduces_the_retained_result_and_refuses_changes() {
        let temp = TempDir::new().unwrap();
        let first = temp.path().join("first");
        assert!(run(options("fifo", "fifo-duplicate", first.clone())).unwrap_or(false) == false);
        let mut replay = options("fifo", "fifo", temp.path().join("replay"));
        replay.replay = Some(first.clone());
        replay.contract = None;
        replay.rtl = Vec::new();
        replay.harness = Vec::new();
        assert!(!run(replay.clone()).unwrap());
        let report = load_report(&temp.path().join("replay"));
        assert_eq!(
            outcome_of(&report, "fifo-order"),
            Some("rejected".to_owned())
        );
        let source = report["subject"]["rtl"][0]["sha256"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(source.len(), 64);

        let tampered = temp.path().join("tampered");
        copy_tree(&first, &tampered);
        let retained = tampered.join("source/rtl/rtl-0000.v");
        let mut text = fs::read_to_string(&retained).unwrap();
        text.push_str("\n// changed bytes\n");
        fs::write(&retained, text).unwrap();
        let mut changed = replay.clone();
        changed.common.out = temp.path().join("tampered-out");
        changed.replay = Some(tampered);
        assert!(run(changed).is_err());

        let contract_tampered = temp.path().join("contract-tampered");
        copy_tree(&first, &contract_tampered);
        let retained = contract_tampered.join("contract.json");
        let mut value: Value = serde_json::from_slice(&fs::read(&retained).unwrap()).unwrap();
        value["covers"] = json!([]);
        fs::write(&retained, serde_json::to_vec(&value).unwrap()).unwrap();
        let mut changed = replay.clone();
        changed.common.out = temp.path().join("contract-out");
        changed.replay = Some(contract_tampered);
        assert!(run(changed).is_err());

        let engine_tampered = temp.path().join("engine-tampered");
        copy_tree(&first, &engine_tampered);
        let retained = engine_tampered.join("request.json");
        let mut value: Value = serde_json::from_slice(&fs::read(&retained).unwrap()).unwrap();
        value["engine"] = json!("another solver");
        fs::write(&retained, serde_json::to_vec(&value).unwrap()).unwrap();
        let mut changed = replay.clone();
        changed.common.out = temp.path().join("engine-out");
        changed.replay = Some(engine_tampered);
        assert!(run(changed).is_err());
    }

    /// A bounded check never satisfies an unbounded or induction requirement.
    #[test]
    fn an_unbounded_requirement_stays_unsupported() {
        let temp = TempDir::new().unwrap();
        let fixtures =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("src/validation/rtl_protocol/fixtures");
        for (name, edit) in [
            (
                "induction",
                Box::new(|value: &mut Value| value["evidence"]["induction"] = json!("required"))
                    as Box<dyn Fn(&mut Value)>,
            ),
            (
                "unbounded",
                Box::new(|value: &mut Value| value["evidence"]["kind"] = json!("unbounded-safety")),
            ),
        ] {
            let mut value: Value = serde_json::from_slice(
                &fs::read(fixtures.join("ready-valid.contract.json")).unwrap(),
            )
            .unwrap();
            edit(&mut value);
            let path = temp.path().join(format!("{name}.contract.json"));
            fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
            let mut selected = options("ready-valid", "ready-valid", temp.path().join(name));
            selected.contract = Some(path);
            assert!(!run(selected).unwrap(), "{name}");
            let report = load_report(&temp.path().join(name));
            assert_eq!(report["outcome"], "unsupported", "{name}");
            assert_eq!(report["passed"], false);
        }
    }

    /// A requested depth above the declared bound refuses the request.
    #[test]
    fn an_excessive_depth_refuses_the_request() {
        let temp = TempDir::new().unwrap();
        let selected = with_depth(
            options("ready-valid", "ready-valid", temp.path().to_path_buf()),
            9,
        );
        assert!(run(selected).is_err());
    }

    /// A shallow bound stays unverified, so the later defect never reads as absent.
    #[test]
    fn a_shallow_bound_never_implies_a_deeper_result() {
        let temp = TempDir::new().unwrap();
        let shallow = temp.path().join("shallow");
        assert!(
            !run(with_depth(
                options("late-buffer", "late-buffer-late-handoff", shallow.clone()),
                6
            ))
            .unwrap()
        );
        let report = load_report(&shallow);
        assert_eq!(report["outcome"], "unverified");
        assert_eq!(
            report["detail"],
            "The checked bound of 6 cycles is shallower than the declared bound of 8 cycles, so later cycles stay unverified."
        );
        assert_eq!(report["completeness"]["checked_bound"], 6);
        assert_eq!(report["completeness"]["declared_bound"], 8);
        assert_eq!(report["completeness"]["shallow"], true);
        assert_eq!(report["completeness"]["unbounded"], "not-established");
        let deep = temp.path().join("deep");
        assert!(
            !run(options(
                "late-buffer",
                "late-buffer-late-handoff",
                deep.clone()
            ))
            .unwrap()
        );
        assert_eq!(
            outcome_of(&load_report(&deep), "no-fabricated-transfer"),
            Some("rejected".to_owned())
        );
    }

    /// The corrected companion holds the same obligations at both configurations.
    #[test]
    fn the_corrected_companion_holds_both_configurations() {
        let temp = TempDir::new().unwrap();
        for (contract, depth) in [("late-buffer", 8), ("late-buffer-large", 16)] {
            let out = temp.path().join(contract);
            assert!(
                run(with_depth(
                    options(contract, "late-buffer", out.clone()),
                    depth
                ))
                .unwrap(),
                "{contract}"
            );
            let report = load_report(&out);
            assert_eq!(report["outcome"], "pass", "{contract}");
            assert_eq!(
                outcome_of(&report, "no-accept-before-init"),
                Some("proved".to_owned())
            );
            assert!(report["subject"]["parameters"].is_object());
        }
        let large = temp.path().join("large-defect");
        assert!(
            !run(with_depth(
                options(
                    "late-buffer-large",
                    "late-buffer-late-handoff",
                    large.clone()
                ),
                16
            ))
            .unwrap()
        );
        assert_eq!(
            outcome_of(&load_report(&large), "occupancy-bound"),
            Some("rejected".to_owned())
        );
        assert_eq!(
            load_report(&large)["subject"]["parameters"]["INIT_STEPS"],
            6
        );
    }

    /// A contract that declares no obligation cannot pass.
    #[test]
    fn an_empty_contract_set_is_refused() {
        let mut contract: Contract = serde_json::from_slice(
            &fs::read(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("src/validation/rtl_protocol/fixtures/ready-valid.contract.json"),
            )
            .unwrap(),
        )
        .unwrap();
        contract.covers.clear();
        let error = validate_contract(&contract).unwrap_err();
        assert!(format!("{error:#}").contains("declares no required cover"));
        contract.covers.push(super::Cover {
            id: "restored".into(),
            signal: contract.clock.name.clone(),
            description: "The cover returns to the idle state".into(),
        });
        contract.properties.clear();
        let error = validate_contract(&contract).unwrap_err();
        assert!(format!("{error:#}").contains("declares no safety property"));
    }

    /// A joined refusal reads as separate sentences.
    #[test]
    fn a_joined_refusal_reads_as_sentences() {
        let reasons = vec![
            "The required cover a reports unreached within the checked bound of 2 cycles"
                .to_owned(),
            "The required cover b reports unreached within the checked bound of 2 cycles"
                .to_owned(),
        ];
        assert_eq!(
            reasons_detail(&reasons),
            "The required cover a reports unreached within the checked bound of 2 cycles. \
             The required cover b reports unreached within the checked bound of 2 cycles."
        );
        assert_eq!(
            holds_detail(1),
            "All safety properties and required covers hold through the checked bound of 1 cycle."
        );
        assert_eq!(
            holds_detail(8),
            "All safety properties and required covers hold through the checked bound of 8 cycles."
        );
    }

    /// A rejected property names its retained counterexample.
    #[test]
    fn a_property_refusal_names_the_counterexample() {
        let reason = property_reason(
            "stable-data-during-stall",
            "rejected",
            8,
            Some("/tmp/out/counterexamples/stable-data-during-stall.json with sha256 abc"),
        );
        assert_eq!(
            reason,
            "The safety property stable-data-during-stall reports rejected within the checked bound of 8 cycles, at /tmp/out/counterexamples/stable-data-during-stall.json with sha256 abc."
        );
        assert_eq!(
            counterexample_summary(
                Path::new("/tmp/out/counterexamples/trace.json"),
                r#"{"path":"trace.json","sha256":"deadbeef"}"#
            ),
            "/tmp/out/counterexamples/trace.json with sha256 deadbeef"
        );
        assert_eq!(
            counterexample_summary(Path::new("/tmp/trace.json"), "not json"),
            "/tmp/trace.json with sha256 no digest"
        );
        assert_eq!(
            property_reason("reset-flush", "unproved", 8, None),
            "The safety property reset-flush reports unproved within the checked bound of 8 cycles, at no counterexample."
        );
    }

    /// The retained defect matrix links each defect, obligation, and replay result.
    #[test]
    fn the_defect_matrix_replays_every_row() {
        let temp = TempDir::new().unwrap();
        let fixtures =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("src/validation/rtl_protocol/fixtures");
        let matrix: Value =
            serde_json::from_slice(&fs::read(fixtures.join("defect-matrix.json")).unwrap())
                .unwrap();
        let rows = matrix["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 11);
        for row in rows {
            let id = row["id"].as_str().unwrap();
            let contract = row["contract"].as_str().unwrap();
            let rtl = row["rtl"].as_str().unwrap();
            let obligation = row["obligation"].as_str().unwrap();
            let expected = match row["evidence"].as_str().unwrap() {
                "counterexample" => "rejected",
                "unreached-cover" => "unreached",
                other => panic!("{id} names the evidence kind {other}"),
            };
            let depth = if contract == "late-buffer-large" {
                16
            } else if contract == "late-buffer" {
                8
            } else {
                8
            };
            let out = temp.path().join(id);
            assert!(
                !run(with_depth(options(contract, rtl, out.clone()), depth)).unwrap(),
                "{id}"
            );
            let report = load_report(&out);
            assert_eq!(report["outcome"], "fail", "{id}");
            assert_eq!(
                outcome_of(&report, obligation),
                Some(expected.to_owned()),
                "{id}"
            );
            let replay = temp.path().join(format!("{id}-replay"));
            let mut selected = options(contract, rtl, replay.clone());
            selected.contract = None;
            selected.rtl = Vec::new();
            selected.harness = Vec::new();
            selected.replay = Some(out.clone());
            selected.depth = depth;
            assert!(!run(selected).unwrap(), "{id}");
            let replayed = load_report(&replay);
            assert_eq!(
                outcome_of(&replayed, obligation),
                Some(expected.to_owned()),
                "{id}"
            );
            assert_eq!(
                replayed["contract_sha256"],
                load_report(&out)["contract_sha256"],
                "{id}"
            );
        }
    }
}
