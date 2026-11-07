use crate::case::Case;
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
use std::fmt::Write;

fn operation(op: Op, x: &str, rhs: &str) -> String {
    match op {
        Op::Add => format!("word_add ({x}) ({rhs})"),
        Op::Sub => format!("word_sub ({x}) ({rhs})"),
        Op::Mul => format!("word_mul ({x}) ({rhs})"),
        Op::Xor => format!("word_xor ({x}) ({rhs})"),
        Op::And => format!("word_and ({x}) ({rhs})"),
        Op::Or => format!("word_or ({x}) ({rhs})"),
        Op::Shl => format!("word_shl ({x}) (val ({rhs}) MOD 64)"),
        Op::Shr => format!("word_ushr ({x}) (val ({rhs}) MOD 64)"),
        Op::SignedShr => format!("word_ishr ({x}) (val ({rhs}) MOD 64)"),
        Op::RotateLeft => format!("word_rol ({x}) (val ({rhs}) MOD 64)"),
    }
}

pub fn case_term(case: &Case) -> String {
    let mut result = String::from("LabProgram [");
    if let Some(buffers) = &case.buffers {
        for (index, word) in buffers.input.iter().enumerate() {
            if index != 0 {
                result.push(';');
            }
            write!(result, "word {word}").unwrap();
        }
    }
    write!(
        result,
        "] {} [",
        case.buffers
            .as_ref()
            .map_or(0, |buffers| buffers.output_len)
    )
    .unwrap();
    for (index, step) in case.steps.iter().enumerate() {
        if index != 0 {
            result.push(';');
        }
        match *step {
            Step::Scalar { op, immediate } => {
                write!(result, "LabScalar {} {immediate}", operation_term(op)).unwrap();
            }
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
            } => {
                let condition = match condition {
                    Condition::Equal => "LabEqual",
                    Condition::UnsignedLess => "LabUnsignedLess",
                    Condition::SignedLess => "LabSignedLess",
                };
                write!(
                    result,
                    "LabBranch {condition} {pivot} {} {} {immediate}",
                    operation_term(then_op),
                    operation_term(else_op)
                )
                .unwrap();
            }
            Step::Loop {
                limit,
                op,
                immediate,
            } => {
                write!(result, "LabLoop {limit} {} {immediate}", operation_term(op)).unwrap();
            }
            Step::Load { index } => write!(result, "LabLoad {index}").unwrap(),
            Step::Store { index } => write!(result, "LabStore {index}").unwrap(),
            Step::Switch {
                ref cases,
                default: (op, immediate),
            } => {
                result.push_str("LabSwitch [");
                for (index, (label, op, immediate)) in cases.iter().enumerate() {
                    if index != 0 {
                        result.push(';');
                    }
                    write!(result, "({label},{},{immediate})", operation_term(*op)).unwrap();
                }
                write!(result, "] ({},{immediate})", operation_term(op)).unwrap();
            }
        }
    }
    result.push(']');
    result
}

fn operation_term(op: Op) -> &'static str {
    match op {
        Op::Add => "LabAdd",
        Op::Sub => "LabSub",
        Op::Mul => "LabMul",
        Op::Xor => "LabXor",
        Op::And => "LabAnd",
        Op::Or => "LabOr",
        Op::Shl => "LabShl",
        Op::Shr => "LabShr",
        Op::SignedShr => "LabSignedShr",
        Op::RotateLeft => "LabRotateLeft",
    }
}

pub fn expression(case: &Case) -> String {
    render(case, false)
}

pub fn recursive_expression(case: &Case) -> String {
    render(case, true)
}

