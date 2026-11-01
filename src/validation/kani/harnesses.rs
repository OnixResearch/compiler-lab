mod evaluator;
mod integer;
mod operation_model;
mod reference;
mod step_model;

use evaluator::{Condition, Step};
use integer::{apply, Op};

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
    let expected =
        ((u128::from(x) + (1_u128 << 64) - u128::from(rhs)) & u128::from(u64::MAX)) as u64;
    assert!(apply(Op::Sub, x, rhs) == expected, "subtraction_modulo_u64");
}

#[kani::proof]
fn multiplication_low_word() {
    let x: u64 = kani::any();
    let rhs: u64 = kani::any();
    let expected = ((u128::from(x) * u128::from(rhs)) & u128::from(u64::MAX)) as u64;
    assert!(
        apply(Op::Mul, x, rhs) == expected,
        "multiplication_low_word"
    );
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
    assert!(
        apply(Op::SignedShr, x, rhs) == expected,
        "arithmetic_shift_right"
    );
}

#[kani::proof]
fn rotate_left_concatenation() {
    let x: u64 = kani::any();
    let rhs: u64 = kani::any();
    let repeated = (u128::from(x) << 64) | u128::from(x);
    let expected = ((repeated << (rhs & 63)) >> 64) as u64;
    assert!(
        apply(Op::RotateLeft, x, rhs) == expected,
        "rotate_left_concatenation"
    );
}

