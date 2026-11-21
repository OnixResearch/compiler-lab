use crate::case::Case;
use crate::evaluator::{Condition, Operand, SLOTS, Step};
use crate::integer::Op;
use std::fmt::Write;

/// Emit a standalone Kotlin/JVM program for a valid case.
pub fn source(case: &Case) -> String {
    case.validate().expect("Kotlin source needs a valid case");
    let observed = case.observes_every_step();
    let mut source = String::from(
        "private fun generated(initialX: Long, y: Long): Long {\n    var x = initialX\n",
    );
    if let Some(buffers) = &case.buffers {
        source = source.replace(
            "initialX: Long, y: Long)",
            "initialX: Long, y: Long, bufferInput: LongArray, output: LongArray)",
        );
        for index in 0..buffers.output_len {
            writeln!(source, "    output[{index}] = 0L").unwrap();
        }
    }
    if observed {
        source.push_str("    val first = initialX\n    var h = 0L\n");
        for slot in 0..SLOTS {
            writeln!(source, "    var s{slot} = 0L").unwrap();
        }
    }
    for (step_index, step) in case.steps.iter().enumerate() {
        match *step {
            Step::Load { index } => writeln!(source, "    x = bufferInput[{index}]").unwrap(),
            Step::Store { index } => writeln!(source, "    output[{index}] = x").unwrap(),
            Step::Scalar {
                op,
                immediate,
                operand,
                ..
            } => {
                writeln!(
                    source,
                    "    x = {}",
                    kotlin_op(op, "x", &kotlin_operand(operand, immediate))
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
                let pivot = format!("(y xor {})", literal(pivot));
                let comparison = match condition {
                    Condition::Equal if mask != u64::MAX => {
                        let mask = literal(mask);
                        format!("(x and {mask}) == ({pivot} and {mask})")
                    }
                    Condition::Equal => format!("x == {pivot}"),
                    Condition::UnsignedLess => {
                        format!("java.lang.Long.compareUnsigned(x, {pivot}) < 0")
                    }
                    Condition::SignedLess => format!("x < {pivot}"),
                };
                let rhs = kotlin_operand(operand, immediate);
                let (then_value, else_value) =
                    (kotlin_op(then_op, "x", &rhs), kotlin_op(else_op, "x", &rhs));
                if select {
                    writeln!(
                        source,
                        "    x = run {{\n        val thenValue = {then_value}\n        val elseValue = {else_value}\n        if ({comparison}) thenValue else elseValue\n    }}"
                    )
                    .unwrap();
                } else {
                    writeln!(
                        source,
                        "    x = if ({comparison}) {{ {then_value} }} else {{ {else_value} }}"
                    )
                    .unwrap();
                }
            }
            Step::Switch { ref cases, default } => {
                source.push_str("    x = when (x) {\n");
                for &(label, op, immediate) in cases {
                    writeln!(
                        source,
                        "        {} -> {}",
                        literal(label),
                        kotlin_op(op, "x", &format!("y xor {}", literal(immediate)))
                    )
                    .unwrap();
                }
                writeln!(
                    source,
                    "        else -> {}",
                    kotlin_op(default.0, "x", &format!("y xor {}", literal(default.1)))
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
                    "    val count{step_index} = java.lang.Long.remainderUnsigned(y, {}L)",
                    u64::from(limit) + 1
                )
                .unwrap();
                writeln!(source, "    var index{step_index} = 0L").unwrap();
                writeln!(
                    source,
                    "    while (index{step_index} < count{step_index}) {{"
                )
                .unwrap();
                writeln!(
                    source,
                    "        x = {}",
                    kotlin_op(
                        op,
                        "x",
                        &format!(
                            "{} xor index{step_index}",
                            kotlin_operand(operand, immediate)
                        )
                    )
                )
                .unwrap();
                writeln!(source, "        index{step_index} += 1L").unwrap();
                source.push_str("    }\n");
            }
            Step::Save { slot } => writeln!(source, "    s{slot} = x").unwrap(),
            Step::Narrow {
                bits,
                signed,
                op,
                immediate,
                operand,
            } => {
                writeln!(
                    source,
                    "    x = {}",
                    kotlin_narrow(op, bits, signed, &kotlin_operand(operand, immediate))
                )
                .unwrap();
            }
        }
        if observed {
            source.push_str("    h = java.lang.Long.rotateLeft(h, 7) xor x\n");
        }
    }
    source.push_str(if observed {
        "    return h xor java.lang.Long.rotateLeft(y, 17)\n}\n\nfun main() {\n    val inputs = longArrayOf(\n"
    } else {
        "    return x xor java.lang.Long.rotateLeft(y, 17)\n}\n\nfun main() {\n    val inputs = longArrayOf(\n"
    });
    for [a, b] in &case.inputs {
        writeln!(source, "        {}, {},", literal(*a), literal(*b)).unwrap();
    }
    source.push_str("    )\n");
    if let Some(buffers) = &case.buffers {
        source.push_str("    val bufferInput = longArrayOf(");
        for word in &buffers.input {
            write!(source, "{},", literal(*word)).unwrap();
        }
        writeln!(
            source,
            ")\n    val output = LongArray({})",
            buffers.output_len
        )
        .unwrap();
        source.push_str("    var index = 0\n    while (index < inputs.size) {\n        println(java.lang.Long.toUnsignedString(generated(inputs[index], inputs[index + 1], bufferInput, output)))\n        for (word in output) println(java.lang.Long.toUnsignedString(word))\n        index += 2\n    }\n}\n");
    } else {
        source.push_str("    var index = 0\n    while (index < inputs.size) {\n        println(java.lang.Long.toUnsignedString(generated(inputs[index], inputs[index + 1])))\n        index += 2\n    }\n}\n");
    }
    source
}

fn literal(value: u64) -> String {
    let signed = value as i64;
    if signed == i64::MIN {
        String::from("Long.MIN_VALUE")
    } else {
        format!("{signed}L")
    }
}

fn kotlin_operand(operand: Operand, immediate: u64) -> String {
    match operand {
        Operand::Mixed => format!("y xor {}", literal(immediate)),
        Operand::Constant => literal(immediate),
        Operand::Input => String::from("y"),
        Operand::First => String::from("first"),
        Operand::Saved(slot) => format!("s{slot}"),
    }
}

fn kotlin_op(op: Op, x: &str, rhs: &str) -> String {
    let signed_guard = format!("r == 0L || ({x} == Long.MIN_VALUE && r == -1L)");
    match op {
        Op::Add => format!("{x} + ({rhs})"),
        Op::Sub => format!("{x} - ({rhs})"),
        Op::Mul => format!("{x} * ({rhs})"),
        Op::Xor => format!("{x} xor ({rhs})"),
        Op::And => format!("{x} and ({rhs})"),
        Op::Or => format!("{x} or ({rhs})"),
        Op::Shl => format!("{x} shl ((({rhs}) and 63L).toInt())"),
        Op::Shr => format!("{x} ushr ((({rhs}) and 63L).toInt())"),
        Op::SignedShr => format!("{x} shr ((({rhs}) and 63L).toInt())"),
        Op::RotateLeft => {
            format!("java.lang.Long.rotateLeft({x}, (({rhs}) and 63L).toInt())")
        }
        Op::UnsignedDiv => format!(
            "({rhs}).let {{ r -> if (r == 0L) {x} else ({x}.toULong() / r.toULong()).toLong() }}"
        ),
        Op::UnsignedRem => format!(
            "({rhs}).let {{ r -> if (r == 0L) {x} else ({x}.toULong() % r.toULong()).toLong() }}"
        ),
        Op::SignedDiv => format!("({rhs}).let {{ r -> if ({signed_guard}) {x} else {x} / r }}"),
        Op::SignedRem => format!("({rhs}).let {{ r -> if ({signed_guard}) {x} else {x} % r }}"),
        Op::UnsignedMin => format!("minOf({x}.toULong(), ({rhs}).toULong()).toLong()"),
        Op::UnsignedMax => format!("maxOf({x}.toULong(), ({rhs}).toULong()).toLong()"),
        Op::SignedMin => format!("minOf({x}, {rhs})"),
        Op::SignedMax => format!("maxOf({x}, {rhs})"),
        Op::LeadingZeros => format!("{x}.countLeadingZeroBits().toLong()"),
        Op::TrailingZeros => format!("{x}.countTrailingZeroBits().toLong()"),
        Op::PopCount => format!("{x}.countOneBits().toLong()"),
        Op::ByteSwap => format!("java.lang.Long.reverseBytes({x})"),
    }
}

/// One Kotlin expression that applies a narrow operation to x in UByte, UShort, or UInt arithmetic.
///
/// The signed operations read the operands as Byte, Short, or Int values.
fn kotlin_narrow(op: Op, bits: u32, signed: bool, rhs: &str) -> String {
    let (ty, to_unsigned, to_signed) = match bits {
        8 => ("UByte", "toUByte", "toByte"),
        16 => ("UShort", "toUShort", "toShort"),
        32 => ("UInt", "toUInt", "toInt"),
        _ => unreachable!("A narrow step selects 8, 16, or 32 bits"),
    };
    let shift = format!("(r.toInt() and {})", bits - 1);
    let guard = format!(
        "r.toUInt() == 0u || (n.toUInt() == {}u && r.toUInt() == {}u)",
        1_u64 << (bits - 1),
        (1_u64 << bits) - 1
    );
    let value = match op {
        Op::Add => format!("(n + r).{to_unsigned}()"),
        Op::Sub => format!("(n - r).{to_unsigned}()"),
        Op::Mul => format!("(n * r).{to_unsigned}()"),
        Op::Xor => String::from("n xor r"),
        Op::And => String::from("n and r"),
        Op::Or => String::from("n or r"),
        Op::Shl => format!("(n.toUInt() shl {shift}).{to_unsigned}()"),
        Op::Shr => format!("(n.toUInt() shr {shift}).{to_unsigned}()"),
        Op::SignedShr => format!("(n.{to_signed}().toInt() shr {shift}).{to_unsigned}()"),
        Op::RotateLeft => format!("n.rotateLeft({shift})"),
        Op::UnsignedDiv => format!("if (r.toUInt() == 0u) n else (n / r).{to_unsigned}()"),
        Op::UnsignedRem => format!("if (r.toUInt() == 0u) n else (n % r).{to_unsigned}()"),
        Op::SignedDiv => {
            format!("if ({guard}) n else (n.{to_signed}() / r.{to_signed}()).{to_unsigned}()")
        }
        Op::SignedRem => {
            format!("if ({guard}) n else (n.{to_signed}() % r.{to_signed}()).{to_unsigned}()")
        }
        Op::UnsignedMin => String::from("minOf(n, r)"),
        Op::UnsignedMax => String::from("maxOf(n, r)"),
        Op::SignedMin => format!("minOf(n.{to_signed}(), r.{to_signed}()).{to_unsigned}()"),
        Op::SignedMax => format!("maxOf(n.{to_signed}(), r.{to_signed}()).{to_unsigned}()"),
        Op::LeadingZeros => format!("n.countLeadingZeroBits().{to_unsigned}()"),
        Op::TrailingZeros => format!("n.countTrailingZeroBits().{to_unsigned}()"),
        Op::PopCount => format!("n.countOneBits().{to_unsigned}()"),
        // The byte swap of one byte is the byte.
        Op::ByteSwap if bits == 8 => String::from("n"),
        Op::ByteSwap if bits == 16 => {
            String::from("java.lang.Short.reverseBytes(n.toShort()).toUShort()")
        }
        Op::ByteSwap => String::from("java.lang.Integer.reverseBytes(n.toInt()).toUInt()"),
    };
    let result = if signed {
        format!("value.{to_signed}().toLong()")
    } else {
        String::from("value.toLong()")
    };
    format!(
        "run {{ val n = x.{to_unsigned}(); val r = ({rhs}).{to_unsigned}(); val value: {ty} = {value}; {result} }}"
    )
}
