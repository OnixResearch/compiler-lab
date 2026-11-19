//! Versioned semantic traces and deterministic input-witness search.
//!
//! The trace records which program locations the reference evaluator
//! actually executed for concrete inputs.
//! It is separate from compiler-region coverage: a matched branch or loop
//! says that syntax occurs, and only an executed trace says that a path ran.
//! Unreachability needs retained checker evidence, which this profile lacks.

use crate::case::Case;
use crate::evaluator::{Condition, Step};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

pub const PROFILE: &str = "semantic-trace-v1";
pub const SCHEMA: u32 = 1;
pub const STRATEGIES: &str =
    "Boundary enumeration, then targeted mutations for loop residues. No solver-backed search.";

/// One program location whose execution the trace can observe.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Target {
    BranchTaken { step: usize },
    BranchFallthrough { step: usize },
    SwitchArm { step: usize, arm: usize },
    SwitchDefault { step: usize },
    LoopIteration { step: usize, iterations: u64 },
    Load { step: usize, index: usize },
    Store { step: usize, index: usize },
    StoreOverwrite { step: usize, index: usize },
}

impl Target {
    /// Stable reviewable label for one target.
    pub fn label(&self) -> String {
        match self {
            Self::BranchTaken { step } => format!("step {step}: branch taken"),
            Self::BranchFallthrough { step } => format!("step {step}: branch fallthrough"),
            Self::SwitchArm { step, arm } => format!("step {step}: switch arm {arm}"),
            Self::SwitchDefault { step } => format!("step {step}: switch default"),
            Self::LoopIteration { step, iterations } => {
                format!("step {step}: loop iterations {iterations}")
            }
            Self::Load { step, index } => format!("step {step}: load buffer {index}"),
            Self::Store { step, index } => format!("step {step}: store buffer {index}"),
            Self::StoreOverwrite { step, index } => {
                format!("step {step}: store buffer {index} overwrites")
            }
        }
    }
}

/// One observed execution event for one program location.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub target: Target,
    /// Buffer contents at this access, when the access reads or writes one.
    pub buffer: Option<Vec<u64>>,
}

/// Execute one case and record every observed program location.
pub fn trace(case: &Case, input: [u64; 2]) -> Result<Trace> {
    let [x, y] = input;
    let mut x = x;
    let mut events = Vec::new();
    let buffers = case.buffers.as_ref();
    let mut output = vec![0_u64; buffers.map_or(0, |buffers| buffers.output_len)];
    let mut stores = vec![false; output.len()];
    for (step, instruction) in case.steps.iter().enumerate() {
        match *instruction {
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
            } => {
                let rhs = y ^ pivot;
                let take_then = match condition {
                    Condition::Equal => x == rhs,
                    Condition::UnsignedLess => x < rhs,
                    Condition::SignedLess => (x as i64) < (rhs as i64),
                };
                events.push(Event {
                    target: if take_then {
                        Target::BranchTaken { step }
                    } else {
                        Target::BranchFallthrough { step }
                    },
                    buffer: None,
                });
                x = crate::integer::apply(
                    if take_then { then_op } else { else_op },
                    x,
                    y ^ immediate,
                );
            }
            Step::Switch { ref cases, default } => {
                let mut selected = None;
                for (arm, &(value, op, immediate)) in cases.iter().enumerate() {
                    if value == x {
                        selected = Some((arm, op, immediate));
                        break;
                    }
                }
                match selected {
                    Some((arm, op, immediate)) => {
                        events.push(Event {
                            target: Target::SwitchArm { step, arm },
                            buffer: None,
                        });
                        x = crate::integer::apply(op, x, y ^ immediate);
                    }
                    None => {
                        events.push(Event {
                            target: Target::SwitchDefault { step },
                            buffer: None,
                        });
                        x = crate::integer::apply(default.0, x, y ^ default.1);
                    }
                }
            }
            Step::Loop {
                limit,
                op,
                immediate,
            } => {
                let count = y % (u64::from(limit) + 1);
                for iterations in 0..=count {
                    events.push(Event {
                        target: Target::LoopIteration { step, iterations },
                        buffer: None,
                    });
                }
                for index in 0..count {
                    x = crate::integer::apply(op, x, y ^ immediate ^ index);
                }
            }
            Step::Load { index } => {
                let buffers = buffers.context("A load needs buffer input")?;
                ensure!(
                    index < buffers.input.len(),
                    "A load index is outside the buffer"
                );
                events.push(Event {
                    target: Target::Load { step, index },
                    buffer: Some(buffers.input.clone()),
                });
                x = buffers.input[index];
            }
            Step::Store { index } => {
                let buffers = case
                    .buffers
                    .as_ref()
                    .context("A store needs buffer output")?;
                ensure!(
                    index < buffers.output_len,
                    "A store index is outside the output"
                );
                events.push(Event {
                    target: Target::Store { step, index },
                    buffer: Some(output.clone()),
                });
                if stores[index] {
                    events.push(Event {
                        target: Target::StoreOverwrite { step, index },
                        buffer: Some(output.clone()),
                    });
                }
                stores[index] = true;
                output[index] = x;
            }
            Step::Scalar { op, immediate } => {
                x = crate::integer::apply(op, x, y ^ immediate);
            }
        }
    }
    let result = x ^ y.rotate_left(17);
    let expected = expected_for(case, input)?;
    ensure!(
        result == expected,
        "The trace result differs from the reference evaluator"
    );
    Ok(Trace {
        input,
        result,
        events,
    })
}

