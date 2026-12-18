//! Bounded live-update scenarios under the pinned Relax host, compared with Noble's corpus.
//!
//! Each scenario is a Rust counterpart of one scenario in Noble's live-update corpus. The
//! compiler-lab fixture states its arithmetic; a frozen Relax profile states the update semantics
//! that upstream declares. A run executes every version with rustc and with a fresh Relax load,
//! then applies the versions as live edits in one Relax process. The report keeps the raw streams,
//! the exact edits, the order of runs and edits, the selected code versions, the effect prefixes,
//! and a separate comparison with Noble's own profile.

mod scenarios;

use super::relax::host::{self, Admission, Artifact, Configuration, Identity, Profile};
use super::{CommonOptions, Outcome, Session, Toolchain, process_passed};
use crate::process::ProcessOutput;
use anyhow::{Context, Result, bail};
use scenarios::{Check, Claim, Scenario, Target};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const PROFILE: &[u8] = include_bytes!("relax_live/profile.json");
const PROFILE_PATH: &str = "src/validation/relax_live/profile.json";
const PROFILE_ID: &str = "compiler-lab-relax-live-profile/relax-5441582-v1";
const CORPUS_SCHEMA: &str = "noble-live-update-corpus/v1";
const PREFIX: &str = "CLRELAX ";
const MAX_CORPUS: u64 = 64 * 1024 * 1024;
const MAX_REPORT: u64 = 64 * 1024 * 1024;
const RESULT_CLASSES: [&str; 7] = [
    "contract-violation",
    "intentional-semantic-difference",
    "supported-outcome",
    "unexpected-refusal",
    "runtime-failure",
    "unsupported",
    "not-run",
];

#[derive(clap::Args, Debug, Clone, Serialize)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Select the pinned Relax host executable from `nix build .#relax-host`.
    #[arg(long)]
    pub host: PathBuf,
    /// Read Noble's live-update corpus, `verification/live-update-corpus/evidence/corpus.json`.
    #[arg(long)]
    pub corpus: PathBuf,
    /// Run the admission scenario under these Relax admission settings.
    #[arg(
        long,
        value_enum,
        value_delimiter = ',',
        default_value = "default,check-first"
    )]
    pub admission: Vec<Admission>,
    /// Verify an earlier report directory and execute its retained edits again.
    #[arg(long)]
    pub replay: Option<PathBuf>,
}

