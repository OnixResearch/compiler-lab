use crate::case::Case;
use crate::evaluator::{Condition, Operand, SLOTS, Step};
use crate::integer::Op;
use std::fmt::Write;

/// Int64 helpers for the case schema 2 operations. Every guard keeps x, so no division raises.
const OBSERVED_HELPERS: &str =
    "let unsigned_div64 x r = if r = 0L then x else Int64.unsigned_div x r

let unsigned_rem64 x r = if r = 0L then x else Int64.unsigned_rem x r

let signed_div64 x r =
  if r = 0L || (x = Int64.min_int && r = Int64.minus_one) then x else Int64.div x r

let signed_rem64 x r =
  if r = 0L || (x = Int64.min_int && r = Int64.minus_one) then x else Int64.rem x r

let unsigned_min64 x r = if Int64.unsigned_compare x r <= 0 then x else r

let unsigned_max64 x r = if Int64.unsigned_compare x r >= 0 then x else r

let pop_count64 x =
  let x = Int64.sub x (Int64.logand (Int64.shift_right_logical x 1) 0x5555555555555555L) in
  let x =
    Int64.add (Int64.logand x 0x3333333333333333L)
      (Int64.logand (Int64.shift_right_logical x 2) 0x3333333333333333L)
  in
  let x = Int64.logand (Int64.add x (Int64.shift_right_logical x 4)) 0x0f0f0f0f0f0f0f0fL in
  Int64.shift_right_logical (Int64.mul x 0x0101010101010101L) 56

let leading_zeros64 x =
  let x = Int64.logor x (Int64.shift_right_logical x 1) in
  let x = Int64.logor x (Int64.shift_right_logical x 2) in
  let x = Int64.logor x (Int64.shift_right_logical x 4) in
  let x = Int64.logor x (Int64.shift_right_logical x 8) in
  let x = Int64.logor x (Int64.shift_right_logical x 16) in
  let x = Int64.logor x (Int64.shift_right_logical x 32) in
  Int64.sub 64L (pop_count64 x)

let trailing_zeros64 x = pop_count64 (Int64.sub (Int64.logand x (Int64.neg x)) 1L)

let byte_swap64 x =
  let x =
    Int64.logor (Int64.shift_left (Int64.logand x 0x00ff00ff00ff00ffL) 8)
      (Int64.logand (Int64.shift_right_logical x 8) 0x00ff00ff00ff00ffL)
  in
  let x =
    Int64.logor (Int64.shift_left (Int64.logand x 0x0000ffff0000ffffL) 16)
      (Int64.logand (Int64.shift_right_logical x 16) 0x0000ffff0000ffffL)
  in
  Int64.logor (Int64.shift_left x 32) (Int64.shift_right_logical x 32)

";

