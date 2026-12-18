//! Pure reference execution for generated programs and bounded proofs.

use crate::integer::{Op, apply, apply_narrow};

/// The number of save slots that schema 2 programs can write and read.
pub const SLOTS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(kani), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(kani), serde(rename_all = "snake_case"))]
pub enum Condition {
    Equal,
    UnsignedLess,
    SignedLess,
}

/// The source of one right operand.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(not(kani), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(kani), serde(rename_all = "snake_case"))]
pub enum Operand {
    /// `y ^ immediate`. Case schema 1 holds only this kind.
    #[default]
    Mixed,
    /// The immediate alone.
    Constant,
    /// The second input `y`.
    Input,
    /// The first input, as the function received it.
    First,
    /// The word in this save slot. A slot that no Save step wrote holds zero.
    Saved(usize),
}

impl Operand {
    pub fn is_mixed(&self) -> bool {
        matches!(self, Self::Mixed)
    }

    /// The operand value. Only Mixed and Constant read the immediate.
    pub fn value(self, immediate: u64, y: u64, live: &Live) -> u64 {
        match self {
            Self::Mixed => y ^ immediate,
            Self::Constant => immediate,
            Self::Input => y,
            Self::First => live.first,
            Self::Saved(slot) => live.slots[slot],
        }
    }
}

/// The words besides the accumulator that stay live for the whole function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Live {
    pub first: u64,
    pub slots: [u64; SLOTS],
}

impl Live {
    pub fn new(first: u64) -> Self {
        Self {
            first,
            slots: [0; SLOTS],
        }
    }
}

#[cfg(not(kani))]
fn is_false(value: &bool) -> bool {
    !*value
}

#[cfg(not(kani))]
fn full_mask() -> u64 {
    u64::MAX
}

#[cfg(not(kani))]
fn is_full_mask(mask: &u64) -> bool {
    *mask == u64::MAX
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
        #[cfg_attr(not(kani), serde(default, skip_serializing_if = "Operand::is_mixed"))]
        operand: Operand,
        /// Compute in 128 bits and keep the low word. The result does not change.
        /// Lanes with a 128-bit integer type use it to reach their wide lowering.
        #[cfg_attr(not(kani), serde(default, skip_serializing_if = "is_false"))]
        wide: bool,
    },
    Branch {
        condition: Condition,
        pivot: u64,
        then_op: Op,
        else_op: Op,
        immediate: u64,
        #[cfg_attr(not(kani), serde(default, skip_serializing_if = "Operand::is_mixed"))]
        operand: Operand,
        /// Equal compares only these bits. The other conditions hold the full mask.
        #[cfg_attr(
            not(kani),
            serde(default = "full_mask", skip_serializing_if = "is_full_mask")
        )]
        mask: u64,
        /// Compute both arms and select one without a branch. The result does not change.
        #[cfg_attr(not(kani), serde(default, skip_serializing_if = "is_false"))]
        select: bool,
    },
    Loop {
        limit: u32,
        op: Op,
        immediate: u64,
        #[cfg_attr(not(kani), serde(default, skip_serializing_if = "Operand::is_mixed"))]
        operand: Operand,
    },
    Switch {
        cases: Vec<(u64, Op, u64)>,
        default: (Op, u64),
    },
    Load {
        index: usize,
    },
    Store {
        index: usize,
    },
    /// Copy the accumulator into one save slot.
    Save {
        slot: usize,
    },
    /// Apply one operation at 8, 16, or 32 bits, then extend the result to 64 bits.
    Narrow {
        bits: u32,
        signed: bool,
        op: Op,
        immediate: u64,
        #[cfg_attr(not(kani), serde(default, skip_serializing_if = "Operand::is_mixed"))]
        operand: Operand,
    },
}

impl Step {
    /// A schema 1 scalar step: `x = x op (y ^ immediate)`.
    pub const fn scalar(op: Op, immediate: u64) -> Self {
        Self::Scalar {
            op,
            immediate,
            operand: Operand::Mixed,
            wide: false,
        }
    }

    /// A schema 1 branch that compares x with `y ^ pivot`.
    pub const fn branch(
        condition: Condition,
        pivot: u64,
        then_op: Op,
        else_op: Op,
        immediate: u64,
    ) -> Self {
        Self::Branch {
            condition,
            pivot,
            then_op,
            else_op,
            immediate,
            operand: Operand::Mixed,
            mask: u64::MAX,
            select: false,
        }
    }

    /// A schema 1 loop that runs `y % (limit + 1)` updates.
    pub const fn repeat(limit: u32, op: Op, immediate: u64) -> Self {
        Self::Loop {
            limit,
            op,
            immediate,
            operand: Operand::Mixed,
        }
    }

