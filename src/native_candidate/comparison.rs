//! Frozen-budget feedback and final-only score evaluation.
use super::*;
use crate::dataset::partition::Partition;
use std::fs::OpenOptions;
#[path = "public_witness.rs"]
mod public_witness;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Submission {
    assembly: Vec<u8>,
    assembly_sha256: String,
    metadata: Option<Vec<u8>>,
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    comparison_identity: String,
    submissions: Vec<Submission>,
    feedback_calls: u32,
    finalized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    public_witness_version: Option<u32>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    schema: u32,
    policy: Partition,
    ledger: Ledger,
    feedback: Vec<Case>,
    scored: Option<Vec<Case>>,
    feedback_only: bool,
}

struct Lock(PathBuf);
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn load<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = read_limited(path, 32 * 1024 * 1024)?;
    serde_json::from_slice(&bytes).with_context(|| {
        format!(
            "The comparison record does not decode at {}",
            path.display()
        )
    })
}

fn retain_submission(
    ledger: &mut Ledger,
    submission: Submission,
    budget: u32,
    reuse_final: bool,
) -> Result<usize> {
    if reuse_final
        && let Some(last) = ledger.submissions.last()
        && last.assembly_sha256 == submission.assembly_sha256
        && last.assembly == submission.assembly
        && (submission.metadata.is_none() || last.metadata == submission.metadata)
    {
        return Ok(ledger.submissions.len() - 1);
    }
    ensure!(
        ledger.submissions.len() < budget as usize,
        "The attempt budget is exhausted"
    );
    ledger.submissions.push(submission);
    Ok(ledger.submissions.len() - 1)
}

fn prepare(options: &Options) -> Result<(Snapshot, Lock)> {
    let root = options
        .comparison
        .as_ref()
        .context("The comparison path is absent")?;
    let policy: Partition = load(&root.join("comparison.json"))?;
    let feedback: Vec<Case> = load(&root.join("feedback.json"))?;
    policy.validate_cases(&feedback, false)?;
    let lock_path = root.join("evaluator/session.lock");
    let _file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock_path)
        .context("The comparison is locked. Preserve a stale lock as process-failure evidence")?;
    let _lock = Lock(lock_path);
    let ledger_path = root.join("evaluator/ledger.json");
    let policy_id = policy.identity()?;
    let mut ledger: Ledger = if ledger_path.exists() {
        load(&ledger_path)?
    } else {
        Ledger {
            comparison_identity: policy_id.clone(),
            ..Ledger::default()
        }
    };
    ensure!(
        ledger.comparison_identity == policy_id,
        "The comparison policy differs"
    );
    ensure!(
        !ledger.finalized,
        "The final submission is frozen. Use replay, not another scored check"
    );
    if options.feedback {
        ensure!(
            options.proofs_root.is_none(),
            "Proof admission applies to the final candidate only"
        );
        ensure!(
            ledger.feedback_calls < policy.feedback_budget,
            "The feedback budget is exhausted"
        );
        ensure!(ledger.public_witness_version.is_none_or(|version| version == public_witness::VERSION), "The public witness policy differs");
        ledger.public_witness_version = Some(public_witness::VERSION);
    }
    let assembly = read_limited(
        options
            .assembly
            .as_ref()
            .context("The assembly path is absent")?,
        1024 * 1024,
    )?;
    let metadata = options
        .metadata
        .as_ref()
        .map(|path| read_limited(path, 1024 * 1024))
        .transpose()?;
    let submission = Submission {
        assembly_sha256: digest(&assembly),
        assembly,
        metadata,
    };
    retain_submission(
        &mut ledger,
        submission,
        policy.attempt_budget,
        !options.feedback,
    )?;
    if options.feedback {
        ledger.feedback_calls += 1;
    } else {
        ledger.finalized = true;
    }
    // Freeze selection and count the call before any evaluator execution.
    fs::write(&ledger_path, serde_json::to_vec_pretty(&ledger)?)?;
    let scored = if options.feedback {
        None
    } else {
        let cases: Vec<Case> = load(&root.join("evaluator/scored.json"))?;
        policy.validate_cases(&cases, true)?;
        let public: std::collections::BTreeSet<_> = feedback
            .iter()
            .flat_map(|case| case.inputs.iter().copied())
            .collect();
        ensure!(
            cases
                .iter()
                .all(|case| case.inputs.iter().all(|pair| !public.contains(pair))),
            "The feedback and scored inputs overlap"
        );
        Some(cases)
    };
    let snapshot = Snapshot {
        schema: if options.feedback { 2 } else { 1 },
        policy,
        ledger,
        feedback,
        scored,
        feedback_only: options.feedback,
    };
    Ok((snapshot, _lock))
}

