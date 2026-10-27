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

pub fn expression(case: &Case) -> String {
    let mut result = String::from("let v0 = x in\n");
    let mut current = 0;
    for step in &case.steps {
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
                for index in 0..limit {
                    let x = format!("v{current}");
                    let rhs = format!("word_xor (word_xor y (word {immediate})) (word {index})");
                    current += 1;
                    writeln!(
                        result,
                        "let v{current} = if {index} < val y MOD {} then ({}) else {x} in",
                        u64::from(limit) + 1,
                        operation(op, &x, &rhs)
                    )
                    .unwrap();
                }
            }
        }
    }
    write!(result, "word_xor v{current} (word_rol y 17)").unwrap();
    result
}
