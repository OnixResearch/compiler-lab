use crate::case::Case;
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
use std::fmt::Write;

/// Emit a standalone Kotlin/JVM program for a valid case.
pub fn source(case: &Case) -> String {
    case.validate().expect("Kotlin source needs a valid case");
    let mut source = String::from(
        "private fun generated(initialX: Long, y: Long): Long {\n    var x = initialX\n",
    );
    if let Some(buffers) = &case.buffers {
        source = source.replace(
            "initialX: Long, y: Long)",
            "initialX: Long, y: Long, bufferInput: LongArray, output: LongArray)",
        );
        for index in 0..buffers.output_len {
            writeln!(source, "    output[{index}] = 0L").unwrap();
        }
    }
    for (step_index, step) in case.steps.iter().enumerate() {
        match *step {
            Step::Load { index } => writeln!(source, "    x = bufferInput[{index}]").unwrap(),
            Step::Store { index } => writeln!(source, "    output[{index}] = x").unwrap(),
            Step::Scalar { op, immediate } => {
                writeln!(
                    source,
                    "    x = {}",
                    kotlin_op(op, "x", &format!("y xor {}", literal(immediate)))
                )
                .unwrap();
            }
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
            } => {
                let pivot = format!("(y xor {})", literal(pivot));
                let comparison = match condition {
                    Condition::Equal => format!("x == {pivot}"),
                    Condition::UnsignedLess => {
                        format!("java.lang.Long.compareUnsigned(x, {pivot}) < 0")
                    }
                    Condition::SignedLess => format!("x < {pivot}"),
                };
                let rhs = format!("y xor {}", literal(immediate));
                writeln!(
                    source,
                    "    x = if ({comparison}) {{ {} }} else {{ {} }}",
                    kotlin_op(then_op, "x", &rhs),
                    kotlin_op(else_op, "x", &rhs)
                )
                .unwrap();
            }
            Step::Switch { ref cases, default } => {
                source.push_str("    x = when (x) {\n");
                for &(label, op, immediate) in cases {
                    writeln!(
                        source,
                        "        {} -> {}",
                        literal(label),
                        kotlin_op(op, "x", &format!("y xor {}", literal(immediate)))
                    )
                    .unwrap();
                }
                writeln!(
                    source,
                    "        else -> {}",
                    kotlin_op(default.0, "x", &format!("y xor {}", literal(default.1)))
                )
                .unwrap();
                source.push_str("    }\n");
            }
            Step::Loop {
                limit,
                op,
                immediate,
            } => {
                writeln!(
                    source,
                    "    val count{step_index} = java.lang.Long.remainderUnsigned(y, {}L)",
                    u64::from(limit) + 1
                )
                .unwrap();
                writeln!(source, "    var index{step_index} = 0L").unwrap();
                writeln!(
                    source,
                    "    while (index{step_index} < count{step_index}) {{"
                )
                .unwrap();
                writeln!(
                    source,
                    "        x = {}",
                    kotlin_op(
                        op,
                        "x",
                        &format!("y xor {} xor index{step_index}", literal(immediate))
                    )
                )
                .unwrap();
                writeln!(source, "        index{step_index} += 1L").unwrap();
                source.push_str("    }\n");
            }
        }
    }
    source.push_str(
        "    return x xor java.lang.Long.rotateLeft(y, 17)\n}\n\nfun main() {\n    val inputs = longArrayOf(\n",
    );
    for [a, b] in &case.inputs {
        writeln!(source, "        {}, {},", literal(*a), literal(*b)).unwrap();
    }
    source.push_str("    )\n");
    if let Some(buffers) = &case.buffers {
        source.push_str("    val bufferInput = longArrayOf(");
        for word in &buffers.input {
            write!(source, "{},", literal(*word)).unwrap();
        }
        writeln!(
            source,
            ")\n    val output = LongArray({})",
            buffers.output_len
        )
        .unwrap();
        source.push_str("    var index = 0\n    while (index < inputs.size) {\n        println(java.lang.Long.toUnsignedString(generated(inputs[index], inputs[index + 1], bufferInput, output)))\n        for (word in output) println(java.lang.Long.toUnsignedString(word))\n        index += 2\n    }\n}\n");
    } else {
        source.push_str("    var index = 0\n    while (index < inputs.size) {\n        println(java.lang.Long.toUnsignedString(generated(inputs[index], inputs[index + 1])))\n        index += 2\n    }\n}\n");
    }
    source
}

fn literal(value: u64) -> String {
    let signed = value as i64;
    if signed == i64::MIN {
        String::from("Long.MIN_VALUE")
    } else {
        format!("{signed}L")
    }
}

fn kotlin_op(op: Op, x: &str, rhs: &str) -> String {
    match op {
        Op::Add => format!("{x} + ({rhs})"),
        Op::Sub => format!("{x} - ({rhs})"),
        Op::Mul => format!("{x} * ({rhs})"),
        Op::Xor => format!("{x} xor ({rhs})"),
        Op::And => format!("{x} and ({rhs})"),
        Op::Or => format!("{x} or ({rhs})"),
        Op::Shl => format!("{x} shl ((({rhs}) and 63L).toInt())"),
        Op::Shr => format!("{x} ushr ((({rhs}) and 63L).toInt())"),
        Op::SignedShr => format!("{x} shr ((({rhs}) and 63L).toInt())"),
        Op::RotateLeft => {
            format!("java.lang.Long.rotateLeft({x}, (({rhs}) and 63L).toInt())")
        }
    }
}
