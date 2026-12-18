//! Datalog sources for bottom-up relational evaluation.
//!
//! The accumulator becomes a relation indexed by input number and step number.
//! Every operation is an unsigned functor expression, so the engine evaluates the same bits.
//! Signed comparison uses the sign-bit flip, and arithmetic shift fills the high bits explicitly.
//! Each loop becomes a per-step recursive relation, and each switch becomes one rule per label plus a default rule.
//! Case schema 2 chains a `checksum` relation through every step.
//! A save slot reads the accumulator of its last Save step, so no slot needs its own relation.

use crate::case::Case;
use crate::evaluator::{Condition, Operand, SLOTS, Step};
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
/// The masks of the portable bit count and byte swap formulas.
const ODD_BITS: u64 = 0x5555_5555_5555_5555;
const BIT_PAIRS: u64 = 0x3333_3333_3333_3333;
const NIBBLES: u64 = 0x0f0f_0f0f_0f0f_0f0f;
const BYTE_SUM: u64 = 0x0101_0101_0101_0101;
const ODD_BYTES: u64 = 0x00ff_00ff_00ff_00ff;
const ODD_HALVES: u64 = 0x0000_ffff_0000_ffff;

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
        Op::UnsignedMin => format!("min({x}, {rhs})"),
        Op::UnsignedMax => format!("max({x}, {rhs})"),
        Op::SignedMin => format!("min({x} bxor {SIGN_BIT}, {rhs} bxor {SIGN_BIT}) bxor {SIGN_BIT}"),
        Op::SignedMax => format!("max({x} bxor {SIGN_BIT}, {rhs} bxor {SIGN_BIT}) bxor {SIGN_BIT}"),
        _ => unreachable!("{op:?} needs more than one functor expression"),
    }
}

/// One rule of an operation: the extra body goals and the new word.
struct Arm {
    goals: Vec<String>,
    value: String,
}

impl Arm {
    fn new(goals: &[&str], value: impl Into<String>) -> Self {
        Self {
            goals: goals.iter().map(|goal| (*goal).to_owned()).collect(),
            value: value.into(),
        }
    }
}

/// Bind the portable 64-bit population count of `value` and return its variable.
fn pop_count(goals: &mut Vec<String>, value: &str) -> String {
    goals.push(format!(
        "pc_a = ({value} - (({value} bshru 1) band {ODD_BITS}))"
    ));
    goals.push(format!(
        "pc_b = ((pc_a band {BIT_PAIRS}) + ((pc_a bshru 2) band {BIT_PAIRS}))"
    ));
    goals.push(format!("pc_c = ((pc_b + (pc_b bshru 4)) band {NIBBLES})"));
    goals.push(format!("pc = ((pc_c * {BYTE_SUM}) bshru 56)"));
    "pc".to_owned()
}

/// Bind the 64-bit leading zero count of `value`. Zero has 64 leading zeros.
fn leading_zeros(goals: &mut Vec<String>, value: &str) -> String {
    let mut previous = value.to_owned();
    for (number, shift) in [1, 2, 4, 8, 16, 32].into_iter().enumerate() {
        let name = format!("lz_{number}");
        goals.push(format!(
            "{name} = ({previous} bor ({previous} bshru {shift}))"
        ));
        previous = name;
    }
    let ones = pop_count(goals, &previous);
    format!("(64 - {ones})")
}

/// Bind the 64-bit trailing zero count of `value`. Zero has 64 trailing zeros.
fn trailing_zeros(goals: &mut Vec<String>, value: &str) -> String {
    goals.push(format!("tz = (({value} band (0 - {value})) - 1)"));
    pop_count(goals, "tz")
}

/// Bind the 64-bit byte reversal of `value`.
fn byte_swap(goals: &mut Vec<String>, value: &str) -> String {
    goals.push(format!(
        "bs_a = ((({value} band {ODD_BYTES}) bshl 8) bor (({value} bshru 8) band {ODD_BYTES}))"
    ));
    goals.push(format!(
        "bs_b = (((bs_a band {ODD_HALVES}) bshl 16) bor ((bs_a bshru 16) band {ODD_HALVES}))"
    ));
    "((bs_b bshl 32) bor (bs_b bshru 32))".to_owned()
}