fn render(case: &Case, recursive: bool) -> String {
    let mut result = String::from("let v0 = x in\n");
    let mut current = 0;
    for (step_index, step) in case.steps.iter().enumerate() {
        match *step {
            Step::Scalar { op, immediate } => {
                let x = format!("v{current}");
                let rhs = format!("word_xor y (word {immediate})");
                current += 1;
                writeln!(result, "let v{current} = {} in", operation(op, &x, &rhs)).unwrap();
            }
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
            } => {
                let x = format!("v{current}");
                let pivot = format!("word_xor y (word {pivot})");
                let test = match condition {
                    Condition::Equal => format!("{x} = {pivot}"),
                    Condition::UnsignedLess => format!("val {x} < val ({pivot})"),
                    Condition::SignedLess => format!("ival {x} < ival ({pivot})"),
                };
                let rhs = format!("word_xor y (word {immediate})");
                current += 1;
                writeln!(
                    result,
                    "let v{current} = if {test} then ({}) else ({}) in",
                    operation(then_op, &x, &rhs),
                    operation(else_op, &x, &rhs)
                )
                .unwrap();
            }
            Step::Loop {
                limit,
                op,
                immediate,
            } => {
                if recursive {
                    let x = format!("v{current}");
                    current += 1;
                    writeln!(
                        result,
                        "let v{current} = lab_iter {} {immediate} y (val y MOD {}) ({x}) in",
                        operation_term(op),
                        u64::from(limit) + 1
                    )
                    .unwrap();
                    continue;
                }
                let x = format!("v{current}");
                current += 1;
                writeln!(
                    result,
                    "let v{current} = lab_unrolled_{step_index}_{limit} ({x}) y in"
                )
                .unwrap();
            }
            Step::Load { index } => {
                let value = case
                    .buffers
                    .as_ref()
                    .expect("A valid load has input buffers")
                    .input[index];
                current += 1;
                writeln!(result, "let v{current} = word {value} in").unwrap();
            }
            Step::Store { .. } => {}
            Step::Switch {
                ref cases,
                default: (op, immediate),
            } => {
                let x = format!("v{current}");
                current += 1;
                write!(result, "let v{current} = ").unwrap();
                for (label, op, immediate) in cases {
                    let rhs = format!("word_xor y (word {immediate})");
                    write!(
                        result,
                        "if {x} = word {label} then ({}) else ",
                        operation(*op, &x, &rhs)
                    )
                    .unwrap();
                }
                let rhs = format!("word_xor y (word {immediate})");
                writeln!(result, "{} in", operation(op, &x, &rhs)).unwrap();
            }
        }
    }
    write!(result, "word_xor v{current} (word_rol y 17)").unwrap();
    result
}

pub fn loop_definitions(case: &Case) -> String {
    let mut result = String::new();
    let mut equivalences = Vec::new();
    for (step_index, step) in case.steps.iter().enumerate() {
        let Step::Loop {
            limit,
            op,
            immediate,
        } = *step
        else {
            continue;
        };
        let name = format!("lab_unrolled_{step_index}");
        let count = u64::from(limit) + 1;
        writeln!(
            result,
            "let {name}_0 = new_definition `{name}_0 (x:int64) (y:int64) = x`;;"
        )
        .unwrap();
        writeln!(result,
            "let {name}_0_equivalence = prove (`!x y:int64. {name}_0 x y = lab_scan {} {immediate} y 0 (val y MOD {count}) x`, REWRITE_TAC[{name}_0; CONJUNCT1 lab_scan]);;",
            operation_term(op)).unwrap();
        for index in 0..limit {
            let next = index + 1;
            let rhs = format!("word_xor (word_xor y (word {immediate})) (word {index})");
            writeln!(result,
                "let {name}_{next} = new_definition `{name}_{next} (x:int64) (y:int64) = let v = {name}_{index} x y in if {index} < val y MOD {count} then ({}) else v`;;",
                operation(op, "v", &rhs)).unwrap();
            writeln!(result,
                "let {name}_{next}_equivalence = prove (`!x y:int64. {name}_{next} x y = lab_scan {} {immediate} y {next} (val y MOD {count}) x`, REWRITE_TAC[{name}_{next}; {name}_{index}_equivalence; el {next} lab_scan_rewrites; lab_operation; LET_DEF; LET_END_DEF]);;",
                operation_term(op)).unwrap();
        }
        equivalences.push(format!("{name}_{limit}_equivalence"));
    }
    writeln!(
        result,
        "let lab_loop_equivalence_rules = [{}];;",
        equivalences.join(";")
    )
    .unwrap();
    result
}

