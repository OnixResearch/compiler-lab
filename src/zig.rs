use crate::case::Case;
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
use std::fmt::Write;

/// Emit a standalone Zig program with explicit 64-bit operations.
pub fn source(case: &Case) -> String {
    case.validate().expect("Zig source needs a valid case");
    let mut source = String::from(
        "const std = @import(\"std\");\n\nfn rotl64(value: u64, shift: u64) u64 {\n    const amount: u6 = @intCast(shift & 63);\n    if (amount == 0) return value;\n    return (value << amount) | (value >> @intCast(64 - @as(u64, amount)));\n}\n\nfn signedShr(value: u64, shift: u64) u64 {\n    const amount: u6 = @intCast(shift & 63);\n    const signed: i64 = @bitCast(value);\n    return @bitCast(signed >> amount);\n}\n\nfn generated(input: u64, y: u64) u64 {\n",
    );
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
            .any(|step| !matches!(step, Step::Store { .. }))
        {
            "    const x = input;\n"
        } else {
            "    var x = input;\n"
        },
    );
    for step in &case.steps {
        match *step {
            Step::Load { index } => writeln!(source, "    x = bufferInput[{index}];").unwrap(),
            Step::Store { index } => writeln!(source, "    output[{index}] = x;").unwrap(),
            Step::Scalar { op, immediate } => {
                writeln!(
                    source,
                    "    x = {};",
                    zig_op(op, "x", &format!("y ^ @as(u64, {})", immediate))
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
                let rhs = format!("y ^ @as(u64, {immediate})");
                let comparison = match condition {
                    Condition::Equal => format!("x == (y ^ @as(u64, {pivot}))"),
                    Condition::UnsignedLess => format!("x < (y ^ @as(u64, {pivot}))"),
                    Condition::SignedLess => {
                        format!("@as(i64, @bitCast(x)) < @as(i64, @bitCast(y ^ @as(u64, {pivot})))")
                    }
                };
                writeln!(source, "    if ({comparison}) {{").unwrap();
                writeln!(source, "        x = {};", zig_op(then_op, "x", &rhs)).unwrap();
                source.push_str("    } else {\n");
                writeln!(source, "        x = {};", zig_op(else_op, "x", &rhs)).unwrap();
                source.push_str("    }\n");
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
                    zig_op(op, "x", &format!("y ^ @as(u64, {immediate}) ^ index"))
                )
                .unwrap();
                source.push_str("    }\n    }\n");
            }
        }
    }
    source.push_str(
        "    return x ^ rotl64(y, 17);\n}\n\npub fn main() !void {\n    const stdout = std.io.getStdOut().writer();\n",
    );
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
    }
}
