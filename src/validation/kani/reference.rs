//! Independent bounded control-flow specifications over the proved integer primitive.

use crate::evaluator::{Condition, Live, Operand, SLOTS, Step};
use crate::integer::{apply, Op};

fn signed_value(value: u64) -> i128 {
    i128::from(value) - (i128::from(value >> 63) << 64)
}

/// Specify scalar word arithmetic with widened integers.
pub fn operation(op: Op, x: u64, rhs: u64) -> u64 {
    let left = u128::from(x);
    let right = u128::from(rhs);
    let shift = (rhs % 64) as u32;
    let (signed_left, signed_right) = (signed_value(x), signed_value(rhs));
    let signed_guard = right == 0 || (signed_left == -(1_i128 << 63) && signed_right == -1);
    match op {
        Op::Add => (left + right) as u64,
        Op::Sub => ((1_u128 << 64) + left - right) as u64,
        Op::Mul => (left * right) as u64,
        Op::Xor => (left ^ right) as u64,
        Op::And => (left & right) as u64,
        Op::Or => (left | right) as u64,
        Op::Shl => (left << shift) as u64,
        Op::Shr => (left >> shift) as u64,
        Op::SignedShr => (signed_left >> shift) as u64,
        Op::RotateLeft => ((((left << 64) | left) << shift) >> 64) as u64,
        Op::UnsignedDiv if right == 0 => x,
        Op::UnsignedDiv => crate::integer::division(op, x, rhs),
        Op::UnsignedRem if right == 0 => x,
        Op::UnsignedRem => crate::integer::division(op, x, rhs),
        Op::SignedDiv | Op::SignedRem if signed_guard => x,
        Op::SignedDiv | Op::SignedRem => crate::integer::division(op, x, rhs),
        Op::UnsignedMin => left.min(right) as u64,
        Op::UnsignedMax => left.max(right) as u64,
        Op::SignedMin => signed_left.min(signed_right) as u64,
        Op::SignedMax => signed_left.max(signed_right) as u64,
        Op::LeadingZeros => u64::from(left.leading_zeros() - 64),
        Op::TrailingZeros => u64::from((left | (1_u128 << 64)).trailing_zeros()),
        Op::PopCount => u64::from(left.count_ones()),
        Op::ByteSwap => (left.swap_bytes() >> 64) as u64,
    }
}

/// Specify one narrow operation and its extension with words that hold every width.
pub fn narrow(op: Op, bits: u32, signed: bool, x: u64, rhs: u64) -> u64 {
    assert!(bits == 8 || bits == 16 || bits == 32, "reference width is 8, 16, or 32");
    let modulus = 1_u64 << bits;
    let half = modulus / 2;
    let left = x % modulus;
    let right = rhs % modulus;
    let widen = |value: u64| value as i64 - if value >= half { modulus as i64 } else { 0 };
    let (signed_left, signed_right) = (widen(left), widen(right));
    let shift = right % u64::from(bits);
    let signed_guard = right == 0 || (left == half && right == modulus - 1);
    let value = match op {
        Op::Add => left + right,
        Op::Sub => left + modulus - right,
        Op::Mul => left * right,
        Op::Xor => left ^ right,
        Op::And => left & right,
        Op::Or => left | right,
        Op::Shl => left << shift,
        Op::Shr => left >> shift,
        Op::SignedShr => (signed_left >> shift) as u64,
        Op::RotateLeft => (left << shift) | (left >> (u64::from(bits) - shift)),
        Op::UnsignedDiv if right == 0 => left,
        Op::UnsignedDiv => crate::integer::division(op, left, right),
        Op::UnsignedRem if right == 0 => left,
        Op::UnsignedRem => crate::integer::division(op, left, right),
        Op::SignedDiv | Op::SignedRem if signed_guard => left,
        Op::SignedDiv | Op::SignedRem => crate::integer::division(op, signed_left as u64, signed_right as u64),
        Op::UnsignedMin => left.min(right),
        Op::UnsignedMax => left.max(right),
        Op::SignedMin if signed_left < signed_right => left,
        Op::SignedMin => right,
        Op::SignedMax if signed_left > signed_right => left,
        Op::SignedMax => right,
        Op::LeadingZeros => u64::from(left.leading_zeros() - (64 - bits)),
        Op::TrailingZeros => u64::from((left | modulus).trailing_zeros()),
        Op::PopCount => u64::from(left.count_ones()),
        Op::ByteSwap => left.swap_bytes() >> (64 - bits),
    } % modulus;
    if signed { widen(value) as u64 } else { value }
}

