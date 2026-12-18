use crate::case::Case;
use crate::evaluator::{Condition, Operand, SLOTS, Step};
use crate::integer::Op;
use std::fmt::Write;

/// BigInt helpers for the case schema 2 operations. Every helper takes and returns u64 words.
const OBSERVED_HELPERS: &str = "function unsignedDiv64(x, r) {
    return r === 0n ? x : x / r;
}

function unsignedRem64(x, r) {
    return r === 0n ? x : x % r;
}

function signedDiv64(x, r) {
    if (r === 0n || (x === 0x8000000000000000n && r === 0xffffffffffffffffn)) return x;
    return U64(S64(x) / S64(r));
}

function signedRem64(x, r) {
    if (r === 0n || (x === 0x8000000000000000n && r === 0xffffffffffffffffn)) return x;
    return U64(S64(x) % S64(r));
}

function unsignedMin64(x, r) {
    return x < r ? x : r;
}

function unsignedMax64(x, r) {
    return x > r ? x : r;
}

function signedMin64(x, r) {
    return S64(x) < S64(r) ? x : r;
}

function signedMax64(x, r) {
    return S64(x) < S64(r) ? r : x;
}

function popCount64(x) {
    x = x - ((x >> 1n) & 0x5555555555555555n);
    x = (x & 0x3333333333333333n) + ((x >> 2n) & 0x3333333333333333n);
    x = (x + (x >> 4n)) & 0x0f0f0f0f0f0f0f0fn;
    return U64(x * 0x0101010101010101n) >> 56n;
}

function leadingZeros64(x) {
    const high = Number(x >> 32n);
    return BigInt(high !== 0 ? Math.clz32(high) : 32 + Math.clz32(Number(x & 0xffffffffn)));
}

function trailingZeros64(x) {
    return popCount64(U64((x & -x) - 1n));
}

function byteSwap64(x) {
    x = ((x & 0x00ff00ff00ff00ffn) << 8n) | ((x >> 8n) & 0x00ff00ff00ff00ffn);
    x = ((x & 0x0000ffff0000ffffn) << 16n) | ((x >> 16n) & 0x0000ffff0000ffffn);
    return U64((x << 32n) | (x >> 32n));
}

";

/// Emit a standalone Node.js program with explicit 64-bit normalization.
pub fn source(case: &Case) -> String {
    case.validate()
        .expect("JavaScript source needs a valid case");
    let observed = case.observes_every_step();
    let mut source = String::from(
        "const U64 = value => BigInt.asUintN(64, value);\nconst S64 = value => BigInt.asIntN(64, value);\n\nfunction rotl64(value, shift) {\n    const amount = shift & 63n;\n    if (amount === 0n) return U64(value);\n    return U64((U64(value) << amount) | (U64(value) >> ((64n - amount) & 63n)));\n}\n\nfunction signedShr(value, shift) {\n    return U64(S64(value) >> (shift & 63n));\n}\n\n",
    );
    if observed {
        source.push_str(OBSERVED_HELPERS);
    }
    source.push_str("function generated(input, y) {\n    let x = U64(input);\n");
    if let Some(buffers) = &case.buffers {
        source = source.replace(
            "function generated(input, y)",
            "function generated(input, y, bufferInput, output)",
        );
        for index in 0..buffers.output_len {
            writeln!(source, "    output[{index}] = 0n;").unwrap();
        }
    }
    if observed {
        source.push_str("    const first = x;\n    let h = 0n;\n");
        for slot in 0..SLOTS {
            writeln!(source, "    let s{slot} = 0n;").unwrap();
        }
    }
    for step in &case.steps {
        match *step {
            Step::Load { index } => writeln!(source, "    x = bufferInput[{index}];").unwrap(),
            Step::Store { index } => writeln!(source, "    output[{index}] = x;").unwrap(),
            Step::Save { slot } => writeln!(source, "    s{slot} = x;").unwrap(),
            Step::Scalar {
                op,
                immediate,
                operand,
                ..
            } => {
                writeln!(
                    source,
                    "    x = {};",
                    javascript_op(op, "x", &javascript_operand(operand, immediate))
                )
                .unwrap();
            }
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
                operand,
                mask,
                select,
            } => {
                let rhs = javascript_operand(operand, immediate);
                let comparison = match condition {
                    Condition::Equal if mask != u64::MAX => {
                        format!("(x & {mask}n) === (U64(y ^ {pivot}n) & {mask}n)")
                    }
                    Condition::Equal => format!("x === U64(y ^ {pivot}n)"),
                    Condition::UnsignedLess => format!("x < U64(y ^ {pivot}n)"),
                    Condition::SignedLess => {
                        format!("S64(x) < S64(U64(y ^ {pivot}n))")
                    }
                };
                let (then_value, else_value) = (
                    javascript_op(then_op, "x", &rhs),
                    javascript_op(else_op, "x", &rhs),
                );
                if select {
                    writeln!(
                        source,
                        "    {{\n        const thenValue = {then_value};\n        const elseValue = {else_value};\n        x = ({comparison}) ? thenValue : elseValue;\n    }}"
                    )
                    .unwrap();
                } else {
                    writeln!(source, "    if ({comparison}) {{").unwrap();
                    writeln!(source, "        x = {then_value};").unwrap();
                    source.push_str("    } else {\n");
                    writeln!(source, "        x = {else_value};").unwrap();
                    source.push_str("    }\n");
                }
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
                operand,
            } => {
                writeln!(
                    source,
                    "    for (let index = 0n; index < y % {}n; index += 1n) {{",
                    u64::from(limit) + 1
                )
                .unwrap();
                let rhs = match operand {
                    Operand::Mixed => format!("U64(y ^ {immediate}n ^ index)"),
                    _ => format!("{} ^ index", javascript_operand(operand, immediate)),
                };
                writeln!(source, "        x = {};", javascript_op(op, "x", &rhs)).unwrap();
                source.push_str("    }\n");
            }
            Step::Narrow {
                bits,
                signed,
                op,
                immediate,
                operand,
            } => {
                let rhs = javascript_operand(operand, immediate);
                source.push_str(&javascript_narrow(op, bits, signed, &rhs));
            }
        }
        if observed {
            source.push_str("    h = rotl64(h, 7n) ^ x;\n");
        }
    }
    source.push_str(if observed {
        "    return U64(h ^ rotl64(y, 17n));\n}\n\nconst inputs = [\n"
    } else {
        "    return U64(x ^ rotl64(y, 17n));\n}\n\nconst inputs = [\n"
    });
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

