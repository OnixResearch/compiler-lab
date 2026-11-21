use crate::case::{Case, slot_uses};
use crate::evaluator::{Condition, Operand, Step};
use crate::integer::Op;
use std::fmt::Write;

/// The 64-bit helpers that only case schema 2 operations call.
const OBSERVED_HELPERS: &str = "fn unsignedDiv(x: u64, r: u64) u64 {
    return if (r == 0) x else x / r;
}

fn unsignedRem(x: u64, r: u64) u64 {
    return if (r == 0) x else x % r;
}

fn signedDiv(x: u64, r: u64) u64 {
    if (r == 0 or (x == 1 << 63 and r == std.math.maxInt(u64))) return x;
    return @bitCast(@divTrunc(@as(i64, @bitCast(x)), @as(i64, @bitCast(r))));
}

fn signedRem(x: u64, r: u64) u64 {
    if (r == 0 or (x == 1 << 63 and r == std.math.maxInt(u64))) return x;
    return @bitCast(@rem(@as(i64, @bitCast(x)), @as(i64, @bitCast(r))));
}

fn signedMin(x: u64, r: u64) u64 {
    return @bitCast(@min(@as(i64, @bitCast(x)), @as(i64, @bitCast(r))));
}

fn signedMax(x: u64, r: u64) u64 {
    return @bitCast(@max(@as(i64, @bitCast(x)), @as(i64, @bitCast(r))));
}

";

