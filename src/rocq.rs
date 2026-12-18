use crate::case::Case;
use crate::evaluator::{Condition, Operand, SLOTS, Step};
use crate::integer::Op;
use std::fmt::Write;

const RUNTIME: &str = r#"From Stdlib Require Import ZArith List Extraction ExtrOcamlBasic ExtrOcamlNatInt ExtrOcamlZBigInt.
Open Scope Z_scope.
Definition modulus : Z := 18446744073709551616.
Definition norm (x : Z) : Z := Z.modulo x modulus.
Definition signed (x : Z) : Z := if Z.ltb x 9223372036854775808 then x else x - modulus.
Definition rot (x n : Z) : Z := norm (Z.lor (Z.shiftl x n) (Z.shiftr x (64 - n))).

"#;

/// Definitions that only case schema 2 programs use. Every argument is a word in [0, 2^64).
/// A narrow helper takes the sign bit and the mask of its width.
const OBSERVED_RUNTIME: &str = r#"Definition udiv (x r : Z) : Z := if Z.eqb r 0 then x else Z.div x r.
Definition urem (x r : Z) : Z := if Z.eqb r 0 then x else Z.modulo x r.
Definition sdiv (x r : Z) : Z :=
  if orb (Z.eqb r 0) (andb (Z.eqb x 9223372036854775808) (Z.eqb r 18446744073709551615)) then x
  else norm (Z.quot (signed x) (signed r)).
Definition srem (x r : Z) : Z :=
  if orb (Z.eqb r 0) (andb (Z.eqb x 9223372036854775808) (Z.eqb r 18446744073709551615)) then x
  else norm (Z.rem (signed x) (signed r)).
Definition smin (x r : Z) : Z := if Z.ltb (signed x) (signed r) then x else r.
Definition smax (x r : Z) : Z := if Z.ltb (signed x) (signed r) then r else x.
Definition clz (x : Z) : Z := if Z.eqb x 0 then 64 else 63 - Z.log2 x.
Definition ctz (x : Z) : Z := if Z.eqb x 0 then 64 else Z.log2 (Z.land x (Z.opp x)).
Definition popcount (x : Z) : Z :=
  let x := x - Z.land (Z.shiftr x 1) 6148914691236517205 in
  let x := Z.land x 3689348814741910323 + Z.land (Z.shiftr x 2) 3689348814741910323 in
  let x := Z.land (x + Z.shiftr x 4) 1085102592571150095 in
  Z.shiftr (norm (x * 72340172838076673)) 56.
Definition bswap (x : Z) : Z :=
  let x := Z.lor (Z.shiftl (Z.land x 71777214294589695) 8) (Z.land (Z.shiftr x 8) 71777214294589695) in
  let x := Z.lor (Z.shiftl (Z.land x 281470681808895) 16) (Z.land (Z.shiftr x 16) 281470681808895) in
  norm (Z.lor (Z.shiftl x 32) (Z.shiftr x 32)).
Definition nsigned (sign v : Z) : Z := Z.lxor v sign - sign.
Definition sext (sign v : Z) : Z := norm (nsigned sign v).
Definition nsdiv (sign all n r : Z) : Z :=
  if orb (Z.eqb r 0) (andb (Z.eqb n sign) (Z.eqb r all)) then n
  else Z.quot (nsigned sign n) (nsigned sign r).
Definition nsrem (sign all n r : Z) : Z :=
  if orb (Z.eqb r 0) (andb (Z.eqb n sign) (Z.eqb r all)) then n
  else Z.rem (nsigned sign n) (nsigned sign r).
Definition checksum (h x : Z) : Z := Z.lxor (rot h 7) x.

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
        Op::UnsignedDiv => return format!("udiv ({x}) ({rhs})"),
        Op::UnsignedRem => return format!("urem ({x}) ({rhs})"),
        Op::SignedDiv => return format!("sdiv ({x}) ({rhs})"),
        Op::SignedRem => return format!("srem ({x}) ({rhs})"),
        Op::UnsignedMin => return format!("Z.min ({x}) ({rhs})"),
        Op::UnsignedMax => return format!("Z.max ({x}) ({rhs})"),
        Op::SignedMin => return format!("smin ({x}) ({rhs})"),
        Op::SignedMax => return format!("smax ({x}) ({rhs})"),
        Op::LeadingZeros => return format!("clz ({x})"),
        Op::TrailingZeros => return format!("ctz ({x})"),
        Op::PopCount => return format!("popcount ({x})"),
        Op::ByteSwap => return format!("bswap ({x})"),
    };
    format!("norm ({value})")
}

