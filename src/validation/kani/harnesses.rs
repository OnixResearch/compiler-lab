mod evaluator;
mod integer;
mod operation_model;
mod reference;
mod step_model;

use evaluator::{Condition, Live, Observation, Operand, Step};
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
        0 => Step::scalar(symbolic_operation(), kani::any()),
        1 => Step::branch(
            symbolic_condition(),
            kani::any(),
            symbolic_operation(),
            symbolic_operation(),
            kani::any(),
        ),
        2 => {
            let limit: u32 = kani::any();
            kani::assume(limit <= 4);
            Step::repeat(limit, symbolic_operation(), kani::any())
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
    let instruction = Step::scalar(op, immediate);
    let rhs = (u128::from(y) ^ u128::from(immediate)) as u64;
    assert!(
        evaluator::step(&instruction, x, y, &Live::new(x)) == reference::operation(op, x, rhs),
        "scalar_step"
    );
}

#[kani::proof]
fn branch_selection() {
    let x: u64 = kani::any();
    let y: u64 = kani::any();
    let live = Live::new(x);
    let instruction = Step::branch(
        symbolic_condition(),
        kani::any(),
        symbolic_operation(),
        symbolic_operation(),
        kani::any(),
    );
    assert!(
        evaluator::step(&instruction, x, y, &live) == reference::step(&instruction, x, y, &live),
        "branch_selection"
    );
}

#[kani::proof]
#[kani::stub(integer::apply, operation_model::apply_pair)]
fn switch_selection() {
    let x: u64 = kani::any();
    let y: u64 = kani::any();
    let live = Live::new(x);
    let instruction = symbolic_switch();
    assert!(
        evaluator::step(&instruction, x, y, &live) == reference::step(&instruction, x, y, &live),
        "switch_selection"
    );
}

