//! Measure how well generated cases expose single-step miscompiles.
//!
//! A mutant miscompiles one step in one way. A mutant is silent when every case
//! input keeps its expected output. The other metrics explain why: lost input
//! dependence, collapsed results, one-sided branches, and operand variety.

pub mod store_omissions;

use crate::case::{Case, GenerationProfile, OBSERVED_SCHEMA, generate_with_profile};
use crate::evaluator::{Condition, Machine, Operand, Step, condition_holds, step};
use crate::integer::{NARROW_BITS, Op, apply};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// One way to miscompile one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// Replace the operation of a scalar, loop, or narrow step.
    Op(Op),
    /// Replace the branch condition.
    Condition(Condition),
    /// Exchange the branch arms.
    SwapArms,
    /// Run one more loop update.
    ExtraIteration,
    /// Run one less loop update. A loop without updates stays unchanged.
    MissingIteration,
    /// Replace the operation of one switch arm. None selects the default.
    SwitchOp(Option<usize>, Op),
    /// Extend a narrow result with the other extension.
    Extension,
    /// Compute a narrow operation at another width.
    Width(u32),
}

const CONDITIONS: [Condition; 3] = [
    Condition::Equal,
    Condition::UnsignedLess,
    Condition::SignedLess,
];

/// The operations that a mutant of this case can select.
fn operations(case: &Case) -> &'static [Op] {
    if case.schema == OBSERVED_SCHEMA {
        &Op::ALL
    } else {
        &Op::SCHEMA_1
    }
}

/// The next operation after `op` in the case operation list.
fn next_operation(case: &Case, op: Op) -> Op {
    let operations = operations(case);
    let index = operations
        .iter()
        .position(|&other| other == op)
        .unwrap_or(0);
    operations[(index + 1) % operations.len()]
}

/// Every fault that this step admits.
///
/// The classes follow the audit model: another operation, another comparison,
/// swapped branch arms, a loop count off by one, or another loop operation.
/// Narrow steps add the other extension and another width.
/// A branch with identical arms admits no fault, because each fault leaves it unchanged.
pub fn faults(case: &Case, instruction: &Step) -> Vec<Fault> {
    let operations = operations(case);
    let others = |op: Op| operations.iter().copied().filter(move |&other| other != op);
    let mut faults = Vec::new();
    match *instruction {
        Step::Scalar { op, .. } => faults.extend(others(op).map(Fault::Op)),
        Step::Branch {
            condition,
            then_op,
            else_op,
            ..
        } => {
            if then_op != else_op {
                faults.extend(
                    CONDITIONS
                        .iter()
                        .copied()
                        .filter(|&other| other != condition)
                        .map(Fault::Condition),
                );
                faults.push(Fault::SwapArms);
            }
        }
        Step::Loop { op, .. } => {
            faults.push(Fault::ExtraIteration);
            faults.push(Fault::MissingIteration);
            faults.extend(others(op).map(Fault::Op));
        }
        Step::Switch { ref cases, default } => {
            for (arm, &(_, op, _)) in cases.iter().enumerate() {
                faults.push(Fault::SwitchOp(Some(arm), next_operation(case, op)));
            }
            faults.push(Fault::SwitchOp(None, next_operation(case, default.0)));
        }
        Step::Narrow { bits, op, .. } => {
            faults.extend(others(op).map(Fault::Op));
            // A bit count never reaches the sign bit of 8 or more bits,
            // so the other extension leaves the step unchanged.
            if !matches!(op, Op::LeadingZeros | Op::TrailingZeros | Op::PopCount) {
                faults.push(Fault::Extension);
            }
            faults.extend(
                NARROW_BITS
                    .iter()
                    .copied()
                    .filter(|&other| other != bits)
                    .map(Fault::Width),
            );
        }
        Step::Load { .. } | Step::Store { .. } | Step::Save { .. } => {}
    }
    faults
}

