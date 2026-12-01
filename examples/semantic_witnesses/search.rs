use std::collections::BTreeSet;

use anyhow::Result;
use compiler_lab::case::Case;
use compiler_lab::evaluator::Step;
use compiler_lab::semantic_trace::{self, Target, Trace};
use serde::{Deserialize, Serialize};

pub(super) type Input = [u64; 2];

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Witness {
    pub input: Input,
    pub result: u64,
    pub gains: Vec<Target>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Coverage {
    pub baseline_evaluations: usize,
    pub baseline_targets: BTreeSet<Target>,
    pub search_evaluations: usize,
    pub evaluated_candidates: Vec<Input>,
    pub duplicate_candidates: usize,
    pub search_budget_exhausted: bool,
    pub witnesses: Vec<Witness>,
    pub unresolved: BTreeSet<Target>,
}

// Use the boundary and step-local input families from semantic-trace-v1.
// This profile owns its candidate order and does not invoke the old search.
pub(super) fn candidates(case: &Case) -> Vec<Input> {
    const VALUES: [u64; 12] = [0, 1, 2, 3, 5, 7, 63, 64, 65, (1 << 63) - 1, 1 << 63, u64::MAX];
    let mut inputs = Vec::new();
    for x in VALUES {
        inputs.extend(VALUES.map(|y| [x, y]));
    }
    for step in &case.steps {
        match *step {
            Step::Loop { limit, .. } => {
                for n in 0..=u64::from(limit) {
                    inputs.extend([[n, n], [0, n]]);
                }
            }
            Step::Branch { pivot, .. } => {
                for n in [pivot, pivot.wrapping_sub(1), pivot.wrapping_add(1)] {
                    inputs.extend([[n, 0], [n, n]]);
                }
            }
            Step::Switch { ref cases, .. } => {
                inputs.extend(cases.iter().map(|&(label, _, _)| [label, 0]));
            }
            _ => {}
        }
    }
    inputs.sort_unstable();
    inputs
}

fn cover(unresolved: &mut BTreeSet<Target>, trace: Trace) -> impl Iterator<Item = Target> + '_ {
    trace.events.into_iter().map(|event| event.target).filter(move |target| unresolved.remove(target))
}

pub(super) fn run(case: &Case, budget: usize, candidates: impl IntoIterator<Item = Input>) -> Result<Coverage> {
    case.validate()?;
    let mut unresolved = semantic_trace::targets(case).into_iter().collect();
    let mut baseline_targets = BTreeSet::new();
    // Trace each saved row, even if the same row occurs twice in the parent.
    for &input in &case.inputs {
        baseline_targets.extend(cover(&mut unresolved, semantic_trace::trace(case, input)?));
    }

    let mut seen: BTreeSet<Input> = case.inputs.iter().copied().collect();
    let mut evaluated_candidates = Vec::new();
    let mut duplicate_candidates = 0;
    let mut search_budget_exhausted = false;
    let mut witnesses = Vec::new();
    for input in candidates {
        if !seen.insert(input) {
            duplicate_candidates += 1;
            continue;
        }
        if evaluated_candidates.len() == budget {
            search_budget_exhausted = true;
            break;
        }
        let trace = semantic_trace::trace(case, input)?;
        evaluated_candidates.push(input);
        let result = trace.result;
        let gains: Vec<_> = cover(&mut unresolved, trace).collect();
        if !gains.is_empty() {
            witnesses.push(Witness { input, result, gains });
        }
    }
    Ok(Coverage {
        baseline_evaluations: case.inputs.len(),
        baseline_targets,
        search_evaluations: evaluated_candidates.len(),
        evaluated_candidates,
        duplicate_candidates,
        search_budget_exhausted,
        witnesses,
        unresolved,
    })
}
