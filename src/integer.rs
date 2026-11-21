//! Pure integer operations for generated programs and bounded proofs.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(kani), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(kani), serde(rename_all = "snake_case"))]
pub enum Op {
    Add,
    Sub,
    Mul,
    Xor,
    And,
    Or,
    Shl,
    Shr,
    SignedShr,
    RotateLeft,
    /// Unsigned division. A zero divisor keeps x.
    UnsignedDiv,
    /// Signed division. A zero divisor or the overflowing quotient keeps x.
    SignedDiv,
    /// Unsigned remainder. A zero divisor keeps x.
    UnsignedRem,
    /// Signed remainder. A zero divisor or the overflowing quotient keeps x.
    SignedRem,
    UnsignedMin,
    UnsignedMax,
    SignedMin,
    SignedMax,
    /// Count the leading zero bits of x. The right operand has no effect.
    LeadingZeros,
    /// Count the trailing zero bits of x. The right operand has no effect.
    TrailingZeros,
    /// Count the one bits of x. The right operand has no effect.
    PopCount,
    /// Reverse the bytes of x. The right operand has no effect.
    ByteSwap,
}

impl Op {
    /// The operations that case schema 1 can hold.
    pub const SCHEMA_1: [Op; 10] = [
        Op::Add,
        Op::Sub,
        Op::Mul,
        Op::Xor,
        Op::And,
        Op::Or,
        Op::Shl,
        Op::Shr,
        Op::SignedShr,
        Op::RotateLeft,
    ];

    /// Every operation, in declaration order.
    pub const ALL: [Op; 22] = [
        Op::Add,
        Op::Sub,
        Op::Mul,
        Op::Xor,
        Op::And,
        Op::Or,
        Op::Shl,
        Op::Shr,
        Op::SignedShr,
        Op::RotateLeft,
        Op::UnsignedDiv,
        Op::SignedDiv,
        Op::UnsignedRem,
        Op::SignedRem,
        Op::UnsignedMin,
        Op::UnsignedMax,
        Op::SignedMin,
        Op::SignedMax,
        Op::LeadingZeros,
        Op::TrailingZeros,
        Op::PopCount,
        Op::ByteSwap,
    ];

    /// Case schema 1 holds this operation.
    pub fn in_schema_1(self) -> bool {
        Self::SCHEMA_1.contains(&self)
    }

    /// The result depends on x alone.
    pub fn is_unary(self) -> bool {
        matches!(
            self,
            Op::LeadingZeros | Op::TrailingZeros | Op::PopCount | Op::ByteSwap
        )
    }
}

/// Evaluate division after the caller excludes zero and signed overflow.
pub(crate) fn division(op: Op, x: u64, rhs: u64) -> u64 {
    match op {
        Op::UnsignedDiv => x / rhs,
        Op::UnsignedRem => x % rhs,
        Op::SignedDiv => ((x as i64) / (rhs as i64)) as u64,
        Op::SignedRem => ((x as i64) % (rhs as i64)) as u64,
        _ => unreachable!("division requires a division or remainder operation"),
    }
}

/// Apply one operation with explicit wrap and masked-shift semantics.
pub fn apply(op: Op, x: u64, rhs: u64) -> u64 {
    let shift = (rhs & 63) as u32;
    let (left, right) = (x as i64, rhs as i64);
    let signed_guard = right == 0 || (left == i64::MIN && right == -1);
    match op {
        Op::Add => x.wrapping_add(rhs),
        Op::Sub => x.wrapping_sub(rhs),
        Op::Mul => x.wrapping_mul(rhs),
        Op::Xor => x ^ rhs,
        Op::And => x & rhs,
        Op::Or => x | rhs,
        Op::Shl => x.wrapping_shl(shift),
        Op::Shr => x.wrapping_shr(shift),
        Op::SignedShr => left.wrapping_shr(shift) as u64,
        Op::RotateLeft => x.rotate_left(shift),
        Op::UnsignedDiv | Op::UnsignedRem if rhs == 0 => x,
        Op::SignedDiv | Op::SignedRem if signed_guard => x,
        Op::UnsignedDiv | Op::UnsignedRem | Op::SignedDiv | Op::SignedRem => division(op, x, rhs),
        Op::UnsignedMin => x.min(rhs),
        Op::UnsignedMax => x.max(rhs),
        Op::SignedMin => left.min(right) as u64,
        Op::SignedMax => left.max(right) as u64,
        Op::LeadingZeros => u64::from(x.leading_zeros()),
        Op::TrailingZeros => u64::from(x.trailing_zeros()),
        Op::PopCount => u64::from(x.count_ones()),
        Op::ByteSwap => x.swap_bytes(),
    }
}

