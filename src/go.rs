use crate::case::{Case, slot_uses};
use crate::evaluator::{Condition, Operand, Step};
use crate::integer::Op;
use std::fmt::Write;

/// The 64-bit helpers that only case schema 2 operations call.
const OBSERVED_HELPERS: &str = "func unsignedDiv(x uint64, r uint64) uint64 {
    if r == 0 {
        return x
    }
    return x / r
}

func unsignedRem(x uint64, r uint64) uint64 {
    if r == 0 {
        return x
    }
    return x % r
}

func signedDiv(x uint64, r uint64) uint64 {
    if r == 0 || (x == 1<<63 && r == 1<<64-1) {
        return x
    }
    return uint64(int64(x) / int64(r))
}

func signedRem(x uint64, r uint64) uint64 {
    if r == 0 || (x == 1<<63 && r == 1<<64-1) {
        return x
    }
    return uint64(int64(x) % int64(r))
}

func signedMin(x uint64, r uint64) uint64 {
    return uint64(min(int64(x), int64(r)))
}

func signedMax(x uint64, r uint64) uint64 {
    return uint64(max(int64(x), int64(r)))
}

";

/// Emit a standalone Go program for a valid case.
pub fn source(case: &Case) -> String {
    case.validate().expect("Go source needs a valid case");
    let observed = case.observes_every_step();
    let mut source = String::from(
        "package main\n\nimport (\n    \"fmt\"\n    \"math/bits\"\n)\n\nfunc signedShr(value uint64, shift uint64) uint64 {\n    amount := shift & 63\n    return uint64(int64(value) >> amount)\n}\n\n",
    );
    if observed {
        source.push_str(OBSERVED_HELPERS);
    }
    source.push_str("func generated(input uint64, y uint64) uint64 {\n    x := input\n");
    if let Some(buffers) = &case.buffers {
        source = source.replace(
            "input uint64, y uint64)",
            "input uint64, y uint64, bufferInput []uint64, output []uint64)",
        );
        for index in 0..buffers.output_len {
            writeln!(source, "    output[{index}] = 0").unwrap();
        }
    }
    if observed {
        source.push_str("    var h uint64\n");
        // Go rejects a declared variable that no expression reads.
        for (slot, uses) in slot_uses(&case.steps).iter().enumerate() {
            if uses.written || uses.read {
                writeln!(source, "    var s{slot} uint64").unwrap();
            }
            if uses.written && !uses.read {
                writeln!(source, "    _ = s{slot}").unwrap();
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
                    go_op(op, "x", &go_operand(operand, immediate))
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
                let rhs = go_operand(operand, immediate);
                let comparison = match condition {
                    Condition::Equal if mask != u64::MAX => {
                        format!("(x & uint64({mask})) == ((y ^ uint64({pivot})) & uint64({mask}))")
                    }
                    Condition::Equal => format!("x == (y ^ uint64({pivot}))"),
                    Condition::UnsignedLess => format!("x < (y ^ uint64({pivot}))"),
                    Condition::SignedLess => {
                        format!("int64(x) < int64(y ^ uint64({pivot}))")
                    }
                };
                let (then_value, else_value) =
                    (go_op(then_op, "x", &rhs), go_op(else_op, "x", &rhs));
                if select {
                    writeln!(
                        source,
                        "    {{\n        thenValue := {then_value}\n        elseValue := {else_value}\n        if {comparison} {{\n            x = thenValue\n        }} else {{\n            x = elseValue\n        }}\n    }}"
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
                operand,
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
                    go_op(
                        op,
                        "x",
                        &format!("{} ^ index", go_operand(operand, immediate))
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
            } => source.push_str(&go_narrow(op, bits, signed, operand, immediate)),
        }
        if observed {
            source.push_str("    h = bits.RotateLeft64(h, 7) ^ x\n");
        }
    }
    source.push_str(if observed {
        "    return h ^ bits.RotateLeft64(y, 17)\n}\n\nfunc main() {\n    inputs := [][2]uint64{\n"
    } else {
        "    return x ^ bits.RotateLeft64(y, 17)\n}\n\nfunc main() {\n    inputs := [][2]uint64{\n"
    });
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

fn go_operand(operand: Operand, immediate: u64) -> String {
    match operand {
        Operand::Mixed => format!("y ^ uint64({immediate})"),
        Operand::Constant => format!("uint64({immediate})"),
        Operand::Input => "y".to_owned(),
        Operand::First => "input".to_owned(),
        Operand::Saved(slot) => format!("s{slot}"),
    }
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
        Op::UnsignedDiv => format!("unsignedDiv({x}, {rhs})"),
        Op::UnsignedRem => format!("unsignedRem({x}, {rhs})"),
        Op::SignedDiv => format!("signedDiv({x}, {rhs})"),
        Op::SignedRem => format!("signedRem({x}, {rhs})"),
        Op::UnsignedMin => format!("min({x}, {rhs})"),
        Op::UnsignedMax => format!("max({x}, {rhs})"),
        Op::SignedMin => format!("signedMin({x}, {rhs})"),
        Op::SignedMax => format!("signedMax({x}, {rhs})"),
        Op::LeadingZeros => format!("uint64(bits.LeadingZeros64({x}))"),
        Op::TrailingZeros => format!("uint64(bits.TrailingZeros64({x}))"),
        Op::PopCount => format!("uint64(bits.OnesCount64({x}))"),
        Op::ByteSwap => format!("bits.ReverseBytes64({x})"),
    }
}

/// One Go block that applies a narrow operation to x with native `uint8`, `uint16`, or `uint32` words.
///
/// The math/bits counts return the bit width for zero, so they need no guard.
fn go_narrow(op: Op, bits: u32, signed: bool, operand: Operand, immediate: u64) -> String {
    let (ty, signed_ty) = (format!("uint{bits}"), format!("int{bits}"));
    let shift = format!("(r & {})", bits - 1);
    let sign = 1_u64 << (bits - 1);
    let all = (1_u64 << bits) - 1;
    let signed_guard = format!("r != 0 && !(n == {sign} && r == {all})");
    // A guarded value replaces the first value when its condition holds.
    let (value, guarded) = match op {
        Op::Add => ("n + r".to_owned(), None),
        Op::Sub => ("n - r".to_owned(), None),
        Op::Mul => ("n * r".to_owned(), None),
        Op::Xor => ("n ^ r".to_owned(), None),
        Op::And => ("n & r".to_owned(), None),
        Op::Or => ("n | r".to_owned(), None),
        Op::Shl => (format!("n << {shift}"), None),
        Op::Shr => (format!("n >> {shift}"), None),
        Op::SignedShr => (format!("{ty}({signed_ty}(n) >> {shift})"), None),
        Op::RotateLeft => (format!("bits.RotateLeft{bits}(n, int({shift}))"), None),
        Op::UnsignedDiv => (
            "n".to_owned(),
            Some(("r != 0".to_owned(), "n / r".to_owned())),
        ),
        Op::UnsignedRem => (
            "n".to_owned(),
            Some(("r != 0".to_owned(), "n % r".to_owned())),
        ),
        Op::SignedDiv => (
            "n".to_owned(),
            Some((
                signed_guard,
                format!("{ty}({signed_ty}(n) / {signed_ty}(r))"),
            )),
        ),
        Op::SignedRem => (
            "n".to_owned(),
            Some((
                signed_guard,
                format!("{ty}({signed_ty}(n) % {signed_ty}(r))"),
            )),
        ),
        Op::UnsignedMin => ("min(n, r)".to_owned(), None),
        Op::UnsignedMax => ("max(n, r)".to_owned(), None),
        Op::SignedMin => (format!("{ty}(min({signed_ty}(n), {signed_ty}(r)))"), None),
        Op::SignedMax => (format!("{ty}(max({signed_ty}(n), {signed_ty}(r)))"), None),
        Op::LeadingZeros => (format!("{ty}(bits.LeadingZeros{bits}(n))"), None),
        Op::TrailingZeros => (format!("{ty}(bits.TrailingZeros{bits}(n))"), None),
        Op::PopCount => (format!("{ty}(bits.OnesCount{bits}(n))"), None),
        // One byte swaps to itself.
        Op::ByteSwap if bits == 8 => ("n".to_owned(), None),
        Op::ByteSwap => (format!("bits.ReverseBytes{bits}(n)"), None),
    };
    let mut block = format!("    {{\n        n := {ty}(x)\n");
    // A unary operation ignores r, and Go rejects an unused variable.
    if !op.is_unary() {
        // A constant conversion that overflows does not compile, so truncate a constant here.
        let rhs = match operand {
            Operand::Constant => (immediate & all).to_string(),
            _ => go_operand(operand, immediate),
        };
        writeln!(block, "        r := {ty}({rhs})").unwrap();
    }
    writeln!(block, "        value := {value}").unwrap();
    if let Some((condition, guarded)) = guarded {
        writeln!(
            block,
            "        if {condition} {{\n            value = {guarded}\n        }}"
        )
        .unwrap();
    }
    if signed {
        writeln!(block, "        x = uint64({signed_ty}(value))").unwrap();
    } else {
        block.push_str("        x = uint64(value)\n");
    }
    block.push_str("    }\n");
    block
}