/// The part of Noble's corpus envelope that this lane reads.
#[derive(Debug, Deserialize)]
struct Corpus {
    schema: String,
    corpus_revision: String,
    profile: CorpusProfile,
    source: CorpusSource,
    result_classes: Vec<CorpusResultClass>,
    scenarios: Vec<Value>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct CorpusProfile {
    path: String,
    id: String,
    sha256: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct CorpusSource {
    commit: String,
    clean: bool,
}

#[derive(Debug, Deserialize)]
struct CorpusResultClass {
    id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct CorpusScenario {
    case_id: String,
    title: String,
    profile_refs: Vec<String>,
    comparison: CorpusComparison,
    expectations: Vec<CorpusExpectation>,
    other_runtime: OtherRuntime,
    /// The digest of the scenario's canonical JSON in the corpus.
    #[serde(skip_deserializing, default)]
    sha256: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct CorpusComparison {
    runtime: String,
    result_class: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct CorpusExpectation {
    expectation_id: String,
    status: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct OtherRuntime {
    name: String,
    anticipated_differences: Vec<AnticipatedDifference>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct AnticipatedDifference {
    dimension: String,
    noble: String,
    relax: String,
    classification_rule: String,
}

/// The corpus identity that every scenario record binds.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct CorpusBinding {
    path: PathBuf,
    sha256: String,
    corpus_revision: String,
    source_commit: String,
    noble_profile_path: String,
    noble_profile_id: String,
    noble_profile_sha256: String,
}

/// One program line: `CLRELAX <kind> key=value ...`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct ProgramLine {
    pub(crate) kind: String,
    pub(crate) fields: BTreeMap<String, String>,
}

/// One test run of the live driver.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct Segment {
    pub(crate) index: usize,
    /// `first-run`, `second-run`, `after-edit` or `rerun-after-rollback`.
    pub(crate) phase: String,
    /// The edit step (1 is `v1.rs`) before this run, or none before the first edit.
    pub(crate) after_edit: Option<usize>,
    pub(crate) lines: Vec<ProgramLine>,
    pub(crate) passed: Option<bool>,
    pub(crate) milliseconds: Option<f64>,
    pub(crate) crash_report: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct Rollback {
    pub(crate) group: Option<u64>,
    pub(crate) functions: Vec<String>,
    pub(crate) milliseconds: Option<f64>,
}

/// One edit step and the driver's reported outcome.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct EditStep {
    pub(crate) index: usize,
    pub(crate) step: String,
    pub(crate) rung: String,
    pub(crate) changed_items: Option<u64>,
    pub(crate) installed: Vec<String>,
    pub(crate) milliseconds: BTreeMap<String, f64>,
    pub(crate) notes: Vec<String>,
    pub(crate) error_codes: Vec<String>,
    pub(crate) rollback: Option<Rollback>,
}

/// The ordered output of one `live` session.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub(crate) struct LiveRun {
    pub(crate) segments: Vec<Segment>,
    pub(crate) edits: Vec<EditStep>,
    /// Lines that match no known form. A strict check counts them.
    pub(crate) unparsed: Vec<String>,
}

fn program_line(rest: &str) -> Option<ProgramLine> {
    let mut parts = rest.split(' ');
    let kind = parts.next().filter(|kind| !kind.is_empty())?.to_owned();
    let mut fields = BTreeMap::new();
    for part in parts {
        let (key, value) = part.split_once('=')?;
        if key.is_empty() || fields.insert(key.to_owned(), value.to_owned()).is_some() {
            return None;
        }
    }
    Some(ProgramLine { kind, fields })
}

fn edit_line(index: usize, line: &str) -> Option<EditStep> {
    let rest = line.strip_prefix("edit ")?;
    let (step, rest) = rest.split_once(": rung=")?;
    let (rung, rest) = rest.split_once(' ').unwrap_or((rest, ""));
    let mut edit = EditStep {
        index,
        step: step.to_owned(),
        rung: rung.to_owned(),
        changed_items: None,
        installed: Vec::new(),
        milliseconds: BTreeMap::new(),
        notes: Vec::new(),
        error_codes: Vec::new(),
        rollback: None,
    };
    if let Some((changed, rest)) = rest.split_once(" changed item(s), ") {
        edit.changed_items = changed.parse().ok();
        let (_, rest) = rest.split_once(" fn(s) installed ")?;
        let (installed, timings) = rest.split_once("; ")?;
        edit.installed = serde_json::from_str(installed).ok()?;
        for timing in timings.split(", ") {
            let (name, value) = timing.trim().strip_suffix(" ms")?.rsplit_once(' ')?;
            edit.milliseconds
                .insert(name.to_owned(), value.parse().ok()?);
        }
    } else if !rest.is_empty() {
        edit.notes.push(rest.to_owned());
    }
    Some(edit)
}

fn rollback_line(line: &str) -> Option<Rollback> {
    let rest = line.strip_prefix("rolled back patch ")?;
    let (group, rest) = rest.split_once(" (")?;
    let (functions, rest) = rest.split_once(") in ")?;
    let milliseconds = rest
        .strip_suffix(" ms; rerun:")
        .and_then(|value| value.parse().ok());
    Some(Rollback {
        group: group.parse().ok(),
        functions: serde_json::from_str(functions).ok()?,
        milliseconds,
    })
}

/// Parse the `live` driver's standard output into runs and edits, in order.
pub(crate) fn parse_live(stdout: &str) -> LiveRun {
    let mut run = LiveRun::default();
    let mut current: Option<Segment> = None;
    let start = |run: &mut LiveRun, current: &mut Option<Segment>, phase: &str, edit| {
        if let Some(segment) = current.take() {
            run.segments.push(segment);
        }
        *current = Some(Segment {
            index: run.segments.len(),
            phase: phase.to_owned(),
            after_edit: edit,
            lines: Vec::new(),
            passed: None,
            milliseconds: None,
            crash_report: None,
        });
    };
    for line in stdout.lines() {
        let trimmed = line.trim_start();
        if line == "v0: first run (lazy compile on first call)" {
            start(&mut run, &mut current, "first-run", None);
        } else if line == "v0: second run (all compiled)" {
            start(&mut run, &mut current, "second-run", None);
        } else if line.starts_with("edit ") {
            let index = run.edits.len() + 1;
            match edit_line(index, line) {
                Some(edit) => {
                    run.edits.push(edit);
                    start(&mut run, &mut current, "after-edit", Some(index));
                }
                None => run.unparsed.push(line.to_owned()),
            }
        } else if let Some(rest) = line.strip_prefix(PREFIX) {
            match (program_line(rest), current.as_mut()) {
                (Some(parsed), Some(segment)) => segment.lines.push(parsed),
                _ => run.unparsed.push(line.to_owned()),
            }
        } else if let Some(verdict) = trimmed
            .strip_prefix("test ")
            .filter(|_| line.starts_with("  "))
        {
            let parsed = verdict.split_once(' ').and_then(|(_, rest)| {
                let (state, timing) = rest.split_once(' ')?;
                Some((state == "ok", host::milliseconds(timing)))
            });
            match (parsed, current.as_mut()) {
                (Some((passed, milliseconds)), Some(segment)) if segment.passed.is_none() => {
                    segment.passed = Some(passed);
                    segment.milliseconds = milliseconds;
                }
                _ => run.unparsed.push(line.to_owned()),
            }
        } else if let Some(report) = trimmed.strip_prefix("crash report: ") {
            match current.as_mut() {
                Some(segment) => segment.crash_report = Some(report.to_owned()),
                None => run.unparsed.push(line.to_owned()),
            }
        } else if trimmed.starts_with("rolled back patch ") {
            match (rollback_line(trimmed), run.edits.last_mut()) {
                (Some(rollback), Some(edit)) => {
                    let index = edit.index;
                    edit.rollback = Some(rollback);
                    start(&mut run, &mut current, "rerun-after-rollback", Some(index));
                }
                _ => run.unparsed.push(line.to_owned()),
            }
        } else {
            // Between an edit line and the next run, every other line belongs to the edit's
            // report, including the unindented continuation lines of a rendered diagnostic.
            let note_target = current
                .as_ref()
                .filter(|segment| {
                    segment.phase == "after-edit"
                        && segment.lines.is_empty()
                        && segment.passed.is_none()
                })
                .and(run.edits.last_mut());
            match note_target {
                Some(edit) => {
                    for code in host::error_codes(trimmed) {
                        if !edit.error_codes.contains(&code) {
                            edit.error_codes.push(code);
                        }
                    }
                    edit.notes.push(line.to_owned());
                }
                None if trimmed == "no patched function on the stack" => {
                    if let Some(edit) = run.edits.last_mut() {
                        edit.notes.push(trimmed.to_owned());
                    }
                }
                None => run.unparsed.push(line.to_owned()),
            }
        }
    }
    if let Some(segment) = current.take() {
        run.segments.push(segment);
    }
    run
}

/// One declared expectation and what the run observed for it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct Expectation {
    pub(crate) expectation_id: String,
    pub(crate) origin: Origin,
    pub(crate) claim: String,
    pub(crate) declared: Value,
    pub(crate) observed: Value,
    pub(crate) status: String,
    pub(crate) mismatch_class: String,
    pub(crate) mapping: String,
    /// The violation that a mismatch names, such as `wrong-version`.
    pub(crate) violation: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Origin {
    pub(crate) kind: String,
    pub(crate) reference: String,
    pub(crate) text: String,
}

/// Read what the run observed for one target.
pub(crate) fn observe(run: &LiveRun, session: &str, target: &Target) -> Value {
    let segment = |index: usize| run.segments.get(index);
    let edit = |index: usize| run.edits.iter().find(|edit| edit.index == index);
    let sorted = |values: &[String]| {
        let mut values = values.to_vec();
        values.sort();
        json!(values)
    };
    match target {
        Target::Field {
            segment: index,
            kind,
            field,
        } => segment(*index)
            .and_then(|segment| segment.lines.iter().find(|line| line.kind == *kind))
            .and_then(|line| line.fields.get(*field))
            .map_or(Value::Null, |value| json!(value)),
        Target::Rung { edit: index } => edit(*index).map_or(Value::Null, |edit| json!(edit.rung)),
        Target::Installed { edit: index } => {
            edit(*index).map_or(Value::Null, |edit| sorted(&edit.installed))
        }
        Target::Codes { edit: index } => {
            edit(*index).map_or(Value::Null, |edit| sorted(&edit.error_codes))
        }
        Target::NoteContains { edit: index, text } => edit(*index).map_or(Value::Null, |edit| {
            json!(edit.notes.iter().any(|note| note.contains(text)))
        }),
        Target::Rollback { edit: index } => edit(*index)
            .and_then(|edit| edit.rollback.as_ref())
            .map_or(Value::Null, |rollback| sorted(&rollback.functions)),
        Target::Effects { segment: index } => segment(*index).map_or(Value::Null, |segment| {
            json!(
                segment
                    .lines
                    .iter()
                    .filter(|line| line.kind == "effect")
                    .map(effect_label)
                    .collect::<Vec<_>>()
            )
        }),
        Target::CrashContains {
            segment: index,
            text,
        } => segment(*index)
            .and_then(|segment| segment.crash_report.as_ref())
            .map_or(Value::Null, |report| json!(report.contains(text))),
        Target::Segments => json!(run.segments.len()),
        Target::AllPassed => json!(
            run.segments
                .iter()
                .map(|segment| segment.passed.unwrap_or(false))
                .collect::<Vec<_>>()
        ),
        Target::Process => {
            let samples: Vec<&ProgramLine> = run
                .segments
                .iter()
                .flat_map(|segment| segment.lines.iter())
                .filter(|line| line.kind == "sample")
                .collect();
            let distinct = |key: &str| {
                samples
                    .iter()
                    .filter_map(|line| line.fields.get(key))
                    .collect::<BTreeSet<_>>()
                    .len()
            };
            json!({
                "samples": samples.len(),
                "driver_session": samples.iter().all(|line| line.fields.get("session").map(String::as_str) == Some(session)),
                "images": distinct("image"),
                "pids": distinct("pid"),
                "backends": samples.iter().filter_map(|line| line.fields.get("backend")).collect::<BTreeSet<_>>(),
            })
        }
        Target::EffectSequence => {
            let sequence: Vec<u64> = run
                .segments
                .iter()
                .flat_map(|segment| segment.lines.iter())
                .filter(|line| line.kind == "effect")
                .filter_map(|line| line.fields.get("sequence")?.parse().ok())
                .collect();
            json!(sequence)
        }
        Target::Unparsed => json!(run.unparsed.len()),
    }
}

fn effect_label(line: &ProgramLine) -> String {
    let field = |key: &str| line.fields.get(key).map_or("?", String::as_str);
    format!(
        "{}:{}:{}",
        field("sequence"),
        field("step"),
        field("version")
    )
}

/// Evaluate the declared checks against one run.
pub(crate) fn evaluate(run: &LiveRun, session: &str, checks: &[Check]) -> Vec<Expectation> {
    checks
        .iter()
        .map(|check| {
            let observed = observe(run, session, &check.target);
            let (claim, holds) = match &check.claim {
                Claim::Equals(declared) => ("equals", *declared == observed),
                Claim::OneOf(values) => ("matches", values.contains(&observed)),
            };
            Expectation {
                expectation_id: check.id.to_owned(),
                origin: Origin {
                    kind: check.origin.to_owned(),
                    reference: check.reference.to_owned(),
                    text: check.text.to_owned(),
                },
                claim: claim.to_owned(),
                declared: match &check.claim {
                    Claim::Equals(value) => value.clone(),
                    Claim::OneOf(values) => json!({ "one_of": values }),
                },
                observed,
                status: if holds { "holds" } else { "mismatch" }.to_owned(),
                mismatch_class: check.mismatch_class.to_owned(),
                mapping: check.mapping.to_owned(),
                violation: check.violation.map(str::to_owned),
            }
        })
        .collect()
}

/// Classify a run under the Relax profile, before any comparison with Noble.
pub(crate) fn relax_class(process_ok: bool, expectations: &[Expectation]) -> (String, Vec<String>) {
    let failed: Vec<&Expectation> = expectations
        .iter()
        .filter(|expectation| expectation.status == "mismatch")
        .collect();
    let mut reasons: Vec<String> = failed
        .iter()
        .map(|expectation| {
            format!(
                "{}: declared {}, observed {}",
                expectation.expectation_id, expectation.declared, expectation.observed
            )
        })
        .collect();
    if !process_ok {
        reasons.insert(0, "The live session did not end successfully.".into());
        return ("runtime-failure".into(), reasons);
    }
    for class in [
        "contract-violation",
        "unexpected-refusal",
        "runtime-failure",
    ] {
        if failed
            .iter()
            .any(|expectation| expectation.mismatch_class == class)
        {
            return (class.into(), reasons);
        }
    }
    ("supported-outcome".into(), reasons)
}

/// A relation between Relax's observation and one dimension that Noble anticipated.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct Relation {
    pub(crate) dimension: String,
    pub(crate) noble: String,
    pub(crate) relax: String,
    pub(crate) classification_rule: String,
    /// `intentional-semantic-difference`, `correspondence` or `unsupported`.
    pub(crate) relation: String,
    pub(crate) observed: Value,
    pub(crate) basis: Vec<String>,
}

/// One code version that a recorded behavior sample selected.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Selection {
    pub(crate) segment: usize,
    pub(crate) subject: String,
    pub(crate) function: String,
    pub(crate) version: String,
}

/// The retained bytes that a scenario record binds.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Provenance {
    pub(crate) role: String,
    pub(crate) artifact: Artifact,
}

