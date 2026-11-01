use crate::case::Case;
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
use std::fmt::Write;

/// Emit a standalone OCaml native program with explicit unsigned helpers.
/// Buffer calls return the scalar word and a distinct zero-initialized output array.
pub fn source(case: &Case) -> String {
    case.validate().expect("OCaml source needs a valid case");
    let mut source = String::from(
        "let signed_less left right = Int64.compare left right < 0\n\nlet unsigned_less left right =\n  Int64.unsigned_compare left right < 0\n\nlet rotl64 value shift =\n  let amount = shift land 63 in\n  if amount = 0 then value\n  else\n    Int64.logor (Int64.shift_left value amount)\n      (Int64.shift_right_logical value (64 - amount))\n\nlet unsigned_to_string value =\n  let rec digits value result =\n    if value = 0L then result\n    else\n      let digit = Int64.to_int (Int64.unsigned_rem value 10L) in\n      digits (Int64.unsigned_div value 10L) (Char.escaped (Char.chr (48 + digit)) ^ result)\n  in\n  if value = 0L then \"0\" else if value >= 0L then Int64.to_string value else digits value \"\"\n\n",
    );
    if let Some(buffers) = &case.buffers {
        writeln!(source, "let generated input y input_words =\n  let x = ref input in\n  let output = Array.make {} 0L in", buffers.output_len).unwrap();
    } else {
        source.push_str("let generated input y =\n  let x = ref input in\n");
    }
    for step in &case.steps {
        match *step {
            Step::Load { index } => {
                writeln!(source, "  x := input_words.({index});").unwrap();
            }
            Step::Store { index } => {
                writeln!(source, "  output.({index}) <- !x;").unwrap();
            }
            Step::Scalar { op, immediate } => {
                writeln!(
                    source,
                    "  x := {};",
                    ocaml_op(
                        op,
                        "!x",
                        &format!("Int64.logxor y (Int64.of_string \"0x{immediate:016x}\")")
                    )
                )
                .unwrap();
            }
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
            } => {
                let rhs = format!("Int64.logxor y (Int64.of_string \"0x{immediate:016x}\")");
                let comparison = match condition {
                    Condition::Equal => {
                        format!("!x = Int64.logxor y (Int64.of_string \"0x{pivot:016x}\")")
                    }
                    Condition::UnsignedLess => format!(
                        "unsigned_less !x (Int64.logxor y (Int64.of_string \"0x{pivot:016x}\"))"
                    ),
                    Condition::SignedLess => format!(
                        "signed_less !x (Int64.logxor y (Int64.of_string \"0x{pivot:016x}\"))"
                    ),
                };
                writeln!(
                    source,
                    "  x := (if {comparison} then {} else {});",
                    ocaml_op(then_op, "!x", &rhs),
                    ocaml_op(else_op, "!x", &rhs)
                )
                .unwrap();
            }
            Step::Switch {
                ref cases,
                default: (op, immediate),
            } => {
                source.push_str("  x := (match !x with\n");
                for &(label, op, immediate) in cases {
                    writeln!(
                        source,
                        "    | 0x{label:016x}L -> {}",
                        ocaml_op(
                            op,
                            "!x",
                            &format!("Int64.logxor y (Int64.of_string \"0x{immediate:016x}\")")
                        )
                    )
                    .unwrap();
                }
                writeln!(
                    source,
                    "    | _ -> {});",
                    ocaml_op(
                        op,
                        "!x",
                        &format!("Int64.logxor y (Int64.of_string \"0x{immediate:016x}\")")
                    )
                )
                .unwrap();
            }
            Step::Loop {
                limit,
                op,
                immediate,
            } => {
                writeln!(
                    source,
                    "  let count = Int64.to_int (Int64.unsigned_rem y (Int64.of_int {})) in",
                    u64::from(limit) + 1
                )
                .unwrap();
                source.push_str("  for index = 0 to count - 1 do\n");
                writeln!(
                    source,
                    "    x := {};",
                    ocaml_op(
                        op,
                        "!x",
                        &format!(
                            "Int64.logxor (Int64.logxor y (Int64.of_string \"0x{immediate:016x}\")) (Int64.of_int index)"
                        ),
                    )
                )
                .unwrap();
                source.push_str("  done;\n");
            }
        }
    }
    if case.buffers.is_some() {
        source.push_str("  (Int64.logxor !x (rotl64 y 17), output)\n\nlet inputs = [\n");
    } else {
        source.push_str("  Int64.logxor !x (rotl64 y 17)\n\nlet inputs = [\n");
    }
    for [a, b] in &case.inputs {
        writeln!(
            source,
            "  (Int64.of_string \"0x{a:016x}\", Int64.of_string \"0x{b:016x}\");"
        )
        .unwrap();
    }
    if let Some(buffers) = &case.buffers {
        source.push_str("]\n\nlet input_words = [|");
        for word in &buffers.input {
            write!(source, "Int64.of_string \"0x{word:016x}\"; ").unwrap();
        }
        source.push_str("|]\n\nlet () =\n  List.iter (fun (a, b) ->\n    let value, output = generated a b input_words in\n    print_endline (unsigned_to_string value);\n    Array.iter (fun word -> print_endline (unsigned_to_string word)) output) inputs\n");
    } else {
        source.push_str(
            "]\n\nlet () =\n  List.iter (fun (a, b) -> print_endline (unsigned_to_string (generated a b))) inputs\n",
        );
    }
    source
}

fn ocaml_op(op: Op, x: &str, rhs: &str) -> String {
    match op {
        Op::Add => format!("Int64.add {x} ({rhs})"),
        Op::Sub => format!("Int64.sub {x} ({rhs})"),
        Op::Mul => format!("Int64.mul {x} ({rhs})"),
        Op::Xor => format!("Int64.logxor {x} ({rhs})"),
        Op::And => format!("Int64.logand {x} ({rhs})"),
        Op::Or => format!("Int64.logor {x} ({rhs})"),
        Op::Shl => format!("Int64.shift_left {x} (Int64.to_int (Int64.logand ({rhs}) 63L))"),
        Op::Shr => {
            format!("Int64.shift_right_logical {x} (Int64.to_int (Int64.logand ({rhs}) 63L))")
        }
        Op::SignedShr => format!("Int64.shift_right {x} (Int64.to_int (Int64.logand ({rhs}) 63L))"),
        Op::RotateLeft => format!("rotl64 {x} (Int64.to_int (Int64.logand ({rhs}) 63L))"),
    }
}