/// Emit a standalone OCaml native program with explicit unsigned helpers.
/// Buffer calls return the scalar word and a distinct zero-initialized output array.
pub fn source(case: &Case) -> String {
    case.validate().expect("OCaml source needs a valid case");
    let observed = case.observes_every_step();
    let mut source = String::from(
        "let signed_less left right = Int64.compare left right < 0\n\nlet unsigned_less left right =\n  Int64.unsigned_compare left right < 0\n\nlet rotl64 value shift =\n  let amount = shift land 63 in\n  if amount = 0 then value\n  else\n    Int64.logor (Int64.shift_left value amount)\n      (Int64.shift_right_logical value (64 - amount))\n\nlet unsigned_to_string value =\n  let rec digits value result =\n    if value = 0L then result\n    else\n      let digit = Int64.to_int (Int64.unsigned_rem value 10L) in\n      digits (Int64.unsigned_div value 10L) (Char.escaped (Char.chr (48 + digit)) ^ result)\n  in\n  if value = 0L then \"0\" else if value >= 0L then Int64.to_string value else digits value \"\"\n\n",
    );
    if observed {
        source.push_str(OBSERVED_HELPERS);
    }
    if let Some(buffers) = &case.buffers {
        writeln!(source, "let generated input y input_words =\n  let x = ref input in\n  let output = Array.make {} 0L in", buffers.output_len).unwrap();
    } else {
        source.push_str("let generated input y =\n  let x = ref input in\n");
    }
    if observed {
        // Bind only the live words that the steps use, so the compiler reports no unused variable.
        let operands: Vec<Operand> = case.steps.iter().filter_map(Step::operand).collect();
        if operands.contains(&Operand::First) {
            source.push_str("  let first = input in\n");
        }
        source.push_str("  let h = ref 0L in\n");
        for slot in 0..SLOTS {
            let saved = case
                .steps
                .iter()
                .any(|step| matches!(*step, Step::Save { slot: target } if target == slot));
            if saved || operands.contains(&Operand::Saved(slot)) {
                writeln!(source, "  let s{slot} = ref 0L in").unwrap();
            }
        }
    }
    for step in &case.steps {
        match *step {
            Step::Load { index } => {
                writeln!(source, "  x := input_words.({index});").unwrap();
            }
            Step::Store { index } => {
                writeln!(source, "  output.({index}) <- !x;").unwrap();
            }
            Step::Save { slot } => {
                writeln!(source, "  s{slot} := !x;").unwrap();
            }
            Step::Scalar {
                op,
                immediate,
                operand,
                ..
            } => {
                writeln!(
                    source,
                    "  x := {};",
                    ocaml_op(op, "!x", &ocaml_operand(operand, immediate))
                )
                .unwrap();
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
                let rhs = ocaml_operand(operand, immediate);
                let comparison = match condition {
                    Condition::Equal if mask != u64::MAX => format!(
                        "Int64.logand !x 0x{mask:016x}L = Int64.logand (Int64.logxor y (Int64.of_string \"0x{pivot:016x}\")) 0x{mask:016x}L"
                    ),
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
                        ocaml_op(op, "!x", &ocaml_operand(Operand::Mixed, immediate))
                    )
                    .unwrap();
                }
                writeln!(
                    source,
                    "    | _ -> {});",
                    ocaml_op(op, "!x", &ocaml_operand(Operand::Mixed, immediate))
                )
                .unwrap();
            }
            Step::Loop {
                limit,
                op,
                immediate,
                operand,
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
                            "Int64.logxor ({}) (Int64.of_int index)",
                            ocaml_operand(operand, immediate)
                        ),
                    )
                )
                .unwrap();
                source.push_str("  done;\n");
            }
            Step::Narrow {
                bits,
                signed,
                op,
                immediate,
                operand,
            } => {
                let rhs = ocaml_operand(operand, immediate);
                writeln!(source, "  x := {};", ocaml_narrow(op, bits, signed, &rhs)).unwrap();
            }
        }
        if observed {
            source.push_str("  h := Int64.logxor (rotl64 !h 7) !x;\n");
        }
    }
    let observed_word = if observed { "!h" } else { "!x" };
    if case.buffers.is_some() {
        writeln!(
            source,
            "  (Int64.logxor {observed_word} (rotl64 y 17), output)\n\nlet inputs = ["
        )
        .unwrap();
    } else {
        writeln!(
            source,
            "  Int64.logxor {observed_word} (rotl64 y 17)\n\nlet inputs = ["
        )
        .unwrap();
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

/// The right operand as an Int64 expression.
fn ocaml_operand(operand: Operand, immediate: u64) -> String {
    match operand {
        Operand::Mixed => format!("Int64.logxor y (Int64.of_string \"0x{immediate:016x}\")"),
        Operand::Constant => format!("0x{immediate:016x}L"),
        Operand::Input => "y".to_owned(),
        Operand::First => "first".to_owned(),
        Operand::Saved(slot) => format!("!s{slot}"),
    }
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
        Op::UnsignedDiv => format!("unsigned_div64 {x} ({rhs})"),
        Op::UnsignedRem => format!("unsigned_rem64 {x} ({rhs})"),
        Op::SignedDiv => format!("signed_div64 {x} ({rhs})"),
        Op::SignedRem => format!("signed_rem64 {x} ({rhs})"),
        Op::UnsignedMin => format!("unsigned_min64 {x} ({rhs})"),
        Op::UnsignedMax => format!("unsigned_max64 {x} ({rhs})"),
        Op::SignedMin => format!("Int64.min {x} ({rhs})"),
        Op::SignedMax => format!("Int64.max {x} ({rhs})"),
        Op::LeadingZeros => format!("leading_zeros64 {x}"),
        Op::TrailingZeros => format!("trailing_zeros64 {x}"),
        Op::PopCount => format!("pop_count64 {x}"),
        Op::ByteSwap => format!("byte_swap64 {x}"),
    }
}