#[kani::proof]
#[kani::stub(integer::apply, operation_model::apply)]
fn bounded_loop() {
    let x: u64 = kani::any();
    let y: u64 = kani::any();
    let live = Live::new(x);
    let limit: u32 = kani::any();
    kani::assume(limit <= 4);
    let instruction = Step::repeat(limit, symbolic_operation(), kani::any());
    assert!(
        evaluator::step(&instruction, x, y, &live) == reference::step(&instruction, x, y, &live),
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
        evaluator::evaluate(instructions, Observation::Final, x, y)
            == reference::evaluate(instructions, x, y),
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
        Observation::Final,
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
    let instruction = Step::branch(Condition::SignedLess, pivot, Op::Add, Op::Sub, immediate);
    let incorrect_operation = if x < (y ^ pivot) { Op::Add } else { Op::Sub };
    assert!(
        evaluator::step(&instruction, x, y, &Live::new(x))
            == apply(incorrect_operation, x, y ^ immediate),
        "signed_branch_counterexample_control"
    );
}

#[kani::proof]
fn loop_iteration_counterexample_control() {
    let x: u64 = kani::any();
    let y: u64 = kani::any();
    let immediate: u64 = kani::any();
    let instruction = Step::repeat(4, Op::Add, immediate);
    assert!(
        evaluator::step(&instruction, x, y, &Live::new(x))
            == reference::loop_without_last(Op::Add, x, y, immediate, 4),
        "loop_iteration_counterexample_control"
    );
}

fn symbolic_schema_2_operation() -> Op {
    let operation: u8 = kani::any();
    kani::assume(operation < 22);
    Op::ALL[usize::from(operation)]
}

fn symbolic_operand() -> Operand {
    let kind: u8 = kani::any();
    kani::assume(kind < 5);
    match kind {
        0 => Operand::Mixed,
        1 => Operand::Constant,
        2 => Operand::Input,
        3 => Operand::First,
        _ => {
            let slot: usize = kani::any();
            kani::assume(slot < evaluator::SLOTS);
            Operand::Saved(slot)
        }
    }
}

#[kani::proof]
#[kani::stub(integer::division, operation_model::guarded_division)]
fn unsigned_division_guards() {
    let x: u64 = kani::any();
    let rhs: u64 = kani::any();
    let (quotient, remainder) = if rhs == 0 {
        (x, x)
    } else {
        (integer::division(Op::UnsignedDiv, x, rhs), integer::division(Op::UnsignedRem, x, rhs))
    };
    assert!(
        (apply(Op::UnsignedDiv, x, rhs), apply(Op::UnsignedRem, x, rhs)) == (quotient, remainder),
        "unsigned_division_guards"
    );
}

#[kani::proof]
#[kani::stub(integer::division, operation_model::guarded_division)]
fn signed_division_guards() {
    let x: u64 = kani::any();
    let rhs: u64 = kani::any();
    let (quotient, remainder) = if rhs == 0 || (x == 1 << 63 && rhs == u64::MAX) {
        (x, x)
    } else {
        (integer::division(Op::SignedDiv, x, rhs), integer::division(Op::SignedRem, x, rhs))
    };
    assert!(
        (apply(Op::SignedDiv, x, rhs), apply(Op::SignedRem, x, rhs)) == (quotient, remainder),
        "signed_division_guards"
    );
}

#[kani::proof]
fn minimum_maximum_order() {
    let x: u64 = kani::any();
    let rhs: u64 = kani::any();
    let (low, high) = (apply(Op::UnsignedMin, x, rhs), apply(Op::UnsignedMax, x, rhs));
    let (left, right) = (x as i64, rhs as i64);
    let signed_low = apply(Op::SignedMin, x, rhs) as i64;
    let signed_high = apply(Op::SignedMax, x, rhs) as i64;
    assert!(
        (low == x || low == rhs)
            && low <= x
            && low <= rhs
            && (high == x || high == rhs)
            && high >= x
            && high >= rhs
            && (signed_low == left || signed_low == right)
            && signed_low <= left
            && signed_low <= right
            && (signed_high == left || signed_high == right)
            && signed_high >= left
            && signed_high >= right,
        "minimum_maximum_order"
    );
}

#[kani::proof]
fn leading_trailing_zero_counts() {
    let x: u64 = kani::any();
    let rhs: u64 = kani::any();
    let leading = apply(Op::LeadingZeros, x, rhs);
    let trailing = apply(Op::TrailingZeros, x, rhs);
    let wide = u128::from(x);
    let leading_holds = if leading == 64 {
        x == 0
    } else {
        leading < 64 && (wide >> (63 - leading)) & 1 == 1 && wide >> (64 - leading) == 0
    };
    let trailing_holds = if trailing == 64 {
        x == 0
    } else {
        trailing < 64 && (wide >> trailing) & 1 == 1 && wide & ((1_u128 << trailing) - 1) == 0
    };
    assert!(leading_holds && trailing_holds, "leading_trailing_zero_counts");
}

#[kani::proof]
fn population_count_bits() {
    let x: u64 = kani::any();
    let rhs: u64 = kani::any();
    let mut count = 0_u64;
    let mut bit = 0_u32;
    while bit < 64 {
        count += (x >> bit) & 1;
        bit += 1;
    }
    assert!(apply(Op::PopCount, x, rhs) == count, "population_count_bits");
}

#[kani::proof]
fn byte_swap_bytes() {
    let x: u64 = kani::any();
    let rhs: u64 = kani::any();
    let swapped = apply(Op::ByteSwap, x, rhs);
    let mut index = 0_u32;
    while index < 8 {
        assert!(
            (swapped >> (8 * index)) & 0xff == (x >> (8 * (7 - index))) & 0xff,
            "byte_swap_bytes"
        );
        index += 1;
    }
}

#[kani::proof]
#[kani::stub(integer::division, operation_model::guarded_division)]
fn narrow_operation() {
    let x: u64 = kani::any();
    let rhs: u64 = kani::any();
    let op = symbolic_schema_2_operation();
    let signed: bool = kani::any();
    let check = |bits| {
        integer::apply_narrow(op, bits, signed, x, rhs)
            == reference::narrow(op, bits, signed, x, rhs)
    };
    let width: u8 = kani::any();
    kani::assume(width < 3);
    // Keep the modulus and the shift mask constant in each proof branch.
    let matches = match width {
        0 => check(8),
        1 => check(16),
        _ => check(32),
    };
    assert!(matches, "narrow_operation");
}

#[kani::proof]
#[kani::stub(integer::apply, operation_model::apply_pair)]
fn operand_selection() {
    let x: u64 = kani::any();
    let y: u64 = kani::any();
    let live = Live {
        first: kani::any(),
        slots: kani::any(),
    };
    let instruction = Step::Scalar {
        op: symbolic_schema_2_operation(),
        immediate: kani::any(),
        operand: symbolic_operand(),
        wide: kani::any(),
    };
    assert!(
        evaluator::step(&instruction, x, y, &live) == reference::step(&instruction, x, y, &live),
        "operand_selection"
    );
}

#[kani::proof]
#[kani::stub(integer::apply, operation_model::apply_pair)]
fn masked_branch_selection() {
    let x: u64 = kani::any();
    let y: u64 = kani::any();
    let live = Live {
        first: kani::any(),
        slots: kani::any(),
    };
    let condition = symbolic_condition();
    let mask = if condition == Condition::Equal {
        kani::any()
    } else {
        u64::MAX
    };
    let instruction = Step::Branch {
        condition,
        pivot: kani::any(),
        then_op: symbolic_schema_2_operation(),
        else_op: symbolic_schema_2_operation(),
        immediate: kani::any(),
        operand: symbolic_operand(),
        mask,
        select: kani::any(),
    };
    assert!(
        evaluator::step(&instruction, x, y, &live) == reference::step(&instruction, x, y, &live),
        "masked_branch_selection"
    );
}

fn symbolic_observed_step() -> Step {
    let kind: u8 = kani::any();
    kani::assume(kind < 6);
    match kind {
        4 => {
            let slot: usize = kani::any();
            kani::assume(slot < evaluator::SLOTS);
            Step::Save { slot }
        }
        5 => {
            let width: u8 = kani::any();
            kani::assume(width < 3);
            Step::Narrow {
                bits: integer::NARROW_BITS[usize::from(width)],
                signed: kani::any(),
                op: symbolic_schema_2_operation(),
                immediate: kani::any(),
                operand: symbolic_operand(),
            }
        }
        _ => symbolic_step(),
    }
}

#[kani::proof]
#[kani::stub(evaluator::step, step_model::step)]
#[kani::stub(reference::step, step_model::step)]
fn observed_program() {
    let x: u64 = kani::any();
    let y: u64 = kani::any();
    let length: u8 = kani::any();
    kani::assume(length <= 4);
    let instructions = [
        symbolic_observed_step(),
        symbolic_observed_step(),
        symbolic_observed_step(),
        symbolic_observed_step(),
    ];
    let instructions = &instructions[..usize::from(length)];
    assert!(
        evaluator::evaluate(instructions, Observation::EveryStep, x, y)
            == reference::evaluate_observed(instructions, x, y),
        "observed_program"
    );
}