/// The observed execution of one concrete input row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trace {
    pub input: [u64; 2],
    pub result: u64,
    pub events: Vec<Event>,
}

/// The reference result for one concrete input row.
fn expected_for(case: &Case, [x, y]: [u64; 2]) -> Result<u64> {
    match &case.buffers {
        Some(buffers) => {
            let mut output = vec![0_u64; buffers.output_len];
            Ok(crate::evaluator::evaluate_with_buffers(
                &case.steps,
                x,
                y,
                &buffers.input,
                &mut output,
            ))
        }
        None => Ok(crate::evaluator::evaluate(&case.steps, x, y)),
    }
}

/// Every program location that the case structure can execute.
pub fn targets(case: &Case) -> Vec<Target> {
    let mut targets = Vec::new();
    for (step, instruction) in case.steps.iter().enumerate() {
        match *instruction {
            Step::Branch { .. } => {
                targets.push(Target::BranchTaken { step });
                targets.push(Target::BranchFallthrough { step });
            }
            Step::Switch { ref cases, .. } => {
                for arm in 0..cases.len() {
                    targets.push(Target::SwitchArm { step, arm });
                }
                targets.push(Target::SwitchDefault { step });
            }
            Step::Loop { limit, .. } => {
                for iterations in 0..=u64::from(limit) {
                    targets.push(Target::LoopIteration { step, iterations });
                }
            }
            Step::Load { index } => targets.push(Target::Load { step, index }),
            Step::Store { index } => {
                targets.push(Target::Store { step, index });
                let repeated = case.steps[..step]
                    .iter()
                    .any(|earlier| matches!(earlier, Step::Store { index: earlier } if *earlier == index));
                if repeated {
                    targets.push(Target::StoreOverwrite { step, index });
                }
            }
            _ => {}
        }
    }
    targets.sort();
    targets.dedup();
    targets
}

/// One retained input witness and the locations it established.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Witness {
    pub input: [u64; 2],
    pub result: u64,
    pub targets: Vec<Target>,
}

/// Deterministic input search under one explicit budget.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    pub profile: String,
    pub schema: u32,
    pub case_blake3: String,
    pub evaluator: String,
    pub seed: u64,
    pub budget: u32,
    pub evaluations: u32,
    pub strategies: String,
    pub candidates: Vec<[u64; 2]>,
    pub targets: Vec<Target>,
    pub witnesses: Vec<Witness>,
    pub exercised: Vec<Target>,
    pub unresolved: Vec<Target>,
    pub unreachable: Vec<Target>,
    pub unreachable_evidence: String,
    pub termination: String,
}

const BOUNDARIES: [u64; 10] = [0, 1, 2, 3, 5, 7, 63, 64, 65, u64::MAX];
const SIGNED_BOUNDARIES: [u64; 2] = [1 << 63, (1 << 63) - 1];

/// Build the ordered deterministic candidate inputs.
fn candidates(case: &Case) -> Vec<[u64; 2]> {
    let mut values = BOUNDARIES.to_vec();
    values.extend(SIGNED_BOUNDARIES);
    values.sort();
    values.dedup();
    let mut candidates = Vec::new();
    for &left in &values {
        for &right in &values {
            candidates.push([left, right]);
        }
    }
    // Targeted mutations reach each feasible loop residue and each
    // branch pivot boundary that the boundary pairs can miss.
    for instruction in &case.steps {
        match *instruction {
            Step::Loop { limit, .. } => {
                for residue in 0..=u64::from(limit) {
                    candidates.push([residue, residue]);
                    candidates.push([0, residue]);
                }
            }
            Step::Branch { pivot, .. } => {
                for value in [pivot, pivot.wrapping_sub(1), pivot.wrapping_add(1)] {
                    candidates.push([value, 0]);
                    candidates.push([value, value]);
                }
            }
            Step::Switch { ref cases, .. } => {
                for &(label, _, _) in cases {
                    candidates.push([label, 0]);
                }
            }
            _ => {}
        }
    }
    candidates.sort();
    candidates.dedup();
    candidates
}