/// The accumulator after a faulty execution of one step from this state.
pub fn faulty_step(instruction: &Step, fault: Fault, machine: &Machine) -> u64 {
    let (x, y, live) = (machine.x, machine.y, &machine.live);
    let mut changed = instruction.clone();
    match (&mut changed, fault) {
        (
            Step::Loop {
                limit,
                op,
                immediate,
                operand,
            },
            Fault::ExtraIteration | Fault::MissingIteration,
        ) => {
            let count = y % (u64::from(*limit) + 1);
            let count = if fault == Fault::ExtraIteration {
                count + 1
            } else {
                count.saturating_sub(1)
            };
            let rhs = operand.value(*immediate, y, live);
            return (0..count).fold(x, |x, index| apply(*op, x, rhs ^ index));
        }
        (
            Step::Scalar { op, .. } | Step::Loop { op, .. } | Step::Narrow { op, .. },
            Fault::Op(other),
        ) => *op = other,
        (
            Step::Branch {
                condition, mask, ..
            },
            Fault::Condition(other),
        ) => {
            *condition = other;
            *mask = u64::MAX;
        }
        (
            Step::Branch {
                then_op, else_op, ..
            },
            Fault::SwapArms,
        ) => std::mem::swap(then_op, else_op),
        (Step::Switch { cases, .. }, Fault::SwitchOp(Some(arm), other)) => cases[arm].1 = other,
        (Step::Switch { default, .. }, Fault::SwitchOp(None, other)) => default.0 = other,
        (Step::Narrow { signed, .. }, Fault::Extension) => *signed = !*signed,
        (Step::Narrow { bits, .. }, Fault::Width(other)) => *bits = other,
        (_, fault) => unreachable!("The step admits no {fault:?} fault"),
    }
    step(&changed, x, y, live)
}

/// Silent and total single-step mutants.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct MutationScore {
    pub mutants: u64,
    pub silent: u64,
}

impl MutationScore {
    pub fn silent_rate(&self) -> f64 {
        ratio(self.silent, self.mutants)
    }
}

/// Detection measurements over one profile, one size, and a seed list.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Metrics {
    pub profile: &'static str,
    pub size: usize,
    pub cases: u64,
    pub mutation: MutationScore,
    /// Cases whose result changes with the first input for some second input.
    pub result_depends_on_first: u64,
    /// Cases whose final accumulator changes with the first input for some second input.
    pub accumulator_depends_on_first: u64,
    pub inputs: u64,
    /// The distinct results of each case, summed over the cases.
    pub distinct_results: u64,
    /// Taken then-arms and evaluated branches for Equal, UnsignedLess, and SignedLess.
    pub then_arms: [[u64; 2]; 3],
    pub branches: u64,
    pub identical_arm_branches: u64,
    /// Evaluated right operands of binary operations, and the boundary words among them.
    pub right_operands: u64,
    pub boundary_operands: u64,
    /// Steps that read each operand kind: mixed, constant, input, first, saved.
    pub operand_kinds: [u64; 5],
}

fn ratio(part: u64, whole: u64) -> f64 {
    if whole == 0 {
        0.0
    } else {
        part as f64 / whole as f64
    }
}

impl Metrics {
    pub fn then_arm_rate(&self, condition: Condition) -> f64 {
        let [taken, evaluated] = self.then_arms[condition_index(condition)];
        ratio(taken, evaluated)
    }

    pub fn mean_distinct_results(&self) -> f64 {
        ratio(self.distinct_results, self.cases)
    }

    pub fn boundary_rate(&self) -> f64 {
        ratio(self.boundary_operands, self.right_operands)
    }

    pub fn identical_arm_rate(&self) -> f64 {
        ratio(self.identical_arm_branches, self.branches)
    }

    pub fn accumulator_dependence_rate(&self) -> f64 {
        ratio(self.accumulator_depends_on_first, self.cases)
    }

    pub fn result_dependence_rate(&self) -> f64 {
        ratio(self.result_depends_on_first, self.cases)
    }

