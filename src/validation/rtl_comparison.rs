//! Compare admitted synthesis measurements under one declared comparability key.
//!
//! The consumer ranks only records that pass one frozen evidence policy.
//! Each record states its implementation stage, metric family, units, and
//! direction of improvement. A changed key prevents a percentage claim.
//! Physical observations stay absent because this profile observes none.

use super::rtl_source::{BundleFile, BundleRoot, binding};
use super::{CommonOptions, Outcome};
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

const SCHEMA: u32 = 1;
const PROFILE: &str = "rtl-comparison-v1";
const STAGE: &str = "generic-synthesis";
const ADMISSION_STAGES: [&str; 3] = ["synthesis", "netlist-simulation", "netlist-equivalence"];
const TRUST: &str = "Every ranked value comes from an admitted Yosys synthesis report with retained sources and netlists. Generic cell and wire counts are synthesis estimates at one implementation stage. They are not mapped site use, routed timing, power, or silicon area.";

/// One retained synthesis measurement family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Family {
    SynthesisEstimate,
    PhysicalObservation,
}

#[derive(Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Admitted baseline synthesis bundle.
    #[arg(long)]
    pub baseline: PathBuf,
    /// Admitted candidate synthesis bundles. Repeat for each candidate.
    #[arg(long, required = true)]
    pub candidate: Vec<PathBuf>,
    /// Refuse a baseline whose comparability key differs from this digest.
    #[arg(long)]
    pub expect_key_sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Request {
    schema: u32,
    contract: String,
    module: String,
    parameters: Vec<String>,
    target: String,
    binding_sha256: String,
    reference: Vec<BundleFile>,
    candidate: Vec<BundleFile>,
    trust_boundary: String,
}

#[derive(Debug, Deserialize)]
struct Measurement {
    candidate: usize,
    metric: String,
    stage: String,
    outcome: Outcome,
    value: Option<u64>,
    source: String,
}

#[derive(Debug, Deserialize)]
struct Observation {
    candidate: usize,
    stage: String,
    outcome: Outcome,
}

#[derive(Debug, Deserialize)]
struct NetlistRecord {
    candidate: usize,
    file: String,
    sha256: String,
    cells: u64,
    wires: u64,
}

#[derive(Debug, Deserialize)]
struct ArtifactIdentity {
    // The synthesis producer stores a BLAKE3 digest in this field.
    sha256: String,
}

#[derive(Debug, Deserialize)]
struct SynthesisTools {
    yosys: ArtifactIdentity,
    simcells: ArtifactIdentity,
}

#[derive(Debug, Deserialize)]
struct Retained {
    schema: u32,
    profile: String,
    target: String,
    request: Request,
    contract: Value,
    tools: SynthesisTools,
    netlists: Vec<NetlistRecord>,
    measurements: Vec<Measurement>,
    /// `read_bundle` sorts these observations by candidate.
    #[serde(default)]
    observations: Vec<Observation>,
    outcome: Outcome,
    #[serde(default)]
    passed: bool,
    trust_boundary: String,
}

/// One admitted measurement record and its exact comparability key.
#[derive(Debug, Serialize)]
struct Record {
    role: &'static str,
    bundle: PathBuf,
    candidate: usize,
    netlist: String,
    netlist_sha256: String,
    cells: u64,
    wires: u64,
    stage: String,
    key_sha256: String,
    admitted: bool,
    reasons: Vec<String>,
}

/// One ranked metric value with its record, direction, and denominator.
#[derive(Debug, Serialize)]
struct Ranked {
    record: usize,
    metric: &'static str,
    family: Family,
    unit: &'static str,
    direction: &'static str,
    stage: &'static str,
    candidate: usize,
    value: u64,
    baseline: u64,
    improvement_ppm: i64,
    improvement_formula: &'static str,
    uncertainty: &'static str,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    profile: &'static str,
    policy: Value,
    key: Value,
    key_sha256: String,
    records: Vec<Record>,
    ranked: Vec<Ranked>,
    frontier: Vec<usize>,
    dominated: Vec<usize>,
    incomparable: Vec<Value>,
    unsupported: Vec<Value>,
    search_accounting: Value,
    uncertainty: &'static str,
    outcome: Outcome,
    detail: String,
    trust_boundary: &'static str,
}

