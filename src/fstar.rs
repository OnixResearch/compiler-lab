use crate::case::Case;
use crate::evaluator::{Condition, Operand, Step};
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

/// Definitions that only case schema 2 programs use.
/// Signed division works on magnitudes, so it needs no signed machine integer.
const OBSERVED_RUNTIME: &str = r#"let udiv (x:U64.t) (r:U64.t) : Tot U64.t =
  if U64.v r = 0 then x else U64.div x r

let urem (x:U64.t) (r:U64.t) : Tot U64.t =
  if U64.v r = 0 then x else U64.rem x r

let negative (x:U64.t) : Tot bool = U64.v x >= 9223372036854775808

let magnitude (x:U64.t) : Tot U64.t = if negative x then U64.sub_mod U64.zero x else x

let negate_if (condition:bool) (x:U64.t) : Tot U64.t =
  if condition then U64.sub_mod U64.zero x else x

let signed_overflow (x:U64.t) (r:U64.t) : Tot bool =
  U64.v x = 9223372036854775808 && U64.v r = 18446744073709551615

let sdiv (x:U64.t) (r:U64.t) : Tot U64.t =
  let m = magnitude r in
  if U64.v m = 0 || signed_overflow x r then x
  else negate_if (negative x <> negative r) (U64.div (magnitude x) m)

let srem (x:U64.t) (r:U64.t) : Tot U64.t =
  let m = magnitude r in
  if U64.v m = 0 || signed_overflow x r then x
  else negate_if (negative x) (U64.rem (magnitude x) m)

let umin (x:U64.t) (r:U64.t) : Tot U64.t = if U64.lt x r then x else r

let umax (x:U64.t) (r:U64.t) : Tot U64.t = if U64.lt x r then r else x

let smin (x:U64.t) (r:U64.t) : Tot U64.t = if signed_less x r then x else r

let smax (x:U64.t) (r:U64.t) : Tot U64.t = if signed_less x r then r else x

let popcount (x:U64.t) : Tot U64.t =
  let x = U64.sub_mod x (U64.logand (U64.shift_right x 1ul) 0x5555555555555555UL) in
  let x = U64.add_mod (U64.logand x 0x3333333333333333UL) (U64.logand (U64.shift_right x 2ul) 0x3333333333333333UL) in
  let x = U64.logand (U64.add_mod x (U64.shift_right x 4ul)) 0x0f0f0f0f0f0f0f0fUL in
  U64.shift_right (U64.mul_mod x 0x0101010101010101UL) 56ul

let clz (x:U64.t) : Tot U64.t =
  let x = U64.logor x (U64.shift_right x 1ul) in
  let x = U64.logor x (U64.shift_right x 2ul) in
  let x = U64.logor x (U64.shift_right x 4ul) in
  let x = U64.logor x (U64.shift_right x 8ul) in
  let x = U64.logor x (U64.shift_right x 16ul) in
  let x = U64.logor x (U64.shift_right x 32ul) in
  U64.sub_mod 64UL (popcount x)

let ctz (x:U64.t) : Tot U64.t =
  popcount (U64.sub_mod (U64.logand x (U64.sub_mod 0UL x)) 1UL)

let bswap (x:U64.t) : Tot U64.t =
  let x = U64.logor (U64.shift_left (U64.logand x 0x00ff00ff00ff00ffUL) 8ul) (U64.logand (U64.shift_right x 8ul) 0x00ff00ff00ff00ffUL) in
  let x = U64.logor (U64.shift_left (U64.logand x 0x0000ffff0000ffffUL) 16ul) (U64.logand (U64.shift_right x 16ul) 0x0000ffff0000ffffUL) in
  U64.logor (U64.shift_left x 32ul) (U64.shift_right x 32ul)

let sext (sign:U64.t) (v:U64.t) : Tot U64.t = U64.sub_mod (U64.logxor v sign) sign

let checksum (h:U64.t) (x:U64.t) : Tot U64.t =
  U64.logxor (U64.rotate_left h 7ul) x

type state = { x: U64.t; h: U64.t; first: U64.t; s0: U64.t; s1: U64.t; s2: U64.t; s3: U64.t }

"#;