    /// The raw counts and the rates that the audit metrics track.
    pub fn summary(&self) -> serde_json::Value {
        serde_json::json!({
            "counts": self,
            "rates": {
                "silent_single_step_mutants": self.mutation.silent_rate(),
                "result_depends_on_first_input": self.result_dependence_rate(),
                "accumulator_depends_on_first_input": self.accumulator_dependence_rate(),
                "mean_distinct_results": self.mean_distinct_results(),
                "mean_inputs": ratio(self.inputs, self.cases),
                "then_arm": {
                    "equal": self.then_arm_rate(Condition::Equal),
                    "unsigned_less": self.then_arm_rate(Condition::UnsignedLess),
                    "signed_less": self.then_arm_rate(Condition::SignedLess),
                },
                "identical_arm_branches": self.identical_arm_rate(),
                "boundary_right_operands": self.boundary_rate(),
            },
        })
    }
}

fn condition_index(condition: Condition) -> usize {
    match condition {
        Condition::Equal => 0,
        Condition::UnsignedLess => 1,
        Condition::SignedLess => 2,
    }
}

fn operand_index(operand: Operand) -> usize {
    match operand {
        Operand::Mixed => 0,
        Operand::Constant => 1,
        Operand::Input => 2,
        Operand::First => 3,
        Operand::Saved(_) => 4,
    }
}

/// 0, all ones, 2^k, 2^k - 1, 2^k + 1, a high mask, or an alternating pattern at this width.
pub fn is_boundary(value: u64, bits: u32) -> bool {
    let all = if bits == 64 {
        u64::MAX
    } else {
        (1 << bits) - 1
    };
    let value = value & all;
    let low_mask = |word: u64| word & word.wrapping_add(1) == 0;
    value.is_power_of_two()
        || low_mask(value)
        || value.wrapping_sub(1).is_power_of_two()
        || low_mask(!value & all)
        || [
            0xaaaa_aaaa_aaaa_aaaa,
            0x5555_5555_5555_5555,
            0x00ff_00ff_00ff_00ff,
            0x0f0f_0f0f_0f0f_0f0f,
        ]
        .iter()
        .any(|pattern| pattern & all == value)
}

/// Record the then-arm choice and the right operands of one step, before it executes.
fn observe(metrics: &mut Metrics, instruction: &Step, machine: &Machine) {
    let (x, y, live) = (machine.x, machine.y, &machine.live);
    let operand = |metrics: &mut Metrics, value: u64, bits: u32| {
        metrics.right_operands += 1;
        metrics.boundary_operands += u64::from(is_boundary(value, bits));
    };
    match *instruction {
        Step::Scalar {
            op,
            immediate,
            operand: kind,
            ..
        } if !op.is_unary() => operand(metrics, kind.value(immediate, y, live), 64),
        Step::Branch {
            condition,
            pivot,
            then_op,
            else_op,
            immediate,
            operand: kind,
            mask,
            ..
        } => {
            let taken = condition_holds(condition, mask, x, y ^ pivot);
            let counts = &mut metrics.then_arms[condition_index(condition)];
            counts[0] += u64::from(taken);
            counts[1] += 1;
            if !(if taken { then_op } else { else_op }).is_unary() {
                operand(metrics, kind.value(immediate, y, live), 64);
            }
        }
        Step::Loop {
            limit,
            op,
            immediate,
            operand: kind,
        } if !op.is_unary() => {
            let rhs = kind.value(immediate, y, live);
            for index in 0..y % (u64::from(limit) + 1) {
                operand(metrics, rhs ^ index, 64);
            }
        }
        Step::Narrow {
            bits,
            op,
            immediate,
            operand: kind,
            ..
        } if !op.is_unary() => operand(metrics, kind.value(immediate, y, live), bits),
        Step::Switch { ref cases, default } => {
            let (op, immediate) = cases
                .iter()
                .find(|&&(label, ..)| label == x)
                .map_or(default, |&(_, op, immediate)| (op, immediate));
            if !op.is_unary() {
                operand(metrics, y ^ immediate, 64);
            }
        }
        _ => {}
    }
}