/// One expression that applies a narrow operation to x and extends the result.
///
/// `n` and `r` hold the low `bits` bits of x and rhs as non-negative Int64 values.
/// `sn` and `sr` are their sign extensions. The result keeps the low `bits` bits of the value.
fn ocaml_narrow(op: Op, bits: u32, signed: bool, rhs: &str) -> String {
    let unused = 64 - bits;
    let (sign, all) = (1_u64 << (bits - 1), (1_u64 << bits) - 1);
    let extend =
        |name: &str| format!("Int64.shift_right (Int64.shift_left {name} {unused}) {unused}");
    let shift = format!("Int64.to_int (Int64.logand r {}L)", bits - 1);
    let signed_guard = format!("r = 0L || (n = 0x{sign:x}L && r = 0x{all:x}L)");
    let value = match op {
        Op::Add => "Int64.add n r".to_owned(),
        Op::Sub => "Int64.sub n r".to_owned(),
        Op::Mul => "Int64.mul n r".to_owned(),
        Op::Xor => "Int64.logxor n r".to_owned(),
        Op::And => "Int64.logand n r".to_owned(),
        Op::Or => "Int64.logor n r".to_owned(),
        Op::Shl => format!("Int64.shift_left n ({shift})"),
        Op::Shr => format!("Int64.shift_right_logical n ({shift})"),
        Op::SignedShr => format!("Int64.shift_right sn ({shift})"),
        Op::RotateLeft => format!(
            "(let amount = {shift} in if amount = 0 then n else Int64.logor (Int64.shift_left n amount) (Int64.shift_right_logical n ({bits} - amount)))"
        ),
        Op::UnsignedDiv => "if r = 0L then n else Int64.unsigned_div n r".to_owned(),
        Op::UnsignedRem => "if r = 0L then n else Int64.unsigned_rem n r".to_owned(),
        Op::SignedDiv => format!("if {signed_guard} then n else Int64.div sn sr"),
        Op::SignedRem => format!("if {signed_guard} then n else Int64.rem sn sr"),
        Op::UnsignedMin => "Int64.min n r".to_owned(),
        Op::UnsignedMax => "Int64.max n r".to_owned(),
        Op::SignedMin => "Int64.min sn sr".to_owned(),
        Op::SignedMax => "Int64.max sn sr".to_owned(),
        Op::LeadingZeros => format!("Int64.sub (leading_zeros64 n) {unused}L"),
        Op::TrailingZeros => format!("trailing_zeros64 (Int64.logor n 0x{:x}L)", 1_u64 << bits),
        Op::PopCount => "pop_count64 n".to_owned(),
        Op::ByteSwap => format!("Int64.shift_right_logical (byte_swap64 n) {unused}"),
    };
    // The bit count operations ignore rhs. Bind only the names that the value reads.
    let reads_rhs = !matches!(
        op,
        Op::LeadingZeros | Op::TrailingZeros | Op::PopCount | Op::ByteSwap
    );
    let reads_signed = matches!(
        op,
        Op::SignedShr | Op::SignedDiv | Op::SignedRem | Op::SignedMin | Op::SignedMax
    );
    let mut bindings = format!("let n = Int64.logand !x 0x{all:x}L in ");
    if reads_rhs {
        write!(bindings, "let r = Int64.logand ({rhs}) 0x{all:x}L in ").unwrap();
    }
    if reads_signed {
        write!(bindings, "let sn = {} in ", extend("n")).unwrap();
        if op != Op::SignedShr {
            write!(bindings, "let sr = {} in ", extend("r")).unwrap();
        }
    }
    let result = if signed {
        extend("value")
    } else {
        format!("Int64.logand value 0x{all:x}L")
    };
    format!("({bindings}let value = {value} in {result})")
}
