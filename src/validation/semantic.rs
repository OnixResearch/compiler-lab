//! Search for concrete inputs that execute each program location.
//!
//! One command either runs a fresh budgeted search or replays a retained one.
//! A witness suite is minimized and stays reviewable: each row states one
//! input pair, its reference result, and the locations it established.
//! Unreachability stays unproven because this profile pins no checker for it.

use super::{CommonOptions, Outcome, Session, hash_file};
use crate::case::Case;
use crate::semantic_trace;
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

const SCHEMA: u32 = 1;
const TRUST: &str = "The reference evaluator ran every retained input and recorded the program locations that it reached. A location without a witness stays unresolved. This is not a proof of unreachability, and it is not a Lean or HOL kernel proof.";

#[derive(Args, Debug, Clone)]
pub struct Options {
    #[command(flatten)]
    pub common: CommonOptions,
    /// Case program to search. Omit with --replay.
    #[arg(long, conflicts_with = "replay")]
    pub case: Option<PathBuf>,
    /// Witness-search evaluation budget.
    #[arg(long, default_value_t = 512, value_parser = clap::value_parser!(u32).range(1..=100_000))]
    pub max_evaluations: u32,
    /// Refuse a case whose file digest differs from this value.
    #[arg(long)]
    pub expect_case_sha256: Option<String>,
    /// Replay a retained search and its copied case program.
    #[arg(long)]
    pub replay: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Request {
    schema: u32,
    profile: String,
    strategies: String,
    evaluator: String,
    budget: u32,
    seed: u64,
    case_sha256: String,
    case_blake3: String,
    trust_boundary: String,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    profile: &'static str,
    strategies: &'static str,
    evaluator: String,
    case_sha256: String,
    case_blake3: String,
    budget: u32,
    evaluations: u32,
    targets: usize,
    exercised: usize,
    unresolved: usize,
    unreachable: usize,
    unreachable_evidence: &'static str,
    witnesses: usize,
    termination: String,
    replay_of: Option<PathBuf>,
    outcome: Outcome,
    detail: String,
    trust_boundary: &'static str,
}

fn read_case(path: &Path) -> Result<(Case, String)> {
    ensure!(
        path.is_file(),
        "The case program is not a file at {}",
        path.display()
    );
    let bytes = fs::read(path).with_context(|| format!("Read {}", path.display()))?;
    let case: Case = serde_json::from_slice(&bytes)
        .with_context(|| format!("Decode the case program at {}", path.display()))?;
    case.validate()
        .with_context(|| format!("Validate the case program at {}", path.display()))?;
    Ok((case, hash_file(path)?))
}

fn request_for(case: &Case, digest: &str, budget: u32) -> Result<Request> {
    Ok(Request {
        schema: SCHEMA,
        profile: semantic_trace::PROFILE.to_owned(),
        strategies: semantic_trace::STRATEGIES.to_owned(),
        evaluator: semantic_trace::evaluator_identity(),
        budget,
        seed: case.seed,
        case_sha256: digest.to_owned(),
        case_blake3: semantic_trace::case_digest(case)?,
        trust_boundary: TRUST.to_owned(),
    })
}

/// A count of one location reads in the singular.
fn coverage_detail(targets: usize, unresolved: usize, evaluations: u32) -> String {
    if unresolved == 0 {
        let noun = if targets == 1 {
            "location"
        } else {
            "locations"
        };
        format!("The retained suite executed all {targets} program {noun}.")
    } else {
        let (noun, verb) = if unresolved == 1 {
            ("location", "stays")
        } else {
            ("locations", "stay")
        };
        let trials = if evaluations == 1 {
            "evaluation"
        } else {
            "evaluations"
        };
        format!("{unresolved} program {noun} {verb} unresolved after {evaluations} {trials}.")
    }
}

fn report_for(
    session: &mut Session,
    request: &Request,
    search: &semantic_trace::Search,
    replay_of: Option<PathBuf>,
) -> Result<bool> {
    let unresolved = search.unresolved.clone();
    let outcome = semantic_outcome(unresolved.len());
    let detail = coverage_detail(search.targets.len(), unresolved.len(), search.evaluations);
    let report = Report {
        schema: SCHEMA,
        profile: semantic_trace::PROFILE,
        strategies: semantic_trace::STRATEGIES,
        evaluator: request.evaluator.clone(),
        case_sha256: request.case_sha256.clone(),
        case_blake3: request.case_blake3.clone(),
        budget: search.budget,
        evaluations: search.evaluations,
        targets: search.targets.len(),
        exercised: search.exercised.len(),
        unresolved: unresolved.len(),
        unreachable: search.unreachable.len(),
        unreachable_evidence: "No supported checker supplied unreachability evidence",
        witnesses: search.witnesses.len(),
        termination: search.termination.clone(),
        replay_of,
        outcome,
        detail,
        trust_boundary: TRUST,
    };
    session.write("request.json", request)?;
    session.write("semantic.json", search)?;
    session.write(
        "witnesses.json",
        &json!({
            "profile": semantic_trace::PROFILE,
            "case_blake3": request.case_blake3,
            "witnesses": search.witnesses,
            "unresolved": unresolved,
        }),
    )?;
    session.finish(&report, outcome == Outcome::Pass)
}

/// A search that leaves an unresolved location stays unverified.
fn semantic_outcome(unresolved: usize) -> Outcome {
    if unresolved == 0 {
        Outcome::Pass
    } else {
        Outcome::Unverified
    }
}

/// An unresolved location keeps the outcome unverified, and a full search passes.
#[test]
fn an_unresolved_location_stays_unverified() {
    assert_eq!(semantic_outcome(0), Outcome::Pass);
    assert_eq!(semantic_outcome(3), Outcome::Unverified);
}

/// The retained witness record must match the fresh search.
fn ensure_witness_record(replay: &std::path::Path, search: &semantic_trace::Search) -> Result<()> {
    let path = replay.join("witnesses.json");
    if !path.is_file() {
        return Ok(());
    }
    let retained: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)
        .with_context(|| format!("Decode {}", path.display()))?;
    let fresh = serde_json::json!({
        "profile": semantic_trace::PROFILE,
        "case_blake3": search.case_blake3,
        "witnesses": search.witnesses,
        "unresolved": search.unresolved,
    });
    ensure!(
        retained == fresh,
        "The retained witness record differs from a fresh search at {}",
        witness_difference(&retained, &fresh)
    );
    Ok(())
}