/// One version of the fixture and its exact bytes.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct EditBinding {
    pub(crate) version: String,
    pub(crate) artifact: Artifact,
}

/// A rustc or fresh Relax execution of one version on its own.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct VersionRun {
    pub(crate) version: String,
    pub(crate) compiler: String,
    pub(crate) accepted: bool,
    pub(crate) error_codes: Vec<String>,
    pub(crate) lines: Vec<ProgramLine>,
    pub(crate) passed: Option<bool>,
    pub(crate) command: String,
    pub(crate) declared: Value,
    pub(crate) holds: bool,
}

/// The checked-before-execution evaluation of issue 189 for one admission setting.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct TemporalAdmission {
    pub(crate) policy: String,
    pub(crate) admission: Admission,
    pub(crate) edits: Vec<EditAdmission>,
    pub(crate) outcome: String,
    pub(crate) detail: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct EditAdmission {
    pub(crate) edit: usize,
    pub(crate) version: String,
    pub(crate) source_sha256: String,
    pub(crate) rust_reference: String,
    pub(crate) relax_outcome: String,
    pub(crate) relax_error_codes: Vec<String>,
    /// The runs in which this version's own value appeared after its edit.
    pub(crate) executed_in_segments: Vec<usize>,
    /// `old-version-continues`, `accepted-replacement`, `rollback`, `restart-required`.
    pub(crate) recovery: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct Timing {
    pub(crate) started_at: String,
    pub(crate) ended_at: String,
    pub(crate) duration_ms: u64,
    pub(crate) edit_milliseconds: Vec<BTreeMap<String, f64>>,
    pub(crate) run_milliseconds: Vec<Option<f64>>,
    pub(crate) memory_kb: Vec<BTreeMap<String, String>>,
    pub(crate) bound_to: Value,
}

/// The Relax column of one scenario, consumable beside Noble's corpus.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct ScenarioRecord {
    pub(crate) case_id: String,
    pub(crate) scenario: String,
    pub(crate) admission: Admission,
    pub(crate) runtime: String,
    pub(crate) profile: Value,
    pub(crate) corpus: CorpusBinding,
    pub(crate) noble: Value,
    pub(crate) session: String,
    pub(crate) edits: Vec<EditBinding>,
    pub(crate) event_binding_sha256: String,
    pub(crate) provenance: Vec<Provenance>,
    pub(crate) host: Value,
    pub(crate) exit_code: Option<i32>,
    pub(crate) process_status: String,
    pub(crate) run: LiveRun,
    pub(crate) ordering: Vec<Value>,
    pub(crate) selected_identities: Vec<Selection>,
    pub(crate) effect_prefixes: Value,
    pub(crate) expectations: Vec<Expectation>,
    pub(crate) references: Vec<VersionRun>,
    pub(crate) temporal_admission: Option<TemporalAdmission>,
    pub(crate) relax_contract: String,
    pub(crate) result_class: String,
    pub(crate) reasons: Vec<String>,
    pub(crate) faithful_mapping: String,
    pub(crate) unsupported_dimensions: Vec<String>,
    pub(crate) relations: Vec<Relation>,
    pub(crate) intentional_differences: Vec<String>,
    pub(crate) timing: Timing,
}

/// A Noble scenario without a faithful Relax counterpart in this lane.
#[derive(Clone, Debug, Serialize)]
struct NotRun {
    case_id: String,
    result_class: &'static str,
    reason: &'static str,
}

#[derive(Clone, Debug, Serialize)]
struct LiveControl {
    name: &'static str,
    purpose: &'static str,
    expected_reason: &'static str,
    observed_reason: Option<String>,
    passed: bool,
}