/// A schema 2 step function reads the accumulator, the first input, and the slots from its state.
/// The generated function reads each state once, so the verification condition stays linear.
const OBSERVED_STEP_LOCALS: &str = "  let x = st.x in\n  let first = st.first in\n  let s0 = st.s0 in\n  let s1 = st.s1 in\n  let s2 = st.s2 in\n  let s3 = st.s3 in\n";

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
        Op::UnsignedDiv => format!("udiv ({x}) ({rhs})"),
        Op::UnsignedRem => format!("urem ({x}) ({rhs})"),
        Op::SignedDiv => format!("sdiv ({x}) ({rhs})"),
        Op::SignedRem => format!("srem ({x}) ({rhs})"),
        Op::UnsignedMin => format!("umin ({x}) ({rhs})"),
        Op::UnsignedMax => format!("umax ({x}) ({rhs})"),
        Op::SignedMin => format!("smin ({x}) ({rhs})"),
        Op::SignedMax => format!("smax ({x}) ({rhs})"),
        Op::LeadingZeros => format!("clz ({x})"),
        Op::TrailingZeros => format!("ctz ({x})"),
        Op::PopCount => format!("popcount ({x})"),
        Op::ByteSwap => format!("bswap ({x})"),
    }
}

/// Apply one operation to the low `bits` bits of x and rhs, then extend the result to a word.
/// Machine literals keep the verification conditions of large cases small.
fn narrow(op: Op, bits: u32, signed: bool, x: &str, rhs: &str) -> String {
    let all = (1_u64 << bits) - 1;
    let sign = 1_u64 << (bits - 1);
    let shift = format!("(U64.logand r {}UL)", bits - 1);
    let extend = |name: &str| format!("(sext {sign}UL {name})");
    let value = match op {
        Op::Add | Op::Sub | Op::Mul | Op::Xor | Op::And | Op::Or => operation(op, "n", "r"),
        Op::Shl => format!("U64.shift_left n (amount {shift})"),
        Op::Shr => format!("U64.shift_right n (amount {shift})"),
        Op::SignedShr => format!("signed_shr {} {shift}", extend("n")),
        Op::RotateLeft => format!(
            "let shift = {shift} in U64.logor (U64.shift_left n (amount shift)) (U64.shift_right n (amount (U64.sub_mod {bits}UL shift)))"
        ),
        Op::UnsignedDiv => "udiv n r".to_owned(),
        Op::UnsignedRem => "urem n r".to_owned(),
        Op::SignedDiv | Op::SignedRem => format!(
            "if U64.eq n {sign}UL && U64.eq r {all}UL then n else {} {} {}",
            if op == Op::SignedDiv { "sdiv" } else { "srem" },
            extend("n"),
            extend("r")
        ),
        Op::UnsignedMin => "umin n r".to_owned(),
        Op::UnsignedMax => "umax n r".to_owned(),
        Op::SignedMin => format!(
            "if signed_less {} {} then n else r",
            extend("n"),
            extend("r")
        ),
        Op::SignedMax => format!(
            "if signed_less {} {} then r else n",
            extend("n"),
            extend("r")
        ),
        Op::LeadingZeros => format!("U64.sub_mod (clz n) {}UL", 64 - bits),
        Op::TrailingZeros => format!("ctz (U64.logor n {}UL)", 1_u64 << bits),
        Op::PopCount => "popcount n".to_owned(),
        Op::ByteSwap => format!("U64.shift_right (bswap n) {}ul", 64 - bits),
    };
    let masked = format!("U64.logand ({value}) {all}UL");
    let result = if signed {
        format!("sext {sign}UL ({masked})")
    } else {
        masked
    };
    format!("let n = U64.logand {x} {all}UL in let r = U64.logand ({rhs}) {all}UL in {result}")
}

/// The right operand inside a step function.
fn operand_value(operand: Operand, immediate: u64) -> String {
    match operand {
        Operand::Mixed => format!("U64.logxor y {}", literal(immediate)),
        Operand::Constant => literal(immediate),
        Operand::Input => "y".to_owned(),
        Operand::First => "first".to_owned(),
        Operand::Saved(slot) => format!("s{slot}"),
    }
}