/// Apply one operation to the low `bits` bits of x and rhs, then extend the result to a word.
/// Intermediate values can be negative. The final mask keeps their two's complement low bits.
fn narrow(op: Op, bits: u32, signed: bool, x: &str, rhs: &str) -> String {
    let all = (1_u64 << bits) - 1;
    let sign = 1_u64 << (bits - 1);
    let shift = format!("(Z.land r {})", bits - 1);
    let value = match op {
        Op::Add | Op::Sub | Op::Mul | Op::Xor | Op::And | Op::Or => operation(op, "n", "r"),
        Op::Shl => format!("Z.shiftl n {shift}"),
        Op::Shr => format!("Z.shiftr n {shift}"),
        Op::SignedShr => format!("Z.shiftr (nsigned {sign} n) {shift}"),
        Op::RotateLeft => format!("Z.lor (Z.shiftl n {shift}) (Z.shiftr n ({bits} - {shift}))"),
        Op::UnsignedDiv => "udiv n r".to_owned(),
        Op::UnsignedRem => "urem n r".to_owned(),
        Op::SignedDiv => format!("nsdiv {sign} {all} n r"),
        Op::SignedRem => format!("nsrem {sign} {all} n r"),
        Op::UnsignedMin => "Z.min n r".to_owned(),
        Op::UnsignedMax => "Z.max n r".to_owned(),
        Op::SignedMin => format!("if Z.ltb (nsigned {sign} n) (nsigned {sign} r) then n else r"),
        Op::SignedMax => format!("if Z.ltb (nsigned {sign} n) (nsigned {sign} r) then r else n"),
        Op::LeadingZeros => format!("clz n - {}", 64 - bits),
        Op::TrailingZeros => format!("ctz (Z.lor n {})", 1_u64 << bits),
        Op::PopCount => "popcount n".to_owned(),
        Op::ByteSwap => format!("Z.shiftr (bswap n) {}", 64 - bits),
    };
    let masked = format!("Z.land ({value}) {all}");
    let result = if signed {
        format!("sext {sign} ({masked})")
    } else {
        masked
    };
    format!("let n := Z.land {x} {all} in let r := Z.land ({rhs}) {all} in {result}")
}

/// The right operand. `x0` is the first input, and slots hold the saved accumulators.
fn operand_value(operand: Operand, immediate: u64, slots: &[String; SLOTS]) -> String {
    match operand {
        Operand::Mixed => format!("Z.lxor y {immediate}"),
        Operand::Constant => immediate.to_string(),
        Operand::Input => "y".to_owned(),
        Operand::First => "x0".to_owned(),
        Operand::Saved(slot) => slots[slot].clone(),
    }
}

/// Emit a checked Rocq function and its normalized OCaml extraction.
/// Buffer calls take a word list and return the scalar word before all output words.
/// Case schema 2 folds every accumulator into the checksum `h`.
pub fn source(case: &Case) -> String {
    case.validate().expect("Rocq source needs a valid case");
    let observed = case.observes_every_step();
    let mut source = RUNTIME.to_owned();
    if observed {
        source.push_str(OBSERVED_RUNTIME);
    }
    for (index, step) in case.steps.iter().enumerate() {
        if let Step::Loop {
            op,
            immediate,
            operand,
            ..
        } = *step
        {
            if operand.is_mixed() {
                let rhs = format!("Z.lxor (Z.lxor y {immediate}) index");
                writeln!(source, "Fixpoint loop_{index} (fuel : nat) (index x y : Z) : Z :=\n  match fuel with\n  | O => x\n  | S rest => loop_{index} rest (index + 1) ({}) y\n  end.\n", operation(op, "x", &rhs)).unwrap();
            } else {
                writeln!(source, "Fixpoint loop_{index} (fuel : nat) (index x rhs : Z) : Z :=\n  match fuel with\n  | O => x\n  | S rest => loop_{index} rest (index + 1) ({}) rhs\n  end.\n", operation(op, "x", "Z.lxor rhs index")).unwrap();
            }
        }
    }
    if case.buffers.is_some() {
        source.push_str("Definition generated (input y : Z) (input_words : list Z) : list Z :=\n  let x0 := norm input in\n  let y := norm y in\n");
    } else {
        source.push_str("Definition generated (input y : Z) : Z :=\n  let x0 := norm input in\n  let y := norm y in\n");
    }
    if observed {
        source.push_str("  let h0 := 0 in\n");
    }
    let mut outputs = case
        .buffers
        .as_ref()
        .map_or_else(Vec::new, |buffers| vec!["0".to_owned(); buffers.output_len]);
    let mut slots: [String; SLOTS] = std::array::from_fn(|_| "0".to_owned());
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
            Step::Save { slot } => {
                slots[slot] = x.clone();
                x.clone()
            }
            Step::Scalar {
                op,
                immediate,
                operand,
                ..
            } => operation(op, &x, &operand_value(operand, immediate, &slots)),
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
                let rhs = operand_value(operand, immediate, &slots);
                let pivot = format!("Z.lxor y {pivot}");
                let condition = match condition {
                    Condition::Equal if mask == u64::MAX => format!("Z.eqb {x} ({pivot})"),
                    Condition::Equal => {
                        format!("Z.eqb (Z.land {x} {mask}) (Z.land ({pivot}) {mask})")
                    }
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
            Step::Loop {
                limit,
                immediate,
                operand,
                ..
            } => {
                let last = if operand.is_mixed() {
                    "y".to_owned()
                } else {
                    format!("({})", operand_value(operand, immediate, &slots))
                };
                format!(
                    "loop_{index} (Z.to_nat (Z.modulo y {})) 0 {x} {last}",
                    u64::from(limit) + 1
                )
            }
            Step::Narrow {
                bits,
                signed,
                op,
                immediate,
                operand,
            } => narrow(
                op,
                bits,
                signed,
                &x,
                &operand_value(operand, immediate, &slots),
            ),
        };
        writeln!(source, "  let x{} := {value} in", index + 1).unwrap();
        if observed {
            writeln!(
                source,
                "  let h{} := checksum h{index} x{} in",
                index + 1,
                index + 1
            )
            .unwrap();
        }
    }
    let observed_word = if observed { 'h' } else { 'x' };
    let result = format!(
        "norm (Z.lxor {observed_word}{} (rot y 17))",
        case.steps.len()
    );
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