/// Specify the right operand of one instruction.
pub fn operand(operand: Operand, immediate: u64, y: u64, live: &Live) -> u64 {
    match operand {
        Operand::Mixed => y ^ immediate,
        Operand::Constant => immediate,
        Operand::Input => y,
        Operand::First => live.first,
        Operand::Saved(slot) => {
            assert!(slot < SLOTS, "reference slot exceeds four");
            live.slots[slot]
        }
    }
}

fn loop_updates(op: Op, mut x: u64, rhs: u64, count: u64) -> u64 {
    assert!(count <= 4, "reference loop count exceeds four");
    if count > 0 {
        x = apply(op, x, rhs);
    }
    if count > 1 {
        x = apply(op, x, rhs ^ 1);
    }
    if count > 2 {
        x = apply(op, x, rhs ^ 2);
    }
    if count > 3 {
        x = apply(op, x, rhs ^ 3);
    }
    x
}

fn switch_arm(cases: &[(u64, Op, u64)], default: (Op, u64), x: u64) -> (Op, u64) {
    assert!(cases.len() <= 32, "reference switch exceeds thirty-two arms");
    macro_rules! select {
        ($($index:literal),*) => {
            $(
                if cases.len() > $index {
                    let (label, op, immediate) = cases[$index];
                    if label == x {
                        return (op, immediate);
                    }
                }
            )*
        };
    }
    select!(
        0, 1, 2, 3, 4, 5, 6, 7,
        8, 9, 10, 11, 12, 13, 14, 15,
        16, 17, 18, 19, 20, 21, 22, 23,
        24, 25, 26, 27, 28, 29, 30, 31
    );
    default
}

/// Specify one instruction with a loop limit of at most four.
pub fn step(instruction: &Step, x: u64, y: u64, live: &Live) -> u64 {
    match *instruction {
        Step::Scalar {
            op,
            immediate,
            operand: kind,
            ..
        } => apply(op, x, operand(kind, immediate, y, live)),
        Step::Branch {
            condition,
            pivot,
            then_op,
            else_op,
            immediate,
            operand: kind,
            mask,
            ..
        } => {
            let comparison_rhs = y ^ pivot;
            let take_then = match condition {
                Condition::Equal => x & mask == comparison_rhs & mask,
                Condition::UnsignedLess => x < comparison_rhs,
                Condition::SignedLess => signed_value(x) < signed_value(comparison_rhs),
            };
            let selected = if take_then { then_op } else { else_op };
            apply(selected, x, operand(kind, immediate, y, live))
        }
        Step::Switch { ref cases, default } => {
            let selected = switch_arm(cases, default, x);
            apply(selected.0, x, y ^ selected.1)
        }
        Step::Loop {
            limit,
            op,
            immediate,
            operand: kind,
        } => {
            assert!(limit <= 4, "reference loop limit exceeds four");
            let count = y % (u64::from(limit) + 1);
            loop_updates(op, x, operand(kind, immediate, y, live), count)
        }
        Step::Narrow {
            bits,
            signed,
            op,
            immediate,
            operand: kind,
        } => narrow(op, bits, signed, x, operand(kind, immediate, y, live)),
        Step::Save { .. } => x,
        Step::Load { .. } | Step::Store { .. } => {
            panic!("A scalar reference step needs no buffer instruction")
        }
    }
}