/// Search for witnesses under an explicit evaluation budget.
pub fn search(case: &Case, budget: u32, seed: u64) -> Result<Search> {
    ensure!(budget != 0, "The witness budget must be positive");
    let targets = targets(case);
    let candidates = candidates(case);
    let mut evaluations = 0;
    let mut covered = std::collections::BTreeSet::new();
    let mut witnesses = Vec::new();
    let mut exhausted = false;
    for candidate in &candidates {
        if evaluations == budget {
            exhausted = true;
            break;
        }
        evaluations += 1;
        let trace = trace(case, *candidate)?;
        let observed = trace
            .events
            .iter()
            .map(|event| event.target.clone())
            .filter(|target| targets.binary_search(target).is_ok())
            .collect::<Vec<_>>();
        let new = observed
            .iter()
            .filter(|target| !covered.contains(*target))
            .count();
        if new > 0 {
            covered.extend(observed.iter().cloned());
            witnesses.push(Witness {
                input: *candidate,
                result: trace.result,
                targets: observed,
            });
        }
    }
    // Keep a witness only when it contributes a target that no kept
    // witness covers, then drop each witness whose targets all remain.
    let mut minimized = Vec::new();
    for witness in witnesses.iter().rev() {
        let covered = minimized
            .iter()
            .flat_map(|kept: &Witness| kept.targets.iter().cloned())
            .collect::<std::collections::BTreeSet<_>>();
        if witness
            .targets
            .iter()
            .any(|target| !covered.contains(target))
        {
            minimized.push(witness.clone());
        }
    }
    minimized.reverse();
    let mut index = 0;
    while index < minimized.len() {
        let others = minimized
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
            .flat_map(|(_, witness)| witness.targets.iter().cloned())
            .collect::<std::collections::BTreeSet<_>>();
        if minimized[index]
            .targets
            .iter()
            .all(|target| others.contains(target))
        {
            minimized.remove(index);
        } else {
            index += 1;
        }
    }
    let mut suite_coverage = std::collections::BTreeSet::new();
    for witness in &minimized {
        suite_coverage.extend(witness.targets.iter().cloned());
    }
    let exercised = targets
        .iter()
        .filter(|target| suite_coverage.contains(*target))
        .cloned()
        .collect::<Vec<_>>();
    let unresolved = targets
        .iter()
        .filter(|target| !suite_coverage.contains(*target))
        .cloned()
        .collect::<Vec<_>>();
    Ok(Search {
        profile: PROFILE.to_owned(),
        schema: SCHEMA,
        case_blake3: case_digest(case)?,
        evaluator: evaluator_identity(),
        seed,
        budget,
        evaluations,
        strategies: STRATEGIES.to_owned(),
        candidates,
        targets,
        witnesses: minimized,
        exercised,
        unresolved,
        unreachable: Vec::new(),
        unreachable_evidence: "No supported checker supplied unreachability evidence".to_owned(),
        termination: if exhausted {
            "The evaluation budget ended the search".to_owned()
        } else {
            "The search covered every candidate input".to_owned()
        },
    })
}

