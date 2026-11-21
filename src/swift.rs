use crate::case::{Case, slot_uses};
use crate::evaluator::{Condition, Operand, Step};
use crate::integer::Op;
use std::fmt::Write;

/// The 64-bit helpers that only case schema 2 operations call.
///
/// Swift traps on a zero divisor and on the overflowing quotient, so each division has a guard.
const OBSERVED_HELPERS: &str = "func unsignedDiv64(_ x: UInt64, _ r: UInt64) -> UInt64 {
    return r == 0 ? x : x / r
}

func unsignedRem64(_ x: UInt64, _ r: UInt64) -> UInt64 {
    return r == 0 ? x : x % r
}

func signedDiv64(_ x: UInt64, _ r: UInt64) -> UInt64 {
    if r == 0 || (x == 0x8000_0000_0000_0000 && r == UInt64.max) { return x }
    return UInt64(bitPattern: Int64(bitPattern: x) / Int64(bitPattern: r))
}

func signedRem64(_ x: UInt64, _ r: UInt64) -> UInt64 {
    if r == 0 || (x == 0x8000_0000_0000_0000 && r == UInt64.max) { return x }
    return UInt64(bitPattern: Int64(bitPattern: x) % Int64(bitPattern: r))
}

func signedMin64(_ x: UInt64, _ r: UInt64) -> UInt64 {
    return UInt64(bitPattern: min(Int64(bitPattern: x), Int64(bitPattern: r)))
}

func signedMax64(_ x: UInt64, _ r: UInt64) -> UInt64 {
    return UInt64(bitPattern: max(Int64(bitPattern: x), Int64(bitPattern: r)))
}

";

/// The caller must supply a valid case.
pub fn source(case: &Case) -> String {
    case.validate().expect("Swift source needs a valid case");
    let observed = case.observes_every_step();
    let mut source = String::from(
        "func rotl64(_ value: UInt64, _ shift: UInt64) -> UInt64 {\n    let amount = shift & 63\n    return (value << amount) | (value >> ((64 &- amount) & 63))\n}\n\n",
    );
    if observed {
        source.push_str(OBSERVED_HELPERS);
    }
    source.push_str("@inline(never)\nfunc generated(_ input: UInt64, _ y: UInt64) -> UInt64 {\n    var x = input\n");
    if let Some(buffers) = &case.buffers {
        source = source.replace(
            "_ input: UInt64, _ y: UInt64)",
            "_ input: UInt64, _ y: UInt64, _ bufferInput: [UInt64], _ output: inout [UInt64])",
        );
        for index in 0..buffers.output_len {
            writeln!(source, "    output[{index}] = 0").unwrap();
        }
    }
    if observed {
        source.push_str("    var h: UInt64 = 0\n");
        for (slot, uses) in slot_uses(&case.steps).iter().enumerate() {
            if uses.written {
                writeln!(source, "    var s{slot}: UInt64 = 0").unwrap();
            } else if uses.read {
                writeln!(source, "    let s{slot}: UInt64 = 0").unwrap();
            }
        }
    }
    for step in &case.steps {
        match *step {
            Step::Load { index } => writeln!(source, "    x = bufferInput[{index}]").unwrap(),
            Step::Store { index } => writeln!(source, "    output[{index}] = x").unwrap(),
            Step::Save { slot } => writeln!(source, "    s{slot} = x").unwrap(),
            Step::Scalar {
                op,
                immediate,
                operand,
                ..
            } => {
                writeln!(
                    source,
                    "    x = {}",
                    swift_op(op, "x", &swift_operand(operand, immediate))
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
                let rhs = swift_operand(operand, immediate);
                let comparison = match condition {
                    Condition::Equal if mask != u64::MAX => {
                        format!("(x & UInt64({mask})) == ((y ^ UInt64({pivot})) & UInt64({mask}))")
                    }
                    Condition::Equal => format!("x == (y ^ UInt64({pivot}))"),
                    Condition::UnsignedLess => format!("x < (y ^ UInt64({pivot}))"),
                    Condition::SignedLess => {
                        format!("Int64(bitPattern: x) < Int64(bitPattern: y ^ UInt64({pivot}))")
                    }
                };
                let (then_value, else_value) =
                    (swift_op(then_op, "x", &rhs), swift_op(else_op, "x", &rhs));
                if select {
                    writeln!(
                        source,
                        "    do {{\n        let thenValue: UInt64 = {then_value}\n        let elseValue: UInt64 = {else_value}\n        x = {comparison} ? thenValue : elseValue\n    }}"
                    )
                    .unwrap();
                } else {
                    writeln!(source, "    if {comparison} {{").unwrap();
                    writeln!(source, "        x = {then_value}").unwrap();
                    source.push_str("    } else {\n");
                    writeln!(source, "        x = {else_value}").unwrap();
                    source.push_str("    }\n");
                }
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
                operand,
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
                    swift_op(
                        op,
                        "x",
                        &format!("{} ^ index", swift_operand(operand, immediate))
                    )
                )
                .unwrap();
                source.push_str("    }\n");
            }
            Step::Narrow {
                bits,
                signed,
                op,
                immediate,
                operand,
            } => {
                source.push_str(&swift_narrow(
                    op,
                    bits,
                    signed,
                    &swift_operand(operand, immediate),
                ));
            }
        }
        if observed {
            source.push_str("    h = rotl64(h, 7) ^ x\n");
        }
    }
    source.push_str(if observed {
        "    return h ^ rotl64(y, 17)\n}\n\nlet inputs: [(UInt64, UInt64)] = [\n"
    } else {
        "    return x ^ rotl64(y, 17)\n}\n\nlet inputs: [(UInt64, UInt64)] = [\n"
    });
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

fn swift_operand(operand: Operand, immediate: u64) -> String {
    match operand {
        Operand::Mixed => format!("y ^ UInt64({immediate})"),
        Operand::Constant => format!("UInt64({immediate})"),
        Operand::Input => "y".to_owned(),
        Operand::First => "input".to_owned(),
        Operand::Saved(slot) => format!("s{slot}"),
    }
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
        Op::UnsignedDiv => format!("unsignedDiv64({x}, {rhs})"),
        Op::UnsignedRem => format!("unsignedRem64({x}, {rhs})"),
        Op::SignedDiv => format!("signedDiv64({x}, {rhs})"),
        Op::SignedRem => format!("signedRem64({x}, {rhs})"),
        Op::UnsignedMin => format!("min({x}, {rhs})"),
        Op::UnsignedMax => format!("max({x}, {rhs})"),
        Op::SignedMin => format!("signedMin64({x}, {rhs})"),
        Op::SignedMax => format!("signedMax64({x}, {rhs})"),
        Op::LeadingZeros => format!("UInt64({x}.leadingZeroBitCount)"),
        Op::TrailingZeros => format!("UInt64({x}.trailingZeroBitCount)"),
        Op::PopCount => format!("UInt64({x}.nonzeroBitCount)"),
        Op::ByteSwap => format!("{x}.byteSwapped"),
    }
}