/// Bind the truncated signed quotient or remainder of two 64-bit words through magnitudes.
///
/// The caller excludes a zero divisor. Each negation is `(v bxor (0 - sign)) + sign`.
fn signed_quotient(goals: &mut Vec<String>, x: &str, rhs: &str, remainder: bool) -> String {
    goals.push(format!("sq_x = ({x} bshru 63)"));
    goals.push(format!("sq_r = ({rhs} bshru 63)"));
    goals.push(format!("sq_mx = (({x} bxor (0 - sq_x)) + sq_x)"));
    goals.push(format!("sq_mr = (({rhs} bxor (0 - sq_r)) + sq_r)"));
    if remainder {
        goals.push("sq_q = (sq_mx % sq_mr)".to_owned());
        "((sq_q bxor (0 - sq_x)) + sq_x)".to_owned()
    } else {
        goals.push("sq_q = (sq_mx / sq_mr)".to_owned());
        goals.push("sq_s = (sq_x bxor sq_r)".to_owned());
        "((sq_q bxor (0 - sq_s)) + sq_s)".to_owned()
    }
}

/// The guarded rules of a division or remainder over the words `x` and `rhs`.
///
/// `minimum` and `all` give the overflowing pair at this width.
/// `signed` names the sign-extended words that the signed quotient reads.
/// Each guard literal takes the unsigned suffix. A word that a lone literal binds
/// otherwise compares unequal to the same bare literal, so a guard could fail silently.
fn division_arms(
    op: Op,
    (x, rhs): (&str, &str),
    (minimum, all): (u64, u64),
    signed: (&str, &str),
) -> Vec<Arm> {
    let zero = format!("{rhs} = 0u");
    let nonzero = format!("{rhs} != 0u");
    match op {
        Op::UnsignedDiv | Op::UnsignedRem => {
            let operator = if op == Op::UnsignedDiv { "/" } else { "%" };
            vec![
                Arm::new(&[&zero], x),
                Arm::new(&[&nonzero], format!("{x} {operator} {rhs}")),
            ]
        }
        Op::SignedDiv | Op::SignedRem => {
            let overflow = [format!("{x} = {minimum}u"), format!("{rhs} = {all}u")];
            let mut goals = vec![
                nonzero,
                format!("(({x} bxor {minimum}u) bor ({rhs} bxor {all}u)) != 0u"),
            ];
            let value = signed_quotient(&mut goals, signed.0, signed.1, op == Op::SignedRem);
            vec![
                Arm::new(&[&zero], x),
                Arm::new(&[&overflow[0], &overflow[1]], x),
                Arm { goals, value },
            ]
        }
        _ => unreachable!("{op:?} is no division"),
    }
}

/// The rules of one schema 2 operation over 64-bit words `x` and `rhs`.
fn wide_arms(op: Op) -> Vec<Arm> {
    let mut goals = Vec::new();
    let value = match op {
        Op::UnsignedDiv | Op::UnsignedRem | Op::SignedDiv | Op::SignedRem => {
            return division_arms(op, ("x", "rhs"), (SIGN_BIT, ALL_ONES), ("x", "rhs"));
        }
        Op::LeadingZeros => leading_zeros(&mut goals, "x"),
        Op::TrailingZeros => trailing_zeros(&mut goals, "x"),
        Op::PopCount => pop_count(&mut goals, "x"),
        Op::ByteSwap => byte_swap(&mut goals, "x"),
        other => expression(other, "x", "rhs"),
    };
    vec![Arm { goals, value }]
}

