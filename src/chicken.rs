//! CHICKEN Scheme emitter with explicit 64-bit normalization.
//!
//! Every result is masked with `bitwise-and`, and each shift count is masked with 63.
//! An arithmetic right shift converts the value to signed first.
//! That conversion sends negative bignums through the CHICKEN shift.

use crate::case::Case;
use crate::evaluator::{Condition, Operand, SLOTS, Step};
use crate::integer::Op;
use std::fmt::Write;

/// The Scheme program file name.
pub const PROGRAM_FILE: &str = "case.scm";
/// The all-ones mask for one model word.
pub const MASK: &str = "#xFFFFFFFFFFFFFFFF";
/// The sign bit of one model word.
pub const SIGN_BIT: &str = "#x8000000000000000";
/// The width of two model words, used to convert to signed.
pub const TWO_WORDS: &str = "#x10000000000000000";
/// The shift mask.
pub const SHIFT_MASK: &str = "63";

/// A 64-bit constant that stays inside the fixnum range of every build.
///
/// A literal above the fixnum range breaks the `-fixnum-arithmetic` fault control at compile time.
fn literal(value: u64) -> String {
    format!(
        "(word {} {} {} {})",
        (value >> 48) & 0xFFFF,
        (value >> 32) & 0xFFFF,
        (value >> 16) & 0xFFFF,
        value & 0xFFFF
    )
}

/// The Scheme expression for the right operand of an operation.
fn right_operand(y: &str, immediate: u64) -> String {
    format!("(u64 (bitwise-xor {y} {}))", literal(immediate))
}

/// The Scheme expression for one operand source.
///
/// `saved` holds the accumulator binding that each slot copied, or None while the slot holds zero.
fn operand_value(operand: Operand, immediate: u64, saved: &[Option<String>; SLOTS]) -> String {
    match operand {
        Operand::Mixed => right_operand("y", immediate),
        Operand::Constant => literal(immediate),
        Operand::Input => "y".to_owned(),
        Operand::First => "x0".to_owned(),
        Operand::Saved(slot) => saved[slot].clone().unwrap_or_else(|| "0".to_owned()),
    }
}

/// The Scheme expression for one operation.
fn operation(op: Op, x: &str, rhs: &str) -> String {
    match op {
        Op::Add => format!("(u64 (+ {x} {rhs}))"),
        Op::Sub => format!("(u64 (- {x} {rhs}))"),
        Op::Mul => format!("(u64 (* {x} {rhs}))"),
        Op::Xor => format!("(u64 (bitwise-xor {x} {rhs}))"),
        Op::And => format!("(u64 (bitwise-and {x} {rhs}))"),
        Op::Or => format!("(u64 (bitwise-ior {x} {rhs}))"),
        Op::Shl => format!("(u64 (arithmetic-shift {x} (bitwise-and {rhs} {SHIFT_MASK})))"),
        Op::Shr => format!("(u64 (shr64 {x} (bitwise-and {rhs} {SHIFT_MASK})))"),
        Op::SignedShr => format!("(signed-shr {x} {rhs})"),
        Op::RotateLeft => format!("(rotl64 {x} {rhs})"),
        Op::UnsignedDiv => format!("(udiv64 {x} {rhs})"),
        Op::UnsignedRem => format!("(urem64 {x} {rhs})"),
        Op::SignedDiv => format!("(sdiv64 {x} {rhs})"),
        Op::SignedRem => format!("(srem64 {x} {rhs})"),
        Op::UnsignedMin => format!("(min {x} {rhs})"),
        Op::UnsignedMax => format!("(max {x} {rhs})"),
        Op::SignedMin => format!("(smin64 {x} {rhs})"),
        Op::SignedMax => format!("(smax64 {x} {rhs})"),
        Op::LeadingZeros => format!("(clz64 {x})"),
        Op::TrailingZeros => format!("(ctz64 {x})"),
        Op::PopCount => format!("(popcount64 {x})"),
        Op::ByteSwap => format!("(bswap64 {x})"),
    }
}

