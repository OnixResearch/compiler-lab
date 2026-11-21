use crate::case::Case;
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
use std::fmt::Write;

fn operation(op: Op, x: &str, rhs: &str) -> String {
    match op {
        Op::Add => format!("({x} + {rhs})"),
        Op::Sub => format!("({x} - {rhs})"),
        Op::Mul => format!("({x} * {rhs})"),
        Op::Xor => format!("({x} ^^^ {rhs})"),
        Op::And => format!("({x} &&& {rhs})"),
        Op::Or => format!("({x} ||| {rhs})"),
        Op::Shl => format!("({x} <<< (({rhs}).toNat % 64))"),
        Op::Shr => format!("({x} >>> (({rhs}).toNat % 64))"),
        Op::SignedShr => format!("BitVec.sshiftRight {x} (({rhs}).toNat % 64)"),
        Op::RotateLeft => format!("BitVec.rotateLeft {x} (({rhs}).toNat % 64)"),
        _ => unreachable!("The RISC-V proof accepts case schema 1 operations only"),
    }
}

pub fn append(text: &mut String, case: &Case, changed: bool) {
    text.push_str("def capturedSpec (x y : BitVec 64) : BitVec 64 :=\n  let v0 := x\n");
    let mut current = 0;
    for step in &case.steps {
        match *step {
            Step::Scalar { op, immediate, .. } => {
                let value = operation(
                    op,
                    &format!("v{current}"),
                    &format!("(y ^^^ {immediate}#64)"),
                );
                current += 1;
                writeln!(text, "  let v{current} := {value}").unwrap();
            }
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
                ..
            } => {
                let x = format!("v{current}");
                let pivot = format!("(y ^^^ {pivot}#64)");
                let test = match condition {
                    Condition::Equal => format!("{x} = {pivot}"),
                    Condition::UnsignedLess => format!("{x}.toNat < {pivot}.toNat"),
                    Condition::SignedLess => format!("{x}.toInt < {pivot}.toInt"),
                };
                let rhs = format!("(y ^^^ {immediate}#64)");
                current += 1;
                writeln!(
                    text,
                    "  let v{current} := if {test} then {} else {}",
                    operation(then_op, &x, &rhs),
                    operation(else_op, &x, &rhs)
                )
                .unwrap();
            }
            Step::Switch { ref cases, default } => {
                let x = format!("v{current}");
                let mut value = operation(default.0, &x, &format!("(y ^^^ {}#64)", default.1));
                for &(label, op, immediate) in cases.iter().rev() {
                    value = format!(
                        "if {x} = {label}#64 then {} else ({value})",
                        operation(op, &x, &format!("(y ^^^ {immediate}#64)"))
                    );
                }
                current += 1;
                writeln!(text, "  let v{current} := {value}").unwrap();
            }
            Step::Loop {
                limit,
                op,
                immediate,
                ..
            } => {
                for index in 0..limit {
                    let x = format!("v{current}");
                    let rhs = format!("(y ^^^ {immediate}#64 ^^^ {index}#64)");
                    current += 1;
                    writeln!(
                        text,
                        "  let v{current} := if {index} < y.toNat % {} then {} else {x}",
                        u64::from(limit) + 1,
                        operation(op, &x, &rhs)
                    )
                    .unwrap();
                }
            }
            Step::Load { .. } | Step::Store { .. } => {
                unreachable!("The scalar proof rejects data buffers")
            }
            Step::Save { .. } | Step::Narrow { .. } => {
                unreachable!("The RISC-V proof accepts case schema 1 steps only")
            }
        }
    }
    writeln!(
        text,
        "  v{current} ^^^ BitVec.rotateLeft y 17{}\n",
        if changed { " ^^^ 1#64" } else { "" }
    )
    .unwrap();
}