/// The first witness entry or field that differs from a fresh search.
fn witness_difference(retained: &serde_json::Value, fresh: &serde_json::Value) -> String {
    let retained_witnesses = retained.get("witnesses").and_then(serde_json::Value::as_array);
    let fresh_witnesses = fresh.get("witnesses").and_then(serde_json::Value::as_array);
    if let (Some(retained), Some(fresh)) = (retained_witnesses, fresh_witnesses)
        && let Some(index) =
            (0..retained.len().max(fresh.len())).find(|index| retained.get(*index) != fresh.get(*index))
    {
        return format!("witnesses[{index}]");
    }
    for key in ["profile", "case_blake3", "unresolved"] {
        if retained.get(key) != fresh.get(key) {
            return key.to_owned();
        }
    }
    "the record".to_owned()
}

pub fn run(options: Options) -> Result<bool> {
    let mut session = options.common.session()?;
    if let Some(replay) = &options.replay {
        let search_path = replay.join("semantic.json");
        let search: semantic_trace::Search = serde_json::from_slice(
            &fs::read(&search_path).with_context(|| {
                format!("Cannot read the retained search {}", search_path.display())
            })?,
        )
        .with_context(|| format!("Cannot decode the retained search {}", search_path.display()))?;
        let case_path = replay.join("case.json");
        let (case, digest) = read_case(&case_path)?;
        // A guided corpus bundle retains no request record, so its case and
        // search identity fields carry the whole check.
        let request_path = replay.join("request.json");
        let request = if request_path.is_file() {
            let request: Request = serde_json::from_slice(&fs::read(&request_path)?)
                .with_context(|| format!("Decode {}", request_path.display()))?;
            ensure!(
                request.schema == SCHEMA,
                "The retained semantic request holds schema {}, not {SCHEMA}",
                request.schema
            );
            ensure!(
                digest == request.case_sha256,
                "The retained case program holds {}, not {}",
                digest,
                request.case_sha256
            );
            ensure!(
                request == request_for(&case, &digest, request.budget)?,
                "The retained semantic request differs from a fresh one"
            );
            request
        } else {
            request_for(&case, &digest, search.budget)?
        };
        semantic_trace::verify(&case, &search)
            .context("The retained semantic search differs from a fresh search")?;
        ensure_witness_record(replay, &search)?;
        return report_for(&mut session, &request, &search, Some(replay.clone()));
    }
    let case_path = options.case.as_ref().context("Supply --case or --replay")?;
    let (case, digest) = read_case(case_path)?;
    if let Some(expected) = &options.expect_case_sha256 {
        ensure!(
            &digest == expected,
            "The case program digest differs from {expected}"
        );
    }
    let request = request_for(&case, &digest, options.max_evaluations)?;
    fs::copy(case_path, session.root.join("case.json"))?;
    let search = semantic_trace::search(&case, options.max_evaluations, case.seed)?;
    report_for(&mut session, &request, &search, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case::SCHEMA as CASE_SCHEMA;
    use crate::evaluator::Condition;
    use crate::evaluator::Step;
    use crate::integer::Op;

    /// A wrong schema refusal names the case path.
    #[test]
    fn a_schema_refusal_names_the_case_path() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("wrong-schema.json");
        let mut value = serde_json::to_value(branch_case())?;
        value["schema"] = serde_json::json!(99);
        fs::write(&path, serde_json::to_vec(&value)?)?;
        let error = read_case(&path).unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("Validate the case program at"), "{text}");
        assert!(text.contains("wrong-schema.json"), "{text}");
        assert!(text.contains("unsupported case schema 99"), "{text}");
        Ok(())
    }

    fn branch_case() -> Case {
        Case {
            buffers: None,
            contract: None,
            schema: CASE_SCHEMA,
            seed: 5,
            inputs: vec![[0, 0]],
            steps: vec![
                Step::Branch {
                    condition: Condition::Equal,
                    pivot: 3,
                    then_op: Op::Add,
                    else_op: Op::Xor,
                    immediate: 1,
                },
                Step::Scalar {
                    op: Op::Mul,
                    immediate: 7,
                },
            ],
        }
    }

    /// A count of one location reads in the singular.
    #[test]
    fn a_coverage_count_matches_its_noun() {
        assert_eq!(
            coverage_detail(1, 0, 198),
            "The retained suite executed all 1 program location."
        );
        assert_eq!(
            coverage_detail(4, 0, 198),
            "The retained suite executed all 4 program locations."
        );
        assert_eq!(
            coverage_detail(4, 1, 198),
            "1 program location stays unresolved after 198 evaluations."
        );
        assert_eq!(
            coverage_detail(4, 3, 198),
            "3 program locations stay unresolved after 198 evaluations."
        );
        assert_eq!(
            coverage_detail(2, 65, 1),
            "65 program locations stay unresolved after 1 evaluation."
        );
    }

    #[test]
    fn a_search_reports_both_branch_arms_and_no_unreachable_targets() {
        let case = branch_case();
        let search = semantic_trace::search(&case, 256, case.seed).unwrap();
        assert_eq!(search.targets.len(), 2, "{:?}", search.targets);
        assert!(search.unresolved.is_empty(), "{:?}", search.unresolved);
        assert!(search.unreachable.is_empty());
        assert!(!search.witnesses.is_empty());
    }

    /// A redirected witness record blocks replay.
    #[test]
    fn a_redirected_witness_record_blocks_replay() {
        let case = branch_case();
        let search = semantic_trace::search(&case, 256, case.seed).unwrap();
        let work = tempfile::tempdir().unwrap();
        let clean = serde_json::json!({
            "profile": semantic_trace::PROFILE,
            "case_blake3": search.case_blake3,
            "witnesses": search.witnesses,
            "unresolved": search.unresolved,
        });
        std::fs::write(
            work.path().join("witnesses.json"),
            serde_json::to_vec(&clean).unwrap(),
        )
        .unwrap();
        assert!(ensure_witness_record(work.path(), &search).is_ok());
        let mut tampered = clean.clone();
        tampered["witnesses"][0]["result"] = serde_json::json!(12345);
        std::fs::write(
            work.path().join("witnesses.json"),
            serde_json::to_vec(&tampered).unwrap(),
        )
        .unwrap();
        let error = ensure_witness_record(work.path(), &search).unwrap_err();
        assert!(format!("{error:#}").contains("The retained witness record differs"));
    }

    #[test]
    fn a_tampered_case_digest_blocks_replay() {
        let case = branch_case();
        let digest = semantic_trace::case_digest(&case).unwrap();
        let request = request_for(&case, "0f", 64).unwrap();
        let mut changed = case.clone();
        changed.steps.pop();
        assert_ne!(digest, semantic_trace::case_digest(&changed).unwrap());
        assert_ne!(
            request,
            request_for(&changed, &digest, 64).unwrap(),
            "a case change must alter the request"
        );
    }
}