fn rotated(y: u64) -> u64 {
    ((u128::from(y) << 17) | (u128::from(y) >> 47)) as u64
}

/// Specify up to four instructions and the final result transformation.
pub fn evaluate(program: &[Step], mut x: u64, y: u64) -> u64 {
    assert!(program.len() <= 4, "reference program exceeds four steps");
    let live = Live::new(x);
    if !program.is_empty() {
        x = step(&program[0], x, y, &live);
    }
    if program.len() > 1 {
        x = step(&program[1], x, y, &live);
    }
    if program.len() > 2 {
        x = step(&program[2], x, y, &live);
    }
    if program.len() > 3 {
        x = step(&program[3], x, y, &live);
    }
    x ^ rotated(y)
}

/// Fold one accumulator into the checksum: `rotl(h, 7) ^ x`.
fn fold(checksum: u64, x: u64) -> u64 {
    ((((u128::from(checksum) << 64) | u128::from(checksum)) << 7) >> 64) as u64 ^ x
}

fn observed_transition(instruction: &Step, x: u64, y: u64, live: &mut Live) -> u64 {
    match *instruction {
        Step::Save { slot } => {
            assert!(slot < SLOTS, "reference slot exceeds four");
            live.slots[slot] = x;
            x
        }
        _ => step(instruction, x, y, live),
    }
}

/// Specify up to four schema 2 instructions, the checksum, and the final transformation.
pub fn evaluate_observed(program: &[Step], mut x: u64, y: u64) -> u64 {
    assert!(program.len() <= 4, "reference program exceeds four steps");
    let mut live = Live::new(x);
    let mut checksum = 0;
    if !program.is_empty() {
        x = observed_transition(&program[0], x, y, &mut live);
        checksum = fold(checksum, x);
    }
    if program.len() > 1 {
        x = observed_transition(&program[1], x, y, &mut live);
        checksum = fold(checksum, x);
    }
    if program.len() > 2 {
        x = observed_transition(&program[2], x, y, &mut live);
        checksum = fold(checksum, x);
    }
    if program.len() > 3 {
        x = observed_transition(&program[3], x, y, &mut live);
        checksum = fold(checksum, x);
    }
    checksum ^ rotated(y)
}

fn buffer_transition(
    instruction: &Step,
    x: u64,
    y: u64,
    live: &Live,
    input: &[u64],
    output: &mut [u64],
) -> u64 {
    match *instruction {
        Step::Load { index } => input[index],
        Step::Store { index } => {
            output[index] = x;
            x
        }
        _ => step(instruction, x, y, live),
    }
}

/// Specify four instructions with separate input and output memory.
pub fn evaluate_with_buffers(
    program: &[Step],
    mut x: u64,
    y: u64,
    input: &[u64],
    output: &mut [u64],
) -> u64 {
    assert!(program.len() <= 4, "The reference program exceeds four steps");
    let live = Live::new(x);
    for word in output.iter_mut() {
        *word = 0;
    }
    if !program.is_empty() {
        x = buffer_transition(&program[0], x, y, &live, input, output);
    }
    if program.len() > 1 {
        x = buffer_transition(&program[1], x, y, &live, input, output);
    }
    if program.len() > 2 {
        x = buffer_transition(&program[2], x, y, &live, input, output);
    }
    if program.len() > 3 {
        x = buffer_transition(&program[3], x, y, &live, input, output);
    }
    x ^ rotated(y)
}

/// Omit the final loop update for the deliberate incorrect control.
pub fn loop_without_last(op: Op, x: u64, y: u64, immediate: u64, limit: u32) -> u64 {
    assert!(limit <= 4, "reference loop limit exceeds four");
    let count = y % (u64::from(limit) + 1);
    let retained_count = if count == 0 { 0 } else { count - 1 };
    loop_updates(op, x, y ^ immediate, retained_count)
}