    /// The right operand source of an ALU, branch, loop, or narrow step.
    pub fn operand(&self) -> Option<Operand> {
        match *self {
            Self::Scalar { operand, .. }
            | Self::Branch { operand, .. }
            | Self::Loop { operand, .. }
            | Self::Narrow { operand, .. } => Some(operand),
            Self::Switch { .. } | Self::Load { .. } | Self::Store { .. } | Self::Save { .. } => {
                None
            }
        }
    }
}

/// Decide one branch condition. Equal compares the bits in mask.
pub fn condition_holds(condition: Condition, mask: u64, x: u64, rhs: u64) -> bool {
    match condition {
        Condition::Equal => (x & mask) == (rhs & mask),
        Condition::UnsignedLess => x < rhs,
        Condition::SignedLess => (x as i64) < (rhs as i64),
    }
}

/// Execute one scalar instruction without the final result transformation.
///
/// A Save step returns x. The caller writes the slot.
pub fn step(instruction: &Step, mut x: u64, y: u64, live: &Live) -> u64 {
    match *instruction {
        Step::Scalar {
            op,
            immediate,
            operand,
            ..
        } => apply(op, x, operand.value(immediate, y, live)),
        Step::Branch {
            condition,
            pivot,
            then_op,
            else_op,
            immediate,
            operand,
            mask,
            ..
        } => {
            let take_then = condition_holds(condition, mask, x, y ^ pivot);
            let rhs = operand.value(immediate, y, live);
            apply(if take_then { then_op } else { else_op }, x, rhs)
        }
        Step::Switch { ref cases, default } => {
            for &(value, op, immediate) in cases {
                if value == x {
                    return apply(op, x, y ^ immediate);
                }
            }
            apply(default.0, x, y ^ default.1)
        }
        Step::Loop {
            limit,
            op,
            immediate,
            operand,
        } => {
            let count = y % (u64::from(limit) + 1);
            let rhs = operand.value(immediate, y, live);
            for index in 0..count {
                x = apply(op, x, rhs ^ index);
            }
            x
        }
        Step::Narrow {
            bits,
            signed,
            op,
            immediate,
            operand,
        } => apply_narrow(op, bits, signed, x, operand.value(immediate, y, live)),
        Step::Save { .. } => x,
        Step::Load { .. } | Step::Store { .. } => {
            panic!("A buffer instruction needs explicit buffer state")
        }
    }
}

/// How the function result observes the instructions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observation {
    /// Case schema 1: the result is `x ^ rotl(y, 17)` after the last instruction.
    Final,
    /// Case schema 2: each instruction folds x into `h = rotl(h, 7) ^ x`, from `h = 0`.
    /// The result is `h ^ rotl(y, 17)`.
    EveryStep,
}

/// The complete evaluation state of one input row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Machine {
    pub x: u64,
    pub y: u64,
    pub live: Live,
    pub checksum: u64,
}

impl Machine {
    pub fn new(x: u64, y: u64) -> Self {
        Self {
            x,
            y,
            live: Live::new(x),
            checksum: 0,
        }
    }

    /// Execute one instruction and fold the new accumulator into the checksum.
    pub fn execute(&mut self, instruction: &Step, input: &[u64], output: &mut [u64]) {
        let x = match *instruction {
            Step::Load { index } => input[index],
            Step::Store { index } => {
                output[index] = self.x;
                self.x
            }
            Step::Save { slot } => {
                self.live.slots[slot] = self.x;
                self.x
            }
            _ => step(instruction, self.x, self.y, &self.live),
        };
        self.commit(x);
    }

    /// Accept x as the accumulator after one instruction.
    pub fn commit(&mut self, x: u64) {
        self.x = x;
        self.checksum = self.checksum.rotate_left(7) ^ x;
    }

    /// The function result after the last instruction.
    pub fn result(&self, observation: Observation) -> u64 {
        let observed = match observation {
            Observation::Final => self.x,
            Observation::EveryStep => self.checksum,
        };
        observed ^ self.y.rotate_left(17)
    }
}

/// Execute instructions in order, then transform the final result.
pub fn evaluate(steps: &[Step], observation: Observation, x: u64, y: u64) -> u64 {
    let mut machine = Machine::new(x, y);
    for instruction in steps {
        machine.execute(instruction, &[], &mut []);
    }
    machine.result(observation)
}

/// Execute a valid buffer program with distinct input and output slices.
pub fn evaluate_with_buffers(
    steps: &[Step],
    observation: Observation,
    x: u64,
    y: u64,
    input: &[u64],
    output: &mut [u64],
) -> u64 {
    output.fill(0);
    let mut machine = Machine::new(x, y);
    for instruction in steps {
        machine.execute(instruction, input, output);
    }
    machine.result(observation)
}