/// Recompute one retained search and check the exact claimed coverage.
pub fn verify(case: &Case, retained: &Search) -> Result<()> {
    ensure!(
        retained.schema == SCHEMA,
        "The retained semantic trace holds schema {}, not {SCHEMA}",
        retained.schema
    );
    ensure!(
        retained.profile == PROFILE,
        "The retained semantic profile is {}, not {PROFILE}",
        retained.profile
    );
    let digest = case_digest(case)?;
    ensure!(
        retained.case_blake3 == digest,
        "The retained semantic trace holds program {}, not {digest}",
        retained.case_blake3
    );
    let evaluator = evaluator_identity();
    ensure!(
        retained.evaluator == evaluator,
        "The retained semantic trace holds evaluator {}, not {evaluator}",
        retained.evaluator
    );
    ensure!(
        retained.seed == case.seed,
        "The retained semantic seed is {}, not the case seed {}",
        retained.seed,
        case.seed
    );
    let fresh = search(case, retained.budget, retained.seed)?;
    if fresh.candidates != retained.candidates {
        let index = (0..fresh.candidates.len().max(retained.candidates.len()))
            .find(|index| fresh.candidates.get(*index) != retained.candidates.get(*index))
            .unwrap_or(0);
        let shown = |entry: Option<&[u64; 2]>| {
            entry.map_or_else(|| "absent".to_owned(), |entry| format!("{entry:?}"))
        };
        anyhow::bail!(
            "The retained candidate {index} is {}, not {}",
            shown(retained.candidates.get(index)),
            shown(fresh.candidates.get(index))
        );
    }
    if fresh.targets != retained.targets {
        let index = (0..fresh.targets.len().max(retained.targets.len()))
            .find(|index| fresh.targets.get(*index) != retained.targets.get(*index))
            .unwrap_or(0);
        let shown = |entry: Option<&Target>| {
            entry.map_or_else(|| "absent".to_owned(), |entry| format!("{entry:?}"))
        };
        anyhow::bail!(
            "The retained target {index} is {}, not {}",
            shown(retained.targets.get(index)),
            shown(fresh.targets.get(index))
        );
    }
    if fresh.witnesses != retained.witnesses {
        let index = (0..fresh.witnesses.len().max(retained.witnesses.len()))
            .find(|index| fresh.witnesses.get(*index) != retained.witnesses.get(*index))
            .unwrap_or(0);
        anyhow::bail!("The retained witness {index} differs");
    }
    ensure!(
        fresh.exercised == retained.exercised && fresh.unresolved == retained.unresolved,
        "The retained coverage holds {} exercised and {} unresolved, not {} and {}",
        retained.exercised.len(),
        retained.unresolved.len(),
        fresh.exercised.len(),
        fresh.unresolved.len()
    );
    if fresh.unreachable != retained.unreachable {
        let index = (0..fresh.unreachable.len().max(retained.unreachable.len()))
            .find(|index| fresh.unreachable.get(*index) != retained.unreachable.get(*index))
            .unwrap_or(0);
        let noun = if retained.unreachable.len() == 1 {
            "entry"
        } else {
            "entries"
        };
        anyhow::bail!(
            "The retained unreachable set holds {} {noun}, not {}. The first difference is at {index}.",
            retained.unreachable.len(),
            fresh.unreachable.len()
        );
    }
    ensure!(
        fresh.evaluations == retained.evaluations,
        "The retained evaluation count is {}, not {}",
        retained.evaluations,
        fresh.evaluations
    );
    ensure!(
        fresh.strategies == retained.strategies,
        "The retained strategies are {}, not {}",
        retained.strategies,
        fresh.strategies
    );
    ensure!(
        fresh.unreachable_evidence == retained.unreachable_evidence,
        "The retained unreachability evidence is {}, not {}",
        retained.unreachable_evidence,
        fresh.unreachable_evidence
    );
    ensure!(
        fresh.termination == retained.termination,
        "The retained termination is {}, not {}",
        retained.termination,
        fresh.termination
    );
    Ok(())
}

pub fn case_digest(case: &Case) -> Result<String> {
    Ok(blake3::hash(&serde_json::to_vec(case)?)
        .to_hex()
        .to_string())
}