/// Read one retained bundle and refuse an inconsistent report.
fn differing_fields(left: &Value, right: &Value) -> String {
    let (Some(left), Some(right)) = (left.as_object(), right.as_object()) else {
        return "<root>".to_owned();
    };
    let mut names: Vec<&str> = left
        .keys()
        .chain(right.keys())
        .filter(|key| left.get(*key) != right.get(*key))
        .map(String::as_str)
        .collect();
    names.sort_unstable();
    names.dedup();
    if names.is_empty() {
        "<root>".to_owned()
    } else {
        names.join(", ")
    }
}

fn read_bundle(bundle: &Path) -> Result<(Retained, Vec<usize>)> {
    ensure!(
        bundle.is_dir(),
        "The synthesis bundle {} is not a directory",
        bundle.display()
    );
    let root = BundleRoot::new(bundle)?;
    let report_path = root.file("report.json")?;
    let bytes = fs::read(&report_path)
        .with_context(|| format!("Read the synthesis bundle report {}", report_path.display()))?;
    let mut retained: Retained = serde_json::from_slice(&bytes)
        .with_context(|| format!("Decode {}", report_path.display()))?;
    ensure!(
        retained.schema == super::rtl_synthesis::SCHEMA,
        "The synthesis bundle at {} holds schema {}, not {}",
        report_path.display(),
        retained.schema,
        super::rtl_synthesis::SCHEMA
    );
    ensure!(
        retained.request.schema == super::rtl_synthesis::SCHEMA,
        "The retained request schema {} is unsupported. This profile supports schema {}.",
        retained.request.schema,
        super::rtl_synthesis::SCHEMA
    );
    ensure!(
        retained.profile == super::rtl_synthesis::PROFILE,
        "The synthesis bundle at {} holds profile {}, not {}",
        report_path.display(),
        retained.profile,
        super::rtl_synthesis::PROFILE
    );
    ensure!(
        retained.target == super::rtl_synthesis::TARGET,
        "The synthesis bundle at {} holds target {}, not {}",
        report_path.display(),
        retained.target,
        super::rtl_synthesis::TARGET
    );
    ensure!(
        retained.request.target == retained.target,
        "The retained request target is {}, not the report target {}",
        retained.request.target,
        retained.target
    );
    ensure!(
        retained.request.binding_sha256
            == binding(&json!({
                "schema": retained.request.schema,
                "contract": retained.request.contract,
                "module": retained.request.module,
                "parameters": retained.request.parameters,
                "target": retained.request.target,
                "reference": retained.request.reference,
                "candidate": retained.request.candidate,
            }))?,
        "The retained request differs from its binding"
    );
    let request_path = root.file("request.json")?;
    let separate: Value = serde_json::from_slice(&fs::read(&request_path)?)
        .with_context(|| format!("Decode {}", request_path.display()))?;
    ensure!(
        separate == serde_json::to_value(&retained.request)?,
        "The separate request record differs from the report request"
    );
    root.verify_sources(&retained.request.reference, &retained.request.candidate)?;
    let mut candidates: Vec<usize> = retained
        .request
        .candidate
        .iter()
        .map(|file| file.candidate_index)
        .collect();
    candidates.sort_unstable();
    candidates.dedup();
    for (kind, candidate) in retained
        .netlists
        .iter()
        .map(|item| ("netlist", item.candidate))
        .chain(
            retained
                .observations
                .iter()
                .map(|item| ("observation", item.candidate)),
        )
        .chain(
            retained
                .measurements
                .iter()
                .map(|item| ("measurement", item.candidate)),
        )
    {
        ensure!(
            candidates.binary_search(&candidate).is_ok(),
            "The synthesis bundle {kind} record names candidate {candidate}, but its source inventory has no matching implementation."
        );
    }
    retained
        .netlists
        .sort_unstable_by_key(|netlist| netlist.candidate);
    for pair in retained.netlists.windows(2) {
        ensure!(
            pair[0].candidate != pair[1].candidate,
            "The synthesis bundle has duplicate netlist records for candidate {}.",
            pair[0].candidate
        );
    }
    for netlist in &retained.netlists {
        root.verify_file(
            Path::new(&format!("candidate{}", netlist.candidate)).join(&netlist.file),
            &netlist.sha256,
        )?;
    }
    ensure!(
        !retained.trust_boundary.trim().is_empty(),
        "The synthesis bundle declares no trust boundary"
    );
    let contract_path = root.file("contract.json")?;
    let frozen: Value = serde_json::from_slice(&fs::read(&contract_path)?)
        .with_context(|| format!("Decode {}", contract_path.display()))?;
    ensure!(
        frozen == retained.contract,
        "The retained contract record differs from its frozen contract at {}",
        differing_fields(&frozen, &retained.contract)
    );
    retained
        .observations
        .sort_unstable_by_key(|observation| observation.candidate);
    Ok((retained, candidates))
}

