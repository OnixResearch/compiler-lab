use crate::case::Case;
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
use std::fmt::Write;

/// The caller must supply a valid case.
pub fn source(case: &Case) -> String {
    case.validate().expect("Swift source needs a valid case");
    let mut source = String::from(
        "func rotl64(_ value: UInt64, _ shift: UInt64) -> UInt64 {\n    let amount = shift & 63\n    return (value << amount) | (value >> ((64 &- amount) & 63))\n}\n\n@inline(never)\nfunc generated(_ input: UInt64, _ y: UInt64) -> UInt64 {\n    var x = input\n",
    );
    if let Some(buffers) = &case.buffers {
        source = source.replace(
            "_ input: UInt64, _ y: UInt64)",
            "_ input: UInt64, _ y: UInt64, _ bufferInput: [UInt64], _ output: inout [UInt64])",
        );
        for index in 0..buffers.output_len {
            writeln!(source, "    output[{index}] = 0").unwrap();
        }
    }
    for step in &case.steps {
        match *step {
            Step::Load { index } => writeln!(source, "    x = bufferInput[{index}]").unwrap(),
            Step::Store { index } => writeln!(source, "    output[{index}] = x").unwrap(),
            Step::Scalar { op, immediate } => {
                writeln!(
                    source,
                    "    x = {}",
                    swift_op(op, "x", &format!("y ^ UInt64({immediate})"))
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
                let rhs = format!("y ^ UInt64({immediate})");
                let comparison = match condition {
                    Condition::Equal => format!("x == (y ^ UInt64({pivot}))"),
                    Condition::UnsignedLess => format!("x < (y ^ UInt64({pivot}))"),
                    Condition::SignedLess => {
                        format!("Int64(bitPattern: x) < Int64(bitPattern: y ^ UInt64({pivot}))")
                    }
                };
                writeln!(source, "    if {comparison} {{").unwrap();
                writeln!(source, "        x = {}", swift_op(then_op, "x", &rhs)).unwrap();
                source.push_str("    } else {\n");
                writeln!(source, "        x = {}", swift_op(else_op, "x", &rhs)).unwrap();
                source.push_str("    }\n");
            }
            Step::Switch { ref cases, default } => {
                source.push_str("    switch x {\n");
                for &(label, op, immediate) in cases {
                    writeln!(source, "    case {label}:").unwrap();
                    writeln!(
                        source,
                        "        x = {}",
                        swift_op(op, "x", &format!("y ^ UInt64({immediate})"))
                    )
                    .unwrap();
                }
                source.push_str("    default:\n");
                writeln!(
                    source,
                    "        x = {}",
                    swift_op(default.0, "x", &format!("y ^ UInt64({})", default.1))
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
                    "    for index in UInt64(0)..<(y % UInt64({})) {{",
                    u64::from(limit) + 1
                )
                .unwrap();
                writeln!(
                    source,
                    "        x = {}",
                    swift_op(op, "x", &format!("y ^ UInt64({immediate}) ^ index"))
                )
                .unwrap();
                source.push_str("    }\n");
            }
        }
    }
    source.push_str("    return x ^ rotl64(y, 17)\n}\n\nlet inputs: [(UInt64, UInt64)] = [\n");
    for [a, b] in &case.inputs {
        writeln!(source, "    (UInt64({a}), UInt64({b})),").unwrap();
    }
    source.push_str("]\n");
    if let Some(buffers) = &case.buffers {
        source.push_str("let bufferInput: [UInt64] = [");
        for word in &buffers.input {
            write!(source, "UInt64({word}),").unwrap();
        }
        source.push_str("]\n");
        writeln!(
            source,
            "var output = [UInt64](repeating: 0, count: {})",
            buffers.output_len
        )
        .unwrap();
        source.push_str("for (a, b) in inputs {\n    print(generated(a, b, bufferInput, &output))\n    for word in output { print(word) }\n}\n");
    } else {
        source.push_str("for (a, b) in inputs {\n    print(generated(a, b))\n}\n");
    }
    source
}

fn swift_op(op: Op, x: &str, rhs: &str) -> String {
    match op {
        Op::Add => format!("{x} &+ ({rhs})"),
        Op::Sub => format!("{x} &- ({rhs})"),
        Op::Mul => format!("{x} &* ({rhs})"),
        Op::Xor => format!("{x} ^ ({rhs})"),
        Op::And => format!("{x} & ({rhs})"),
        Op::Or => format!("{x} | ({rhs})"),
        Op::Shl => format!("{x} << (({rhs}) & 63)"),
        Op::Shr => format!("{x} >> (({rhs}) & 63)"),
        Op::SignedShr => {
            format!("UInt64(bitPattern: Int64(bitPattern: {x}) >> (({rhs}) & 63))")
        }
        Op::RotateLeft => format!("rotl64({x}, ({rhs}) & 63)"),
    }
}