/// Emit a standalone Zig program with explicit 64-bit operations.
pub fn source(case: &Case) -> String {
    case.validate().expect("Zig source needs a valid case");
    let observed = case.observes_every_step();
    let mut source = String::from(
        "const std = @import(\"std\");\n\nfn rotl64(value: u64, shift: u64) u64 {\n    const amount: u6 = @intCast(shift & 63);\n    if (amount == 0) return value;\n    return (value << amount) | (value >> @intCast(64 - @as(u64, amount)));\n}\n\nfn signedShr(value: u64, shift: u64) u64 {\n    const amount: u6 = @intCast(shift & 63);\n    const signed: i64 = @bitCast(value);\n    return @bitCast(signed >> amount);\n}\n\n",
    );
    if observed {
        source.push_str(OBSERVED_HELPERS);
    }
    source.push_str("fn generated(input: u64, y: u64) u64 {\n");
    if case.buffers.is_some() {
        source = source.replace(
            "input: u64, y: u64)",
            "input: u64, y: u64, bufferInput: []const u64, output: []u64)",
        );
        if !case
            .steps
            .iter()
            .any(|step| matches!(step, Step::Load { .. }))
        {
            source.push_str("    _ = bufferInput;\n");
        }
        source.push_str("    @memset(output, 0);\n");
    }
    source.push_str(
        if !case
            .steps
            .iter()
            .any(|step| !matches!(step, Step::Store { .. } | Step::Save { .. }))
        {
            "    const x = input;\n"
        } else {
            "    var x = input;\n"
        },
    );
    if observed {
        source.push_str(if case.steps.is_empty() {
            "    const h: u64 = 0;\n"
        } else {
            "    var h: u64 = 0;\n"
        });
        // Zig rejects an unused constant and a variable that never changes.
        for (slot, uses) in slot_uses(&case.steps).iter().enumerate() {
            if uses.written {
                writeln!(source, "    var s{slot}: u64 = 0;").unwrap();
            } else if uses.read {
                writeln!(source, "    const s{slot}: u64 = 0;").unwrap();
            }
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
                    zig_op(op, "x", &zig_operand(operand, immediate))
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
                let rhs = zig_operand(operand, immediate);
                let comparison = match condition {
                    Condition::Equal if mask != u64::MAX => format!(
                        "(x & @as(u64, {mask})) == ((y ^ @as(u64, {pivot})) & @as(u64, {mask}))"
                    ),
                    Condition::Equal => format!("x == (y ^ @as(u64, {pivot}))"),
                    Condition::UnsignedLess => format!("x < (y ^ @as(u64, {pivot}))"),
                    Condition::SignedLess => {
                        format!("@as(i64, @bitCast(x)) < @as(i64, @bitCast(y ^ @as(u64, {pivot})))")
                    }
                };
                let (then_value, else_value) =
                    (zig_op(then_op, "x", &rhs), zig_op(else_op, "x", &rhs));
                if select {
                    writeln!(
                        source,
                        "    {{\n        const thenValue: u64 = {then_value};\n        const elseValue: u64 = {else_value};\n        x = if ({comparison}) thenValue else elseValue;\n    }}"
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
                source.push_str("    x = switch (x) {\n");
                for &(label, op, immediate) in cases {
                    writeln!(
                        source,
                        "        {label} => {},",
                        zig_op(op, "x", &format!("y ^ @as(u64, {immediate})"))
                    )
                    .unwrap();
                }
                writeln!(
                    source,
                    "        else => {},",
                    zig_op(default.0, "x", &format!("y ^ @as(u64, {})", default.1))
                )
                .unwrap();
                source.push_str("    };\n");
            }
            Step::Loop {
                limit,
                op,
                immediate,
                operand,
            } => {
                writeln!(
                    source,
                    "    {{\n    var index: u64 = 0;\n    while (index < (y % @as(u64, {}))) : (index += 1) {{",
                    u64::from(limit) + 1
                )
                .unwrap();
                writeln!(
                    source,
                    "        x = {};",
                    zig_op(
                        op,
                        "x",
                        &format!("{} ^ index", zig_operand(operand, immediate))
                    )
                )
                .unwrap();
                source.push_str("    }\n    }\n");
            }
            Step::Narrow {
                bits,
                signed,
                op,
                immediate,
                operand,
            } => {
                source.push_str(&zig_narrow(
                    op,
                    bits,
                    signed,
                    &zig_operand(operand, immediate),
                ));
            }
        }
        if observed {
            source.push_str("    h = rotl64(h, 7) ^ x;\n");
        }
    }
    source.push_str(if observed {
        "    return h ^ rotl64(y, 17);\n}\n\npub fn main() !void {\n    const stdout = std.io.getStdOut().writer();\n"
    } else {
        "    return x ^ rotl64(y, 17);\n}\n\npub fn main() !void {\n    const stdout = std.io.getStdOut().writer();\n"
    });
    if let Some(buffers) = &case.buffers {
        source.push_str("    const bufferInput = [_]u64{");
        for word in &buffers.input {
            write!(source, "{word},").unwrap();
        }
        writeln!(
            source,
            "}};\n    var output: [{}]u64 = undefined;",
            buffers.output_len
        )
        .unwrap();
    }
    for [a, b] in &case.inputs {
        if case.buffers.is_some() {
            writeln!(
                source,
                "    try stdout.print(\"{{d}}\\n\", .{{generated(@as(u64, {a}), @as(u64, {b}), &bufferInput, &output)}});\n    for (output) |word| {{\n        try stdout.print(\"{{d}}\\n\", .{{word}});\n    }}"
            ).unwrap();
        } else {
            writeln!(
                source,
                "    try stdout.print(\"{{d}}\\n\", .{{generated(@as(u64, {a}), @as(u64, {b}))}});"
            )
            .unwrap();
        }
    }
    source.push_str("}\n");
    source
}

fn zig_operand(operand: Operand, immediate: u64) -> String {
    match operand {
        Operand::Mixed => format!("y ^ @as(u64, {immediate})"),
        Operand::Constant => format!("@as(u64, {immediate})"),
        Operand::Input => "y".to_owned(),
        Operand::First => "input".to_owned(),
        Operand::Saved(slot) => format!("s{slot}"),
    }
}

fn zig_op(op: Op, x: &str, rhs: &str) -> String {
    match op {
        Op::Add => format!("{x} +% ({rhs})"),
        Op::Sub => format!("{x} -% ({rhs})"),
        Op::Mul => format!("{x} *% ({rhs})"),
        Op::Xor => format!("{x} ^ ({rhs})"),
        Op::And => format!("{x} & ({rhs})"),
        Op::Or => format!("{x} | ({rhs})"),
        Op::Shl => format!("{x} << @as(u6, @intCast(({rhs}) & 63))"),
        Op::Shr => format!("{x} >> @as(u6, @intCast(({rhs}) & 63))"),
        Op::SignedShr => format!("signedShr({x}, ({rhs}) & 63)"),
        Op::RotateLeft => format!("rotl64({x}, ({rhs}) & 63)"),
        Op::UnsignedDiv => format!("unsignedDiv({x}, {rhs})"),
        Op::UnsignedRem => format!("unsignedRem({x}, {rhs})"),
        Op::SignedDiv => format!("signedDiv({x}, {rhs})"),
        Op::SignedRem => format!("signedRem({x}, {rhs})"),
        Op::UnsignedMin => format!("@min({x}, {rhs})"),
        Op::UnsignedMax => format!("@max({x}, {rhs})"),
        Op::SignedMin => format!("signedMin({x}, {rhs})"),
        Op::SignedMax => format!("signedMax({x}, {rhs})"),
        Op::LeadingZeros => format!("@as(u64, @clz({x}))"),
        Op::TrailingZeros => format!("@as(u64, @ctz({x}))"),
        Op::PopCount => format!("@as(u64, @popCount({x}))"),
        Op::ByteSwap => format!("@byteSwap({x})"),
    }
}

/// One Zig block that applies a narrow operation to x with native `u8`, `u16`, or `u32` words.
///
/// `@clz` and `@ctz` return the bit width for zero, so the bit counts need no guard.
fn zig_narrow(op: Op, bits: u32, signed: bool, rhs: &str) -> String {
    let (ty, signed_ty) = (format!("u{bits}"), format!("i{bits}"));
    let shift = format!("@as(u{}, @truncate(r))", bits.trailing_zeros());
    let sign = 1_u64 << (bits - 1);
    let all = (1_u64 << bits) - 1;
    let as_signed = |name: &str| format!("@as({signed_ty}, @bitCast({name}))");
    let (left, right) = (as_signed("n"), as_signed("r"));
    let signed_guard = format!("r == 0 or (n == {sign} and r == {all})");
    let value = match op {
        Op::Add => "n +% r".to_owned(),
        Op::Sub => "n -% r".to_owned(),
        Op::Mul => "n *% r".to_owned(),
        Op::Xor => "n ^ r".to_owned(),
        Op::And => "n & r".to_owned(),
        Op::Or => "n | r".to_owned(),
        Op::Shl => format!("n << {shift}"),
        Op::Shr => format!("n >> {shift}"),
        Op::SignedShr => format!("@as({ty}, @bitCast({left} >> {shift}))"),
        Op::RotateLeft => format!("std.math.rotl({ty}, n, r)"),
        Op::UnsignedDiv => "if (r == 0) n else n / r".to_owned(),
        Op::UnsignedRem => "if (r == 0) n else n % r".to_owned(),
        Op::SignedDiv => {
            format!("if ({signed_guard}) n else @as({ty}, @bitCast(@divTrunc({left}, {right})))")
        }
        Op::SignedRem => {
            format!("if ({signed_guard}) n else @as({ty}, @bitCast(@rem({left}, {right})))")
        }
        Op::UnsignedMin => "@min(n, r)".to_owned(),
        Op::UnsignedMax => "@max(n, r)".to_owned(),
        // A comptime-known operand narrows the @min and @max result type, so restore the width first.
        Op::SignedMin => format!("@as({ty}, @bitCast(@as({signed_ty}, @min({left}, {right}))))"),
        Op::SignedMax => format!("@as({ty}, @bitCast(@as({signed_ty}, @max({left}, {right}))))"),
        Op::LeadingZeros => "@clz(n)".to_owned(),
        Op::TrailingZeros => "@ctz(n)".to_owned(),
        Op::PopCount => "@popCount(n)".to_owned(),
        Op::ByteSwap => "@byteSwap(n)".to_owned(),
    };
    let mut block = format!("    {{\n        const n: {ty} = @truncate(x);\n");
    // A unary operation ignores r, and Zig rejects an unused constant.
    if !op.is_unary() {
        writeln!(block, "        const r: {ty} = @truncate({rhs});").unwrap();
    }
    writeln!(block, "        const value: {ty} = {value};").unwrap();
    if signed {
        writeln!(
            block,
            "        x = @bitCast(@as(i64, @as({signed_ty}, @bitCast(value))));"
        )
        .unwrap();
    } else {
        block.push_str("        x = value;\n");
    }
    block.push_str("    }\n");
    block
}
