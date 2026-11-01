use crate::case::Case;
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
use std::fmt::Write;

/// Emit a standalone Go program for a valid case.
pub fn source(case: &Case) -> String {
    case.validate().expect("Go source needs a valid case");
    let mut source = String::from(
        "package main\n\nimport (\n    \"fmt\"\n    \"math/bits\"\n)\n\nfunc signedShr(value uint64, shift uint64) uint64 {\n    amount := shift & 63\n    return uint64(int64(value) >> amount)\n}\n\nfunc generated(input uint64, y uint64) uint64 {\n    x := input\n",
    );
    if let Some(buffers) = &case.buffers {
        source = source.replace(
            "input uint64, y uint64)",
            "input uint64, y uint64, bufferInput []uint64, output []uint64)",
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
                    go_op(op, "x", &format!("y ^ uint64({immediate})"))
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
                let rhs = format!("y ^ uint64({immediate})");
                let comparison = match condition {
                    Condition::Equal => format!("x == (y ^ uint64({pivot}))"),
                    Condition::UnsignedLess => format!("x < (y ^ uint64({pivot}))"),
                    Condition::SignedLess => {
                        format!("int64(x) < int64(y ^ uint64({pivot}))")
                    }
                };
                writeln!(source, "    if {comparison} {{").unwrap();
                writeln!(source, "        x = {}", go_op(then_op, "x", &rhs)).unwrap();
                source.push_str("    } else {\n");
                writeln!(source, "        x = {}", go_op(else_op, "x", &rhs)).unwrap();
                source.push_str("    }\n");
            }
            Step::Switch { ref cases, default } => {
                source.push_str("    switch x {\n");
                for &(label, op, immediate) in cases {
                    writeln!(source, "    case {label}:").unwrap();
                    writeln!(
                        source,
                        "        x = {}",
                        go_op(op, "x", &format!("y ^ uint64({immediate})"))
                    )
                    .unwrap();
                }
                source.push_str("    default:\n");
                writeln!(
                    source,
                    "        x = {}",
                    go_op(default.0, "x", &format!("y ^ uint64({})", default.1))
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
                    "    for index := uint64(0); index < y%uint64({}); index++ {{",
                    u64::from(limit) + 1
                )
                .unwrap();
                writeln!(
                    source,
                    "        x = {}",
                    go_op(op, "x", &format!("y ^ uint64({immediate}) ^ index"))
                )
                .unwrap();
                source.push_str("    }\n");
            }
        }
    }
    source.push_str(
        "    return x ^ bits.RotateLeft64(y, 17)\n}\n\nfunc main() {\n    inputs := [][2]uint64{\n",
    );
    for [a, b] in &case.inputs {
        writeln!(source, "        {{uint64({a}), uint64({b})}},").unwrap();
    }
    source.push_str("    }\n");
    if let Some(buffers) = &case.buffers {
        source.push_str("    bufferInput := []uint64{");
        for word in &buffers.input {
            write!(source, "{word},").unwrap();
        }
        writeln!(
            source,
            "}}\n    output := make([]uint64, {})",
            buffers.output_len
        )
        .unwrap();
        source.push_str("    for _, input := range inputs {\n        fmt.Println(generated(input[0], input[1], bufferInput, output))\n        for _, word := range output {\n            fmt.Println(word)\n        }\n    }\n}\n");
    } else {
        source.push_str("    for _, input := range inputs {\n        fmt.Println(generated(input[0], input[1]))\n    }\n}\n");
    }
    source
}

fn go_op(op: Op, x: &str, rhs: &str) -> String {
    match op {
        Op::Add => format!("{x} + ({rhs})"),
        Op::Sub => format!("{x} - ({rhs})"),
        Op::Mul => format!("{x} * ({rhs})"),
        Op::Xor => format!("{x} ^ ({rhs})"),
        Op::And => format!("{x} & ({rhs})"),
        Op::Or => format!("{x} | ({rhs})"),
        Op::Shl => format!("{x} << (({rhs}) & 63)"),
        Op::Shr => format!("{x} >> (({rhs}) & 63)"),
        Op::SignedShr => format!("signedShr({x}, ({rhs}) & 63)"),
        Op::RotateLeft => format!("bits.RotateLeft64({x}, int(({rhs}) & 63))"),
    }
}