/// Emit a total F* function with explicit 64-bit arithmetic.
/// Buffer calls take a fixed input record and return the scalar word before all output words.
/// Case schema 2 folds every accumulator into the checksum `h`.
/// Its step functions read and return a state record with the slots and the checksum.
pub fn source(case: &Case) -> String {
    case.validate().expect("F* source needs a valid case");
    let observed = case.observes_every_step();
    let mut source = RUNTIME.to_owned();
    if observed {
        source.push_str(OBSERVED_RUNTIME);
    }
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
        if let Step::Loop {
            op,
            immediate,
            operand,
            ..
        } = *step
        {
            if operand.is_mixed() {
                let rhs = format!("U64.logxor (U64.logxor y {}) index", literal(immediate));
                writeln!(source, "let rec loop_{index} (fuel:nat) (index:U64.t) (x:U64.t) (y:U64.t) : Tot U64.t (decreases fuel) =\n  if fuel = 0 then x\n  else loop_{index} (fuel - 1) (U64.add_mod index U64.one) ({}) y\n", operation(op, "x", &rhs)).unwrap();
            } else {
                writeln!(source, "let rec loop_{index} (fuel:nat) (index:U64.t) (x:U64.t) (rhs:U64.t) : Tot U64.t (decreases fuel) =\n  if fuel = 0 then x\n  else loop_{index} (fuel - 1) (U64.add_mod index U64.one) ({}) rhs\n", operation(op, "x", "U64.logxor rhs index")).unwrap();
            }
        }
    }
    for (index, step) in case.steps.iter().enumerate() {
        let x = "x";
        let value = match *step {
            Step::Load { index } => format!("input_words.word{index}"),
            Step::Store { .. } | Step::Save { .. } => x.to_owned(),
            Step::Scalar {
                op,
                immediate,
                operand,
                ..
            } => operation(op, x, &operand_value(operand, immediate)),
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
                let rhs = operand_value(operand, immediate);
                let pivot = format!("U64.logxor y {}", literal(pivot));
                let condition = match condition {
                    Condition::Equal if mask == u64::MAX => format!("U64.eq {x} ({pivot})"),
                    Condition::Equal => format!(
                        "U64.eq (U64.logand {x} {mask}) (U64.logand ({pivot}) {mask})",
                        mask = literal(mask)
                    ),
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
            Step::Loop {
                limit,
                immediate,
                operand,
                ..
            } => {
                let last = if operand.is_mixed() {
                    "y".to_owned()
                } else {
                    format!("({})", operand_value(operand, immediate))
                };
                format!(
                    "loop_{index} (U64.v y % {}) U64.zero {x} {last}",
                    u64::from(limit) + 1
                )
            }
            Step::Narrow {
                bits,
                signed,
                op,
                immediate,
                operand,
            } => narrow(op, bits, signed, x, &operand_value(operand, immediate)),
        };
        let buffer_argument = if case.buffers.is_some() {
            " (input_words:buffer_input)"
        } else {
            ""
        };
        if observed {
            let save = match *step {
                Step::Save { slot } => format!("; s{slot} = next"),
                _ => String::new(),
            };
            writeln!(
                source,
                "let step_{index} (st:state) (y:U64.t){buffer_argument} : Tot state =\n{OBSERVED_STEP_LOCALS}  let next = {value} in\n  {{ st with x = next; h = checksum st.h next{save} }}\n"
            )
            .unwrap();
        } else {
            writeln!(
                source,
                "let step_{index} (x:U64.t) (y:U64.t){buffer_argument} : Tot U64.t =\n  {value}\n"
            )
            .unwrap();
        }
    }
    let mut outputs = case.buffers.as_ref().map_or_else(Vec::new, |buffers| {
        vec!["U64.zero".to_owned(); buffers.output_len]
    });
    if case.buffers.is_some() {
        source.push_str("let generated (input:U64.t) (y:U64.t) (input_words:buffer_input) : Tot (list U64.t) =\n");
    } else {
        source.push_str("let generated (input:U64.t) (y:U64.t) : Tot U64.t =\n");
    }
    let (word, field) = if observed {
        source.push_str("  let st0 = { x = input; h = U64.zero; first = input; s0 = U64.zero; s1 = U64.zero; s2 = U64.zero; s3 = U64.zero } in\n");
        ("st", ".x")
    } else {
        source.push_str("  let x0 = input in\n");
        ("x", "")
    };
    for (index, step) in case.steps.iter().enumerate() {
        if let Step::Store { index: slot } = *step {
            let output = format!("output{index}");
            writeln!(source, "  let {output} = {word}{index}{field} in").unwrap();
            outputs[slot] = output;
        }
        let buffer_argument = if case.buffers.is_some() {
            " input_words"
        } else {
            ""
        };
        writeln!(
            source,
            "  let {word}{} = step_{index} {word}{index} y{buffer_argument} in",
            index + 1
        )
        .unwrap();
    }
    let observed_word = if observed {
        format!("st{}.h", case.steps.len())
    } else {
        format!("x{}", case.steps.len())
    };
    let result = format!("U64.logxor {observed_word} (U64.rotate_left y (U32.uint_to_t 17))");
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