#[kani::proof]
fn rotation_counterexample_control() {
    let x: u64 = kani::any();
    assert!(
        apply(Op::RotateLeft, x, 1) == x,
        "rotation_counterexample_control"
    );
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

fn symbolic_operation() -> Op {
    let operation: u8 = kani::any();
    kani::assume(operation < 10);
    match operation {
        0 => Op::Add,
        1 => Op::Sub,
        2 => Op::Mul,
        3 => Op::Xor,
        4 => Op::And,
        5 => Op::Or,
        6 => Op::Shl,
        7 => Op::Shr,
        8 => Op::SignedShr,
        _ => Op::RotateLeft,
    }
}

fn symbolic_condition() -> Condition {
    let condition: u8 = kani::any();
    kani::assume(condition < 3);
    match condition {
        0 => Condition::Equal,
        1 => Condition::UnsignedLess,
        _ => Condition::SignedLess,
    }
}

fn symbolic_switch() -> Step {
    let length: usize = kani::any();
    kani::assume(length <= 32);
    macro_rules! arms {
        ($($index:literal),*) => {
            Vec::from([$({
                let _ = $index;
                (kani::any(), symbolic_operation(), kani::any())
            }),*])
        };
    }
    let mut cases = arms!(
        0, 1, 2, 3, 4, 5, 6, 7,
        8, 9, 10, 11, 12, 13, 14, 15,
        16, 17, 18, 19, 20, 21, 22, 23,
        24, 25, 26, 27, 28, 29, 30, 31
    );
    cases.truncate(length);
    Step::Switch {
        cases,
        default: (symbolic_operation(), kani::any()),
    }
}

fn symbolic_step() -> Step {
    let kind: u8 = kani::any();
    kani::assume(kind < 4);
    match kind {
        0 => Step::Scalar {
            op: symbolic_operation(),
            immediate: kani::any(),
        },
        1 => Step::Branch {
            condition: symbolic_condition(),
            pivot: kani::any(),
            then_op: symbolic_operation(),
            else_op: symbolic_operation(),
            immediate: kani::any(),
        },
        2 => {
            let limit: u32 = kani::any();
            kani::assume(limit <= 4);
            Step::Loop {
                limit,
                op: symbolic_operation(),
                immediate: kani::any(),
            }
        }
        _ => symbolic_switch(),
    }
}

#[kani::proof]
fn xor_bit_truth_table() {
    let x: u64 = kani::any();
    let rhs: u64 = kani::any();
    let bit: u8 = kani::any();
    kani::assume(bit < 64);
    let left = (x >> bit) & 1 != 0;
    let right = (rhs >> bit) & 1 != 0;
    let result = (apply(Op::Xor, x, rhs) >> bit) & 1 != 0;
    assert!(result == (left != right), "xor_bit_truth_table");
}

#[kani::proof]
fn and_bit_truth_table() {
    let x: u64 = kani::any();
    let rhs: u64 = kani::any();
    let bit: u8 = kani::any();
    kani::assume(bit < 64);
    let left = (x >> bit) & 1 != 0;
    let right = (rhs >> bit) & 1 != 0;
    let result = (apply(Op::And, x, rhs) >> bit) & 1 != 0;
    assert!(result == (left && right), "and_bit_truth_table");
}

#[kani::proof]
fn or_bit_truth_table() {
    let x: u64 = kani::any();
    let rhs: u64 = kani::any();
    let bit: u8 = kani::any();
    kani::assume(bit < 64);
    let left = (x >> bit) & 1 != 0;
    let right = (rhs >> bit) & 1 != 0;
    let result = (apply(Op::Or, x, rhs) >> bit) & 1 != 0;
    assert!(result == (left || right), "or_bit_truth_table");
}

#[kani::proof]
fn scalar_step() {
    let x: u64 = kani::any();
    let y: u64 = kani::any();
    let immediate: u64 = kani::any();
    let op = symbolic_operation();
    let instruction = Step::Scalar { op, immediate };
    let rhs = (u128::from(y) ^ u128::from(immediate)) as u64;
    assert!(
        evaluator::step(&instruction, x, y) == reference::operation(op, x, rhs),
        "scalar_step"
    );
}

#[kani::proof]
fn branch_selection() {
    let x: u64 = kani::any();
    let y: u64 = kani::any();
    let instruction = Step::Branch {
        condition: symbolic_condition(),
        pivot: kani::any(),
        then_op: symbolic_operation(),
        else_op: symbolic_operation(),
        immediate: kani::any(),
    };
    assert!(
        evaluator::step(&instruction, x, y) == reference::step(&instruction, x, y),
        "branch_selection"
    );
}

#[kani::proof]
#[kani::stub(integer::apply, operation_model::apply_pair)]
fn switch_selection() {
    let x: u64 = kani::any();
    let y: u64 = kani::any();
    let instruction = symbolic_switch();
    assert!(
        evaluator::step(&instruction, x, y) == reference::step(&instruction, x, y),
        "switch_selection"
    );
}

#[kani::proof]
#[kani::stub(integer::apply, operation_model::apply)]
fn bounded_loop() {
    let x: u64 = kani::any();
    let y: u64 = kani::any();
    let limit: u32 = kani::any();
    kani::assume(limit <= 4);
    let instruction = Step::Loop {
        limit,
        op: symbolic_operation(),
        immediate: kani::any(),
    };
    assert!(
        evaluator::step(&instruction, x, y) == reference::step(&instruction, x, y),
        "bounded_loop"
    );
}

#[kani::proof]
#[kani::stub(evaluator::step, step_model::step)]
#[kani::stub(reference::step, step_model::step)]
fn bounded_program() {
    let x: u64 = kani::any();
    let y: u64 = kani::any();
    let length: u8 = kani::any();
    kani::assume(length <= 4);
    let instructions = [
        symbolic_step(),
        symbolic_step(),
        symbolic_step(),
        symbolic_step(),
    ];
    let instructions = &instructions[..usize::from(length)];
    assert!(
        evaluator::evaluate(instructions, x, y) == reference::evaluate(instructions, x, y),
        "bounded_program"
    );
}

fn symbolic_buffer_step(input_len: usize, output_len: usize) -> Step {
    let kind: u8 = kani::any();
    kani::assume(kind < 3);
    if kind == 1 && input_len > 0 {
        let index: usize = kani::any();
        kani::assume(index < input_len);
        Step::Load { index }
    } else if kind == 2 && output_len > 0 {
        let index: usize = kani::any();
        kani::assume(index < output_len);
        Step::Store { index }
    } else {
        symbolic_step()
    }
}

#[kani::proof]
#[kani::stub(evaluator::step, step_model::step)]
#[kani::stub(reference::step, step_model::step)]
fn bounded_buffer_program() {
    let x: u64 = kani::any();
    let y: u64 = kani::any();
    let length: usize = kani::any();
    let input_len: usize = kani::any();
    let output_len: usize = kani::any();
    kani::assume(length <= 4 && input_len <= 16 && output_len <= 16);
    let input: [u64; 16] = kani::any();
    let mut actual_output: [u64; 16] = kani::any();
    let mut expected_output = actual_output;
    let watched_word: usize = kani::any();
    kani::assume(watched_word < 16);
    let original_word = actual_output[watched_word];
    let instructions = [
        symbolic_buffer_step(input_len, output_len),
        symbolic_buffer_step(input_len, output_len),
        symbolic_buffer_step(input_len, output_len),
        symbolic_buffer_step(input_len, output_len),
    ];
    let instructions = &instructions[..length];
    let actual = evaluator::evaluate_with_buffers(
        instructions,
        x,
        y,
        &input[..input_len],
        &mut actual_output[..output_len],
    );
    let expected = reference::evaluate_with_buffers(
        instructions,
        x,
        y,
        &input[..input_len],
        &mut expected_output[..output_len],
    );
    assert!(
        actual == expected && actual_output[watched_word] == expected_output[watched_word],
        "bounded_buffer_program"
    );
    if watched_word >= output_len {
        assert!(
            actual_output[watched_word] == original_word
                && expected_output[watched_word] == original_word,
            "bounded_buffer_program_frame"
        );
    }
}

#[kani::proof]
fn signed_branch_counterexample_control() {
    let x: u64 = kani::any();
    let y: u64 = kani::any();
    let pivot: u64 = kani::any();
    let immediate: u64 = kani::any();
    let instruction = Step::Branch {
        condition: Condition::SignedLess,
        pivot,
        then_op: Op::Add,
        else_op: Op::Sub,
        immediate,
    };
    let incorrect_operation = if x < (y ^ pivot) { Op::Add } else { Op::Sub };
    assert!(
        evaluator::step(&instruction, x, y) == apply(incorrect_operation, x, y ^ immediate),
        "signed_branch_counterexample_control"
    );
}

#[kani::proof]
fn loop_iteration_counterexample_control() {
    let x: u64 = kani::any();
    let y: u64 = kani::any();
    let immediate: u64 = kani::any();
    let instruction = Step::Loop {
        limit: 4,
        op: Op::Add,
        immediate,
    };
    assert!(
        evaluator::step(&instruction, x, y)
            == reference::loop_without_last(Op::Add, x, y, immediate, 4),
        "loop_iteration_counterexample_control"
    );
}
