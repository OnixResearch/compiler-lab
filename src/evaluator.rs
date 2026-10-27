//! Pure reference execution for generated programs and bounded proofs.

use crate::integer::{Op, apply};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(kani), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(kani), serde(rename_all = "snake_case"))]
pub enum Condition {
    Equal,
    UnsignedLess,
    SignedLess,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(kani), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    not(kani),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum Step {
    Scalar {
        op: Op,
        immediate: u64,
    },
    Branch {
        condition: Condition,
        pivot: u64,
        then_op: Op,
        else_op: Op,
        immediate: u64,
    },
    Loop {
        limit: u32,
        op: Op,
        immediate: u64,
    },
}

/// Execute one instruction without the final result transformation.
pub fn step(instruction: &Step, mut x: u64, y: u64) -> u64 {
    match *instruction {
        Step::Scalar { op, immediate } => apply(op, x, y ^ immediate),
        Step::Branch {
            condition,
            pivot,
            then_op,
            else_op,
            immediate,
        } => {
            let rhs = y ^ pivot;
            let take_then = match condition {
                Condition::Equal => x == rhs,
                Condition::UnsignedLess => x < rhs,
                Condition::SignedLess => (x as i64) < (rhs as i64),
            };
            apply(if take_then { then_op } else { else_op }, x, y ^ immediate)
        }
        Step::Loop {
            limit,
            op,
            immediate,
        } => {
            let count = y % (u64::from(limit) + 1);
            for index in 0..count {
                x = apply(op, x, y ^ immediate ^ index);
            }
            x
        }
    }
}

/// Execute instructions in order, then transform the final result.
pub fn evaluate(steps: &[Step], mut x: u64, y: u64) -> u64 {
    for instruction in steps {
        x = step(instruction, x, y);
    }
    x ^ y.rotate_left(17)
}