/// Add one case to the metrics.
pub fn measure_case(metrics: &mut Metrics, case: &Case) {
    case.validate()
        .expect("Detection metrics need a valid case");
    assert!(
        case.buffers.is_none(),
        "Detection metrics cover scalar cases"
    );
    let observation = case.observation();
    let steps = &case.steps;
    // states[row][index] holds the machine before step index.
    let mut states = Vec::with_capacity(case.inputs.len());
    let mut results = Vec::with_capacity(case.inputs.len());
    for &[a, b] in &case.inputs {
        let mut machine = Machine::new(a, b);
        let mut row = Vec::with_capacity(steps.len() + 1);
        for instruction in steps {
            row.push(machine);
            observe(metrics, instruction, &machine);
            machine.execute(instruction, &[], &mut []);
        }
        row.push(machine);
        results.push(machine.result(observation));
        states.push(row);
    }
    for instruction in steps {
        if let Some(operand) = instruction.operand() {
            metrics.operand_kinds[operand_index(operand)] += 1;
        }
        if let Step::Branch {
            then_op, else_op, ..
        } = *instruction
        {
            metrics.branches += 1;
            metrics.identical_arm_branches += u64::from(then_op == else_op);
        }
    }
    let mut by_second: BTreeMap<u64, (BTreeSet<u64>, BTreeSet<u64>)> = BTreeMap::new();
    for (row, &[_, b]) in case.inputs.iter().enumerate() {
        let entry = by_second.entry(b).or_default();
        entry.0.insert(results[row]);
        entry.1.insert(states[row][steps.len()].x);
    }
    metrics.result_depends_on_first +=
        u64::from(by_second.values().any(|(results, _)| results.len() > 1));
    metrics.accumulator_depends_on_first += u64::from(
        by_second
            .values()
            .any(|(_, accumulators)| accumulators.len() > 1),
    );
    metrics.inputs += case.inputs.len() as u64;
    metrics.distinct_results += results.iter().collect::<BTreeSet<_>>().len() as u64;
    metrics.cases += 1;
    for (index, instruction) in steps.iter().enumerate() {
        for fault in faults(case, instruction) {
            metrics.mutation.mutants += 1;
            let detected = states.iter().zip(&results).any(|(row, &expected)| {
                let x = faulty_step(instruction, fault, &row[index]);
                if x == row[index + 1].x {
                    return false;
                }
                let mut machine = row[index];
                machine.commit(x);
                for later in &steps[index + 1..] {
                    machine.execute(later, &[], &mut []);
                }
                machine.result(observation) != expected
            });
            metrics.mutation.silent += u64::from(!detected);
        }
    }
}