/// The frozen fields that make two synthesis records comparable.
fn comparability_key(retained: &Retained) -> Result<(Value, String)> {
    let contract = retained
        .contract
        .as_object()
        .context("The retained synthesis contract is not an object")?;
    for (role, digest) in [
        ("Yosys", retained.tools.yosys.sha256.as_str()),
        ("simulation model", retained.tools.simcells.sha256.as_str()),
    ] {
        ensure!(
            digest.len() == 64
                && digest
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
            "The retained {role} BLAKE3 digest must use 64 lowercase hexadecimal characters."
        );
    }
    let contract_field = |name: &str| {
        contract
            .get(name)
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .with_context(|| {
                format!("The frozen synthesis contract field {name} needs non-whitespace text.")
            })
    };
    let contract_id = contract_field("id")?;
    let module = contract_field("module")?;
    for (field, actual, expected) in [
        ("id", contract_id, retained.request.contract.as_str()),
        ("module", module, retained.request.module.as_str()),
    ] {
        ensure!(
            actual == expected,
            "The frozen synthesis contract field {field} differs from its retained request."
        );
    }
    ensure!(
        contract
            .get("parameters")
            .and_then(Value::as_array)
            .is_some_and(|parameters| {
                parameters.iter().map(Value::as_str).eq(retained
                    .request
                    .parameters
                    .iter()
                    .map(|parameter| Some(parameter.as_str())))
            }),
        "The frozen synthesis contract field parameters differs from its retained request."
    );
    let key = json!({
        "schema": retained.schema,
        "profile": retained.profile,
        "target": retained.target,
        "yosys_blake3": retained.tools.yosys.sha256,
        "simcells_blake3": retained.tools.simcells.sha256,
        "contract_id": contract_id,
        "reference_semantics": contract_field("reference")?,
        "domain": contract_field("domain")?,
        "ports": contract_field("ports")?,
        "cell_model": contract_field("cell_model")?,
        "constraints": contract_field("constraints")?,
        "implementation_seed": contract_field("implementation_seed")?,
        "module": module,
        "parameters": retained.request.parameters,
        "reference": retained
            .request
            .reference
            .iter()
            .map(|file| json!({"name": file.name, "sha256": file.sha256}))
            .collect::<Vec<_>>(),
        "stage": STAGE,
        "metric_families": ["synthesis-estimate"],
    });
    Ok((key.clone(), binding(&key)?))
}

