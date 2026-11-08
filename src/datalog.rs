//! Datalog sources for bottom-up relational evaluation.
//!
//! The accumulator becomes a relation indexed by input number and step number.
//! Every operation is an unsigned functor expression, so the engine evaluates the same bits.
//! Signed comparison uses the sign-bit flip, and arithmetic shift fills the high bits explicitly.
//! Each loop becomes a per-step recursive relation, and each switch becomes one rule per label plus a default rule.

use crate::case::Case;
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
use std::fmt::Write;

/// The bundle program name.
pub const PROGRAM_FILE: &str = "case.dl";

/// The mask that turns a functor shift count into `0..=63`.
const SHIFT_MASK: u64 = 63;
/// The sign bit, which flips signed order into unsigned order.
const SIGN_BIT: u64 = 1 << 63;
/// The all-ones word that fills an arithmetic right shift.
const ALL_ONES: u64 = u64::MAX;

fn literal(value: u64) -> String {
    format!("{value}")
}

/// One unsigned functor expression. `rhs` already includes the immediate XOR.
fn expression(op: Op, x: &str, rhs: &str) -> String {
    match op {
        Op::Add => format!("{x} + {rhs}"),
        Op::Sub => format!("{x} - {rhs}"),
        Op::Mul => format!("{x} * {rhs}"),
        Op::Xor => format!("{x} bxor {rhs}"),
        Op::And => format!("{x} band {rhs}"),
        Op::Or => format!("{x} bor {rhs}"),
        Op::Shl => format!("{x} bshl ({rhs} band {SHIFT_MASK})"),
        Op::Shr => format!("{x} bshru ({rhs} band {SHIFT_MASK})"),
        Op::SignedShr => format!("souffle-needs-rules({x}, {rhs})"),
        Op::RotateLeft => format!("souffle-needs-rules({x}, {rhs})"),
    }
}

fn comparison(condition: Condition, left: &str, right: &str) -> String {
    match condition {
        Condition::Equal => format!("{left} = {right}"),
        Condition::UnsignedLess => format!("{left} < {right}"),
        Condition::SignedLess => format!("({left} bxor {SIGN_BIT}) < ({right} bxor {SIGN_BIT})"),
    }
}

fn opposite(condition: Condition, left: &str, right: &str) -> String {
    match condition {
        Condition::Equal => format!("{left} != {right}"),
        Condition::UnsignedLess => format!("{left} >= {right}"),
        Condition::SignedLess => format!("({left} bxor {SIGN_BIT}) >= ({right} bxor {SIGN_BIT})"),
    }
}

/// Append the rules that map `x` and `rhs` onto one successor head.
///
/// The head function receives the new accumulator word expression.
/// The body binds the current accumulator word as `x` and the input as `y`.
fn transform(out: &mut String, op: Op, head: &dyn Fn(&str) -> String, body: &str) {
    match op {
        Op::SignedShr => {
            writeln!(out, "{} :- {body}, (rhs band {SHIFT_MASK}) = 0.", head("x")).unwrap();
            writeln!(
                out,
                "{} :- {body}, s = (rhs band {SHIFT_MASK}), s != 0, (x bshru 63) = 0.",
                head("x bshru s")
            )
            .unwrap();
            writeln!(
                out,
                "{} :- {body}, s = (rhs band {SHIFT_MASK}), s != 0, (x bshru 63) != 0.",
                head(&format!(
                    "(x bshru s) bor (({ALL_ONES} bshru s) bxor {ALL_ONES})"
                ))
            )
            .unwrap();
        }
        Op::RotateLeft => {
            // Rotation replaces the accumulator with its own rotated word.
            writeln!(out, "{} :- {body}, (rhs band {SHIFT_MASK}) = 0.", head("x")).unwrap();
            writeln!(
                out,
                "{} :- {body}, s = (rhs band {SHIFT_MASK}), s != 0.",
                head("(x bshl s) bor (x bshru (64 - s))")
            )
            .unwrap();
        }
        other => {
            writeln!(out, "{} :- {body}.", head(&expression(other, "x", "rhs"))).unwrap();
        }
    }
}