fn evaluate_set(
    options: &Options,
    root: &Path,
    label: &str,
    submission: &Submission,
    cases: &[Case],
    proof: bool,
    deadline: Option<Instant>,
) -> Result<Value> {
    let mut results = Vec::new();
    let source = root.join(format!("{label}-candidate.s"));
    fs::write(&source, &submission.assembly)?;
    let metadata = root.join(format!("{label}-metadata.json"));
    if let Some(bytes) = &submission.metadata {
        fs::write(&metadata, bytes)?;
    }
    for (index, case) in cases.iter().enumerate() {
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            results.push(json!({"outcome": "timeout", "agreement": false}));
            break;
        }
        let input = root.join(format!("{label}-{index}-input.json"));
        fs::write(&input, serde_json::to_vec_pretty(case)?)?;
        let mut child = options.clone();
        child.common.out = root.join(format!("{label}-{index}"));
        child.case = Some(input);
        child.assembly = Some(source.clone());
        child.replay = None;
        child.comparison = None;
        child.feedback = false;
        child.metadata = submission.metadata.as_ref().map(|_| metadata.clone());
        if let Some(previous) = &options.replay {
            let bundle = previous.join(format!("{label}-{index}"));
            ensure!(
                file_digest(&bundle.join("candidate.s"))? == submission.assembly_sha256,
                "The replay source differs from the retained submission"
            );
            let previous_case = read_case(&bundle.join("case.json"))?;
            ensure!(
                serde_json::to_vec(&previous_case)? == serde_json::to_vec(case)?,
                "The replay inputs differ from the retained partition"
            );
            child.case = None;
            child.assembly = None;
            child.metadata = None;
            child.replay = Some(bundle);
        }
        if !proof {
            child.proofs_root = None;
        }
        run_single_bound(child.clone(), None, None, deadline)?;
        let report: Value = load(&child.common.out.join("report.json"))?;
        results.push(
            json!({"bundle": format!("{label}-{index}"), "outcome": report["outcome"],
            "agreement": report["agreement"], "proof": report["proof"],
            "comparisons": report.get("comparisons").cloned().unwrap_or(json!([]))}),
        );
    }
    let agreement = results.iter().all(|result| result["agreement"] == true);
    let pass = results.iter().all(|result| result["outcome"] == "pass");
    Ok(
        json!({"outcome": if pass { "pass" } else { "failure" }, "agreement": agreement, "results": results}),
    )
}