/// The bit widths that a narrow step can select.
pub const NARROW_BITS: [u32; 3] = [8, 16, 32];

/// Sign-extend the low `bits` bits of a word.
pub fn sign_extend(value: u64, bits: u32) -> u64 {
    let unused = 64 - bits;
    (((value << unused) as i64) >> unused) as u64
}

/// Apply one operation to the low `bits` bits of both words, then extend the result.
///
/// The shift count equals rhs modulo `bits`.
/// Signed operations read both operands as `bits`-bit two's complement values.
/// `signed` selects sign extension of the `bits`-bit result. Otherwise the result is zero-extended.
/// The caller must select a width from NARROW_BITS.
pub fn apply_narrow(op: Op, bits: u32, signed: bool, x: u64, rhs: u64) -> u64 {
    let mask = (1_u64 << bits) - 1;
    let (x, rhs) = (x & mask, rhs & mask);
    let (left, right) = (sign_extend(x, bits), sign_extend(rhs, bits));
    let shift = (rhs & u64::from(bits - 1)) as u32;
    let result = match op {
        Op::Shl => x << shift,
        Op::Shr => x >> shift,
        Op::SignedShr => ((left as i64) >> shift) as u64,
        Op::RotateLeft if shift == 0 => x,
        Op::RotateLeft => (x << shift) | (x >> (bits - shift)),
        Op::SignedDiv | Op::SignedRem | Op::SignedMin | Op::SignedMax => {
            let minimum = 1_u64 << (bits - 1);
            if matches!(op, Op::SignedDiv | Op::SignedRem)
                && (rhs == 0 || (x == minimum && rhs == mask))
            {
                x
            } else {
                apply(op, left, right)
            }
        }
        Op::LeadingZeros => u64::from(x.leading_zeros() - (64 - bits)),
        Op::TrailingZeros => u64::from((x | (1 << bits)).trailing_zeros()),
        Op::ByteSwap => x.swap_bytes() >> (64 - bits),
        _ => apply(op, x, rhs),
    } & mask;
    if signed {
        sign_extend(result, bits)
    } else {
        result
    }
}

#[cfg(all(test, not(kani)))]
mod tests {
    use super::*;

    #[test]
    fn guarded_division_keeps_x_for_zero_and_overflow() {
        assert_eq!(apply(Op::UnsignedDiv, 7, 0), 7);
        assert_eq!(apply(Op::UnsignedRem, 7, 0), 7);
        assert_eq!(apply(Op::UnsignedDiv, u64::MAX, 2), u64::MAX / 2);
        assert_eq!(apply(Op::UnsignedRem, 7, 4), 3);
        let minimum = 1_u64 << 63;
        assert_eq!(apply(Op::SignedDiv, minimum, u64::MAX), minimum);
        assert_eq!(apply(Op::SignedRem, minimum, u64::MAX), minimum);
        assert_eq!(apply(Op::SignedDiv, 7, 0), 7);
        assert_eq!(apply(Op::SignedDiv, (-7_i64) as u64, 2), (-3_i64) as u64);
        assert_eq!(apply(Op::SignedRem, (-7_i64) as u64, 2), (-1_i64) as u64);
    }