/// The right operand as a u64 BigInt expression.
fn javascript_operand(operand: Operand, immediate: u64) -> String {
    match operand {
        Operand::Mixed => format!("U64(y ^ {immediate}n)"),
        Operand::Constant => format!("{immediate}n"),
        Operand::Input => "y".to_owned(),
        Operand::First => "first".to_owned(),
        Operand::Saved(slot) => format!("s{slot}"),
    }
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
        Op::UnsignedDiv => format!("unsignedDiv64({x}, {rhs})"),
        Op::UnsignedRem => format!("unsignedRem64({x}, {rhs})"),
        Op::SignedDiv => format!("signedDiv64({x}, {rhs})"),
        Op::SignedRem => format!("signedRem64({x}, {rhs})"),
        Op::UnsignedMin => format!("unsignedMin64({x}, {rhs})"),
        Op::UnsignedMax => format!("unsignedMax64({x}, {rhs})"),
        Op::SignedMin => format!("signedMin64({x}, {rhs})"),
        Op::SignedMax => format!("signedMax64({x}, {rhs})"),
        Op::LeadingZeros => format!("leadingZeros64({x})"),
        Op::TrailingZeros => format!("trailingZeros64({x})"),
        Op::PopCount => format!("popCount64({x})"),
        Op::ByteSwap => format!("byteSwap64({x})"),
    }
}

/// One block that applies a narrow operation to x and extends the result.
///
/// `n` and `r` hold the low `bits` bits of x and rhs. `BigInt.asIntN` reads them as signed values,
/// and the final `BigInt.asUintN` or `BigInt.asIntN` keeps the low `bits` bits of the value.
fn javascript_narrow(op: Op, bits: u32, signed: bool, rhs: &str) -> String {
    let shift = format!("(r & {}n)", bits - 1);
    let (sign, all) = (1_u64 << (bits - 1), (1_u64 << bits) - 1);
    let (left, right) = (
        format!("BigInt.asIntN({bits}, n)"),
        format!("BigInt.asIntN({bits}, r)"),
    );
    let signed_guard = format!("r === 0n || (n === {sign}n && r === {all}n)");
    let value = match op {
        Op::Add => "n + r".to_owned(),
        Op::Sub => "n - r".to_owned(),
        Op::Mul => "n * r".to_owned(),
        Op::Xor => "n ^ r".to_owned(),
        Op::And => "n & r".to_owned(),
        Op::Or => "n | r".to_owned(),
        Op::Shl => format!("n << {shift}"),
        Op::Shr => format!("n >> {shift}"),
        Op::SignedShr => format!("{left} >> {shift}"),
        Op::RotateLeft => {
            format!("{shift} === 0n ? n : (n << {shift}) | (n >> ({bits}n - {shift}))")
        }
        Op::UnsignedDiv => "r === 0n ? n : n / r".to_owned(),
        Op::UnsignedRem => "r === 0n ? n : n % r".to_owned(),
        Op::SignedDiv => format!("{signed_guard} ? n : {left} / {right}"),
        Op::SignedRem => format!("{signed_guard} ? n : {left} % {right}"),
        Op::UnsignedMin => "n < r ? n : r".to_owned(),
        Op::UnsignedMax => "n > r ? n : r".to_owned(),
        Op::SignedMin => format!("{left} < {right} ? n : r"),
        Op::SignedMax => format!("{left} < {right} ? r : n"),
        Op::LeadingZeros => format!("leadingZeros64(n) - {}n", 64 - bits),
        Op::TrailingZeros => format!("trailingZeros64(n | {}n)", 1_u64 << bits),
        Op::PopCount => "popCount64(n)".to_owned(),
        Op::ByteSwap => format!("byteSwap64(n) >> {}n", 64 - bits),
    };
    let result = if signed {
        format!("U64(BigInt.asIntN({bits}, value))")
    } else {
        format!("BigInt.asUintN({bits}, value)")
    };
    format!(
        "    {{\n        const n = BigInt.asUintN({bits}, x);\n        const r = BigInt.asUintN({bits}, {rhs});\n        const value = {value};\n        x = {result};\n    }}\n"
    )
}