/// Emit a stratified Datalog program for a valid case.
pub fn source(case: &Case) -> String {
    case.validate().expect("Datalog source needs a valid case");
    let mut out = String::from(
        "// compiler-lab generated Datalog for one valid case.\n\
// `input` is a reserved Souffle qualifier, so the pair relation is `in_pair`.
.decl in_pair(i: unsigned, x: unsigned, y: unsigned)\n\
.decl val(i: unsigned, y: unsigned)\n\
.decl acc(i: unsigned, k: unsigned, x: unsigned)\n\
.decl result(i: unsigned, w: unsigned, v: unsigned)\n",
    );
    if case.buffers.is_some() {
        out.push_str(".decl buf_in(idx: unsigned, v: unsigned)\n");
        out.push_str(".decl out_idx(idx: unsigned)\n");
        out.push_str(".decl stored(idx: unsigned)\n");
    }
    for (index, step) in case.steps.iter().enumerate() {
        match *step {
            Step::Loop { .. } => {
                writeln!(
                    out,
                    ".decl loop_{index}(i: unsigned, j: unsigned, x: unsigned)"
                )
                .unwrap();
            }
            Step::Switch { .. } => {
                writeln!(out, ".decl label_{index}(x: unsigned)").unwrap();
            }
            Step::Store { .. } => {
                writeln!(
                    out,
                    ".decl store_{index}(i: unsigned, idx: unsigned, v: unsigned)"
                )
                .unwrap();
            }
            _ => {}
        }
    }
    out.push_str(".output result\n\n");

    for (index, &[x, y]) in case.inputs.iter().enumerate() {
        writeln!(out, "in_pair({index}, {}, {}).", literal(x), literal(y)).unwrap();
        writeln!(out, "val({index}, {}).", literal(y)).unwrap();
    }
    if let Some(buffers) = &case.buffers {
        for (index, word) in buffers.input.iter().enumerate() {
            writeln!(out, "buf_in({index}, {}).", literal(*word)).unwrap();
        }
        for index in 0..buffers.output_len {
            writeln!(out, "out_idx({index}).").unwrap();
        }
    }
    out.push('\n');
    out.push_str("acc(i, 0, x) :- in_pair(i, x, _y).\n");

    let mut stores: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
    for (index, step) in case.steps.iter().enumerate() {
        let next = index + 1;
        let head = |value: &str| format!("acc(i, {next}, {value})");
        match *step {
            Step::Scalar { op, immediate } => {
                let body = format!(
                    "acc(i, {index}, x), val(i, y), rhs = (y bxor {})",
                    literal(immediate)
                );
                transform(&mut out, op, &head, &body);
            }
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
            } => {
                let rhs = format!("y bxor {}", literal(immediate));
                let pivot = format!("y bxor {}", literal(pivot));
                let base = format!("acc(i, {index}, x), val(i, y), rhs = ({rhs})");
                let then_body = format!("{base}, {}", comparison(condition, "x", &pivot));
                let else_body = format!("{base}, {}", opposite(condition, "x", &pivot));
                transform(&mut out, then_op, &head, &then_body);
                transform(&mut out, else_op, &head, &else_body);
            }
            Step::Switch { ref cases, default } => {
                for &(label, _, _) in cases {
                    writeln!(out, "label_{index}({}).", literal(label)).unwrap();
                }
                for &(label, op, immediate) in cases {
                    let body = format!(
                        "acc(i, {index}, x), val(i, y), rhs = (y bxor {}), x = {}",
                        literal(immediate),
                        literal(label)
                    );
                    transform(&mut out, op, &head, &body);
                }
                let body = format!(
                    "acc(i, {index}, x), val(i, y), rhs = (y bxor {}), !label_{index}(x)",
                    literal(default.1)
                );
                transform(&mut out, default.0, &head, &body);
            }
            Step::Loop {
                limit,
                op,
                immediate,
            } => {
                let bound = literal(u64::from(limit) + 1);
                writeln!(out, "loop_{index}(i, 0, x) :- acc(i, {index}, x).").unwrap();
                let next_head = |value: &str| format!("loop_{index}(i, j + 1, {value})");
                let body = format!(
                    "loop_{index}(i, j, x), val(i, y), j < (y % {bound}), rhs = (y bxor {} bxor j)",
                    literal(immediate)
                );
                transform(&mut out, op, &next_head, &body);
                writeln!(
                    out,
                    "acc(i, {next}, x) :- loop_{index}(i, j, x), val(i, y), j = (y % {bound})."
                )
                .unwrap();
            }
            Step::Load { index: buffer } => {
                writeln!(
                    out,
                    "acc(i, {next}, v) :- acc(i, {index}, _x), buf_in({buffer}, v)."
                )
                .unwrap();
            }
            Step::Store { index: buffer } => {
                writeln!(out, "store_{index}(i, {buffer}, x) :- acc(i, {index}, x).").unwrap();
                writeln!(out, "acc(i, {next}, x) :- acc(i, {index}, x).").unwrap();
                stores.insert(buffer, index);
            }
        }
    }
    let final_step = case.steps.len();
    writeln!(
        out,
        "result(i, 0, x bxor ((y bshl 17) bor (y bshru 47))) :- acc(i, {final_step}, x), val(i, y)."
    )
    .unwrap();
    if case.buffers.is_some() {
        for (&buffer, &index) in &stores {
            writeln!(
                out,
                "stored({buffer}).\nresult(i, {}, v) :- store_{index}(i, {buffer}, v).",
                1 + buffer
            )
            .unwrap();
        }
        out.push_str("result(i, 1 + idx, 0) :- val(i, _y), out_idx(idx), !stored(idx).\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case::SCHEMA;
    use crate::evaluator::Step;

    fn sample() -> Case {
        Case {
            schema: SCHEMA,
            seed: 54,
            inputs: vec![[u64::MAX, 1], [1 << 63, 7]],
            steps: vec![
                Step::Scalar {
                    op: Op::SignedShr,
                    immediate: 0,
                },
                Step::Branch {
                    condition: Condition::SignedLess,
                    pivot: 1 << 63,
                    then_op: Op::RotateLeft,
                    else_op: Op::Mul,
                    immediate: 0,
                },
                Step::Switch {
                    cases: vec![(u64::MAX, Op::Sub, 1)],
                    default: (Op::Shl, 63),
                },
                Step::Loop {
                    limit: 2,
                    op: Op::SignedShr,
                    immediate: 3,
                },
            ],
            buffers: None,
            contract: None,
        }
    }

    #[test]
    fn emitted_program_is_stratified_and_masks_shift_counts() {
        let source = source(&sample());
        assert!(source.contains(".decl acc(i: unsigned, k: unsigned, x: unsigned)"));
        assert!(source.contains("(rhs band 63)"));
        assert!(source.contains("!label_2(x)"));
        assert!(source.contains("loop_3(i, j + 1"));
        assert!(source.contains(&format!("bxor {SIGN_BIT}")));
        assert!(!source.contains("souffle-needs-rules"));
        assert!(source.contains(".output result"));
    }

    #[test]
    fn stores_keep_only_the_last_value_for_one_output_index() {
        let mut case = sample();
        case.buffers = Some(crate::case::Buffers {
            input: vec![7, 9],
            output_len: 2,
        });
        case.steps = vec![
            Step::Load { index: 0 },
            Step::Store { index: 1 },
            Step::Scalar {
                op: Op::Add,
                immediate: 0,
            },
            Step::Store { index: 1 },
        ];
        let source = source(&case);
        let result_stores: Vec<_> = source
            .lines()
            .filter(|line| line.contains("v) :- store_"))
            .collect();
        assert_eq!(result_stores.len(), 1, "{result_stores:?}");
        assert!(result_stores[0].contains("store_3(i, 1, v)"));
        assert!(source.contains("stored(1)."));
        assert!(source.contains("!stored(idx)"));
    }
}