/// The rules of one narrow operation over the masked words `n` and `r`.
///
/// The signed operations bind `sn` and `sr`, the sign-extended words.
/// The head masks the value to the width, so no rule needs to.
fn narrow_arms(op: Op, bits: u32) -> Vec<Arm> {
    let top = bits - 1;
    let sign = 1_u64 << top;
    let all = (1_u64 << bits) - 1;
    let extend = [
        format!("sn = ((n bxor {sign}) - {sign})"),
        format!("sr = ((r bxor {sign}) - {sign})"),
    ];
    let mut goals = Vec::new();
    let value = match op {
        Op::Shl => format!("n bshl (r band {top})"),
        Op::Shr => format!("n bshru (r band {top})"),
        Op::SignedShr => {
            goals.push(extend[0].clone());
            goals.push("sm = (0 - (sn bshru 63))".to_owned());
            format!("((sn bxor sm) bshru (r band {top})) bxor sm")
        }
        Op::RotateLeft => {
            return vec![
                Arm::new(&[&format!("(r band {top}u) = 0u")], "n"),
                Arm::new(
                    &[&format!("t = (r band {top}u)"), "t != 0u"],
                    format!("(n bshl t) bor (n bshru ({bits} - t))"),
                ),
            ];
        }
        Op::UnsignedDiv | Op::UnsignedRem => {
            return division_arms(op, ("n", "r"), (sign, all), ("n", "r"));
        }
        Op::SignedDiv | Op::SignedRem => {
            let mut arms = division_arms(op, ("n", "r"), (sign, all), ("sn", "sr"));
            let general = arms
                .last_mut()
                .expect("a signed division has a general rule");
            general.goals.splice(0..0, extend.iter().cloned());
            return arms;
        }
        Op::SignedMin | Op::SignedMax => {
            goals.extend(extend.iter().cloned());
            expression(op, "sn", "sr")
        }
        Op::LeadingZeros => format!("{} - {}", leading_zeros(&mut goals, "n"), 64 - bits),
        Op::TrailingZeros => trailing_zeros(&mut goals, &format!("(n bor {})", 1_u64 << bits)),
        Op::PopCount => pop_count(&mut goals, "n"),
        Op::ByteSwap => format!("{} bshru {}", byte_swap(&mut goals, "n"), 64 - bits),
        other => expression(other, "n", "r"),
    };
    vec![Arm { goals, value }]
}

/// The body atoms and the value expression of one right operand.
///
/// `saves` holds the step of the last Save into each slot, whose accumulator the slot keeps.
fn operand(
    operand: Operand,
    immediate: u64,
    saves: &[Option<usize>; SLOTS],
) -> (Option<String>, String) {
    match operand {
        Operand::Mixed => (None, format!("y bxor {}", literal(immediate))),
        // A lone literal takes the unsigned suffix. Without it, Souffle types the word as a number.
        Operand::Constant => (None, format!("{}u", literal(immediate))),
        Operand::Input => (None, "y".to_owned()),
        Operand::First => (
            Some("in_pair(i, first, _first_y)".to_owned()),
            "first".to_owned(),
        ),
        Operand::Saved(slot) => match saves[slot] {
            Some(step) => (Some(format!("acc(i, {step}, saved)")), "saved".to_owned()),
            None => (None, "0u".to_owned()),
        },
    }
}

/// The body that binds `rhs` for one step after the goals in `prefix`.
///
/// `counter` appends a loop counter to the operand word.
fn step_body(
    prefix: &str,
    (source, immediate): (Operand, u64),
    saves: &[Option<usize>; SLOTS],
    counter: Option<&str>,
) -> String {
    let (atom, value) = operand(source, immediate, saves);
    let mut body = prefix.to_owned();
    if let Some(atom) = atom {
        write!(body, ", {atom}").unwrap();
    }
    match counter {
        Some(counter) => write!(body, ", rhs = ({value} bxor {counter})").unwrap(),
        None => write!(body, ", rhs = ({value})").unwrap(),
    }
    body
}

/// Append the rules of one narrow step onto one successor head.
fn narrow_transform(
    out: &mut String,
    (bits, signed, op): (u32, bool, Op),
    head: &dyn Fn(&str) -> String,
    body: &str,
) {
    let all = (1_u64 << bits) - 1;
    let sign = 1_u64 << (bits - 1);
    for arm in narrow_arms(op, bits) {
        let masked = format!("(({}) band {all})", arm.value);
        let value = if signed {
            format!("({masked} bxor {sign}) - {sign}")
        } else {
            masked
        };
        let mut goals = format!("{body}, n = (x band {all}), r = (rhs band {all})");
        for goal in &arm.goals {
            write!(goals, ", {goal}").unwrap();
        }
        writeln!(out, "{} :- {goals}.", head(&value)).unwrap();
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
        Op::Add | Op::Sub | Op::Mul | Op::Xor | Op::And | Op::Or | Op::Shl | Op::Shr => {
            writeln!(out, "{} :- {body}.", head(&expression(op, "x", "rhs"))).unwrap();
        }
        other => {
            for arm in wide_arms(other) {
                let mut goals = body.to_owned();
                for goal in &arm.goals {
                    write!(goals, ", {goal}").unwrap();
                }
                writeln!(out, "{} :- {goals}.", head(&arm.value)).unwrap();
            }
        }
    }
}

