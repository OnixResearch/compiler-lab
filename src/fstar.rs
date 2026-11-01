use crate::case::Case;
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
use std::fmt::Write;

const RUNTIME: &str = r#"module Case
module U64 = FStar.UInt64
module U32 = FStar.UInt32

let amount (x:U64.t) : Tot (n:U32.t{U32.v n < 64}) =
  U32.uint_to_t (U64.v x % 64)

let signed_less (a:U64.t) (b:U64.t) : Tot bool =
  let sign = U64.uint_to_t 9223372036854775808 in
  U64.lt (U64.logxor a sign) (U64.logxor b sign)

let signed_shr (x:U64.t) (rhs:U64.t) : Tot U64.t =
  let n = amount rhs in
  let shifted = U64.shift_right x n in
  if U32.v n = 0 || U64.v x < 9223372036854775808 then shifted
  else U64.logor shifted
    (U64.shift_left (U64.uint_to_t 18446744073709551615)
      (U32.uint_to_t (64 - U32.v n)))

"#;

fn literal(value: u64) -> String {
    format!("(U64.uint_to_t {value})")
}

fn operation(op: Op, x: &str, rhs: &str) -> String {
    match op {
        Op::Add => format!("U64.add_mod ({x}) ({rhs})"),
        Op::Sub => format!("U64.sub_mod ({x}) ({rhs})"),
        Op::Mul => format!("U64.mul_mod ({x}) ({rhs})"),
        Op::Xor => format!("U64.logxor ({x}) ({rhs})"),
        Op::And => format!("U64.logand ({x}) ({rhs})"),
        Op::Or => format!("U64.logor ({x}) ({rhs})"),
        Op::Shl => format!("U64.shift_left ({x}) (amount ({rhs}))"),
        Op::Shr => format!("U64.shift_right ({x}) (amount ({rhs}))"),
        Op::SignedShr => format!("signed_shr ({x}) ({rhs})"),
        Op::RotateLeft => format!("U64.rotate_left ({x}) (amount ({rhs}))"),
    }
}