pub(super) fn run(options: Options) -> Result<bool> {
    let session = options.common.session()?;
    let deadline = Instant::now() + public_witness::DEADLINE;
    let (snapshot, _feedback_lock): (Snapshot, Option<Lock>) = if let Some(root) = &options.replay {
        (load(&root.join("comparison-run.json"))?, None)
    } else {
        let (snapshot, lock) = prepare(&options)?;
        let feedback = snapshot.feedback_only.then_some(lock);
        (snapshot, feedback)
    };
    ensure!(
        snapshot.schema == 1 || (snapshot.schema == 2 && snapshot.feedback_only),
        "The comparison snapshot schema differs"
    );
    ensure!(
        snapshot.policy.identity()? == snapshot.ledger.comparison_identity,
        "The retained policy identity differs"
    );
    snapshot.policy.validate_cases(&snapshot.feedback, false)?;
    ensure!(
        !snapshot.ledger.submissions.is_empty(),
        "The retained submissions are absent"
    );
    ensure!(
        snapshot.ledger.submissions.len() <= snapshot.policy.attempt_budget as usize,
        "The retained attempt budget differs"
    );
    ensure!(
        snapshot.ledger.feedback_calls <= snapshot.policy.feedback_budget,
        "The retained feedback budget differs"
    );
    ensure!(
        snapshot.feedback_only == snapshot.scored.is_none(),
        "The retained evaluation stage differs"
    );
    for (index, submission) in snapshot.ledger.submissions.iter().enumerate() {
        ensure!(
            digest(&submission.assembly) == submission.assembly_sha256,
            "The retained assembly identity differs"
        );
        fs::write(
            session.root.join(format!("submission-{}.s", index + 1)),
            &submission.assembly,
        )?;
    }
    session.write("comparison-run.json", &snapshot)?;
    session.write("acceptance-profile.json", &snapshot.policy)?;
    let first = &snapshot.ledger.submissions[0];
    let final_candidate = snapshot
        .ledger
        .submissions
        .last()
        .context("The final candidate is absent")?;
    let feedback = evaluate_set(
        &options,
        &session.root,
        "feedback",
        final_candidate,
        &snapshot.feedback,
        false,
        (snapshot.schema == 2).then_some(deadline),
    )?;
    if snapshot.schema == 2 {
        public_witness::finish(&options, &session, &snapshot, deadline)?;
    }
    let mut report = json!({"schema": 1, "kind": "native_candidate_comparison",
        "comparison_identity": snapshot.ledger.comparison_identity,
        "feedback_identity": snapshot.policy.feedback_identity, "scored_identity": snapshot.policy.scored_identity,
        "attempt_budget": snapshot.policy.attempt_budget, "attempts": snapshot.ledger.submissions.len(),
        "feedback_budget": snapshot.policy.feedback_budget, "feedback_calls": snapshot.ledger.feedback_calls,
        "feedback_set": feedback, "first_attempt": {"outcome": "not_scored"},
        "scored_set": {"outcome": "not_scored"}, "selection": snapshot.policy.selection,
        "final_submission": snapshot.ledger.submissions.len(), "replay": options.replay,
        "proof_admission": if snapshot.feedback_only { "not_requested_on_feedback" } else { "final_candidate_only" }});
    if let Some(scored) = &snapshot.scored {
        snapshot.policy.validate_cases(scored, true)?;
        if snapshot.ledger.submissions.len() > 1 {
            report["first_attempt"] =
                evaluate_set(&options, &session.root, "first-score", first, scored, false, None)?;
        }
        // Freeze the final submission before either score. Neither result can select a replacement.
        report["scored_set"] = evaluate_set(
            &options,
            &session.root,
            "final-score",
            final_candidate,
            scored,
            true,
            None,
        )?;
        if snapshot.ledger.submissions.len() == 1 {
            report["first_attempt"] = report["scored_set"].clone();
        }
    }
    let passed = if snapshot.feedback_only {
        report["feedback_set"]["outcome"] == "pass"
    } else {
        report["scored_set"]["outcome"] == "pass"
    };
    report["outcome"] = json!(if passed { "pass" } else { "failure" });
    session.finish(&report, passed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_feedback_submission_consumes_an_attempt_but_final_can_reuse_the_last() {
        let mut ledger = Ledger::default();
        let first = Submission {
            assembly: vec![1],
            assembly_sha256: digest(&[1]),
            metadata: None,
        };
        assert_eq!(
            retain_submission(&mut ledger, first.clone(), 2, false).unwrap(),
            0
        );
        assert_eq!(
            retain_submission(&mut ledger, first.clone(), 2, false).unwrap(),
            1
        );
        assert_eq!(
            retain_submission(&mut ledger, first.clone(), 2, true).unwrap(),
            1
        );
        assert!(retain_submission(&mut ledger, first, 2, false).is_err());
        assert_eq!(ledger.submissions.len(), 2);
    }
}