/// Measure one profile at one size over a seed list.
pub fn measure(
    profile: GenerationProfile,
    size: usize,
    seeds: impl IntoIterator<Item = u64>,
) -> Metrics {
    let mut metrics = Metrics {
        profile: profile.id(),
        size,
        ..Metrics::default()
    };
    for seed in seeds {
        measure_case(&mut metrics, &generate_with_profile(seed, size, profile));
    }
    metrics
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Committed detection floors for scalar-v2. A generator change that lowers
    /// detection below one of them fails this test.
    const MAXIMUM_SILENT_RATE: f64 = 0.02;
    const MINIMUM_RESULT_DEPENDENCE: f64 = 0.95;
    const MINIMUM_ACCUMULATOR_DEPENDENCE: f64 = 0.85;
    const MINIMUM_DISTINCT_RESULTS: f64 = 100.0;
    const THEN_ARM_RATES: std::ops::RangeInclusive<f64> = 0.10..=0.90;
    const MAXIMUM_IDENTICAL_ARMS: f64 = 0.01;
    const MINIMUM_BOUNDARY_RATE: f64 = 0.10;

    fn check(metrics: &Metrics) {
        let label = format!("{} at size {}", metrics.profile, metrics.size);
        assert!(
            metrics.mutation.silent_rate() < MAXIMUM_SILENT_RATE,
            "{label}: {} of {} single-step mutants are silent",
            metrics.mutation.silent,
            metrics.mutation.mutants
        );
        assert!(
            metrics.result_dependence_rate() >= MINIMUM_RESULT_DEPENDENCE,
            "{label}: the result depends on the first input in {} of {} cases",
            metrics.result_depends_on_first,
            metrics.cases
        );
        assert!(
            metrics.accumulator_dependence_rate() >= MINIMUM_ACCUMULATOR_DEPENDENCE,
            "{label}: the final accumulator depends on the first input in {} of {} cases",
            metrics.accumulator_depends_on_first,
            metrics.cases
        );
        assert!(
            metrics.mean_distinct_results() >= MINIMUM_DISTINCT_RESULTS,
            "{label}: a case yields {:.1} distinct results on average",
            metrics.mean_distinct_results()
        );
        for condition in CONDITIONS {
            assert!(
                THEN_ARM_RATES.contains(&metrics.then_arm_rate(condition)),
                "{label}: {condition:?} takes its then-arm at rate {:.3}",
                metrics.then_arm_rate(condition)
            );
        }
        assert!(
            metrics.identical_arm_rate() < MAXIMUM_IDENTICAL_ARMS,
            "{label}: {} of {} branches have identical arms",
            metrics.identical_arm_branches,
            metrics.branches
        );
        assert!(
            metrics.boundary_rate() >= MINIMUM_BOUNDARY_RATE,
            "{label}: {} of {} right operands are boundary words",
            metrics.boundary_operands,
            metrics.right_operands
        );
    }

    #[test]
    fn scalar_v2_exposes_single_step_miscompiles_at_size_24() {
        check(&measure(GenerationProfile::ScalarV2, 24, 1..=120));
    }

    #[test]
    fn scalar_v2_exposes_single_step_miscompiles_at_size_96() {
        check(&measure(GenerationProfile::ScalarV2, 96, 1..=40));
    }

    #[test]
    fn every_operand_kind_appears_in_a_hundred_cases() {
        for size in [24, 96] {
            let mut kinds = [0_u64; 5];
            for seed in 1..=100 {
                let case = generate_with_profile(seed, size, GenerationProfile::ScalarV2);
                for operand in case.steps.iter().filter_map(Step::operand) {
                    kinds[operand_index(operand)] += 1;
                }
            }
            assert!(
                kinds.iter().all(|&count| count > 0),
                "size {size}: operand kinds {kinds:?}"
            );
        }
    }

    #[test]
    fn a_silent_mutant_keeps_every_output() {
        // x & 0 forgets every earlier step under the final-result rule.
        let mut case = crate::case::generate(1, 3);
        case.steps = vec![
            Step::scalar(Op::Add, 5),
            Step::Scalar {
                op: Op::And,
                immediate: 0,
                operand: Operand::Constant,
                wide: false,
            },
        ];
        case.schema = OBSERVED_SCHEMA;
        let mut metrics = Metrics::default();
        measure_case(&mut metrics, &case);
        let first = faults(&case, &case.steps[0]).len() as u64;
        assert!(
            metrics.mutation.silent < first,
            "The checksum observes the first step"
        );
        let mut final_only = case.clone();
        final_only.schema = crate::case::SCHEMA;
        final_only.steps[1] = Step::scalar(Op::And, 0);
        final_only.inputs = vec![[3, 0], [9, 0]];
        let first = faults(&final_only, &final_only.steps[0]).len() as u64;
        let mut metrics = Metrics::default();
        measure_case(&mut metrics, &final_only);
        assert!(
            metrics.mutation.silent >= first,
            "x & y with y zero hides every fault of the first step"
        );
    }

    #[test]
    fn boundary_words_cover_the_audit_families() {
        for value in [
            0,
            1,
            u64::MAX,
            1 << 63,
            (1 << 63) - 1,
            1 << 17,
            (1 << 17) + 1,
            !0xff,
        ] {
            assert!(is_boundary(value, 64), "{value:#x}");
        }
        for value in [0x1234_5678, 37, 0x0123_4567_89ab_cdef] {
            assert!(!is_boundary(value, 64), "{value:#x}");
        }
        assert!(is_boundary(0x7f, 8) && is_boundary(0x1_0080, 8));
    }
}