/// Emit a stratified Datalog program for a valid case.
pub fn source(case: &Case) -> String {
    case.validate().expect("Datalog source needs a valid case");
    let observed = case.observes_every_step();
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
    if observed {
        out.push_str(".decl checksum(i: unsigned, k: unsigned, h: unsigned)\n");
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
    if observed {
        out.push_str("checksum(i, 0, 0) :- in_pair(i, _x, _y).\n");
    }

    let mut stores: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
    let mut saves: [Option<usize>; SLOTS] = [None; SLOTS];
    for (index, step) in case.steps.iter().enumerate() {
        let next = index + 1;
        let head = |value: &str| format!("acc(i, {next}, {value})");
        let current = format!("acc(i, {index}, x), val(i, y)");
        match *step {
            Step::Scalar {
                op,
                immediate,
                operand,
                ..
            } => {
                let body = step_body(&current, (operand, immediate), &saves, None);
                transform(&mut out, op, &head, &body);
            }
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
                operand,
                mask,
                ..
            } => {
                let pivot = format!("y bxor {}", literal(pivot));
                let base = step_body(&current, (operand, immediate), &saves, None);
                let (then_test, else_test) = match condition {
                    Condition::Equal if mask != u64::MAX => {
                        let mask = literal(mask);
                        (
                            format!("(x band {mask}) = (({pivot}) band {mask})"),
                            format!("(x band {mask}) != (({pivot}) band {mask})"),
                        )
                    }
                    _ => (
                        comparison(condition, "x", &pivot),
                        opposite(condition, "x", &pivot),
                    ),
                };
                let then_body = format!("{base}, {then_test}");
                let else_body = format!("{base}, {else_test}");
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
                operand,
            } => {
                let bound = literal(u64::from(limit) + 1);
                writeln!(out, "loop_{index}(i, 0, x) :- acc(i, {index}, x).").unwrap();
                let next_head = |value: &str| format!("loop_{index}(i, j + 1, {value})");
                let body = step_body(
                    &format!("loop_{index}(i, j, x), val(i, y), j < (y % {bound})"),
                    (operand, immediate),
                    &saves,
                    Some("j"),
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
            Step::Save { slot } => {
                writeln!(out, "acc(i, {next}, x) :- acc(i, {index}, x).").unwrap();
                saves[slot] = Some(index);
            }
            Step::Narrow {
                bits,
                signed,
                op,
                immediate,
                operand,
            } => {
                let body = step_body(&current, (operand, immediate), &saves, None);
                narrow_transform(&mut out, (bits, signed, op), &head, &body);
            }
        }
        if observed {
            writeln!(
                out,
                "checksum(i, {next}, ((h bshl 7) bor (h bshru 57)) bxor x) :- checksum(i, {index}, h), acc(i, {next}, x)."
            )
            .unwrap();
        }
    }
    let final_step = case.steps.len();
    if observed {
        writeln!(
            out,
            "result(i, 0, h bxor ((y bshl 17) bor (y bshru 47))) :- checksum(i, {final_step}, h), val(i, y)."
        )
        .unwrap();
    } else {
        writeln!(
            out,
            "result(i, 0, x bxor ((y bshl 17) bor (y bshru 47))) :- acc(i, {final_step}, x), val(i, y)."
        )
        .unwrap();
    }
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
                Step::scalar(Op::SignedShr, 0),
                Step::branch(Condition::SignedLess, 1 << 63, Op::RotateLeft, Op::Mul, 0),
                Step::Switch {
                    cases: vec![(u64::MAX, Op::Sub, 1)],
                    default: (Op::Shl, 63),
                },
                Step::repeat(2, Op::SignedShr, 3),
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
            Step::scalar(Op::Add, 0),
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