/// Emit a total F* function with explicit 64-bit arithmetic.
/// Buffer calls take a fixed input record and return the scalar word before all output words.
pub fn source(case: &Case) -> String {
    case.validate().expect("F* source needs a valid case");
    let mut source = RUNTIME.to_owned();
    if let Some(buffers) = &case.buffers {
        if buffers.input.is_empty() {
            source.push_str("type buffer_input = unit\n\n");
        } else {
            source.push_str("type buffer_input = {\n");
            for index in 0..buffers.input.len() {
                writeln!(source, "  word{index}: U64.t;").unwrap();
            }
            source.push_str("}\n\n");
        }
    }
    for (index, step) in case.steps.iter().enumerate() {
        if let Step::Loop { op, immediate, .. } = *step {
            let rhs = format!("U64.logxor (U64.logxor y {}) index", literal(immediate));
            writeln!(source, "let rec loop_{index} (fuel:nat) (index:U64.t) (x:U64.t) (y:U64.t) : Tot U64.t (decreases fuel) =\n  if fuel = 0 then x\n  else loop_{index} (fuel - 1) (U64.add_mod index U64.one) ({}) y\n", operation(op, "x", &rhs)).unwrap();
        }
    }
    for (index, step) in case.steps.iter().enumerate() {
        let x = "x";
        let value = match *step {
            Step::Load { index } => format!("input_words.word{index}"),
            Step::Store { .. } => x.to_owned(),
            Step::Scalar { op, immediate } => {
                operation(op, x, &format!("U64.logxor y {}", literal(immediate)))
            }
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
            } => {
                let rhs = format!("U64.logxor y {}", literal(immediate));
                let pivot = format!("U64.logxor y {}", literal(pivot));
                let condition = match condition {
                    Condition::Equal => format!("U64.eq {x} ({pivot})"),
                    Condition::UnsignedLess => format!("U64.lt {x} ({pivot})"),
                    Condition::SignedLess => format!("signed_less {x} ({pivot})"),
                };
                format!(
                    "if {condition} then ({}) else ({})",
                    operation(then_op, x, &rhs),
                    operation(else_op, x, &rhs)
                )
            }
            Step::Switch {
                ref cases,
                default: (op, immediate),
            } => {
                let mut value = operation(op, x, &format!("U64.logxor y {}", literal(immediate)));
                for &(label, op, immediate) in cases.iter().rev() {
                    value = format!(
                        "if U64.eq {x} {} then ({}) else ({value})",
                        literal(label),
                        operation(op, x, &format!("U64.logxor y {}", literal(immediate)))
                    );
                }
                value
            }
            Step::Loop { limit, .. } => format!(
                "loop_{index} (U64.v y % {}) U64.zero {x} y",
                u64::from(limit) + 1
            ),
        };
        let buffer_argument = if case.buffers.is_some() {
            " (input_words:buffer_input)"
        } else {
            ""
        };
        writeln!(
            source,
            "let step_{index} (x:U64.t) (y:U64.t){buffer_argument} : Tot U64.t =\n  {value}\n"
        )
        .unwrap();
    }
    let mut outputs = case.buffers.as_ref().map_or_else(Vec::new, |buffers| {
        vec!["U64.zero".to_owned(); buffers.output_len]
    });
    if case.buffers.is_some() {
        source.push_str("let generated (input:U64.t) (y:U64.t) (input_words:buffer_input) : Tot (list U64.t) =\n  let x0 = input in\n");
    } else {
        source
            .push_str("let generated (input:U64.t) (y:U64.t) : Tot U64.t =\n  let x0 = input in\n");
    }
    for (index, step) in case.steps.iter().enumerate() {
        if let Step::Store { index: slot } = *step {
            let output = format!("output{index}");
            writeln!(source, "  let {output} = x{index} in").unwrap();
            outputs[slot] = output;
        }
        let buffer_argument = if case.buffers.is_some() {
            " input_words"
        } else {
            ""
        };
        writeln!(
            source,
            "  let x{} = step_{index} x{index} y{buffer_argument} in",
            index + 1
        )
        .unwrap();
    }
    let result = format!(
        "U64.logxor x{} (U64.rotate_left y (U32.uint_to_t 17))",
        case.steps.len()
    );
    if case.buffers.is_some() {
        writeln!(
            source,
            "  [{}]",
            std::iter::once(result)
                .chain(outputs)
                .collect::<Vec<_>>()
                .join("; ")
        )
        .unwrap();
    } else {
        writeln!(source, "  {result}").unwrap();
    }
    source
}

/// Emit an OCaml driver for the extracted F* function.
pub fn driver(case: &Case) -> String {
    let mut driver = String::from("let inputs = [\n");
    for [a, b] in &case.inputs {
        writeln!(driver, "  (\"{a}\", \"{b}\");").unwrap();
    }
    if let Some(buffers) = &case.buffers {
        driver.push_str("]\nlet input_words = ");
        if buffers.input.is_empty() {
            driver.push_str("()\n");
        } else {
            driver.push_str("{\n");
            for (index, word) in buffers.input.iter().enumerate() {
                writeln!(
                    driver,
                    "  Case.word{index} = FStar_UInt64.of_string \"{word}\";"
                )
                .unwrap();
            }
            driver.push_str("}\n");
        }
        driver.push_str("let () = List.iter (fun (a,b) ->\n  let words = Case.generated (FStar_UInt64.of_string a) (FStar_UInt64.of_string b) input_words in\n  List.iter (fun value -> print_endline (FStar_UInt64.to_string value)) words) inputs\n");
    } else {
        driver.push_str("]\nlet () = List.iter (fun (a,b) ->\n  let value = Case.generated (FStar_UInt64.of_string a) (FStar_UInt64.of_string b) in\n  print_endline (FStar_UInt64.to_string value)) inputs\n");
    }
    driver
}
