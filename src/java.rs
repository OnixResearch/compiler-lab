use crate::case::Case;
use crate::evaluator::{Condition, Operand, SLOTS, Step};
use crate::integer::Op;
use std::fmt::Write;

/// Emit a standalone Java program with a stable class name.
pub fn source(case: &Case) -> String {
    case.validate().expect("Java source needs a valid case");
    let observed = case.observes_every_step();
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
    if observed {
        source.push_str("        final long first = input;\n        long h = 0L;\n");
        for slot in 0..SLOTS {
            writeln!(source, "        long s{slot} = 0L;").unwrap();
        }
    }
    for step in &case.steps {
        match *step {
            Step::Load { index } => writeln!(source, "        x = bufferInput[{index}];").unwrap(),
            Step::Store { index } => writeln!(source, "        output[{index}] = x;").unwrap(),
            Step::Scalar {
                op,
                immediate,
                operand,
                ..
            } => {
                writeln!(
                    source,
                    "        x = {};",
                    java_op(op, "x", &java_operand(operand, immediate))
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
                let rhs = java_operand(operand, immediate);
                let comparison = match condition {
                    Condition::Equal if mask != u64::MAX => format!(
                        "(x & {mask}) == ((y ^ {}) & {mask})",
                        literal(pivot),
                        mask = literal(mask)
                    ),
                    Condition::Equal => format!("x == (y ^ {})", literal(pivot)),
                    Condition::UnsignedLess => {
                        format!("Long.compareUnsigned(x, y ^ {}) < 0", literal(pivot))
                    }
                    Condition::SignedLess => format!("x < (y ^ {})", literal(pivot)),
                };
                if select {
                    writeln!(
                        source,
                        "        {{\n            long thenValue = {};\n            long elseValue = {};\n            x = ({comparison}) ? thenValue : elseValue;\n        }}",
                        java_op(then_op, "x", &rhs),
                        java_op(else_op, "x", &rhs)
                    )
                    .unwrap();
                } else {
                    writeln!(source, "        if ({comparison}) {{").unwrap();
                    writeln!(source, "            x = {};", java_op(then_op, "x", &rhs)).unwrap();
                    source.push_str("        } else {\n");
                    writeln!(source, "            x = {};", java_op(else_op, "x", &rhs)).unwrap();
                    source.push_str("        }\n");
                }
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
                operand,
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
                    java_op(
                        op,
                        "x",
                        &format!("{} ^ index", java_operand(operand, immediate))
                    )
                )
                .unwrap();
                source.push_str("        }\n        }\n");
            }
            Step::Save { slot } => writeln!(source, "        s{slot} = x;").unwrap(),
            Step::Narrow {
                bits,
                signed,
                op,
                immediate,
                operand,
            } => {
                writeln!(
                    source,
                    "        {}",
                    java_narrow(op, bits, signed, &java_operand(operand, immediate))
                )
                .unwrap();
            }
        }
        if observed {
            source.push_str("        h = Long.rotateLeft(h, 7) ^ x;\n");
        }
    }
    source.push_str(if observed {
        "        return h ^ Long.rotateLeft(y, 17);\n    }\n\n    public static void main(String[] args) {\n        long[][] inputs = new long[][] {\n"
    } else {
        "        return x ^ Long.rotateLeft(y, 17);\n    }\n\n    public static void main(String[] args) {\n        long[][] inputs = new long[][] {\n"
    });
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

fn java_operand(operand: Operand, immediate: u64) -> String {
    match operand {
        Operand::Mixed => format!("y ^ {}", literal(immediate)),
        Operand::Constant => literal(immediate),
        Operand::Input => "y".to_owned(),
        Operand::First => "first".to_owned(),
        Operand::Saved(slot) => format!("s{slot}"),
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
        Op::UnsignedDiv => format!("({rhs}) == 0L ? {x} : Long.divideUnsigned({x}, {rhs})"),
        Op::UnsignedRem => format!("({rhs}) == 0L ? {x} : Long.remainderUnsigned({x}, {rhs})"),
        Op::SignedDiv => format!(
            "({rhs}) == 0L || ({x} == Long.MIN_VALUE && ({rhs}) == -1L) ? {x} : {x} / ({rhs})"
        ),
        Op::SignedRem => format!(
            "({rhs}) == 0L || ({x} == Long.MIN_VALUE && ({rhs}) == -1L) ? {x} : {x} % ({rhs})"
        ),
        Op::UnsignedMin => format!("Long.compareUnsigned({x}, {rhs}) <= 0 ? {x} : ({rhs})"),
        Op::UnsignedMax => format!("Long.compareUnsigned({x}, {rhs}) >= 0 ? {x} : ({rhs})"),
        Op::SignedMin => format!("Math.min({x}, {rhs})"),
        Op::SignedMax => format!("Math.max({x}, {rhs})"),
        Op::LeadingZeros => format!("(long) Long.numberOfLeadingZeros({x})"),
        Op::TrailingZeros => format!("(long) Long.numberOfTrailingZeros({x})"),
        Op::PopCount => format!("(long) Long.bitCount({x})"),
        Op::ByteSwap => format!("Long.reverseBytes({x})"),
    }
}

/// One Java block that applies a narrow operation in byte, short, or int arithmetic.
///
/// Java promotes byte and short operands to int, so the cast to the narrow type keeps the low bits.
fn java_narrow(op: Op, bits: u32, signed: bool, rhs: &str) -> String {
    let (ty, boxed) = match bits {
        8 => ("byte", "Byte"),
        16 => ("short", "Short"),
        32 => ("int", "Integer"),
        _ => unreachable!("A narrow step selects 8, 16, or 32 bits"),
    };
    let wide = bits == 32;
    // The zero-extended int value of a narrow variable.
    let unsigned = |name: &str| {
        if wide {
            name.to_owned()
        } else {
            format!("({name} & {:#x})", (1_u32 << bits) - 1)
        }
    };
    let (n, r) = (unsigned("n"), unsigned("r"));
    let shift = format!("(r & {})", bits - 1);
    let guard = format!("r == 0 || (n == {boxed}.MIN_VALUE && r == -1)");
    let value = match op {
        Op::Add => "n + r".to_owned(),
        Op::Sub => "n - r".to_owned(),
        Op::Mul => "n * r".to_owned(),
        Op::Xor => "n ^ r".to_owned(),
        Op::And => "n & r".to_owned(),
        Op::Or => "n | r".to_owned(),
        Op::Shl => format!("n << {shift}"),
        Op::Shr => format!("{n} >>> {shift}"),
        Op::SignedShr => format!("n >> {shift}"),
        Op::RotateLeft if wide => format!("Integer.rotateLeft(n, {shift})"),
        Op::RotateLeft => format!("({n} << {shift}) | ({n} >>> ({bits} - {shift}))"),
        Op::UnsignedDiv if wide => "r == 0 ? n : Integer.divideUnsigned(n, r)".to_owned(),
        Op::UnsignedDiv => format!("r == 0 ? n : {n} / {r}"),
        Op::UnsignedRem if wide => "r == 0 ? n : Integer.remainderUnsigned(n, r)".to_owned(),
        Op::UnsignedRem => format!("r == 0 ? n : {n} % {r}"),
        Op::SignedDiv => format!("{guard} ? n : n / r"),
        Op::SignedRem => format!("{guard} ? n : n % r"),
        Op::UnsignedMin => format!("{boxed}.compareUnsigned(n, r) <= 0 ? n : r"),
        Op::UnsignedMax => format!("{boxed}.compareUnsigned(n, r) >= 0 ? n : r"),
        Op::SignedMin => "Math.min(n, r)".to_owned(),
        Op::SignedMax => "Math.max(n, r)".to_owned(),
        Op::LeadingZeros if wide => "Integer.numberOfLeadingZeros(n)".to_owned(),
        Op::LeadingZeros => format!("Integer.numberOfLeadingZeros({n}) - {}", 32 - bits),
        Op::TrailingZeros if wide => "Integer.numberOfTrailingZeros(n)".to_owned(),
        Op::TrailingZeros => format!("Integer.numberOfTrailingZeros(n | {:#x})", 1_u32 << bits),
        Op::PopCount => format!("Integer.bitCount({n})"),
        // The byte swap of one byte is the byte.
        Op::ByteSwap if bits == 8 => "n".to_owned(),
        Op::ByteSwap => format!("{boxed}.reverseBytes(n)"),
    };
    let result = if signed {
        "value".to_owned()
    } else {
        format!("{boxed}.toUnsignedLong(value)")
    };
    format!(
        "{{ {ty} n = ({ty}) x; {ty} r = ({ty}) ({rhs}); {ty} value = ({ty}) ({value}); x = {result}; }}"
    )
}