/// The Scheme expression for one operation on the low `bits` bits.
///
/// It reads the bindings `n` and `r`, which hold the masked operands, and `shift`, which holds `r` modulo `bits`.
fn narrow_operation(op: Op, bits: u32) -> String {
    match op {
        Op::Shl => "(arithmetic-shift n shift)".to_owned(),
        Op::Shr => "(shr64 n shift)".to_owned(),
        Op::SignedShr => format!("(floor-div (sext {bits} n) (expt 2 shift))"),
        Op::RotateLeft => format!(
            "(if (= shift 0) n (bitwise-ior (arithmetic-shift n shift) (shr64 n (- {bits} shift))))"
        ),
        Op::SignedDiv => {
            format!("(if (narrow-guard {bits} n r) n (quotient (sext {bits} n) (sext {bits} r)))")
        }
        Op::SignedRem => {
            format!("(if (narrow-guard {bits} n r) n (remainder (sext {bits} n) (sext {bits} r)))")
        }
        Op::SignedMin => format!("(if (< (sext {bits} r) (sext {bits} n)) r n)"),
        Op::SignedMax => format!("(if (< (sext {bits} n) (sext {bits} r)) r n)"),
        Op::LeadingZeros => format!("(- {bits} (integer-length n))"),
        Op::TrailingZeros => format!("(ctz64 (bitwise-ior n (arithmetic-shift 1 {bits})))"),
        Op::ByteSwap => format!("(shr64 (bswap64 n) (- 64 {bits}))"),
        _ => operation(op, "n", "r"),
    }
}

/// The Scheme comparison of the accumulator against a pivot. Equal compares only the bits in mask.
fn comparison(condition: Condition, x: &str, pivot: u64, mask: u64) -> String {
    let right = format!("(u64 (bitwise-xor y {}))", literal(pivot));
    match condition {
        Condition::Equal if mask != u64::MAX => {
            let mask = literal(mask);
            format!("(= (bitwise-and {x} {mask}) (bitwise-and {right} {mask}))")
        }
        Condition::Equal => format!("(= {x} {right})"),
        Condition::UnsignedLess => format!("(< {x} {right})"),
        Condition::SignedLess => format!("(< (s64 {x}) (s64 {right}))"),
    }
}

/// Helpers that only case schema 2 programs call.
///
/// Every division is guarded, so a zero divisor or the overflowing signed quotient keeps the dividend.
const OBSERVED_HELPERS: &str = "\
(define (udiv64 a b) (if (= b 0) a (quotient a b)))
(define (urem64 a b) (if (= b 0) a (remainder a b)))
(define (signed-guard a b) (or (= b 0) (and (= a sign-bit) (= b mask))))
(define (sdiv64 a b) (if (signed-guard a b) a (u64 (quotient (s64 a) (s64 b)))))
(define (srem64 a b) (if (signed-guard a b) a (u64 (remainder (s64 a) (s64 b)))))
(define (smin64 a b) (if (< (s64 b) (s64 a)) b a))
(define (smax64 a b) (if (< (s64 a) (s64 b)) b a))
(define (clz64 a) (- 64 (integer-length a)))
(define (ctz64 a) (if (= a 0) 64 (- (integer-length (bitwise-and a (- 0 a))) 1)))
(define (popcount64 a)
  (let loop ((value a) (count 0))
    (if (= value 0) count (loop (bitwise-and value (- value 1)) (+ count 1)))))
(define (bswap64 a)
  (let loop ((index 0) (value a) (swapped 0))
    (if (= index 8)
        swapped
        (loop (+ index 1) (quotient value 256) (+ (* swapped 256) (bitwise-and value 255))))))
(define (low-bits bits value) (bitwise-and value (- (arithmetic-shift 1 bits) 1)))
(define (sext bits value)
  (if (>= value (arithmetic-shift 1 (- bits 1))) (- value (arithmetic-shift 1 bits)) value))
(define (narrow-guard bits n r)
  (or (= r 0) (and (= n (arithmetic-shift 1 (- bits 1))) (= r (low-bits bits mask)))))
