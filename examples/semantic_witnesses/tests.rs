use super::*;
use compiler_lab::case::{Buffers, generate_observed};
use compiler_lab::evaluator::Step;
use compiler_lab::integer::Op;
use serde_json::Value;
use tempfile::tempdir;

fn wrong_arm_case() -> Case {
    serde_json::from_str(include_str!("../../validation/semantic_witnesses/wrong-arm.json")).unwrap()
}

fn config(lanes: &[Lane], row_limit: usize) -> Config {
    Config {
        search_budget: 512,
        row_limit,
        timeout_ms: TIMEOUT_MS,
        capture_bytes: CAPTURE_BYTES,
        backends: lanes.iter().map(|&lane| Backend::new(lane, "rustc", "cc")).collect(),
    }
}

#[test]
fn guided_seed_one_keeps_the_saved_branch_pair_in_the_baseline() -> Result<()> {
    let parent = generate_observed(1, 24);
    let pair = [65, 12297829382473034410];
    let target = Target::BranchTaken { step: 5 };
    assert_eq!(parent.inputs.len(), MAX_INPUTS);
    assert!(parent.inputs.contains(&pair));
    assert!(semantic_trace::trace(&parent, pair)?.events.iter().any(|event| event.target == target));
    let (bundle, _) = prepare(parent.clone(), config(&[Lane::RustcO3], 1))?;
    let record = bundle.record;
    assert_eq!(record.parent, parent);
    assert_eq!(record.coverage.baseline_evaluations, MAX_INPUTS);
    assert!(record.coverage.baseline_targets.contains(&target));
    assert!(!record.coverage.unresolved.contains(&target));
    assert!(record.coverage.witnesses.iter().all(|witness| !witness.gains.contains(&target)));
    assert!(record.coverage.evaluated_candidates.iter().all(|input| !parent.inputs.contains(input)));
    Ok(())
}

#[test]
fn duplicate_saved_rows_count_as_baseline_but_duplicates_do_not_spend_search_budget() -> Result<()> {
    let mut parent = wrong_arm_case();
    parent.inputs.push([0, 0]);
    let fresh = [0, 1 << 63 | 1];
    let coverage = search::run(&parent, 1, [[0, 0], fresh, fresh, [2, 2]])?;
    assert_eq!(coverage.baseline_evaluations, 2);
    assert_eq!(coverage.search_evaluations, 1);
    assert_eq!(coverage.evaluated_candidates, [fresh]);
    assert_eq!(coverage.duplicate_candidates, 2);
    assert!(coverage.search_budget_exhausted);
    assert_eq!(coverage.witnesses.len(), 1);
    assert_eq!(coverage.witnesses[0].gains, [Target::BranchTaken { step: 0 }]);
    assert!(coverage.unresolved.is_empty());
    Ok(())
}

#[test]
fn cap_keeps_the_parent_and_records_the_omitted_model_witness() -> Result<()> {
    let mut parent = wrong_arm_case();
    parent.inputs = vec![[0, 0]; MAX_INPUTS];
    parent.steps = vec![Step::Switch { cases: vec![(1, Op::Add, 11), (2, Op::Sub, 12)], default: (Op::Add, 13) }];
    let (bundle, sources) = prepare(parent.clone(), config(&[Lane::RustcO3], 1))?;
    assert_eq!(bundle.record.parent, parent);
    let batch = bundle.record.batch.as_ref().unwrap();
    assert_eq!(batch.case.inputs, [[1, 0]]);
    assert_eq!(batch.case.steps, parent.steps);
    assert_eq!(bundle.record.coverage.witnesses.len(), 2);
    assert_eq!(bundle.record.coverage.witnesses[1].input, [2, 0]);
    assert_eq!(replay_sources(&bundle)?, sources);
    Ok(())
}

#[test]
fn zero_execution_budget_keeps_model_evidence_but_does_not_start_a_backend() -> Result<()> {
    let mut config = config(&[Lane::RustcO3], 0);
    config.backends = vec![Backend::new(Lane::RustcO3, "/no-such-semantic-witness-compiler", "cc")];
    let (bundle, sources) = prepare(wrong_arm_case(), config)?;
    assert!(bundle.record.batch.is_none());
    assert_eq!(bundle.record.coverage.witnesses.len(), 1);
    let work = tempdir()?;
    let out = work.path().join("out");
    let execution = execute(&bundle, &sources, &out, false)?;
    assert_eq!(execution[0].outcome, Outcome::NoSelectedRows);
    assert!(execution[0].observed_words.is_none());
    let report: Value = serde_json::from_slice(&fs::read(out.join("backend.json"))?)?;
    assert_eq!(report["selected_rows"], 0);
    assert_eq!(report["untested"].as_array().unwrap().len(), 1);
    assert!(!out.join("rustc-o3").exists());
    Ok(())
}