    #[test]
    fn minimum_and_maximum_respect_signedness() {
        assert_eq!(apply(Op::UnsignedMin, u64::MAX, 1), 1);
        assert_eq!(apply(Op::SignedMin, u64::MAX, 1), u64::MAX);
        assert_eq!(apply(Op::UnsignedMax, 1 << 63, 1), 1 << 63);
        assert_eq!(apply(Op::SignedMax, 1 << 63, 1), 1);
    }

    #[test]
    fn bit_counts_and_byte_swap_ignore_the_right_operand() {
        for rhs in [0, 1, u64::MAX] {
            assert_eq!(apply(Op::LeadingZeros, 0, rhs), 64);
            assert_eq!(apply(Op::LeadingZeros, 1, rhs), 63);
            assert_eq!(apply(Op::TrailingZeros, 0, rhs), 64);
            assert_eq!(apply(Op::TrailingZeros, 1 << 63, rhs), 63);
            assert_eq!(apply(Op::PopCount, u64::MAX, rhs), 64);
            assert_eq!(
                apply(Op::ByteSwap, 0x0102_0304_0506_0708, rhs),
                0x0807_0605_0403_0201
            );
        }
    }

    #[test]
    fn narrow_operations_wrap_shift_and_extend_at_their_width() {
        assert_eq!(apply_narrow(Op::Add, 8, false, 0xff, 1), 0);
        assert_eq!(apply_narrow(Op::Add, 8, true, 0x7f, 1), (-128_i64) as u64);
        assert_eq!(apply_narrow(Op::Sub, 16, false, 0, 1), 0xffff);
        assert_eq!(apply_narrow(Op::Mul, 16, false, 0xffff, 0xffff), 1);
        assert_eq!(apply_narrow(Op::Shl, 8, false, 1, 9), 2);
        assert_eq!(apply_narrow(Op::Shr, 32, false, 1 << 31, 63), 1);
        assert_eq!(apply_narrow(Op::SignedShr, 8, false, 0x80, 7), 0xff);
        assert_eq!(apply_narrow(Op::RotateLeft, 8, false, 0x81, 1), 0x03);
        assert_eq!(apply_narrow(Op::RotateLeft, 16, false, 0x8001, 16), 0x8001);
        assert_eq!(apply_narrow(Op::SignedDiv, 8, false, 0x80, 0xff), 0x80);
        assert_eq!(
            apply_narrow(Op::SignedDiv, 8, true, 0xf9, 2),
            (-3_i64) as u64
        );
        assert_eq!(
            apply_narrow(Op::UnsignedRem, 16, false, 0x1_0007, 0x1_0000),
            7
        );
        assert_eq!(apply_narrow(Op::SignedMin, 8, false, 0x80, 0x7f), 0x80);
        assert_eq!(apply_narrow(Op::UnsignedMax, 8, false, 0x80, 0x7f), 0x80);
        assert_eq!(apply_narrow(Op::LeadingZeros, 32, false, 0, 0), 32);
        assert_eq!(apply_narrow(Op::LeadingZeros, 16, false, 1, 0), 15);
        assert_eq!(apply_narrow(Op::TrailingZeros, 8, false, 0x100, 0), 8);
        assert_eq!(apply_narrow(Op::PopCount, 8, false, u64::MAX, 0), 8);
        assert_eq!(
            apply_narrow(Op::ByteSwap, 32, false, 0x1122_3344, 0),
            0x4433_2211
        );
        assert_eq!(apply_narrow(Op::ByteSwap, 8, true, 0x80, 0), u64::MAX << 7);
    }

    #[test]
    fn schema_1_lists_the_original_operations() {
        assert!(Op::ALL[..10] == Op::SCHEMA_1);
        assert!(Op::ALL[10..].iter().all(|op| !op.in_schema_1()));
    }
}