pub fn evaluator_identity() -> String {
    format!(
        "{PROFILE} reference evaluator {}",
        env!("CARGO_PKG_VERSION")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case::SCHEMA as CASE_SCHEMA;
    use crate::integer::Op;

    fn branch_case() -> Case {
        Case {
            buffers: None,
            contract: None,
            schema: CASE_SCHEMA,
            seed: 7,
            inputs: vec![[0, 0]],
            steps: vec![
                Step::Scalar {
                    op: Op::Add,
                    immediate: 9,
                },
                Step::Branch {
                    condition: Condition::SignedLess,
                    pivot: 6,
                    then_op: Op::Add,
                    else_op: Op::Sub,
                    immediate: 11,
                },
            ],
        }
    }

    #[test]
    fn a_branch_arm_beyond_the_initial_suite_gets_a_witness() {
        let case = branch_case();
        let initial = trace(&case, [0, 0]).unwrap();
        let taken = initial
            .events
            .iter()
            .any(|event| event.target == Target::BranchTaken { step: 1 });
        assert!(!taken, "the initial row must miss the taken arm");
        let search = search(&case, 400, 7).unwrap();
        assert!(
            search.exercised.contains(&Target::BranchTaken { step: 1 }),
            "the search missed the reachable arm"
        );
        assert!(search.unresolved.is_empty(), "{:?}", search.unresolved);
        assert!(
            search
                .witnesses
                .iter()
                .any(|witness| witness.input == [0, 0]),
            "the initial row stays in the minimized suite"
        );
        assert!(!search.witnesses.is_empty());
    }

    #[test]
    fn zero_one_and_maximum_loop_counts_are_feasible_targets() {
        let case = Case {
            buffers: None,
            contract: None,
            schema: CASE_SCHEMA,
            seed: 9,
            inputs: vec![[0, 0]],
            steps: vec![Step::Loop {
                limit: 3,
                op: Op::Xor,
                immediate: 5,
            }],
        };
        let search = search(&case, 400, 1).unwrap();
        for iterations in 0..=3 {
            assert!(
                search.exercised.contains(&Target::LoopIteration {
                    step: 0,
                    iterations
                }),
                "iterations {iterations}"
            );
        }
        assert_eq!(search.unresolved.len(), 0);
    }

    #[test]
    fn a_budget_stop_leaves_targets_unresolved_and_never_unreachable() {
        let case = branch_case();
        let search = search(&case, 1, 1).unwrap();
        assert_eq!(search.evaluations, 1);
        assert!(search.termination.contains("budget"));
        assert!(!search.unresolved.is_empty());
        assert!(search.unreachable.is_empty());
        assert!(search.unreachable_evidence.contains("checker"));
        assert!(
            search
                .exercised
                .iter()
                .all(|target| search.targets.contains(target)),
            "a budget stop cannot invent coverage"
        );
    }

    /// Every recorded count and label stays bound to a fresh search.
    #[test]
    fn a_changed_count_or_label_differs_from_a_fresh_search() {
        let case = branch_case();
        let retained = search(&case, 256, case.seed).unwrap();
        let mut changed = retained.clone();
        changed.evaluations += 1;
        assert!(
            format!("{:#}", verify(&case, &changed).unwrap_err())
                .contains("evaluation count is")
        );
        let mut changed = retained.clone();
        changed.strategies = String::from("another");
        assert!(
            format!("{:#}", verify(&case, &changed).unwrap_err())
                .contains("retained strategies are")
        );
        let mut changed = retained.clone();
        changed.unreachable_evidence = String::from("proof absent");
        assert!(
            format!("{:#}", verify(&case, &changed).unwrap_err())
                .contains("unreachability evidence is")
        );
        let mut changed = retained.clone();
        changed.termination = String::from("bounded");
        assert!(
            format!("{:#}", verify(&case, &changed).unwrap_err()).contains("termination is")
        );
    }

    /// A changed seed refuses, because the case declares the seed.
    #[test]
    fn a_changed_seed_differs_from_the_case_seed() {
        let case = branch_case();
        let retained = search(&case, 256, case.seed).unwrap();
        assert!(verify(&case, &retained).is_ok());
        let mut changed = retained.clone();
        changed.seed = case.seed + 96;
        let error = verify(&case, &changed).unwrap_err();
        assert!(format!("{error:#}").contains("The retained semantic seed is"));
    }

    #[test]
    fn a_changed_program_or_evaluator_rejects_the_retained_trace() {
        let case = branch_case();
        let retained = search(&case, 40, case.seed).unwrap();
        verify(&case, &retained).unwrap();
        let mut changed = case.clone();
        changed.steps[0] = Step::Scalar {
            op: Op::Sub,
            immediate: 9,
        };
        let error = verify(&changed, &retained).unwrap_err().to_string();
        assert!(error.contains("holds program"), "{error}");
        let mut tampered = retained.clone();
        tampered
            .exercised
            .push(Target::BranchFallthrough { step: 0 });
        assert!(verify(&case, &tampered).is_err());
        let mut tapped = retained.clone();
        tapped.witnesses[0].input = [u64::MAX, u64::MAX];
        assert!(verify(&case, &tapped).is_err());
        let mut stale = retained;
        stale.evaluator = "another evaluator".to_owned();
        assert!(verify(&case, &stale).is_err());
    }

    #[test]
    fn a_buffer_store_overwrite_stays_observable() {
        let case = Case {
            buffers: Some(crate::case::Buffers {
                input: vec![7, 9],
                output_len: 2,
            }),
            contract: None,
            schema: CASE_SCHEMA,
            seed: 3,
            inputs: vec![[0, 0]],
            steps: vec![
                Step::Load { index: 0 },
                Step::Store { index: 0 },
                Step::Load { index: 1 },
                Step::Store { index: 0 },
                Step::Store { index: 1 },
            ],
        };
        case.validate().unwrap();
        let search = search(&case, 200, 1).unwrap();
        assert!(
            search
                .exercised
                .contains(&Target::StoreOverwrite { step: 3, index: 0 }),
            "{:?}",
            search.exercised
        );
        assert!(
            search
                .exercised
                .contains(&Target::Load { step: 2, index: 1 })
        );
    }
}
