//! Independent bounded control-flow specifications over the proved integer primitive.

use crate::evaluator::{Condition, Step};
use crate::integer::{apply, Op};

fn signed_value(value: u64) -> i128 {
    i128::from(value) - (i128::from(value >> 63) << 64)
}

/// Specify scalar word arithmetic with widened integers.
pub fn operation(op: Op, x: u64, rhs: u64) -> u64 {
    let left = u128::from(x);
    let right = u128::from(rhs);
    let shift = (rhs % 64) as u32;
    match op {
        Op::Add => (left + right) as u64,
        Op::Sub => ((1_u128 << 64) + left - right) as u64,
        Op::Mul => (left * right) as u64,
        Op::Xor => (left ^ right) as u64,
        Op::And => (left & right) as u64,
        Op::Or => (left | right) as u64,
        Op::Shl => (left << shift) as u64,
        Op::Shr => (left >> shift) as u64,
        Op::SignedShr => (signed_value(x) >> shift) as u64,
        Op::RotateLeft => ((((left << 64) | left) << shift) >> 64) as u64,
    }
}

fn loop_updates(op: Op, mut x: u64, y: u64, immediate: u64, count: u64) -> u64 {
    assert!(count <= 4, "reference loop count exceeds four");
    if count > 0 {
        x = apply(op, x, y ^ immediate);
    }
    if count > 1 {
        x = apply(op, x, y ^ immediate ^ 1);
    }
    if count > 2 {
        x = apply(op, x, y ^ immediate ^ 2);
    }
    if count > 3 {
        x = apply(op, x, y ^ immediate ^ 3);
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
pub fn step(instruction: &Step, x: u64, y: u64) -> u64 {
    match *instruction {
        Step::Scalar { op, immediate } => apply(op, x, y ^ immediate),
        Step::Branch {
            condition,
            pivot,
            then_op,
            else_op,
            immediate,
        } => {
            let comparison_rhs = y ^ pivot;
            let take_then = match condition {
                Condition::Equal => x == comparison_rhs,
                Condition::UnsignedLess => x < comparison_rhs,
                Condition::SignedLess => signed_value(x) < signed_value(comparison_rhs),
            };
            let selected = if take_then { then_op } else { else_op };
            apply(selected, x, y ^ immediate)
        }
        Step::Switch { ref cases, default } => {
            let selected = switch_arm(cases, default, x);
            apply(selected.0, x, y ^ selected.1)
        }
        Step::Loop {
            limit,
            op,
            immediate,
        } => {
            assert!(limit <= 4, "reference loop limit exceeds four");
            let count = y % (u64::from(limit) + 1);
            loop_updates(op, x, y, immediate, count)
        }
        Step::Load { .. } | Step::Store { .. } => {
            panic!("A scalar reference step needs no buffer instruction")
        }
    }
}

/// Specify up to four instructions and the final result transformation.
pub fn evaluate(program: &[Step], mut x: u64, y: u64) -> u64 {
    assert!(program.len() <= 4, "reference program exceeds four steps");
    if !program.is_empty() {
        x = step(&program[0], x, y);
    }
    if program.len() > 1 {
        x = step(&program[1], x, y);
    }
    if program.len() > 2 {
        x = step(&program[2], x, y);
    }
    if program.len() > 3 {
        x = step(&program[3], x, y);
    }
    let rotated = ((u128::from(y) << 17) | (u128::from(y) >> 47)) as u64;
    x ^ rotated
}

fn buffer_transition(
    instruction: &Step,
    x: u64,
    y: u64,
    input: &[u64],
    output: &mut [u64],
) -> u64 {
    match *instruction {
        Step::Load { index } => input[index],
        Step::Store { index } => {
            output[index] = x;
            x
        }
        _ => step(instruction, x, y),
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
    for word in output.iter_mut() {
        *word = 0;
    }
    if !program.is_empty() {
        x = buffer_transition(&program[0], x, y, input, output);
    }
    if program.len() > 1 {
        x = buffer_transition(&program[1], x, y, input, output);
    }
    if program.len() > 2 {
        x = buffer_transition(&program[2], x, y, input, output);
    }
    if program.len() > 3 {
        x = buffer_transition(&program[3], x, y, input, output);
    }
    let rotated = ((u128::from(y) << 17) | (u128::from(y) >> 47)) as u64;
    x ^ rotated
}

/// Omit the final loop update for the deliberate incorrect control.
pub fn loop_without_last(op: Op, x: u64, y: u64, immediate: u64, limit: u32) -> u64 {
    assert!(limit <= 4, "reference loop limit exceeds four");
    let count = y % (u64::from(limit) + 1);
    let retained_count = if count == 0 { 0 } else { count - 1 };
    loop_updates(op, x, y, immediate, retained_count)
}