(define (narrow-finish bits signed value)
  (let ((low (low-bits bits value))) (if signed (u64 (sext bits low)) low)))

";

/// Emit a standalone CHICKEN program for one case.
pub fn source(case: &Case) -> String {
    case.validate().expect("Scheme source needs a valid case");
    let observed = case.observes_every_step();
    let mut out = String::from(
        ";; Generated CHICKEN Scheme for one valid case.\n\
         (import (chicken bitwise) (chicken base))\n\n\
         (define halves (vector 48 32 16))\n\
         (define shifts (vector 63 64))\n\
         (define zeroes (vector 0))\n\
         (define (word w3 w2 w1 w0)\n\
         \x20 (+ (arithmetic-shift w3 (vector-ref halves 0))\n\
         \x20    (arithmetic-shift w2 (vector-ref halves 1))\n\
         \x20    (arithmetic-shift w1 (vector-ref halves 2))\n\
         \x20    w0))\n\
         (define mask (+ (word 65535 65535 65535 65535) (vector-ref zeroes 0)))\n\
         (define sign-bit (arithmetic-shift 1 (vector-ref shifts 0)))\n\
         (define two-words (arithmetic-shift 1 (vector-ref shifts 1)))\n\n\
         (define (u64 value) (bitwise-and value mask))\n\
         (define (s64 value) (if (>= value sign-bit) (- value two-words) value))\n\
         (define (floor-div numerator divisor)\n\
         \x20 (let ((q (quotient numerator divisor)))\n\
         \x20   (if (and (negative? numerator) (not (= 0 (remainder numerator divisor))))\n\
         \x20       (- q 1)\n\
         \x20       q)))\n\
         (define (shr64 value shift) (quotient value (expt 2 shift)))\n\
         (define (signed-shr value shift)\n\
         \x20 (let ((amount (bitwise-and shift 63)))\n\
         \x20   (if (= amount 0)\n\
         \x20       (u64 value)\n\
         \x20       (u64 (floor-div (s64 value) (expt 2 amount))))))\n\
         (define (rotl64 value shift)\n\
         \x20 (let ((amount (bitwise-and shift 63)))\n\
         \x20   (if (= amount 0)\n\
         \x20       (u64 value)\n\
         \x20       (u64 (bitwise-ior (arithmetic-shift (u64 value) amount)\n\
         \x20                         (shr64 (u64 value) (- 64 amount)))))))\n\n",
    );
    if observed {
        out.push_str(OBSERVED_HELPERS);
    }
    out.push_str("(define inputs (vector");
    for [x, y] in &case.inputs {
        write!(out, " (list {} {})", literal(*x), literal(*y)).unwrap();
    }
    out.push_str("))\n");
    if let Some(buffers) = &case.buffers {
        out.push_str("(define buffer-input (vector");
        for word in &buffers.input {
            write!(out, " {}", literal(*word)).unwrap();
        }
        writeln!(out, "))\n(define output-len {})", buffers.output_len).unwrap();
    } else {
        out.push_str("(define buffer-input (vector))\n(define output-len 0)\n");
    }
    out.push_str(
        "\n(define (generated start y)\n  (let ((output (make-vector output-len 0)))\n    (let* (\n",
    );
    out.push_str("        (x0 (u64 start))");
    if observed {
        out.push_str("\n        (h0 0)");
    }
    let mut saved: [Option<String>; SLOTS] = Default::default();
    for (index, step) in case.steps.iter().enumerate() {
        let next = format!("x{}", index + 1);
        let current = format!("x{index}");
        match *step {
            Step::Load { index } => {
                writeln!(out, "\n        ({next} (vector-ref buffer-input {index}))").unwrap();
            }
            Step::Store { index } => {
                writeln!(
                    out,
                    "\n        ({next} (begin (vector-set! output {index} {current}) {current}))"
                )
                .unwrap();
            }
            Step::Save { slot } => {
                writeln!(out, "\n        ({next} {current})").unwrap();
                saved[slot] = Some(current);
            }
            Step::Scalar {
                op,
                immediate,
                operand,
                ..
            } => {
                let rhs = operand_value(operand, immediate, &saved);
                writeln!(out, "\n        ({next} {})", operation(op, &current, &rhs)).unwrap();
            }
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
                let rhs = operand_value(operand, immediate, &saved);
                writeln!(
                    out,
                    "\n        ({next} (if {}\n                   {}\n                   {}))",
                    comparison(condition, &current, pivot, mask),
                    operation(then_op, &current, &rhs),
                    operation(else_op, &current, &rhs)
                )
                .unwrap();
            }
            Step::Switch { ref cases, default } => {
                writeln!(out, "\n        ({next} (cond").unwrap();
                for &(label, op, immediate) in cases {
                    writeln!(
                        out,
                        "                 ((= {current} {}) {})",
                        literal(label),
                        operation(op, &current, &right_operand("y", immediate))
                    )
                    .unwrap();
                }
                writeln!(
                    out,
                    "                 (else {})))",
                    operation(default.0, &current, &right_operand("y", default.1))
                )
                .unwrap();
            }
            Step::Loop {
                limit,
                op,
                immediate,
                operand,
            } => {
                let rhs = if operand.is_mixed() {
                    format!(
                        "(u64 (bitwise-xor (bitwise-xor y {}) index))",
                        literal(immediate)
                    )
                } else {
                    format!(
                        "(u64 (bitwise-xor {} index))",
                        operand_value(operand, immediate, &saved)
                    )
                };
                writeln!(
                    out,
                    "\n        ({next} (let loop ((index 0) (value {current}))\n\
                     \x20              (if (>= index (modulo y {}))\n\
                     \x20                  value\n\
                     \x20                  (loop (+ index 1) {}))))",
                    u64::from(limit) + 1,
                    operation(op, "value", &rhs)
                )
                .unwrap();
            }
            Step::Narrow {
                bits,
                signed,
                op,
                immediate,
                operand,
            } => {
                writeln!(
                    out,
                    "\n        ({next} (let* ((n (low-bits {bits} {current}))\n\
                     \x20                     (r (low-bits {bits} {}))\n\
                     \x20                     (shift (bitwise-and r {})))\n\
                     \x20                (narrow-finish {bits} {} {})))",
                    operand_value(operand, immediate, &saved),
                    bits - 1,
                    if signed { "#t" } else { "#f" },
                    narrow_operation(op, bits)
                )
                .unwrap();
            }
        }
        if observed {
            writeln!(
                out,
                "        (h{} (bitwise-xor (rotl64 h{index} 7) {next}))",
                index + 1
            )
            .unwrap();
        }
    }
    let steps = case.steps.len();
    let observation = if observed {
        format!("h{steps}")
    } else {
        format!("x{steps}")
    };
    writeln!(
        out,
        "\n        (result (u64 (bitwise-xor {observation} (rotl64 y 17))))) \n\
         \x20   (values result output))))\n"
    )
    .unwrap();
    out.push_str(
        "(define (print-run start y)\n\
         \x20 (let-values (((result output) (generated start y)))\n\
         \x20   (display result) (newline)\n\
         \x20   (do ((index 0 (+ index 1))) ((>= index (vector-length output)))\n\
         \x20     (display (vector-ref output index)) (newline))))\n\
         (do ((rest (vector->list inputs) (cdr rest))) ((null? rest))\n\
         \x20 (print-run (car (car rest)) (cadr (car rest))))\n\
         (exit 0)\n",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case::{Buffers, SCHEMA};
    use crate::evaluator::Condition;

    fn sample() -> Case {
        Case {
            schema: SCHEMA,
            seed: 901,
            inputs: vec![[u64::MAX, 1 << 63], [0, 0]],
            steps: vec![
                Step::scalar(Op::SignedShr, u64::MAX),
                Step::branch(Condition::SignedLess, 1 << 63, Op::RotateLeft, Op::Add, 0),
                Step::repeat(4, Op::Shr, 3),
                Step::Load { index: 1 },
                Step::Store { index: 0 },
                Step::Switch {
                    cases: vec![(u64::MAX, Op::Sub, 1), (0, Op::Or, 0)],
                    default: (Op::And, u64::MAX),
                },
            ],
            buffers: Some(Buffers {
                input: vec![1, 2],
                output_len: 2,
            }),
            contract: None,
        }
    }

    #[test]
    fn emitted_literals_stay_inside_the_fixnum_range() {
        let source = source(&sample());
        let mut largest = 0_u64;
        for word in source.split(|c: char| !c.is_ascii_digit()) {
            if let Ok(value) = word.parse::<u64>() {
                largest = largest.max(value);
            }
        }
        assert!(largest <= 65535, "a literal escapes the limbs: {largest}");
        assert!(source.contains("(define (word w3 w2 w1 w0)"));
        assert!(source.contains("(bitwise-and value mask)"));
        assert!(source.contains("(cond"));
        assert!(!source.contains("case "));
    }

    /// The boundary corpus exercises every step shape, including a zero limit and a full buffer.
    fn corpus() -> Vec<Case> {
        let mut cases: Vec<Case> = crate::switch::corpus()
            .into_iter()
            .map(|(_, case)| case)
            .collect();
        for seed in 1..12 {
            cases.push(crate::case::generate(seed, 12));
            cases.push(crate::case::generate_observed(seed, 48));
        }
        cases.push(Case {
            schema: SCHEMA,
            seed: 501,
            inputs: vec![[0, 0], [u64::MAX, u64::MAX]],
            steps: vec![
                Step::repeat(32, Op::RotateLeft, u64::MAX),
                Step::Store { index: 15 },
                Step::Load { index: 15 },
                Step::scalar(Op::SignedShr, 63),
            ],
            buffers: Some(Buffers {
                input: (0..16).map(|index| (1_u64 << 63) | index).collect(),
                output_len: 16,
            }),
            contract: None,
        });
        cases
    }

    /// Count parentheses with the comment lines removed, since Scheme has no strings here.
    fn balance(text: &str) -> i64 {
        text.lines()
            .filter(|line| !line.trim_start().starts_with(';'))
            .map(|line| line.matches('(').count() as i64 - line.matches(')').count() as i64)
            .sum()
    }

    #[test]
    fn emitted_program_is_balanced_over_the_whole_corpus() {
        for case in corpus() {
            let source = source(&case);
            assert_eq!(balance(&source), 0, "seed {}: unbalanced forms", case.seed);
            assert_eq!(
                source.matches("(define (generated start y)").count(),
                1,
                "seed {}: one generator only",
                case.seed
            );
            assert_eq!(
                source.matches("(define (print-run start y)").count(),
                1,
                "seed {}: one printer only",
                case.seed
            );
            // One accumulator binding may span lines, but it must close before the next one starts.
            let mut group = String::new();
            let mut groups = Vec::new();
            for line in source.lines() {
                let trimmed = line.trim_start();
                let starts_binding = trimmed.starts_with("(x") || trimmed.starts_with("(result ");
                if starts_binding && !group.trim().is_empty() {
                    groups.push(std::mem::take(&mut group));
                }
                if trimmed.starts_with("(values") || trimmed.starts_with("(result ") {
                    continue;
                }
                if starts_binding || !group.trim().is_empty() {
                    group.push_str(line);
                    group.push('\n');
                }
            }
            if !group.trim().is_empty() {
                groups.push(group);
            }

            for group in groups {
                assert_eq!(
                    balance(&group),
                    0,
                    "seed {}: one binding does not close before the next one starts:\n{group}",
                    case.seed
                );
            }
        }
    }

    #[test]
    fn emitted_arithmetic_shift_never_shifts_a_negative_value_right() {
        let source = source(&sample());
        assert!(source.contains("(floor-div (s64 value) (expt 2 amount))"));
        assert!(source.contains("(quotient value (expt 2 shift))"));
        for line in source
            .lines()
            .filter(|line| line.contains("arithmetic-shift"))
        {
            assert!(
                !line.contains("(- amount)"),
                "a negative shift count reaches CHICKEN: {line}"
            );
        }
    }
}
