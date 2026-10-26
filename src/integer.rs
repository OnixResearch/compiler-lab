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
}

/// Apply one operation with explicit wrap and masked-shift semantics.
pub fn apply(op: Op, x: u64, rhs: u64) -> u64 {
    let shift = (rhs & 63) as u32;
    match op {
        Op::Add => x.wrapping_add(rhs),
        Op::Sub => x.wrapping_sub(rhs),
        Op::Mul => x.wrapping_mul(rhs),
        Op::Xor => x ^ rhs,
        Op::And => x & rhs,
        Op::Or => x | rhs,
        Op::Shl => x.wrapping_shl(shift),
        Op::Shr => x.wrapping_shr(shift),
        Op::SignedShr => (x as i64).wrapping_shr(shift) as u64,
        Op::RotateLeft => x.rotate_left(shift),
    }
}