/// Read the single passing measurement for one implementation and metric.
fn measurement_of<'a>(
    retained: &'a Retained,
    candidate: usize,
    metric: &str,
) -> Option<&'a Measurement> {
    let mut matches = retained
        .measurements
        .iter()
        .filter(|item| item.candidate == candidate && item.metric == metric);
    let measurement = matches.next()?;
    if matches.next().is_some() || measurement.outcome != Outcome::Pass {
        return None;
    }
    Some(measurement)
}

/// The label that the report itself uses for an outcome.
fn outcome_label(outcome: Outcome) -> &'static str {
    outcome.label()
}

fn record(
    role: &'static str,
    bundle: &Path,
    retained: &Retained,
    candidate: usize,
    key_sha256: &str,
) -> Result<Record> {
    let netlist = retained
        .netlists
        .iter()
        .find(|netlist| netlist.candidate == candidate)
        .with_context(|| {
            format!(
                "The bundle {} is {}, so it holds no netlist for candidate {candidate}",
                bundle.display(),
                outcome_label(retained.outcome)
            )
        })?;
    let mut reasons = Vec::new();
    if !retained.passed || retained.outcome != Outcome::Pass {
        reasons.push(format!(
            "The bundle outcome is {}",
            outcome_name(retained.outcome)
        ));
    }
    let mut observation_counts = [0_usize; ADMISSION_STAGES.len()];
    let start = retained
        .observations
        .partition_point(|observation| observation.candidate < candidate);
    for observation in retained.observations[start..]
        .iter()
        .take_while(|observation| observation.candidate == candidate)
    {
        if observation.outcome != Outcome::Pass {
            reasons.push(format!(
                "The candidate {candidate} {} observation outcome is {}",
                observation.stage,
                outcome_label(observation.outcome)
            ));
        }
        if let Some(index) = ADMISSION_STAGES
            .iter()
            .position(|stage| *stage == observation.stage)
        {
            observation_counts[index] += 1;
        }
    }
    for (check, count) in ADMISSION_STAGES.into_iter().zip(observation_counts) {
        if count != 1 {
            reasons.push(format!(
                "Candidate {candidate} has {count} {check} observations but needs exactly one"
            ));
        }
    }
    let mut stage = String::new();
    for (metric, expected) in [
        ("generic-cells", netlist.cells),
        ("generic-wires", netlist.wires),
    ] {
        match measurement_of(retained, candidate, metric) {
            Some(Measurement {
                value: Some(value),
                stage: observed,
                source,
                ..
            }) => {
                if *value != expected {
                    reasons.push(format!(
                        "The {metric} measurement {value} differs from the retained netlist count {expected}"
                    ));
                }
                if observed != STAGE {
                    reasons.push(format!(
                        "The {metric} stage {observed:?} differs from {STAGE}"
                    ));
                }
                if source.trim().is_empty() {
                    reasons.push(format!("The {metric} measurement source is empty."));
                }
                if stage.is_empty() {
                    stage.clone_from(observed);
                }
            }
            _ => reasons.push(format!(
                "The {metric} measurement is missing or unsupported"
            )),
        }
    }
    Ok(Record {
        role,
        bundle: bundle.to_path_buf(),
        candidate,
        netlist: netlist.file.clone(),
        netlist_sha256: netlist.sha256.clone(),
        cells: netlist.cells,
        wires: netlist.wires,
        stage,
        key_sha256: key_sha256.to_owned(),
        admitted: reasons.is_empty(),
        reasons,
    })
}

/// A refused baseline keeps the record reasons that it earned.
/// The frontier count agrees with its noun and verb.
fn frontier_phrase(points: usize) -> String {
    if points == 1 {
        "1 point stays nondominated.".to_owned()
    } else {
        format!("{points} points stay nondominated.")
    }
}

/// A comparison with no admitted candidate stays unverified.
fn comparison_outcome(candidates_admitted: bool) -> Outcome {
    if candidates_admitted {
        Outcome::Pass
    } else {
        Outcome::Unverified
    }
}