/// One Swift block that applies a narrow operation to x with native `UInt8`, `UInt16`, or `UInt32` words.
///
/// The masking shifts `&<<` and `&>>` reduce the count modulo the width.
/// The bit counts return the width for zero, so they need no guard.
fn swift_narrow(op: Op, bits: u32, signed: bool, rhs: &str) -> String {
    let (ty, signed_ty) = (format!("UInt{bits}"), format!("Int{bits}"));
    let sign = 1_u64 << (bits - 1);
    let all = (1_u64 << bits) - 1;
    let as_signed = |name: &str| format!("{signed_ty}(bitPattern: {name})");
    let (left, right) = (as_signed("n"), as_signed("r"));
    let signed_guard = format!("r == 0 || (n == {sign} && r == {all})");
    let value = match op {
        Op::Add => "n &+ r".to_owned(),
        Op::Sub => "n &- r".to_owned(),
        Op::Mul => "n &* r".to_owned(),
        Op::Xor => "n ^ r".to_owned(),
        Op::And => "n & r".to_owned(),
        Op::Or => "n | r".to_owned(),
        Op::Shl => "n &<< r".to_owned(),
        Op::Shr => "n &>> r".to_owned(),
        Op::SignedShr => format!("{ty}(bitPattern: {left} &>> r)"),
        // A zero count shifts n right by the width, which the mask turns into a shift by 0.
        Op::RotateLeft => format!("(n &<< r) | (n &>> ({bits} &- (r & {})))", bits - 1),
        Op::UnsignedDiv => "r == 0 ? n : n / r".to_owned(),
        Op::UnsignedRem => "r == 0 ? n : n % r".to_owned(),
        Op::SignedDiv => format!("({signed_guard}) ? n : {ty}(bitPattern: {left} / {right})"),
        Op::SignedRem => format!("({signed_guard}) ? n : {ty}(bitPattern: {left} % {right})"),
        Op::UnsignedMin => "min(n, r)".to_owned(),
        Op::UnsignedMax => "max(n, r)".to_owned(),
        Op::SignedMin => format!("{ty}(bitPattern: min({left}, {right}))"),
        Op::SignedMax => format!("{ty}(bitPattern: max({left}, {right}))"),
        Op::LeadingZeros => format!("{ty}(n.leadingZeroBitCount)"),
        Op::TrailingZeros => format!("{ty}(n.trailingZeroBitCount)"),
        Op::PopCount => format!("{ty}(n.nonzeroBitCount)"),
        Op::ByteSwap => "n.byteSwapped".to_owned(),
    };
    let mut block = format!("    do {{\n        let n = {ty}(truncatingIfNeeded: x)\n");
    if !op.is_unary() {
        writeln!(block, "        let r = {ty}(truncatingIfNeeded: {rhs})").unwrap();
    }
    writeln!(block, "        let value: {ty} = {value}").unwrap();
    if signed {
        writeln!(
            block,
            "        x = UInt64(bitPattern: Int64({signed_ty}(bitPattern: value)))"
        )
        .unwrap();
    } else {
        block.push_str("        x = UInt64(value)\n");
    }
    block.push_str("    }\n");
    block
}
