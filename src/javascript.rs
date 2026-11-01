use crate::case::Case;
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
use std::fmt::Write;

/// Emit a standalone Node.js program with explicit 64-bit normalization.
pub fn source(case: &Case) -> String {
    case.validate()
        .expect("JavaScript source needs a valid case");
    let mut source = String::from(
        "const U64 = value => BigInt.asUintN(64, value);\nconst S64 = value => BigInt.asIntN(64, value);\n\nfunction rotl64(value, shift) {\n    const amount = shift & 63n;\n    if (amount === 0n) return U64(value);\n    return U64((U64(value) << amount) | (U64(value) >> ((64n - amount) & 63n)));\n}\n\nfunction signedShr(value, shift) {\n    return U64(S64(value) >> (shift & 63n));\n}\n\nfunction generated(input, y) {\n    let x = U64(input);\n",
    );
    if let Some(buffers) = &case.buffers {
        source = source.replace(
            "function generated(input, y)",
            "function generated(input, y, bufferInput, output)",
        );
        for index in 0..buffers.output_len {
            writeln!(source, "    output[{index}] = 0n;").unwrap();
        }
    }
    for step in &case.steps {
        match *step {
            Step::Load { index } => writeln!(source, "    x = bufferInput[{index}];").unwrap(),
            Step::Store { index } => writeln!(source, "    output[{index}] = x;").unwrap(),
            Step::Scalar { op, immediate } => {
                writeln!(
                    source,
                    "    x = {};",
                    javascript_op(op, "x", &format!("U64(y ^ {immediate}n)"))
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
                let rhs = format!("U64(y ^ {immediate}n)");
                let comparison = match condition {
                    Condition::Equal => format!("x === U64(y ^ {pivot}n)"),
                    Condition::UnsignedLess => format!("x < U64(y ^ {pivot}n)"),
                    Condition::SignedLess => {
                        format!("S64(x) < S64(U64(y ^ {pivot}n))")
                    }
                };
                writeln!(source, "    if ({comparison}) {{").unwrap();
                writeln!(source, "        x = {};", javascript_op(then_op, "x", &rhs)).unwrap();
                source.push_str("    } else {\n");
                writeln!(source, "        x = {};", javascript_op(else_op, "x", &rhs)).unwrap();
                source.push_str("    }\n");
            }
            Step::Switch { ref cases, default } => {
                source.push_str("    switch (x) {\n");
                for &(label, op, immediate) in cases {
                    writeln!(source, "    case {label}n:").unwrap();
                    writeln!(
                        source,
                        "        x = {};",
                        javascript_op(op, "x", &format!("U64(y ^ {immediate}n)"))
                    )
                    .unwrap();
                    source.push_str("        break;\n");
                }
                source.push_str("    default:\n");
                writeln!(
                    source,
                    "        x = {};",
                    javascript_op(default.0, "x", &format!("U64(y ^ {}n)", default.1))
                )
                .unwrap();
                source.push_str("        break;\n    }\n");
            }
            Step::Loop {
                limit,
                op,
                immediate,
            } => {
                writeln!(
                    source,
                    "    for (let index = 0n; index < y % {}n; index += 1n) {{",
                    u64::from(limit) + 1
                )
                .unwrap();
                writeln!(
                    source,
                    "        x = {};",
                    javascript_op(op, "x", &format!("U64(y ^ {immediate}n ^ index)"))
                )
                .unwrap();
                source.push_str("    }\n");
            }
        }
    }
    source.push_str("    return U64(x ^ rotl64(y, 17n));\n}\n\nconst inputs = [\n");
    for [a, b] in &case.inputs {
        writeln!(source, "    [{a}n, {b}n],").unwrap();
    }
    source.push_str(" ];\n");
    if let Some(buffers) = &case.buffers {
        source.push_str("const bufferInput = new BigUint64Array([");
        for word in &buffers.input {
            write!(source, "{word}n,").unwrap();
        }
        writeln!(
            source,
            "]);\nconst output = new BigUint64Array({});",
            buffers.output_len
        )
        .unwrap();
        source.push_str("for (const [a, b] of inputs) {\n    console.log(generated(a, b, bufferInput, output).toString());\n    for (const word of output) console.log(word.toString());\n}\n");
    } else {
        source.push_str("for (const [a, b] of inputs) console.log(generated(a, b).toString());\n");
    }
    source
}

fn javascript_op(op: Op, x: &str, rhs: &str) -> String {
    match op {
        Op::Add => format!("U64({x} + ({rhs}))"),
        Op::Sub => format!("U64({x} - ({rhs}))"),
        Op::Mul => format!("U64({x} * ({rhs}))"),
        Op::Xor => format!("U64({x} ^ ({rhs}))"),
        Op::And => format!("U64({x} & ({rhs}))"),
        Op::Or => format!("U64({x} | ({rhs}))"),
        Op::Shl => format!("U64({x} << (({rhs}) & 63n))"),
        Op::Shr => format!("U64({x} >> (({rhs}) & 63n))"),
        Op::SignedShr => format!("signedShr({x}, ({rhs}) & 63n)"),
        Op::RotateLeft => format!("rotl64({x}, ({rhs}) & 63n)"),
    }
}
