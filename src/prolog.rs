//! Prolog sources for deterministic integer evaluation.
//!
//! Every value stays non-negative and below `2^64`.
//! ISO `>>` on a negative integer is implementation-defined, so no goal needs it.
//! Each operation masks to 64 bits, and each shift count masks to 63.
//! An arithmetic right shift is a logical shift of a non-negative value plus an explicit sign fill.
//! Each loop is a tail-recursive predicate, and each switch is one clause of guarded arms.

use crate::case::Case;
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
use std::fmt::Write;

/// The bundle program name.
pub const PROGRAM_FILE: &str = "case.pl";
/// The 64-bit mask as a Prolog hexadecimal literal.
const MASK: &str = "0xFFFFFFFFFFFFFFFF";
/// The sign bit as a Prolog hexadecimal literal.
const SIGN_BIT: &str = "0x8000000000000000";
/// The shift mask.
const SHIFT_MASK: &str = "63";

fn literal(value: u64) -> String {
    format!("{value}")
}

/// The right operand of one step: the input word XORed with an immediate.
fn right_operand(y: &str, immediate: u64) -> String {
    format!("xor({y}, {})", literal(immediate))
}

/// The goals of one operation, from `x` onto `next`.
///
/// `tag` keeps the shift and fill variables of each step distinct.
fn transform(op: Op, x: &str, rhs: &str, next: &str, tag: &str) -> Vec<String> {
    let shift = format!("Sh{tag}");
    let fill = format!("Fi{tag}");
    match op {
        Op::Add => vec![format!("{next} is (({x} + {rhs}) /\\ {MASK})")],
        Op::Sub => vec![format!("{next} is (({x} - {rhs}) /\\ {MASK})")],
        Op::Mul => vec![format!("{next} is (({x} * {rhs}) /\\ {MASK})")],
        Op::Xor => vec![format!("{next} is xor({x}, {rhs})")],
        Op::And => vec![format!("{next} is ({x} /\\ {rhs})")],
        Op::Or => vec![format!("{next} is ({x} \\/ {rhs})")],
        Op::Shl => vec![
            format!("{shift} is ({rhs} /\\ {SHIFT_MASK})"),
            format!("{next} is (({x} << {shift}) /\\ {MASK})"),
        ],
        Op::Shr => vec![
            format!("{shift} is ({rhs} /\\ {SHIFT_MASK})"),
            format!("{next} is ({x} >> {shift})"),
        ],
        Op::SignedShr => vec![
            format!("{shift} is ({rhs} /\\ {SHIFT_MASK})"),
            format!(
                "({shift} =:= 0 -> {next} = {x} ; \
                 ({fill} is (64 - {shift}), \
                 (({x} /\\ {SIGN_BIT}) =\\= 0 -> {next} is (({x} >> {shift}) \\/ (({MASK} << {fill}) /\\ {MASK})) \
                 ; {next} is ({x} >> {shift}))))"
            ),
        ],
        Op::RotateLeft => vec![
            format!("{shift} is ({rhs} /\\ {SHIFT_MASK})"),
            format!(
                "({shift} =:= 0 -> {next} = {x} ; \
                 ({fill} is (64 - {shift}), \
                 {next} is ((({x} << {shift}) \\/ ({x} >> {fill})) /\\ {MASK})))"
            ),
        ],
    }
}

fn comparison(condition: Condition, left: &str, right: &str) -> String {
    match condition {
        Condition::Equal => format!("{left} =:= {right}"),
        Condition::UnsignedLess => format!("{left} < {right}"),
        Condition::SignedLess => format!("xor({left}, {SIGN_BIT}) < xor({right}, {SIGN_BIT})"),
    }
}

/// The goals of a switch clause, from the label word onto `next`.
fn switch_clause_body(
    op: Op,
    label: &str,
    y: &str,
    immediate: u64,
    next: &str,
    tag: &str,
) -> Vec<String> {
    let rhs = right_operand(y, immediate);
    transform(op, label, &rhs, next, tag)
}