pub fn checks(case: &Case) -> String {
    let mut result = String::from("[\n");
    let stride = 1 + case
        .buffers
        .as_ref()
        .map_or(0, |buffers| buffers.output_len);
    let observations = case.expected();
    for (index, ([a, b], expected)) in case
        .inputs
        .iter()
        .zip(observations.chunks_exact(stride))
        .enumerate()
    {
        let sample = if case.buffers.is_some() {
            2 * index
        } else {
            index
        };
        writeln!(
            result,
            "({sample}, `lab_eval lab_case (word {a}) (word {b})`, `word {}:int64`);",
            expected[0]
        )
        .unwrap();
        if case.buffers.is_some() {
            let output = expected[1..]
                .iter()
                .map(|word| format!("word {word}"))
                .collect::<Vec<_>>()
                .join(";");
            writeln!(
                result,
                "({}, `lab_eval_output lab_case (word {a}) (word {b})`, `[{output}]:int64 list`);",
                sample + 1
            )
            .unwrap();
        }
    }
    result.push(']');
    result
}

/// Definition names that the closed specification evaluation must unfold.
fn unrolled_names(case: &Case) -> Vec<String> {
    let mut names = Vec::new();
    for (step_index, step) in case.steps.iter().enumerate() {
        let Step::Loop { limit, .. } = *step else {
            continue;
        };
        for index in 0..=u64::from(limit) {
            names.push(format!("lab_unrolled_{step_index}_{index}"));
        }
    }
    names
}

/// Prove one closed `lab_spec` value per stored input pair by kernel evaluation.
/// The expected value comes from the reference evaluator.
pub fn sample_theorems(case: &Case, changed: bool) -> String {
    let mut result = String::new();
    let stride = 1 + case
        .buffers
        .as_ref()
        .map_or(0, |buffers| buffers.output_len);
    let observations = case.expected();
    let mut goals = Vec::new();
    for (index, ([a, b], expected)) in case
        .inputs
        .iter()
        .zip(observations.chunks_exact(stride))
        .enumerate()
    {
        let expected = if changed { expected[0] ^ 1 } else { expected[0] };
        goals.push((index, format!("lab_spec (word {a}:int64) (word {b}:int64) = (word {expected}:int64)")));
    }
    result.push_str("[\n");
    for (index, goal) in goals {
        writeln!(result, "({index}, `{goal}`);").unwrap();
    }
    result.push(']');
    result
}

/// The rewrite list for closed specification evaluation.
pub fn sample_rules(case: &Case) -> String {
    let mut names = vec!["lab_spec".to_owned()];
    names.extend(unrolled_names(case));
    names.join(";")
}

pub fn check_count(case: &Case) -> usize {
    case.inputs.len() * if case.buffers.is_some() { 2 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_serialization_keeps_labels_operations_and_default() {
        let case = Case {
            schema: crate::case::SCHEMA,
            seed: 48,
            inputs: vec![[0, 1], [u64::MAX, 2], [7, 9]],
            steps: vec![Step::Switch {
                cases: vec![(0, Op::Add, 0), (u64::MAX, Op::Sub, 7)],
                default: (Op::Xor, 3),
            }],
            buffers: None,
            contract: None,
        };
        case.validate().unwrap();
        assert_eq!(
            case_term(&case),
            "LabProgram [] 0 [LabSwitch [(0,LabAdd,0);(18446744073709551615,LabSub,7)] (LabXor,3)]"
        );
        let specification = expression(&case);
        assert_eq!(specification, recursive_expression(&case));
        assert!(specification.contains("if v0 = word 0 then (word_add"));
        assert!(specification.contains("else if v0 = word 18446744073709551615 then (word_sub"));
        assert!(specification.contains("else word_xor (v0) (word_xor y (word 3)) in"));
        assert_eq!(check_count(&case), 3);
    }
}