/// Prefer a refused record, then an incomparable bundle cause.
fn refused_candidate_detail(
    records: &[Record],
    baseline_key: &str,
    incomparable: &[Value],
) -> String {
    records
        .iter()
        .find(|item| item.role != "baseline")
        .map(|item| {
            let reasons = item
                .reasons
                .iter()
                .map(|reason| reason.trim().trim_end_matches('.'))
                .collect::<Vec<_>>()
                .join(". ");
            format!(
                "candidate {} of {} is absent. {reasons}.",
                item.candidate,
                item.bundle.display()
            )
        })
        .unwrap_or_else(|| {
            if let Some(item) = incomparable.first() {
                format!(
                    "The candidate bundle {} holds comparability key {}, not {}.",
                    item["bundle"].as_str().unwrap_or_default(),
                    item["key_sha256"].as_str().unwrap_or_default(),
                    baseline_key
                )
            } else {
                "the bundle holds no candidate record.".to_owned()
            }
        })
}

fn refused_baseline_detail(records: &[Record]) -> String {
    records
        .iter()
        .find(|item| item.role == "baseline")
        .map(|item| item.reasons.join(" "))
        .unwrap_or_default()
}

fn outcome_name(outcome: Outcome) -> String {
    serde_json::to_value(outcome)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| "unknown".to_owned())
}

/// Each canonical bundle path can appear only once in a comparison.
fn refuse_reused_bundles(baseline: &Path, candidates: &[PathBuf]) -> Result<()> {
    let baseline =
        std::fs::canonicalize(baseline).with_context(|| format!("Read {}", baseline.display()))?;
    let mut seen = std::collections::HashSet::with_capacity(candidates.len());
    for path in candidates {
        let candidate =
            std::fs::canonicalize(path).with_context(|| format!("Read {}", path.display()))?;
        ensure!(
            candidate != baseline,
            "The candidate bundle is the baseline bundle, so the ranking proves nothing"
        );
        ensure!(
            seen.insert(candidate),
            "The candidate bundle {} repeats another candidate bundle, so it supplies no new measurement.",
            path.display()
        );
    }
    Ok(())
}

/// Exact signed improvement in millionths of the baseline value.
fn improvement_ppm(baseline: u64, candidate: u64) -> Result<i64> {
    ensure!(
        baseline > 0,
        "The baseline value is zero, so it divides no improvement"
    );
    let delta = i128::from(baseline) - i128::from(candidate);
    let ppm = delta * 1_000_000 / i128::from(baseline);
    i64::try_from(ppm).context("The improvement value is out of range")
}

/// Whether one admitted point dominates another on both lower-is-better metrics.
fn dominates(left: &Record, right: &Record) -> bool {
    left.cells <= right.cells
        && left.wires <= right.wires
        && (left.cells < right.cells || left.wires < right.wires)
}

