use compiler_lab::{
    case::{Case, OBSERVED_SCHEMA},
    evaluator::{Condition, Operand, SLOTS, Step},
    integer::Op,
};

fn signed(word: u128, modulus: u128) -> i128 {
    if word < modulus / 2 {
        word as i128
    } else {
        word as i128 - modulus as i128
    }
}

fn rotate(word: u128, shift: u32, bits: u32) -> u128 {
    let shifted = word << shift;
    (shifted % (1 << bits)) + (shifted >> bits)
}

fn arithmetic(op: Op, x: u64, rhs: u64, bits: u32, extend_signed: bool) -> u64 {
    let modulus = 1u128 << bits;
    let (a, b) = (u128::from(x) % modulus, u128::from(rhs) % modulus);
    let (s, t) = (signed(a, modulus), signed(b, modulus));
    let shift = (b % u128::from(bits)) as u32;
    use Op::*;
    let word = match op {
        Add => a + b,
        Sub => modulus + a - b,
        Mul => a * b,
        Xor => a ^ b,
        And => a & b,
        Or => a | b,
        Shl => a * (1 << shift),
        Shr => a / (1 << shift),
        SignedShr => s.div_euclid(1 << shift) as u128,
        RotateLeft => rotate(a, shift, bits),
        UnsignedDiv | UnsignedRem if b == 0 => a,
        UnsignedDiv => a / b,
        UnsignedRem => a % b,
        SignedDiv | SignedRem if t == 0 || (s == -(modulus as i128 / 2) && t == -1) => a,
        SignedDiv => (s / t) as u128,
        SignedRem => (s - (s / t) * t) as u128,
        UnsignedMin => a.min(b),
        UnsignedMax => a.max(b),
        SignedMin => s.min(t) as u128,
        SignedMax => s.max(t) as u128,
        LeadingZeros => (0..bits).rev().take_while(|&i| a & (1 << i) == 0).count() as u128,
        TrailingZeros => (0..bits).take_while(|&i| a & (1 << i) == 0).count() as u128,
        PopCount => (0..bits).map(|i| (a >> i) & 1).sum(),
        ByteSwap => (0..bits / 8).fold(0, |out, i| out * 256 + ((a >> (8 * i)) % 256)),
    } % modulus;
    if extend_signed {
        signed(word, modulus) as u64
    } else {
        word as u64
    }
}

pub fn evaluate(case: &Case) -> Vec<u64> {
    let observe_steps = case.schema == OBSERVED_SCHEMA;
    let (input, output_len) = case
        .buffers
        .as_ref()
        .map_or((&[][..], 0), |b| (b.input.as_slice(), b.output_len));
    let mut words = Vec::with_capacity(case.inputs.len() * (1 + output_len));
    for &[first, y] in &case.inputs {
        let start = words.len();
        words.resize(start + 1 + output_len, 0);
        let mut saved = [0; SLOTS];
        let mut x = first;
        let mut sum = 0;
        for step in &case.steps {
            let rhs = |kind, immediate| match kind {
                Operand::Mixed => y ^ immediate,
                Operand::Constant => immediate,
                Operand::Input => y,
                Operand::First => first,
                Operand::Saved(index) => saved[index],
            };
            match *step {
                Step::Scalar { op, immediate, operand, .. } => {
                    x = arithmetic(op, x, rhs(operand, immediate), 64, false);
                }
                Step::Branch { condition, pivot, then_op, else_op, immediate, operand, mask, .. } => {
                    let bound = y ^ pivot;
                    let take = match condition {
                        Condition::Equal => (x ^ bound) & mask == 0,
                        Condition::UnsignedLess => x < bound,
                        Condition::SignedLess => (x ^ (1 << 63)) < (bound ^ (1 << 63)),
                    };
                    x = arithmetic(if take { then_op } else { else_op }, x, rhs(operand, immediate), 64, false);
                }
                Step::Loop { limit, op, immediate, operand } => {
                    let base = rhs(operand, immediate);
                    for i in 0..y % (u64::from(limit) + 1) {
                        x = arithmetic(op, x, base ^ i, 64, false);
                    }
                }
                Step::Switch { ref cases, default } => {
                    let (op, imm) = cases.iter().find_map(|&(label, op, imm)| {
                        (x == label).then_some((op, imm))
                    }).unwrap_or(default);
                    x = arithmetic(op, x, y ^ imm, 64, false);
                }
                Step::Load { index } => x = input[index],
                Step::Store { index } => words[start + 1 + index] = x,
                Step::Save { slot } => saved[slot] = x,
                Step::Narrow { bits, signed, op, immediate, operand } => {
                    x = arithmetic(op, x, rhs(operand, immediate), bits, signed);
                }
            }
            if observe_steps {
                sum = rotate(sum, 7, 64) ^ u128::from(x);
            }
        }
        let observed = if observe_steps { sum as u64 } else { x };
        words[start] = observed ^ rotate(u128::from(y), 17, 64) as u64;
    }
    words
}
