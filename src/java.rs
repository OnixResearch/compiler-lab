use crate::case::Case;
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
use std::fmt::Write;

/// Emit a standalone Java program with a stable class name.
pub fn source(case: &Case) -> String {
    case.validate().expect("Java source needs a valid case");
    let mut source = String::from(
        "public final class Case {\n    private static long generated(long input, long y) {\n        long x = input;\n",
    );
    if let Some(buffers) = &case.buffers {
        source = source.replace(
            "long input, long y)",
            "long input, long y, long[] bufferInput, long[] output)",
        );
        for index in 0..buffers.output_len {
            writeln!(source, "        output[{index}] = 0L;").unwrap();
        }
    }
    for step in &case.steps {
        match *step {
            Step::Load { index } => writeln!(source, "        x = bufferInput[{index}];").unwrap(),
            Step::Store { index } => writeln!(source, "        output[{index}] = x;").unwrap(),
            Step::Scalar { op, immediate } => {
                writeln!(
                    source,
                    "        x = {};",
                    java_op(op, "x", &format!("y ^ {}", literal(immediate)))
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
                let rhs = format!("y ^ {}", literal(immediate));
                let comparison = match condition {
                    Condition::Equal => format!("x == (y ^ {})", literal(pivot)),
                    Condition::UnsignedLess => {
                        format!("Long.compareUnsigned(x, y ^ {}) < 0", literal(pivot))
                    }
                    Condition::SignedLess => format!("x < (y ^ {})", literal(pivot)),
                };
                writeln!(source, "        if ({comparison}) {{").unwrap();
                writeln!(source, "            x = {};", java_op(then_op, "x", &rhs)).unwrap();
                source.push_str("        } else {\n");
                writeln!(source, "            x = {};", java_op(else_op, "x", &rhs)).unwrap();
                source.push_str("        }\n");
            }
            Step::Switch { ref cases, default } => {
                // Java long selectors need preview features for switch.
                for (index, &(label, op, immediate)) in cases.iter().enumerate() {
                    let prefix = if index == 0 { "if" } else { "} else if" };
                    writeln!(source, "        {prefix} (x == {}) {{", literal(label)).unwrap();
                    writeln!(
                        source,
                        "            x = {};",
                        java_op(op, "x", &format!("y ^ {}", literal(immediate)))
                    )
                    .unwrap();
                }
                if !cases.is_empty() {
                    source.push_str("        } else {\n");
                }
                writeln!(
                    source,
                    "        {}x = {};",
                    if cases.is_empty() { "" } else { "    " },
                    java_op(default.0, "x", &format!("y ^ {}", literal(default.1)))
                )
                .unwrap();
                if !cases.is_empty() {
                    source.push_str("        }\n");
                }
            }
            Step::Loop {
                limit,
                op,
                immediate,
            } => {
                writeln!(
                    source,
                    "        {{\n        long count = Long.remainderUnsigned(y, {}L);",
                    u64::from(limit) + 1
                )
                .unwrap();
                source.push_str("        for (long index = 0; index < count; index++) {\n");
                writeln!(
                    source,
                    "            x = {};",
                    java_op(op, "x", &format!("y ^ {} ^ index", literal(immediate)),)
                )
                .unwrap();
                source.push_str("        }\n        }\n");
            }
        }
    }
    source.push_str(
        "        return x ^ Long.rotateLeft(y, 17);\n    }\n\n    public static void main(String[] args) {\n        long[][] inputs = new long[][] {\n",
    );
    for [a, b] in &case.inputs {
        writeln!(source, "            {{{}, {}}},", literal(*a), literal(*b)).unwrap();
    }
    source.push_str("        };\n");
    if let Some(buffers) = &case.buffers {
        source.push_str("        long[] bufferInput = new long[] {");
        for word in &buffers.input {
            write!(source, "{},", literal(*word)).unwrap();
        }
        writeln!(
            source,
            "}};\n        long[] output = new long[{}];",
            buffers.output_len
        )
        .unwrap();
        source.push_str("        for (long[] input : inputs) {\n            System.out.println(Long.toUnsignedString(generated(input[0], input[1], bufferInput, output)));\n            for (long word : output) System.out.println(Long.toUnsignedString(word));\n        }\n    }\n}\n");
    } else {
        source.push_str("        for (long[] input : inputs) {\n            System.out.println(Long.toUnsignedString(generated(input[0], input[1])));\n        }\n    }\n}\n");
    }
    source
}

fn literal(value: u64) -> String {
    let signed = value as i64;
    if signed == i64::MIN {
        "Long.MIN_VALUE".to_owned()
    } else {
        format!("{signed}L")
    }
}

fn java_op(op: Op, x: &str, rhs: &str) -> String {
    match op {
        Op::Add => format!("{x} + ({rhs})"),
        Op::Sub => format!("{x} - ({rhs})"),
        Op::Mul => format!("{x} * ({rhs})"),
        Op::Xor => format!("{x} ^ ({rhs})"),
        Op::And => format!("{x} & ({rhs})"),
        Op::Or => format!("{x} | ({rhs})"),
        Op::Shl => format!("{x} << (int)(({rhs}) & 63L)"),
        Op::Shr => format!("{x} >>> (int)(({rhs}) & 63L)"),
        Op::SignedShr => format!("{x} >> (int)(({rhs}) & 63L)"),
        Op::RotateLeft => format!("Long.rotateLeft({x}, (int)(({rhs}) & 63L))"),
    }
}