pub fn run(options: Options) -> Result<bool> {
    let session = options.common.session()?;
    let baseline_bundle = options.baseline.clone();
    let (baseline, baseline_candidates) = read_bundle(&baseline_bundle)?;
    let (key, key_sha256) = comparability_key(&baseline)?;
    if let Some(expected) = &options.expect_key_sha256 {
        ensure!(
            &key_sha256 == expected,
            "The baseline comparability key differs from {expected}: it is {key_sha256}"
        );
    }
    refuse_reused_bundles(&baseline_bundle, &options.candidate)?;
    let mut records = baseline_candidates
        .into_iter()
        .map(|candidate| {
            record(
                "baseline",
                &baseline_bundle,
                &baseline,
                candidate,
                &key_sha256,
            )
        })
        .collect::<Result<Vec<_>>>()?;
    let mut incomparable = Vec::new();
    let mut unsupported = Vec::new();
    let mut accounted = Vec::new();
    for bundle in &options.candidate {
        accounted.push(json!({"bundle": bundle, "role": "candidate"}));
        let (retained, candidates) = read_bundle(bundle)?;
        let (_, candidate_key) = comparability_key(&retained)?;
        if candidate_key != key_sha256 {
            incomparable.push(json!({
                "bundle": bundle,
                "reason": "The synthesis comparability key differs from the baseline",
                "key_sha256": candidate_key,
            }));
            continue;
        }
        for candidate in candidates {
            records.push(record(
                "candidate",
                bundle,
                &retained,
                candidate,
                &candidate_key,
            )?);
        }
        for measurement in retained
            .measurements
            .iter()
            .filter(|item| item.outcome == Outcome::Unsupported)
        {
            unsupported.push(json!({
                "bundle": bundle,
                "candidate": measurement.candidate,
                "metric": measurement.metric,
                "stage": measurement.stage,
                "source": measurement.source,
                "reason": super::sentence(
                    "Unsupported stays absent from every frontier".to_owned(),
                ),
            }));
        }
    }
    let admitted: Vec<usize> = records
        .iter()
        .enumerate()
        .filter_map(|(position, item)| item.admitted.then_some(position))
        .collect();
    let Some(denominator) = admitted
        .iter()
        .map(|&position| &records[position])
        .find(|item| item.role == "baseline")
    else {
        anyhow::bail!(
            "The evidence policy admitted no baseline record: {}",
            refused_baseline_detail(&records)
        );
    };
    let mut ranked = Vec::new();
    for metric in ["generic-cells", "generic-wires"] {
        let (unit, family) = ("count", Family::SynthesisEstimate);
        for &record in &admitted {
            let item = &records[record];
            let value = if metric == "generic-cells" {
                item.cells
            } else {
                item.wires
            };
            ranked.push(Ranked {
                record,
                metric,
                family,
                unit,
                direction: "lower-is-better",
                stage: STAGE,
                candidate: item.candidate,
                value,
                baseline: if metric == "generic-cells" {
                    denominator.cells
                } else {
                    denominator.wires
                },
                improvement_ppm: improvement_ppm(
                    if metric == "generic-cells" {
                        denominator.cells
                    } else {
                        denominator.wires
                    },
                    value,
                )?,
                improvement_formula: "(baseline - candidate) * 1000000 / baseline, truncated toward zero",
                uncertainty: "No uncertainty declared. The pinned Yosys flow reports deterministic counts.",
            });
        }
    }
    let mut frontier = Vec::new();
    let mut dominated = Vec::new();
    for &position in &admitted {
        let item = &records[position];
        if admitted
            .iter()
            .any(|&other| dominates(&records[other], item))
        {
            dominated.push(position);
        } else {
            frontier.push(position);
        }
    }
    let search_accounting = json!({
        "attempts": accounted,
        "records": records.len(),
        "admitted": admitted.len(),
        "dominated": dominated.len(),
        "frontier": frontier.len(),
        "incomparable": incomparable.len(),
        "unsupported": unsupported.len(),
        "selection": "Every retained attempt stays listed. Dominated records stay inspectable and never disappear.",
    });
    let candidates_admitted = admitted
        .iter()
        .any(|&position| records[position].role != "baseline");
    let outcome = comparison_outcome(candidates_admitted);
    let detail = if candidates_admitted {
        format!(
            "The evidence policy admitted {} records, and {}",
            admitted.len(),
            frontier_phrase(frontier.len())
        )
    } else {
        format!(
            "The evidence policy admitted no candidate record: {}",
            refused_candidate_detail(&records, &key_sha256, &incomparable)
        )
    };
    let report = Report {
        schema: SCHEMA,
        profile: PROFILE,
        policy: json!({
            "admission": "Each bundle needs a passing outcome, retained bindings and artifacts, complete passing observations per implementation, and matching measurements with named sources at one stage.",
            "denominator": "The first admitted baseline record of the baseline bundle.",
            "direction": "Lower generic cell and wire counts are better.",
            "families": "Synthesis estimates stay apart from physical observations.",
        }),
        key,
        key_sha256: key_sha256.clone(),
        records,
        ranked,
        frontier,
        dominated,
        incomparable,
        unsupported,
        search_accounting,
        uncertainty: "Deterministic tool counts only. This report states no statistical interval and no universal fastest implementation.",
        outcome,
        detail,
        trust_boundary: TRUST,
    };
    session.write("comparison.json", &report)?;
    session.finish(&report, outcome == Outcome::Pass)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A comparison passes only with an admitted candidate.
    #[test]
    fn a_comparison_pass_needs_an_admitted_candidate() {
        assert_eq!(comparison_outcome(true), Outcome::Pass);
        assert_eq!(comparison_outcome(false), Outcome::Unverified);
    }

    fn point(cells: u64, wires: u64) -> Record {
        Record {
            role: "candidate",
            bundle: PathBuf::from("/tmp/bundle"),
            candidate: 0,
            netlist: "netlist-0.v".to_owned(),
            netlist_sha256: "0".repeat(64),
            cells,
            wires,
            stage: STAGE.to_owned(),
            key_sha256: "0".repeat(64),
            admitted: true,
            reasons: Vec::new(),
        }
    }

    #[test]
    fn improvement_is_exact_signed_and_truncated() {
        assert_eq!(improvement_ppm(325, 319).unwrap(), 18_461);
        assert_eq!(improvement_ppm(378, 378).unwrap(), 0);
        assert_eq!(improvement_ppm(319, 325).unwrap(), -18_808);
        assert_eq!(improvement_ppm(3, 2).unwrap(), 333_333);
        assert!(improvement_ppm(0, 1).is_err());
    }

    #[test]
    fn dominance_keeps_equal_and_mixed_points() {
        assert!(dominates(&point(10, 10), &point(10, 11)));
        assert!(dominates(&point(10, 10), &point(11, 10)));
        assert!(!dominates(&point(10, 10), &point(10, 10)));
        assert!(!dominates(&point(9, 12), &point(10, 10)));
        assert!(!dominates(&point(12, 9), &point(10, 10)));
    }

    /// A refused baseline keeps the reasons that its record earned.
    #[test]
    fn a_refused_baseline_names_its_reasons() {
        let record = |role: &'static str, reasons: &[&str]| Record {
            role,
            bundle: PathBuf::from("bundle"),
            candidate: 0,
            netlist: "netlist-0.v".to_owned(),
            netlist_sha256: "0".repeat(64),
            cells: 1,
            wires: 1,
            stage: "generic-synthesis".to_owned(),
            key_sha256: "1".repeat(64),
            admitted: reasons.is_empty(),
            reasons: reasons.iter().map(|reason| (*reason).to_owned()).collect(),
        };
        let refused = record(
            "baseline",
            &[
                "The bundle outcome is fail",
                "The generic-cells measurement is missing or unsupported",
            ],
        );
        assert_eq!(
            refused_baseline_detail(&[refused]),
            "The bundle outcome is fail The generic-cells measurement is missing or unsupported"
        );
        assert_eq!(
            refused_baseline_detail(&[record("candidate", &["The bundle outcome is fail"])]),
            ""
        );
    }

    /// Two references with the same module name are not one workload.
    #[test]
    fn a_changed_reference_source_forces_the_key() {
        let reference = |sha256: &str| json!([{"name": "reference-0000.v", "sha256": sha256}]);
        let left = reference("5c7771");
        let right = reference("e0ac9b");
        assert_ne!(binding(&left).unwrap(), binding(&right).unwrap());
        assert_eq!(
            binding(&left).unwrap(),
            binding(&reference("5c7771")).unwrap()
        );
    }

    #[test]
    fn a_changed_key_field_changes_the_key_digest() {
        let frozen = json!({
            "id": "signed-scale",
            "cell_model": "generic",
            "constraints": "none",
            "implementation_seed": "none",
        });
        let mut changed = frozen.clone();
        changed["cell_model"] = json!("characterized");
        assert_ne!(binding(&frozen).unwrap(), binding(&changed).unwrap());
    }
}
