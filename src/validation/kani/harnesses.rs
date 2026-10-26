mod integer;

use integer::{Op, apply};

#[kani::proof]
fn addition_modulo_u64() {
    let x: u64 = kani::any();
    let rhs: u64 = kani::any();
    let expected = ((u128::from(x) + u128::from(rhs)) & u128::from(u64::MAX)) as u64;
    assert!(apply(Op::Add, x, rhs) == expected, "addition_modulo_u64");
}

#[kani::proof]
fn subtraction_modulo_u64() {
    let x: u64 = kani::any();
    let rhs: u64 = kani::any();
    let expected = ((u128::from(x) + (1_u128 << 64) - u128::from(rhs))
        & u128::from(u64::MAX)) as u64;
    assert!(apply(Op::Sub, x, rhs) == expected, "subtraction_modulo_u64");
}

#[kani::proof]
fn multiplication_low_word() {
    let x: u64 = kani::any();
    let rhs: u64 = kani::any();
    let expected = ((u128::from(x) * u128::from(rhs)) & u128::from(u64::MAX)) as u64;
    assert!(apply(Op::Mul, x, rhs) == expected, "multiplication_low_word");
}

#[kani::proof]
fn shift_left_low_word() {
    let x: u64 = kani::any();
    let rhs: u64 = kani::any();
    let expected = ((u128::from(x) << (rhs & 63)) & u128::from(u64::MAX)) as u64;
    assert!(apply(Op::Shl, x, rhs) == expected, "shift_left_low_word");
}

#[kani::proof]
fn logical_shift_right() {
    let x: u64 = kani::any();
    let rhs: u64 = kani::any();
    let expected = (u128::from(x) >> (rhs & 63)) as u64;
    assert!(apply(Op::Shr, x, rhs) == expected, "logical_shift_right");
}

#[kani::proof]
fn arithmetic_shift_right() {
    let x: u64 = kani::any();
    let rhs: u64 = kani::any();
    let expected = (i128::from(x as i64) >> (rhs & 63)) as u64;
    assert!(apply(Op::SignedShr, x, rhs) == expected, "arithmetic_shift_right");
}

#[kani::proof]
fn rotate_left_concatenation() {
    let x: u64 = kani::any();
    let rhs: u64 = kani::any();
    let repeated = (u128::from(x) << 64) | u128::from(x);
    let expected = ((repeated << (rhs & 63)) >> 64) as u64;
    assert!(apply(Op::RotateLeft, x, rhs) == expected, "rotate_left_concatenation");
}

#[kani::proof]
fn rotation_counterexample_control() {
    let x: u64 = kani::any();
    assert!(apply(Op::RotateLeft, x, 1) == x, "rotation_counterexample_control");
}

#[kani::proof]
fn insufficient_unwind_control() {
    let count: u8 = kani::any();
    kani::assume(count <= 4);
    let mut index = 0_u8;
    while index < count {
        index += 1;
    }
    assert!(index == count, "insufficient_unwind_control");
}