#[derive(Serialize)]
struct Report {
    schema: u32,
    outcome: Outcome,
    detail: String,
    scope: &'static str,
    non_claims: [&'static str; 5],
    result_classes: [&'static str; 7],
    pins: Option<Artifact>,
    profile: Option<Value>,
    profile_sources: Vec<Value>,
    identity: Option<Identity>,
    identity_unchanged: bool,
    reference: Option<Toolchain>,
    corpus: Option<CorpusBinding>,
    replay_of: Option<PathBuf>,
    scenarios: Vec<ScenarioRecord>,
    /// Issue 189's policy outcome per admission setting. A failure is a retained observation of
    /// that Relax setting, separate from the command's own acceptance.
    temporal_admission: Vec<Value>,
    /// One Relax column for each Noble case, shaped after the corpus's `other_runtime` entry.
    noble_columns: Vec<Value>,
    unsupported: Vec<NotRun>,
    controls: Vec<LiveControl>,
    replay: Vec<Value>,
}

#[derive(Deserialize)]
struct RetainedReport {
    schema: u32,
    identity: Option<Identity>,
    scenarios: Vec<ScenarioRecord>,
}

pub fn run(options: Options) -> Result<bool> {
    let mut common = options.common.clone();
    if host::native_target().is_none() {
        common.check_lifecycle = false;
    }
    let mut session = common.session()?;
    session.write("request.json", &options)?;
    let mut report = Report {
        schema: 1,
        outcome: Outcome::Unverified,
        detail: String::new(),
        scope: "Bounded Rust counterparts of Noble live-update scenarios, applied as live edits in one pinned Relax process and classified under a frozen Relax profile.",
        non_claims: [
            "No canonical Noble LSLOT case changes state.",
            "No model-to-implementation correspondence claim.",
            "No claim that Relax implements Noble's root-pinned selection.",
            "No complete Rust soundness, memory-safety, or compiler-correctness claim.",
            "Timing and memory samples are bounded observations, not benchmarks.",
        ],
        result_classes: RESULT_CLASSES,
        pins: None,
        profile: None,
        profile_sources: Vec::new(),
        identity: None,
        identity_unchanged: false,
        reference: None,
        corpus: None,
        replay_of: options.replay.clone(),
        scenarios: Vec::new(),
        temporal_admission: Vec::new(),
        noble_columns: Vec::new(),
        unsupported: Vec::new(),
        controls: Vec::new(),
        replay: Vec::new(),
    };
    if host::native_target().is_none() {
        report.outcome = Outcome::Unsupported;
        report.detail = "The pinned Relax host is set up for native x86_64 Linux only.".into();
        return session.finish(&report, false);
    }
    match execute(&options, &mut session, &mut report) {
        Ok(outcome) => report.outcome = outcome,
        Err(error) => {
            report.outcome = host::error_outcome(&error);
            report.detail = format!("{error:#}");
        }
    }
    if let Some(before) = report.identity.clone() {
        match host::resolve(&mut session, &options.host) {
            Ok(after) => {
                report.identity_unchanged = after == before;
                if !report.identity_unchanged {
                    report.outcome = Outcome::Fail;
                    report.detail = "The Relax host identity changed during the run.".into();
                }
            }
            Err(error) => {
                report.outcome = host::error_outcome(&error);
                report.detail = format!("Recheck the Relax host: {error:#}");
            }
        }
    }
    let passed = report.outcome == Outcome::Pass && report.identity_unchanged;
    session.finish(&report, passed)
}

fn execute(options: &Options, session: &mut Session, report: &mut Report) -> Result<Outcome> {
    report.pins = Some(host::write_bytes(session, "pins.json", host::PINS)?);
    let profile_artifact = host::write_bytes(session, "profile.json", PROFILE)?;
    let profile: Value = serde_json::from_slice(PROFILE).context("Parse the Relax profile")?;
    anyhow::ensure!(
        profile["id"] == PROFILE_ID && profile["status"] == "frozen",
        "The compiled Relax profile is not the frozen profile"
    );
    report.profile = Some(json!({
        "path": PROFILE_PATH,
        "id": PROFILE_ID,
        "sha256": profile_artifact.sha256,
    }));
    let identity = host::resolve(session, &options.host)?;
    session.write("identity.json", &identity)?;
    report.identity = Some(identity.clone());
    report.profile_sources = check_profile_sources(&profile, &identity)?;
    let toolchain = Toolchain::resolve(session, &options.common.toolchain)?;
    report.reference = Some(toolchain.clone());
    let (binding, corpus_scenarios) = read_corpus(session, &options.corpus)?;
    report.corpus = Some(binding.clone());
    let retained = match &options.replay {
        Some(directory) => Some(read_retained(session, directory)?),
        None => None,
    };
    for scenario in scenarios::all() {
        let Some(noble) = corpus_scenarios.get(scenario.case_id) else {
            bail!(
                "The Noble corpus has no scenario {}; it cannot anchor its Relax counterpart",
                scenario.case_id
            );
        };
        let settings: Vec<Admission> = if scenario.admission_sensitive {
            options.admission.clone()
        } else {
            vec![Admission::Default]
        };
        for admission in settings {
            let files = match &retained {
                Some((directory, report)) => {
                    retained_files(directory, report, &scenario, admission)?
                }
                None => scenario
                    .files
                    .iter()
                    .map(|(name, text)| ((*name).to_owned(), text.as_bytes().to_vec()))
                    .collect(),
            };
            let record = run_scenario(
                session,
                &identity,
                &toolchain,
                &binding,
                noble,
                &scenario,
                admission,
                &files,
                &profile_artifact,
            )?;
            if let Some((_, retained_report)) = &retained {
                report
                    .replay
                    .push(relate(retained_report, &record, &identity));
            }
            report.scenarios.push(record);
            session.check_storage()?;
        }
    }
    for (case_id, reason) in scenarios::NOT_RUN {
        anyhow::ensure!(
            corpus_scenarios.contains_key(*case_id),
            "The Noble corpus has no scenario {case_id}"
        );
        report.unsupported.push(NotRun {
            case_id: (*case_id).to_owned(),
            result_class: "unsupported",
            reason,
        });
    }
    report.controls = controls(session, &report.scenarios)?;
    session.write("controls.json", &report.controls)?;
    report.temporal_admission = report
        .scenarios
        .iter()
        .filter_map(|record| {
            let temporal = record.temporal_admission.as_ref()?;
            Some(json!({
                "scenario": record.scenario,
                "admission": record.admission,
                "policy": temporal.policy,
                "outcome": temporal.outcome,
                "detail": temporal.detail,
            }))
        })
        .collect();
    report.noble_columns = noble_columns(session, report)?;
    let controls_pass = report.controls.iter().all(|control| control.passed);
    let scenarios_pass = report.scenarios.len() >= 3
        && report.scenarios.iter().all(|record| {
            matches!(
                record.result_class.as_str(),
                "supported-outcome" | "intentional-semantic-difference"
            ) && record.references.iter().all(|run| run.holds)
        });
    let replay_pass = report
        .replay
        .iter()
        .all(|relation| relation["relation"] != "diverged");
    Ok(if scenarios_pass && controls_pass && replay_pass {
        Outcome::Pass
    } else {
        Outcome::Fail
    })
}

/// Check every upstream file that the frozen profile cites against the pinned source tree.
fn check_profile_sources(profile: &Value, identity: &Identity) -> Result<Vec<Value>> {
    let sources = profile["frozen_from"]
        .as_array()
        .context("The Relax profile cites no source")?;
    let mut checked = Vec::new();
    for source in sources {
        let path = source["path"]
            .as_str()
            .context("A cited source has no path")?;
        super::safe_relative(Path::new(path))?;
        let digest = host::file_sha256(&identity.manifest.source_path.join(path))?;
        if Some(digest.as_str()) != source["sha256"].as_str() {
            bail!(host::IdentityMismatch(format!(
                "The profile cites {path} with another digest than the pinned Relax source."
            )));
        }
        checked.push(json!({"path": path, "sha256": digest, "lines": source["lines"]}));
    }
    Ok(checked)
}

/// Shape the results as one Relax column per Noble case, after the corpus's `other_runtime` entry.
///
/// Each admission setting names its record file and that file's digest, so a consumer can check the
/// column against the retained evidence. The first setting in `--admission` gives the top-level class.
fn noble_columns(session: &Session, report: &Report) -> Result<Vec<Value>> {
    let profile = report.profile.clone().unwrap_or(Value::Null);
    let mut columns = Vec::new();
    for scenario in scenarios::all() {
        let records: Vec<&ScenarioRecord> = report
            .scenarios
            .iter()
            .filter(|record| record.case_id == scenario.case_id)
            .collect();
        let Some(first) = records.first() else {
            continue;
        };
        let mut settings = Vec::new();
        for record in &records {
            let path = format!(
                "scenarios/{}/{}/record.json",
                record.scenario,
                record.admission.label()
            );
            let bytes = host::read_bounded(&session.root.join(&path), MAX_REPORT)?;
            settings.push(json!({
                "admission": record.admission,
                "result_class": record.result_class,
                "relax_contract": record.relax_contract,
                "temporal_admission": record.temporal_admission.as_ref().map(|temporal| {
                    json!({"policy": temporal.policy, "outcome": temporal.outcome})
                }),
                "event_binding_sha256": record.event_binding_sha256,
                "record": {"path": path, "sha256": host::sha256(&bytes)},
            }));
        }
        columns.push(json!({
            "case_id": scenario.case_id,
            "name": "makepad-relax",
            "scenario": scenario.name,
            "profile": profile,
            "result_class": first.result_class,
            "reason": first.reasons.join(" "),
            "faithful_mapping": first.faithful_mapping,
            "unsupported_dimensions": first.unsupported_dimensions,
            "anticipated_differences": first.relations,
            "admission_settings": settings,
        }));
    }
    for not_run in &report.unsupported {
        columns.push(json!({
            "case_id": not_run.case_id,
            "name": "makepad-relax",
            "profile": profile,
            "result_class": not_run.result_class,
            "reason": not_run.reason,
            "admission_settings": [],
        }));
    }
    Ok(columns)
}

/// Read Noble's corpus and index its scenarios by case identifier.
fn read_corpus(
    session: &Session,
    path: &Path,
) -> Result<(CorpusBinding, BTreeMap<String, CorpusScenario>)> {
    let bytes = host::read_bounded(path, MAX_CORPUS)
        .with_context(|| format!("Read the Noble corpus at {}", path.display()))?;
    let corpus: Corpus = serde_json::from_slice(&bytes).context("Parse the Noble corpus")?;
    anyhow::ensure!(
        corpus.schema == CORPUS_SCHEMA,
        "The Noble corpus uses schema {}, not {CORPUS_SCHEMA}",
        corpus.schema
    );
    anyhow::ensure!(
        corpus.source.clean,
        "The Noble corpus comes from a dirty source tree"
    );
    let classes: BTreeSet<&str> = corpus
        .result_classes
        .iter()
        .map(|class| class.id.as_str())
        .collect();
    anyhow::ensure!(
        classes == RESULT_CLASSES.into_iter().collect(),
        "The Noble corpus names other result classes than this lane"
    );
    let artifact = host::write_bytes(session, "noble/corpus.json", &bytes)?;
    let mut scenarios = BTreeMap::new();
    for value in corpus.scenarios {
        let mut scenario: CorpusScenario =
            serde_json::from_value(value.clone()).context("Parse a Noble corpus scenario")?;
        anyhow::ensure!(
            scenario.other_runtime.name == "makepad-relax"
                && scenario.comparison.runtime == "noble",
            "The Noble scenario {} names another runtime pair",
            scenario.case_id
        );
        scenario.sha256 = host::sha256(&canonical(&value));
        scenarios.insert(scenario.case_id.clone(), scenario);
    }
    let binding = CorpusBinding {
        path: path.to_owned(),
        sha256: artifact.sha256,
        corpus_revision: corpus.corpus_revision,
        source_commit: corpus.source.commit,
        noble_profile_path: corpus.profile.path,
        noble_profile_id: corpus.profile.id,
        noble_profile_sha256: corpus.profile.sha256,
    };
    Ok((binding, scenarios))
}

/// Serialize JSON with sorted object keys, independent of the map implementation.
pub(crate) fn canonical(value: &Value) -> Vec<u8> {
    fn write(value: &Value, out: &mut Vec<u8>) {
        match value {
            Value::Object(map) => {
                out.push(b'{');
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                for (index, key) in keys.into_iter().enumerate() {
                    if index > 0 {
                        out.push(b',');
                    }
                    out.extend(serde_json::to_vec(key).expect("A key serializes"));
                    out.push(b':');
                    write(&map[key], out);
                }
                out.push(b'}');
            }
            Value::Array(values) => {
                out.push(b'[');
                for (index, value) in values.iter().enumerate() {
                    if index > 0 {
                        out.push(b',');
                    }
                    write(value, out);
                }
                out.push(b']');
            }
            other => out.extend(serde_json::to_vec(other).expect("A value serializes")),
        }
    }
    let mut out = Vec::new();
    write(value, &mut out);
    out
}

fn read_retained(session: &Session, directory: &Path) -> Result<(PathBuf, RetainedReport)> {
    let directory = directory
        .canonicalize()
        .with_context(|| format!("Resolve the retained report at {}", directory.display()))?;
    let bytes = host::read_bounded(&directory.join("report.json"), MAX_REPORT)
        .context("Read the retained report")?;
    let report: RetainedReport =
        serde_json::from_slice(&bytes).context("Parse the retained report")?;
    anyhow::ensure!(
        report.schema == 1,
        "The retained report uses another schema"
    );
    host::write_bytes(session, "replay/retained-report.json", &bytes)?;
    for record in &report.scenarios {
        if let Err(reason) = verify(record, &DirectoryFiles(&directory), PROFILE) {
            bail!(host::IdentityMismatch(format!(
                "The retained evidence of {} ({}) does not verify: {reason}",
                record.scenario,
                record.admission.label()
            )));
        }
    }
    Ok((directory, report))
}

/// The retained edit files of one scenario, as the earlier run bound them.
fn retained_files(
    directory: &Path,
    report: &RetainedReport,
    scenario: &Scenario,
    admission: Admission,
) -> Result<Vec<(String, Vec<u8>)>> {
    let record = report
        .scenarios
        .iter()
        .find(|record| record.scenario == scenario.name && record.admission == admission)
        .with_context(|| {
            format!(
                "The retained report has no {} ({}) scenario",
                scenario.name,
                admission.label()
            )
        })?;
    record
        .edits
        .iter()
        .map(|edit| {
            let bytes = DirectoryFiles(directory).read(&edit.artifact.path)?;
            Ok((format!("{}.rs", edit.version), bytes))
        })
        .collect()
}

/// Relate a replayed scenario to its retained record, ignoring process-specific values.
fn relate(retained: &RetainedReport, record: &ScenarioRecord, identity: &Identity) -> Value {
    let Some(old) = retained
        .scenarios
        .iter()
        .find(|old| old.scenario == record.scenario && old.admission == record.admission)
    else {
        return json!({"scenario": record.scenario, "relation": "stale", "detail": "No retained record."});
    };
    let same_tools = retained.identity.as_ref().is_some_and(|old_identity| {
        old_identity.executable_sha256 == identity.executable_sha256
            && old_identity.reported_version == identity.reported_version
            && old_identity.std_tree_sha256 == identity.std_tree_sha256
    });
    let rungs = |record: &ScenarioRecord| {
        record
            .run
            .edits
            .iter()
            .map(|edit| edit.rung.clone())
            .collect::<Vec<_>>()
    };
    let effects = |record: &ScenarioRecord| record.effect_prefixes.clone();
    let reproduced = old.selected_identities == record.selected_identities
        && rungs(old) == rungs(record)
        && effects(old) == effects(record)
        && old.result_class == record.result_class;
    let relation = if !same_tools {
        "stale"
    } else if reproduced {
        "reproduced"
    } else {
        "diverged"
    };
    json!({
        "scenario": record.scenario,
        "admission": record.admission,
        "relation": relation,
        "retained_event_binding_sha256": old.event_binding_sha256,
        "event_binding_sha256": record.event_binding_sha256,
        "detail": match relation {
            "stale" => "The retained evidence names another host, library provenance, or standard library; it does not stand for this run.",
            "reproduced" => "The retained edits produced the same edit outcomes, selected versions, effect prefixes, and class.",
            _ => "The retained edits produced another outcome under the same tools.",
        },
    })
}

#[allow(clippy::too_many_arguments)]
fn run_scenario(
    session: &mut Session,
    identity: &Identity,
    toolchain: &Toolchain,
    corpus: &CorpusBinding,
    noble: &CorpusScenario,
    scenario: &Scenario,
    admission: Admission,
    files: &[(String, Vec<u8>)],
    profile: &Artifact,
) -> Result<ScenarioRecord> {
    let directory = format!("scenarios/{}/{}", scenario.name, admission.label());
    let mut edits = Vec::new();
    for (name, bytes) in files {
        let artifact = host::write_bytes(session, &format!("{directory}/source/{name}"), bytes)?;
        edits.push(EditBinding {
            version: name.trim_end_matches(".rs").to_owned(),
            artifact,
        });
    }
    anyhow::ensure!(
        edits.len() == scenario.files.len(),
        "The scenario {} needs {} versions",
        scenario.name,
        scenario.files.len()
    );
    let configuration = Configuration::new(Profile::Default, admission);
    let token = format!("{:016x}{:016x}", host::random_word(), host::random_word());
    let source_directory = session.root.join(format!("{directory}/source"));
    let references = version_runs(
        session,
        identity,
        toolchain,
        &configuration,
        scenario,
        &directory,
        &source_directory,
        &token,
    )?;
    let work = session.root.join(format!("{directory}/work"));
    fs::create_dir_all(&work)?;
    let mut command = host::command(&identity.executable, identity, &configuration, &work)?;
    command
        .current_dir(&source_directory)
        .env(host::SESSION_VARIABLE, &token)
        .env("MAKEPAD_RUN_LIVE_LOG", work.join("live-log.jsonl"))
        .arg("live");
    for edit in &edits {
        command.arg(format!("{}.rs", edit.version));
    }
    let label = format!("{}-{}-live", scenario.name, admission.label());
    let started = SystemTime::now();
    let output = session.run(&label, &mut command)?;
    let ended = SystemTime::now();
    let mut provenance = vec![
        Provenance {
            role: "live-stdout".into(),
            artifact: host::write_bytes(
                session,
                &format!("{directory}/live.stdout"),
                output.stdout.as_bytes(),
            )?,
        },
        Provenance {
            role: "live-stderr".into(),
            artifact: host::write_bytes(
                session,
                &format!("{directory}/live.stderr"),
                output.stderr.as_bytes(),
            )?,
        },
    ];
    let log = work.join("live-log.jsonl");
    if log.is_file() {
        let bytes = host::read_bounded(&log, MAX_REPORT)?;
        provenance.push(Provenance {
            role: "live-log".into(),
            artifact: host::write_bytes(session, &format!("{directory}/live-log.jsonl"), &bytes)?,
        });
    }
    let process_ok = process_passed(&output);
    let record = assemble(
        Assembly {
            scenario,
            admission,
            corpus,
            noble,
            profile,
            identity,
            token: &token,
            edits,
            provenance,
            references,
            output: &output,
            started,
            ended,
        },
        process_ok,
    );
    session.write(&format!("{directory}/record.json"), &record)?;
    Ok(record)
}

struct Assembly<'a> {
    scenario: &'a Scenario,
    admission: Admission,
    corpus: &'a CorpusBinding,
    noble: &'a CorpusScenario,
    profile: &'a Artifact,
    identity: &'a Identity,
    token: &'a str,
    edits: Vec<EditBinding>,
    provenance: Vec<Provenance>,
    references: Vec<VersionRun>,
    output: &'a ProcessOutput,
    started: SystemTime,
    ended: SystemTime,
}

/// Derive a scenario record from the live output; `verify` repeats this derivation.
fn assemble(input: Assembly<'_>, process_ok: bool) -> ScenarioRecord {
    let run = parse_live(&input.output.stdout);
    let checks = (input.scenario.checks)(input.admission);
    let expectations = evaluate(&run, input.token, &checks);
    let (relax_contract, mut reasons) = relax_class(process_ok, &expectations);
    let relations = relations(input.scenario, input.noble, &run, input.admission);
    let intentional_differences: Vec<String> = relations
        .iter()
        .filter(|relation| relation.relation == "intentional-semantic-difference")
        .map(|relation| relation.dimension.clone())
        .collect();
    let result_class =
        if relax_contract == "supported-outcome" && !intentional_differences.is_empty() {
            reasons.push(format!(
                "Relax holds its own profile and differs from Noble on {}.",
                intentional_differences.join(", ")
            ));
            "intentional-semantic-difference".to_owned()
        } else {
            relax_contract.clone()
        };
    let temporal_admission = input
        .scenario
        .admission_sensitive
        .then(|| temporal(input.admission, &run, &input.edits, &input.references));
    let selected_identities = (input.scenario.selections)(&run);
    let effect_prefixes = effect_prefixes(&run);
    let ordering = ordering(&run);
    let event_binding_sha256 = event_binding(&input.edits);
    let admission_outcome: Vec<Value> = run
        .edits
        .iter()
        .map(|edit| json!({"edit": edit.index, "rung": edit.rung, "error_codes": edit.error_codes}))
        .collect();
    let timing = Timing {
        started_at: rfc3339(input.started),
        ended_at: rfc3339(input.ended),
        duration_ms: input.output.elapsed_ms,
        edit_milliseconds: run
            .edits
            .iter()
            .map(|edit| edit.milliseconds.clone())
            .collect(),
        run_milliseconds: run
            .segments
            .iter()
            .map(|segment| segment.milliseconds)
            .collect(),
        memory_kb: run
            .segments
            .iter()
            .map(|segment| {
                segment
                    .lines
                    .iter()
                    .find(|line| line.kind == "sample")
                    .map(|line| {
                        line.fields
                            .iter()
                            .filter(|(key, _)| key.ends_with("_kb"))
                            .map(|(key, value)| (key.clone(), value.clone()))
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .collect(),
        bound_to: json!({
            "case_id": input.scenario.case_id,
            "scenario": input.scenario.name,
            "admission": input.admission,
            "relax_revision": input.identity.manifest.source_revision,
            "host_sha256": input.identity.executable_sha256,
            "profile_sha256": input.profile.sha256,
            "event_binding_sha256": event_binding_sha256,
            "result_class": result_class,
            "admission_outcome": admission_outcome,
        }),
    };
    ScenarioRecord {
        case_id: input.scenario.case_id.to_owned(),
        scenario: input.scenario.name.to_owned(),
        admission: input.admission,
        runtime: "makepad-relax".into(),
        profile: json!({"path": PROFILE_PATH, "id": PROFILE_ID, "sha256": input.profile.sha256}),
        corpus: input.corpus.clone(),
        noble: json!({
            "case_id": input.noble.case_id,
            "title": input.noble.title,
            "sha256": input.noble.sha256,
            "profile_refs": input.noble.profile_refs,
            "result_class": input.noble.comparison.result_class,
            "expectations": input.noble.expectations,
        }),
        session: input.token.to_owned(),
        edits: input.edits,
        event_binding_sha256,
        provenance: input.provenance,
        host: json!({
            "executable_sha256": input.identity.executable_sha256,
            "reported_version": input.identity.reported_version,
            "std_tree_sha256": input.identity.std_tree_sha256,
            "configuration": Configuration::new(Profile::Default, input.admission),
        }),
        exit_code: input.output.exit_code,
        process_status: format!("{:?}", input.output.status),
        run,
        ordering,
        selected_identities,
        effect_prefixes,
        expectations,
        references: input.references,
        temporal_admission,
        relax_contract,
        result_class,
        reasons,
        faithful_mapping: input.scenario.faithful_mapping.to_owned(),
        unsupported_dimensions: input
            .scenario
            .unsupported_dimensions
            .iter()
            .map(|dimension| (*dimension).to_owned())
            .collect(),
        relations,
        intentional_differences,
        timing,
    }
}

/// The digest of the ordered edit list: version names and exact bytes.
fn event_binding(edits: &[EditBinding]) -> String {
    let pairs: Vec<Value> = edits
        .iter()
        .map(|edit| json!([edit.version, edit.artifact.sha256]))
        .collect();
    host::sha256(&canonical(&json!(pairs)))
}

/// The order of runs and edits, as the driver synchronized them.
fn ordering(run: &LiveRun) -> Vec<Value> {
    let mut events = Vec::new();
    for segment in &run.segments {
        if let Some(index) = segment.after_edit
            && segment.phase == "after-edit"
            && let Some(edit) = run.edits.iter().find(|edit| edit.index == index)
        {
            events.push(
                json!({"event": "edit", "edit": index, "step": edit.step, "rung": edit.rung}),
            );
        }
        if segment.phase == "rerun-after-rollback"
            && let Some(edit) = run
                .edits
                .iter()
                .find(|edit| Some(edit.index) == segment.after_edit)
        {
            events.push(json!({"event": "rollback", "edit": edit.index, "functions": edit.rollback.as_ref().map(|rollback| rollback.functions.clone())}));
        }
        events.push(json!({
            "event": "checkpoint",
            "segment": segment.index,
            "phase": segment.phase,
            "after_edit": segment.after_edit,
            "passed": segment.passed,
        }));
    }
    events
}

/// Every effect line in output order, split by whether its run passed.
fn effect_prefixes(run: &LiveRun) -> Value {
    let mut normal = Vec::new();
    let mut abnormal = Vec::new();
    for segment in &run.segments {
        let lines: Vec<Value> = segment
            .lines
            .iter()
            .filter(|line| line.kind != "sample")
            .map(|line| json!({"segment": segment.index, "kind": line.kind, "fields": line.fields}))
            .collect();
        if segment.passed == Some(true) {
            normal.extend(lines);
        } else {
            abnormal.extend(lines);
        }
    }
    json!({"normal": normal, "abnormal": abnormal})
}

/// Run each version alone: rustc compiles and runs it, and Relax loads it fresh.
#[allow(clippy::too_many_arguments)]
fn version_runs(
    session: &mut Session,
    identity: &Identity,
    toolchain: &Toolchain,
    configuration: &Configuration,
    scenario: &Scenario,
    directory: &str,
    source_directory: &Path,
    token: &str,
) -> Result<Vec<VersionRun>> {
    let mut runs = Vec::new();
    for (index, (name, _)) in scenario.files.iter().enumerate() {
        let version = name.trim_end_matches(".rs");
        let declared = (scenario.reference)(index);
        let source = source_directory.join(name);
        let binary = session
            .root
            .join(format!("{directory}/reference/{version}"));
        fs::create_dir_all(
            binary
                .parent()
                .context("The reference path has no parent")?,
        )?;
        let mut compile = toolchain.rustc_command();
        compile
            .args(["--edition", "2021", "--test", "-Copt-level=0", "-o"])
            .arg(&binary)
            .arg(&source);
        let label = format!(
            "{}-{}-{version}-rustc",
            scenario.name,
            configuration.admission.label()
        );
        let output = session.run(&label, &mut compile)?;
        let mut rustc = VersionRun {
            version: version.to_owned(),
            compiler: "rustc".into(),
            accepted: process_passed(&output),
            error_codes: host::parse_test("", &output.stderr, PREFIX).error_codes,
            lines: Vec::new(),
            passed: None,
            command: label,
            declared: declared.clone(),
            holds: false,
        };
        if rustc.accepted {
            let mut run = Command::new(&binary);
            run.env_clear()
                .env(host::SESSION_VARIABLE, token)
                .args(["--nocapture", "--test-threads=1"]);
            let label = format!("{}-run", rustc.command);
            let output = session.run(&label, &mut run)?;
            rustc.passed = Some(process_passed(&output));
            rustc.lines = program_lines(&output.stdout);
            rustc.command = label;
        }
        rustc.holds = version_holds(&rustc, &declared);
        runs.push(rustc);
        let work = session.root.join(format!("{directory}/fresh/{version}"));
        fs::create_dir_all(&work)?;
        let mut fresh = host::command(&identity.executable, identity, configuration, &work)?;
        fresh
            .env(host::SESSION_VARIABLE, token)
            .arg("test")
            .arg(&source);
        let label = format!(
            "{}-{}-{version}-relax",
            scenario.name,
            configuration.admission.label()
        );
        let output = session.run(&label, &mut fresh)?;
        let test = host::parse_test(&output.stdout, &output.stderr, PREFIX);
        let mut relax = VersionRun {
            version: version.to_owned(),
            compiler: "relax".into(),
            accepted: !test.rejected && test.summary.is_some(),
            error_codes: test.error_codes.clone(),
            lines: test
                .program
                .iter()
                .filter_map(|line| program_line(line))
                .collect(),
            passed: test
                .summary
                .as_ref()
                .map(|summary| summary.failed == 0 && summary.passed > 0),
            command: label,
            declared: declared.clone(),
            holds: false,
        };
        relax.holds = version_holds(&relax, &declared) && fresh_backend(&relax);
        runs.push(relax);
    }
    Ok(runs)
}

fn fresh_backend(run: &VersionRun) -> bool {
    !run.accepted
        || run
            .lines
            .iter()
            .filter(|line| line.kind == "sample")
            .all(|line| line.fields.get("backend").map(String::as_str) == Some("relax"))
}

fn program_lines(stdout: &str) -> Vec<ProgramLine> {
    host::libtest_lines(stdout, PREFIX)
        .iter()
        .filter_map(|line| program_line(line))
        .collect()
}

/// Compare one fresh execution with its declared reference behavior.
fn version_holds(run: &VersionRun, declared: &Value) -> bool {
    if let Some(code) = declared["rejected"].as_str() {
        return !run.accepted && run.error_codes.iter().any(|found| found == code);
    }
    if !run.accepted {
        return false;
    }
    let passed = declared["passed"].as_bool().unwrap_or(true);
    if run.passed != Some(passed) {
        return false;
    }
    let Some(lines) = declared["lines"].as_array() else {
        return false;
    };
    let observed: Vec<Value> = run
        .lines
        .iter()
        .filter(|line| line.kind != "sample")
        .map(|line| json!({"kind": line.kind, "fields": line.fields}))
        .collect();
    observed.len() == lines.len()
        && observed.iter().zip(lines).all(|(observed, declared)| {
            observed["kind"] == declared["kind"]
                && declared["fields"].as_object().is_some_and(|fields| {
                    fields
                        .iter()
                        .all(|(key, value)| observed["fields"][key] == *value)
                })
        })
}

/// Evaluate issue 189's checked-before-execution policy for one admission setting.
fn temporal(
    admission: Admission,
    run: &LiveRun,
    edits: &[EditBinding],
    references: &[VersionRun],
) -> TemporalAdmission {
    let mut records = Vec::new();
    for edit in &run.edits {
        let Some(binding) = edits.get(edit.index) else {
            continue;
        };
        let version = binding.version.clone();
        let reference = references
            .iter()
            .find(|run| run.compiler == "rustc" && run.version == version);
        let rust_reference = match reference {
            Some(run) if run.accepted => "accepted".to_owned(),
            Some(run) => format!("rejected {}", run.error_codes.join(" ")),
            None => "absent".to_owned(),
        };
        let tags = scenarios::typed_version_values(&version);
        let executed_in_segments: Vec<usize> = run
            .segments
            .iter()
            .filter(|segment| segment.after_edit.is_some_and(|after| after >= edit.index))
            .filter(|segment| {
                segment.lines.iter().any(|line| {
                    line.kind == "typed-admission"
                        && line
                            .fields
                            .get("value")
                            .is_some_and(|value| tags.contains(&value.as_str()))
                })
            })
            .map(|segment| segment.index)
            .collect();
        let recovery = match edit.rung.as_str() {
            "patch" if edit.rollback.is_some() => "rollback",
            "patch" => "accepted-replacement",
            "restart" => "restart-required",
            _ => "old-version-continues",
        };
        records.push(EditAdmission {
            edit: edit.index,
            version,
            source_sha256: binding.artifact.sha256.clone(),
            rust_reference,
            relax_outcome: edit.rung.clone(),
            relax_error_codes: edit.error_codes.clone(),
            executed_in_segments,
            recovery: recovery.into(),
        });
    }
    let violations: Vec<&EditAdmission> = records
        .iter()
        .filter(|record| {
            record.rust_reference.starts_with("rejected") && !record.executed_in_segments.is_empty()
        })
        .collect();
    let complete = !records.is_empty() && records.len() + 1 == edits.len();
    let (outcome, detail) = if !complete {
        (
            "unverified".to_owned(),
            "The run lacks an observed outcome for every edit.".to_owned(),
        )
    } else if violations.is_empty() {
        (
            "pass".to_owned(),
            "No version that the rustc reference rejects ran after its edit.".to_owned(),
        )
    } else {
        (
            "fail".to_owned(),
            format!(
                "Rejected versions ran: {}. A later verdict cannot erase an execution.",
                violations
                    .iter()
                    .map(|record| format!(
                        "{} in runs {:?}",
                        record.version, record.executed_in_segments
                    ))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
        )
    };
    TemporalAdmission {
        policy: "checked-before-execution".into(),
        admission,
        edits: records,
        outcome,
        detail,
    }
}

/// Relate the run to each dimension that Noble's scenario anticipated.
fn relations(
    scenario: &Scenario,
    noble: &CorpusScenario,
    run: &LiveRun,
    admission: Admission,
) -> Vec<Relation> {
    noble
        .other_runtime
        .anticipated_differences
        .iter()
        .map(|difference| {
            let (relation, observed, basis) =
                (scenario.relate)(&difference.dimension, run, admission);
            Relation {
                dimension: difference.dimension.clone(),
                noble: difference.noble.clone(),
                relax: difference.relax.clone(),
                classification_rule: difference.classification_rule.clone(),
                relation: relation.to_owned(),
                observed,
                basis: basis.iter().map(|basis| (*basis).to_owned()).collect(),
            }
        })
        .collect()
}

/// Read retained files by their recorded relative paths.
pub(crate) trait Files {
    fn read(&self, path: &str) -> Result<Vec<u8>>;
}

pub(crate) struct DirectoryFiles<'a>(pub(crate) &'a Path);

impl Files for DirectoryFiles<'_> {
    fn read(&self, path: &str) -> Result<Vec<u8>> {
        super::safe_relative(Path::new(path))?;
        host::read_bounded(&self.0.join(path), MAX_REPORT)
    }
}

/// Files with selected replacements: the controls mutate copies, never the evidence.
struct Overlay<'a> {
    base: &'a dyn Files,
    replaced: BTreeMap<String, Vec<u8>>,
}

impl Files for Overlay<'_> {
    fn read(&self, path: &str) -> Result<Vec<u8>> {
        match self.replaced.get(path) {
            Some(bytes) => Ok(bytes.clone()),
            None => self.base.read(path),
        }
    }
}

/// Verify a retained scenario record: bytes, edit binding, profile, and the derivation itself.
///
/// The error names the first violated property, such as `stale-evidence` or `wrong-version`.
pub(crate) fn verify(
    record: &ScenarioRecord,
    files: &dyn Files,
    profile: &[u8],
) -> Result<(), String> {
    if record.profile["sha256"].as_str() != Some(host::sha256(profile).as_str())
        || host::sha256(profile) != host::sha256(PROFILE)
    {
        return Err("profile-changed".into());
    }
    let mut stdout = None;
    for provenance in &record.provenance {
        let bytes = files
            .read(&provenance.artifact.path)
            .map_err(|_| "stale-evidence".to_owned())?;
        if host::sha256(&bytes) != provenance.artifact.sha256 {
            return Err("stale-evidence".into());
        }
        if provenance.role == "live-stdout" {
            stdout = Some(bytes);
        }
    }
    for edit in &record.edits {
        let bytes = files
            .read(&edit.artifact.path)
            .map_err(|_| "event-binding-changed".to_owned())?;
        if host::sha256(&bytes) != edit.artifact.sha256 {
            return Err("event-binding-changed".into());
        }
    }
    if event_binding(&record.edits) != record.event_binding_sha256
        || record.timing.bound_to["event_binding_sha256"] != record.event_binding_sha256
    {
        return Err("event-binding-changed".into());
    }
    let stdout =
        String::from_utf8(stdout.ok_or("stale-evidence")?).map_err(|_| "stale-evidence")?;
    let run = parse_live(&stdout);
    let Some(scenario) = scenarios::all()
        .into_iter()
        .find(|scenario| scenario.name == record.scenario)
    else {
        return Err("unknown-scenario".into());
    };
    let expectations = evaluate(&run, &record.session, &(scenario.checks)(record.admission));
    if let Some(failed) = expectations
        .iter()
        .find(|expectation| expectation.status == "mismatch" && expectation.violation.is_some())
        .filter(|_| expectations != record.expectations)
    {
        return Err(failed.violation.clone().unwrap_or_default());
    }
    if (scenario.selections)(&run) != record.selected_identities {
        return Err("wrong-version".into());
    }
    if run != record.run
        || expectations != record.expectations
        || effect_prefixes(&run) != record.effect_prefixes
    {
        return Err("observation-changed".into());
    }
    Ok(())
}

/// Deliberate evidence mutations that must fail verification for their intended reasons.
fn controls(session: &Session, scenarios: &[ScenarioRecord]) -> Result<Vec<LiveControl>> {
    let files = DirectoryFiles(&session.root);
    let mut controls = Vec::new();
    let held = scenarios
        .iter()
        .find(|record| record.scenario == "held-root-and-new-root");
    let saved = scenarios
        .iter()
        .find(|record| record.scenario == "saved-callables-and-retention");
    let baseline = scenarios
        .iter()
        .map(|record| verify(record, &files, PROFILE).err())
        .find(Option::is_some)
        .flatten();
    controls.push(LiveControl {
        name: "unchanged-evidence",
        purpose: "The retained evidence of every scenario verifies before any mutation.",
        expected_reason: "none",
        observed_reason: baseline.clone(),
        passed: baseline.is_none(),
    });
    let stdout = |record: &ScenarioRecord| {
        record
            .provenance
            .iter()
            .find(|provenance| provenance.role == "live-stdout")
            .map(|provenance| provenance.artifact.clone())
    };
    // A wrong version: the held root claims that it kept leaf_b version 0, with refreshed digests.
    let wrong_version = held.and_then(|record| {
        let artifact = stdout(record)?;
        let text = String::from_utf8(files.read(&artifact.path).ok()?).ok()?;
        let changed = text.replacen("held=1100201", "held=1100101", 1);
        (changed != text).then(|| refreshed(record, &artifact, changed.into_bytes()))
    });
    controls.push(mutation_control(
        "wrong-version",
        "A held root that reports leaf_b version 0 after the edit violates the per-call selection that the profile declares.",
        "wrong-version",
        wrong_version,
        &files,
    ));
    // Stale evidence: one retained byte changes and the recorded digest stays.
    let stale = held.and_then(|record| {
        let artifact = stdout(record)?;
        let mut bytes = files.read(&artifact.path).ok()?;
        let last = bytes.last_mut()?;
        *last ^= 1;
        Some((record.clone(), BTreeMap::from([(artifact.path, bytes)])))
    });
    controls.push(mutation_control(
        "stale-evidence",
        "A changed raw stream with its old digest is stale evidence.",
        "stale-evidence",
        stale,
        &files,
    ));
    // Premature retirement: the saved closure traps after later edits, with refreshed digests.
    let retirement = saved.and_then(|record| {
        let artifact = stdout(record)?;
        let text = String::from_utf8(files.read(&artifact.path).ok()?).ok()?;
        let last = text.rfind("CLRELAX saved-callables ")?;
        let end = text[last..].find('\n')? + last + 1;
        let tail = text[end..].replacen("  test live::root ok", "  test live::root PANICKED", 1);
        let changed = format!("{}{tail}", &text[..last]);
        Some(refreshed(record, &artifact, changed.into_bytes()))
    });
    controls.push(mutation_control(
        "premature-retirement",
        "A saved closure whose retained code traps after later edits violates the code-only-grows profile.",
        "premature-retirement",
        retirement,
        &files,
    ));
    // Event binding: the record names another digest for the first edit.
    let binding = held.map(|record| {
        let mut record = record.clone();
        if let Some(edit) = record.edits.get_mut(1) {
            edit.artifact.sha256 = host::sha256(b"another edit");
        }
        (record, BTreeMap::new())
    });
    controls.push(mutation_control(
        "event-binding",
        "A changed edit digest invalidates the prior comparison.",
        "event-binding-changed",
        binding,
        &files,
    ));
    let observed = held.and_then(|record| {
        let mut profile = PROFILE.to_vec();
        profile.extend_from_slice(b"\n");
        verify(record, &files, &profile).err()
    });
    controls.push(LiveControl {
        name: "profile",
        purpose: "A changed Relax profile invalidates the prior comparison.",
        expected_reason: "profile-changed",
        passed: observed.as_deref() == Some("profile-changed"),
        observed_reason: observed,
    });
    Ok(controls)
}

/// Replace one retained stream and refresh its digests, so only the derivation can object.
fn refreshed(
    record: &ScenarioRecord,
    artifact: &Artifact,
    bytes: Vec<u8>,
) -> (ScenarioRecord, BTreeMap<String, Vec<u8>>) {
    let mut record = record.clone();
    for provenance in &mut record.provenance {
        if provenance.artifact.path == artifact.path {
            provenance.artifact.sha256 = host::sha256(&bytes);
            provenance.artifact.bytes = bytes.len() as u64;
        }
    }
    (record, BTreeMap::from([(artifact.path.clone(), bytes)]))
}

fn mutation_control(
    name: &'static str,
    purpose: &'static str,
    expected_reason: &'static str,
    mutation: Option<(ScenarioRecord, BTreeMap<String, Vec<u8>>)>,
    files: &dyn Files,
) -> LiveControl {
    let observed = mutation.and_then(|(record, replaced)| {
        let overlay = Overlay {
            base: files,
            replaced,
        };
        verify(&record, &overlay, PROFILE).err()
    });
    LiveControl {
        name,
        purpose,
        expected_reason,
        passed: observed.as_deref() == Some(expected_reason),
        observed_reason: observed,
    }
}

/// Format a time as an RFC 3339 UTC timestamp with milliseconds.
pub(crate) fn rfc3339(time: SystemTime) -> String {
    let duration = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = duration.as_secs();
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60,
        duration.subsec_millis()
    )
}

#[cfg(test)]
mod tests;
