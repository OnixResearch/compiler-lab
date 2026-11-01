use crate::case::Case;
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
use std::fmt::Write;

const RUNTIME: &str = r#"From Stdlib Require Import ZArith List Extraction ExtrOcamlBasic ExtrOcamlNatInt ExtrOcamlZBigInt.
Open Scope Z_scope.
Definition modulus : Z := 18446744073709551616.
Definition norm (x : Z) : Z := Z.modulo x modulus.
Definition signed (x : Z) : Z := if Z.ltb x 9223372036854775808 then x else x - modulus.
Definition rot (x n : Z) : Z := norm (Z.lor (Z.shiftl x n) (Z.shiftr x (64 - n))).

"#;

fn operation(op: Op, x: &str, rhs: &str) -> String {
    let value = match op {
        Op::Add => format!("({x}) + ({rhs})"),
        Op::Sub => format!("({x}) - ({rhs})"),
        Op::Mul => format!("({x}) * ({rhs})"),
        Op::Xor => format!("Z.lxor ({x}) ({rhs})"),
        Op::And => format!("Z.land ({x}) ({rhs})"),
        Op::Or => format!("Z.lor ({x}) ({rhs})"),
        Op::Shl => format!("Z.shiftl ({x}) (Z.land ({rhs}) 63)"),
        Op::Shr => format!("Z.shiftr ({x}) (Z.land ({rhs}) 63)"),
        Op::SignedShr => format!("Z.shiftr (signed ({x})) (Z.land ({rhs}) 63)"),
        Op::RotateLeft => return format!("rot ({x}) (Z.land ({rhs}) 63)"),
    };
    format!("norm ({value})")
}

/// Emit a checked Rocq function and its normalized OCaml extraction.
/// Buffer calls take a word list and return the scalar word before all output words.
pub fn source(case: &Case) -> String {
    case.validate().expect("Rocq source needs a valid case");
    let mut source = RUNTIME.to_owned();
    for (index, step) in case.steps.iter().enumerate() {
        if let Step::Loop { op, immediate, .. } = *step {
            let rhs = format!("Z.lxor (Z.lxor y {immediate}) index");
            writeln!(source, "Fixpoint loop_{index} (fuel : nat) (index x y : Z) : Z :=\n  match fuel with\n  | O => x\n  | S rest => loop_{index} rest (index + 1) ({}) y\n  end.\n", operation(op, "x", &rhs)).unwrap();
        }
    }
    if case.buffers.is_some() {
        source.push_str("Definition generated (input y : Z) (input_words : list Z) : list Z :=\n  let x0 := norm input in\n  let y := norm y in\n");
    } else {
        source.push_str("Definition generated (input y : Z) : Z :=\n  let x0 := norm input in\n  let y := norm y in\n");
    }
    let mut outputs = case
        .buffers
        .as_ref()
        .map_or_else(Vec::new, |buffers| vec!["0".to_owned(); buffers.output_len]);
    for (index, step) in case.steps.iter().enumerate() {
        let x = format!("x{index}");
        let value = match *step {
            Step::Load { index } => format!("norm (List.nth {index}%nat input_words 0)"),
            Step::Store { index: slot } => {
                let output = format!("output{index}");
                writeln!(source, "  let {output} := {x} in").unwrap();
                outputs[slot] = output;
                x.clone()
            }
            Step::Scalar { op, immediate } => operation(op, &x, &format!("Z.lxor y {immediate}")),
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
            } => {
                let rhs = format!("Z.lxor y {immediate}");
                let pivot = format!("Z.lxor y {pivot}");
                let condition = match condition {
                    Condition::Equal => format!("Z.eqb {x} ({pivot})"),
                    Condition::UnsignedLess => format!("Z.ltb {x} ({pivot})"),
                    Condition::SignedLess => format!("Z.ltb (signed {x}) (signed ({pivot}))"),
                };
                format!(
                    "if {condition} then ({}) else ({})",
                    operation(then_op, &x, &rhs),
                    operation(else_op, &x, &rhs)
                )
            }
            Step::Switch {
                ref cases,
                default: (op, immediate),
            } => {
                let mut value = operation(op, &x, &format!("Z.lxor y {immediate}"));
                for &(label, op, immediate) in cases.iter().rev() {
                    value = format!(
                        "if Z.eqb {x} {label} then ({}) else ({value})",
                        operation(op, &x, &format!("Z.lxor y {immediate}"))
                    );
                }
                value
            }
            Step::Loop { limit, .. } => format!(
                "loop_{index} (Z.to_nat (Z.modulo y {})) 0 {x} y",
                u64::from(limit) + 1
            ),
        };
        writeln!(source, "  let x{} := {value} in", index + 1).unwrap();
    }
    let result = format!("norm (Z.lxor x{} (rot y 17))", case.steps.len());
    if case.buffers.is_some() {
        writeln!(
            source,
            "  ({} :: nil).",
            std::iter::once(result)
                .chain(outputs)
                .collect::<Vec<_>>()
                .join(" :: ")
        )
        .unwrap();
    } else {
        writeln!(source, "  {result}.").unwrap();
    }
    source
}

pub fn extraction() -> &'static str {
    "Require Import case.\nExtraction Language OCaml.\nExtraction \"CaseRocq.ml\" case.generated.\n"
}

pub fn driver(case: &Case) -> String {
    let mut driver = String::from("let inputs = [\n");
    for [a, b] in &case.inputs {
        writeln!(driver, "  (\"{a}\", \"{b}\");").unwrap();
    }
    if let Some(buffers) = &case.buffers {
        driver.push_str("]\nlet input_words = [");
        for word in &buffers.input {
            write!(driver, "Big_int_Z.big_int_of_string \"{word}\"; ").unwrap();
        }
        driver.push_str("]\nlet () = List.iter (fun (a,b) ->\n  let words = CaseRocq.generated (Big_int_Z.big_int_of_string a) (Big_int_Z.big_int_of_string b) input_words in\n  List.iter (fun value -> print_endline (Big_int_Z.string_of_big_int value)) words) inputs\n");
    } else {
        driver.push_str("]\nlet () = List.iter (fun (a,b) ->\n  let value = CaseRocq.generated (Big_int_Z.big_int_of_string a) (Big_int_Z.big_int_of_string b) in\n  print_endline (Big_int_Z.string_of_big_int value)) inputs\n");
    }
    driver
}