#[test]
fn unavailable_backend_does_not_claim_agreement() -> Result<()> {
    let work = tempdir()?;
    let absent = work.path().join("absent-rustc");
    let mut config = config(&[Lane::RustcO3], 1);
    config.backends = vec![Backend::new(Lane::RustcO3, absent.to_str().unwrap(), "cc")];
    let (bundle, sources) = prepare(wrong_arm_case(), config)?;
    let evidence = execute(&bundle, &sources, &work.path().join("out"), false)?;
    assert_eq!(evidence[0].outcome, Outcome::Unavailable);
    assert!(evidence[0].observed_words.is_none());
    Ok(())
}

#[test]
fn wrong_arm_agrees_on_the_parent_and_replays_the_exact_child_mismatch() -> Result<()> {
    let parent = wrong_arm_case();
    let work = tempdir()?;
    let (bundle, sources) = prepare(parent.clone(), config(&[Lane::RustcO3, Lane::WrongArm], 1))?;
    let batch = bundle.record.batch.as_ref().unwrap();
    assert_eq!(batch.wrong_arm, Some(Target::BranchTaken { step: 0 }));
    let control = &bundle.record.config.backends[1];
    let parent_source = control.source(&parent, batch.wrong_arm.as_ref())?;
    let parent_evidence = backend::execute(work.path(), control, Some((&parent, &parent.expected(), &parent_source)), TIMEOUT_MS, CAPTURE_BYTES)?;
    assert_eq!(parent_evidence.outcome, Outcome::Agreement);
    let out = work.path().join("out");
    let first = execute(&bundle, &sources, &out, false)?;
    assert_eq!(first[0].outcome, Outcome::Agreement);
    assert_eq!(first[1].outcome, Outcome::Mismatch);
    assert_eq!(first[1].differences.len(), 1);
    let diff = &first[1].differences[0];
    assert_eq!((diff.row, diff.word, diff.input), (0, 0, batch.case.inputs[0]));
    assert_eq!(diff.expected, batch.expected_words[0]);
    assert_eq!(diff.observed, first[1].observed_words.as_ref().unwrap()[0]);
    let retained: Bundle = serde_json::from_slice(&fs::read(out.join("bundle.json"))?)?;
    let second = execute(&retained, &replay_sources(&retained)?, &work.path().join("fresh"), true)?;
    assert_eq!(second[1].outcome, Outcome::Mismatch);
    assert_eq!(first[1].observed_words, second[1].observed_words);
    assert_eq!(first[1].differences, second[1].differences);
    Ok(())
}

#[test]
fn buffer_only_control_preserves_the_return_but_changes_a_buffer_word() -> Result<()> {
    let mut parent = wrong_arm_case();
    parent.schema = 2;
    parent.buffers = Some(Buffers { input: vec![3], output_len: 2 });
    parent.steps.push(Step::Store { index: 0 });
    let work = tempdir()?;
    let (bundle, sources) = prepare(parent.clone(), config(&[Lane::CcO2, Lane::BufferOnly], 1))?;
    let batch = bundle.record.batch.as_ref().unwrap();
    assert_eq!(batch.case.buffers, parent.buffers);
    assert_eq!(batch.case.observation(), parent.observation());
    let evidence = execute(&bundle, &sources, &work.path().join("out"), false)?;
    assert_eq!(evidence[0].outcome, Outcome::Agreement);
    assert_eq!(evidence[1].outcome, Outcome::Mismatch);
    let observed = evidence[1].observed_words.as_ref().unwrap();
    assert_eq!(observed[0], batch.expected_words[0]);
    assert_eq!(observed[2], batch.expected_words[2]);
    assert_eq!(evidence[1].differences.len(), 1);
    let diff = &evidence[1].differences[0];
    assert_eq!((diff.row, diff.word, diff.input), (0, 1, batch.case.inputs[0]));
    assert_eq!(diff.expected, batch.expected_words[1]);
    assert_eq!(diff.observed, observed[1]);
    Ok(())
}

#[test]
fn replay_refuses_changes_to_the_bound_config_parent_or_child() -> Result<()> {
    let (mut bundle, _) = prepare(wrong_arm_case(), config(&[Lane::RustcO3], 1))?;
    bundle.record.config.row_limit = 2;
    assert!(replay_sources(&bundle).is_err());
    bundle.record.config.row_limit = 1;
    bundle.record.parent.inputs[0] = [3, 3];
    assert!(replay_sources(&bundle).is_err());
    bundle.record.parent.inputs[0] = [0, 0];
    bundle.record.batch.as_mut().unwrap().case.inputs[0] = [4, 4];
    assert!(replay_sources(&bundle).is_err());
    Ok(())
}

#[test]
fn legacy_search_records_keep_the_original_reader_and_replay() -> Result<()> {
    let parent = wrong_arm_case();
    let legacy = semantic_trace::search(&parent, 512, parent.seed)?;
    let retained: semantic_trace::Search = serde_json::from_slice(&serde_json::to_vec(&legacy)?)?;
    assert_eq!(retained.profile, "semantic-trace-v1");
    semantic_trace::verify(&parent, &retained)
}