/// Emit a stratisfied Prolog program for a valid case.
pub fn source(case: &Case) -> String {
    case.validate().expect("Prolog source needs a valid case");
    let mut out = String::from("%% Generated Prolog for one valid case.\n\n");

    for (index, &[x, y]) in case.inputs.iter().enumerate() {
        writeln!(out, "input({index}, {}, {}).", literal(x), literal(y)).unwrap();
    }
    if let Some(buffers) = &case.buffers {
        for (index, word) in buffers.input.iter().enumerate() {
            writeln!(out, "buffer({index}, {}).", literal(*word)).unwrap();
        }
    }
    out.push('\n');

    for (index, step) in case.steps.iter().enumerate() {
        if let Step::Switch { cases, default } = step {
            writeln!(out, "switch_{index}(X, Y, R) :-").unwrap();
            let mut arms = Vec::new();
            for &(label, op, immediate) in cases {
                let body = switch_clause_body(op, "X", "Y", immediate, "R", &format!("c{index}"));
                arms.push(format!("X =:= {} -> ({})", literal(label), body.join(", ")));
            }
            let body =
                switch_clause_body(default.0, "X", "Y", default.1, "R", &format!("d{index}"));
            arms.push(format!("({})", body.join(", ")));
            writeln!(out, "    ({}).", arms.join(" ; ")).unwrap();
            out.push('\n');
        }
        if let Step::Loop {
            limit,
            op,
            immediate,
        } = step
        {
            let body = transform(*op, "X", "Rhs", "X1", &format!("l{index}"));
            writeln!(
                out,
                "loop_{index}(I, N, X, Y, Out) :-\n\
                 \x20 ( I >= N -> Out = X\n\
                 \x20 ; I1 is I + 1, Rhs is xor(xor(Y, {}), I), {},\n\
                 \x20   loop_{index}(I1, N, X1, Y, Out) ).\n",
                literal(*immediate),
                body.join(", ")
            )
            .unwrap();
            writeln!(
                out,
                "loop_run_{index}(X, Y, Out) :-\n\
                 \x20 N is (Y mod {}),\n\
                 \x20 loop_{index}(0, N, X, Y, Out).\n",
                literal(u64::from(*limit) + 1)
            )
            .unwrap();
        }
    }

    out.push_str("%% stored_last(+List, +Index, -Value) keeps the last write for one index.\n");
    out.push_str("stored_last(List, Index, V) :- stored_last(List, Index, 0, V).\n");
    out.push_str("stored_last([], _, V, V).\n");
    out.push_str(
        "stored_last([Index-Value|Rest], Index, _, V) :- !, stored_last(Rest, Index, Value, V).\n",
    );
    out.push_str("stored_last([_|Rest], Index, Acc, V) :- stored_last(Rest, Index, Acc, V).\n\n");

    out.push_str("%% generated(+InputIndex, +X0, +Y, -Result, -StoreList)\n");
    out.push_str("generated(I, X0, Y, R, S) :-\n");
    out.push_str("    S0 = [],\n");
    let mut accumulator = "X0".to_owned();
    let mut stores = "S0".to_owned();
    let mut store_count = 0_usize;
    for (index, step) in case.steps.iter().enumerate() {
        let next = format!("X{}", index + 1);
        match *step {
            Step::Scalar { op, immediate } => {
                let body = transform(
                    op,
                    &accumulator,
                    &right_operand("Y", immediate),
                    &next,
                    &format!("{index}"),
                );
                writeln!(out, "    {},", body.join(", ")).unwrap();
            }
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
            } => {
                let rhs = right_operand("Y", immediate);
                let pivot_term = format!("xor(Y, {})", literal(pivot));
                let then_body = transform(then_op, &accumulator, &rhs, &next, &format!("t{index}"));
                let else_body = transform(else_op, &accumulator, &rhs, &next, &format!("e{index}"));
                writeln!(
                    out,
                    "    ({} -> ({}) ; ({})),",
                    comparison(condition, &accumulator, &pivot_term),
                    then_body.join(", "),
                    else_body.join(", "),
                )
                .unwrap();
            }
            Step::Switch { .. } => {
                writeln!(out, "    switch_{index}({}, Y, {}),", accumulator, next).unwrap();
            }
            Step::Loop { .. } => {
                writeln!(out, "    loop_run_{index}({}, Y, {}),", accumulator, next).unwrap();
            }
            Step::Load { index: buffer } => {
                writeln!(out, "    buffer({buffer}, {}),", next).unwrap();
            }
            Step::Store { index: buffer } => {
                store_count += 1;
                let updated = format!("S{store_count}");
                writeln!(out, "    {updated} = [{buffer}-{accumulator}|{stores}],").unwrap();
                writeln!(out, "    {next} = {accumulator},").unwrap();
                stores = updated;
            }
        }
        accumulator = next;
    }
    writeln!(
        out,
        "    R is ((xor({}, ((Y << 17) \\/ (Y >> 47)))) /\\ {MASK}),",
        accumulator
    )
    .unwrap();
    writeln!(out, "    S = {stores}.").unwrap();
    out.push('\n');

    out.push_str("%% main prints the final word and every output word in model order.\n");
    out.push_str("main :-\n");
    out.push_str("    input(_, X0, Y),\n");
    out.push_str("    once(generated(_, X0, Y, R, S)),\n");
    out.push_str("    format(\"~d~n\", [R]),\n");
    let output_len = case
        .buffers
        .as_ref()
        .map_or(0, |buffers| buffers.output_len);
    for word in 0..output_len {
        writeln!(
            out,
            "    stored_last(S, {word}, W{word}), format(\"~d~n\", [W{word}]),"
        )
        .unwrap();
    }
    out.push_str("    fail.\n");
    out.push_str("main.\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case::{Buffers, SCHEMA};
    use crate::evaluator::Step;

    fn sample() -> Case {
        Case {
            schema: SCHEMA,
            seed: 55,
            inputs: vec![[u64::MAX, 1 << 63], [0, 3]],
            steps: vec![
                Step::Scalar {
                    op: Op::SignedShr,
                    immediate: 0,
                },
                Step::Branch {
                    condition: Condition::SignedLess,
                    pivot: u64::MAX,
                    then_op: Op::RotateLeft,
                    else_op: Op::Mul,
                    immediate: 1,
                },
                Step::Switch {
                    cases: vec![(u64::MAX, Op::Sub, 2), (0, Op::Shl, 63)],
                    default: (Op::Xor, 5),
                },
                Step::Loop {
                    limit: 3,
                    op: Op::SignedShr,
                    immediate: 7,
                },
            ],
            buffers: None,
            contract: None,
        }
    }

    #[test]
    fn emitted_program_keeps_every_shift_operand_non_negative() {
        let source = source(&sample());
        assert!(source.contains(&format!("/\\ {MASK}")));
        assert!(source.contains(&format!("/\\ {SHIFT_MASK}")));
        assert!(source.contains("switch_2(X, Y, R) :-"));
        assert!(source.contains("X =:= 18446744073709551615 -> ("));
        assert!(source.contains("loop_run_3(X3, Y, X4)"));
        for line in source.lines().filter(|line| line.contains(">>")) {
            assert!(!line.contains("- X"), "a subtraction feeds a shift: {line}");
            assert!(
                line.contains("X") || line.contains("x"),
                "a shift needs a named operand: {line}"
            );
        }
        assert!(!source.contains("-> (X0 - "));
    }

    /// The corpus exercises every step shape, including a zero limit and a full buffer.
    fn corpus() -> Vec<Case> {
        let mut cases: Vec<Case> = crate::switch::corpus()
            .into_iter()
            .map(|(_, case)| case)
            .collect();
        for seed in 1..12 {
            cases.push(crate::case::generate(seed, 12));
        }
        cases.push(Case {
            schema: SCHEMA,
            seed: 601,
            inputs: vec![[0, 0], [u64::MAX, u64::MAX]],
            steps: vec![
                Step::Loop {
                    limit: 32,
                    op: Op::RotateLeft,
                    immediate: u64::MAX,
                },
                Step::Store { index: 15 },
                Step::Load { index: 15 },
                Step::Scalar {
                    op: Op::SignedShr,
                    immediate: 63,
                },
            ],
            buffers: Some(Buffers {
                input: (0..16).map(|index| (1_u64 << 63) | index).collect(),
                output_len: 16,
            }),
            contract: None,
        });
        cases
    }

    /// Each goal of the generator ends with a comma, so one clause body stays one sentence.
    #[test]
    fn emitted_generator_keeps_one_comma_per_goal() {
        for case in corpus() {
            let source = source(&case);
            let mut body = source
                .lines()
                .skip_while(|line| !line.starts_with("generated("))
                .skip(1);
            let mut goals = 0;
            for line in body.by_ref() {
                let trimmed = line.trim_start();
                if trimmed.starts_with("S = ") {
                    break;
                }
                if trimmed.is_empty() {
                    continue;
                }
                goals += 1;
                if trimmed.starts_with("S0 = []") {
                    assert!(trimmed.ends_with(','), "seed {}: {trimmed}", case.seed);
                    continue;
                }
                assert!(
                    trimmed.ends_with(','),
                    "seed {}: a goal lacks its comma: {trimmed}",
                    case.seed
                );
            }
            assert!(goals > 0, "seed {}: no goals", case.seed);
            assert_eq!(
                source.matches("main :-").count(),
                1,
                "seed {}: one entry point only",
                case.seed
            );
        }
    }

    #[test]
    fn stores_keep_the_last_value_for_one_output_index() {
        let mut case = sample();
        case.buffers = Some(crate::case::Buffers {
            input: vec![1, 2],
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
        assert!(source.contains("S1 = [1-X1|S0]"));
        assert!(source.contains("S2 = [1-X3|S1]"));
        assert!(source.contains("stored_last(S, 1, W1)"));
        assert!(source.contains("stored_last(S, 0, W0)"));
    }
}
