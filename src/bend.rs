use crate::case::Case;
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
use std::fmt::Write;

const RUNTIME: &str = r#"import Base

type LabWord is Data:
  W{lo: U32, hi: U32}

def bit(b: Bool) -> U32:
  match b:
    case True{}: 1
    case False{}: 0

def choose(b: Bool, left: LabWord, right: LabWord) -> LabWord:
  match b:
    case True{}: left
    case False{}: right

def low(a: LabWord) -> U32:
  match a:
    case W{lo, hi}: lo

def high(a: LabWord) -> U32:
  match a:
    case W{lo, hi}: hi

def equal(a: LabWord, b: LabWord) -> Bool:
  W{+al, +ah} = a
  W{+bl, +bh} = b
  U32.is_eq(al, bl) && U32.is_eq(ah, bh)

def less(a: LabWord, b: LabWord) -> Bool:
  W{+al, +ah} = a
  W{+bl, +bh} = b
  U32.is_lt(ah, bh) || (U32.is_eq(ah, bh) && U32.is_lt(al, bl))

def signed_less(a: LabWord, b: LabWord) -> Bool:
  W{al, ah} = a
  W{bl, bh} = b
  less(W{al, (ah .^. 2147483648 : U32)}, W{bl, (bh .^. 2147483648 : U32)})

def add(a: LabWord, b: LabWord) -> LabWord:
  W{+al, ah} = a
  W{bl, bh} = b
  +lo = (al + bl : U32)
  W{lo, (ah + bh + bit(U32.is_lt(lo, al)) : U32)}

def sub(a: LabWord, b: LabWord) -> LabWord:
  W{+al, ah} = a
  W{+bl, bh} = b
  W{(al - bl : U32), (ah - bh - bit(U32.is_lt(al, bl)) : U32)}

def mul_high(+a: U32, +b: U32) -> U32:
  +a0 = (a .&. 65535 : U32)
  +a1 = (a >> 16n : U32)
  +b0 = (b .&. 65535 : U32)
  +b1 = (b >> 16n : U32)
  +p0 = (a0 * b0 : U32)
  +p1 = (a1 * b0 : U32)
  +p2 = (a0 * b1 : U32)
  carry = (((p0 >> 16n : U32) + (p1 .&. 65535 : U32) + (p2 .&. 65535 : U32) : U32) >> 16n : U32)
  (a1 * b1 + (p1 >> 16n : U32) + (p2 >> 16n : U32) + carry : U32)

def mul(a: LabWord, b: LabWord) -> LabWord:
  W{+al, ah} = a
  W{+bl, bh} = b
  W{(al * bl : U32), (mul_high(al, bl) + ah * bl + al * bh : U32)}

def xor(a: LabWord, b: LabWord) -> LabWord:
  W{al, ah} = a
  W{bl, bh} = b
  W{(al .^. bl : U32), (ah .^. bh : U32)}

def and(a: LabWord, b: LabWord) -> LabWord:
  W{al, ah} = a
  W{bl, bh} = b
  W{(al .&. bl : U32), (ah .&. bh : U32)}

def or(a: LabWord, b: LabWord) -> LabWord:
  W{al, ah} = a
  W{bl, bh} = b
  W{(al .|. bl : U32), (ah .|. bh : U32)}

def shl_parts(small: Bool, +al: U32, +ah: U32, +n: U32) -> LabWord:
  match small:
    case True{}:
      W{(al << U32.to_nat(n) : U32), ((ah << U32.to_nat(n) : U32) .|. (al >> U32.to_nat((32 - n : U32)) : U32) : U32)}
    case False{}:
      W{0, (al << U32.to_nat((n - 32 : U32)) : U32)}

def shl_zero(zero: Bool, +a: LabWord, +n: U32) -> LabWord:
  match zero:
    case True{}: a
    case False{}: shl_parts(U32.is_lt(n, 32), low(a), high(a), n)

def shl(a: LabWord, +n: U32) -> LabWord:
  +amount = (n .&. 63 : U32)
  shl_zero(U32.is_eq(amount, 0), a, amount)

def shr_parts(small: Bool, +al: U32, +ah: U32, +n: U32) -> LabWord:
  match small:
    case True{}:
      W{((al >> U32.to_nat(n) : U32) .|. (ah << U32.to_nat((32 - n : U32)) : U32) : U32), (ah >> U32.to_nat(n) : U32)}
    case False{}:
      W{(ah >> U32.to_nat((n - 32 : U32)) : U32), 0}

def shr_zero(zero: Bool, +a: LabWord, +n: U32) -> LabWord:
  match zero:
    case True{}: a
    case False{}: shr_parts(U32.is_lt(n, 32), low(a), high(a), n)

def shr(a: LabWord, +n: U32) -> LabWord:
  +amount = (n .&. 63 : U32)
  shr_zero(U32.is_eq(amount, 0), a, amount)

def ashr_zero(zero: Bool, +a: LabWord, +n: U32) -> LabWord:
  match zero:
    case True{}: a
    case False{}:
      choose(U32.is_lt(high(a), 2147483648), shr(a, n), or(shr(a, n), shl(W{4294967295, 4294967295}, (64 - n : U32))))

def ashr(a: LabWord, +n: U32) -> LabWord:
  +amount = (n .&. 63 : U32)
  ashr_zero(U32.is_eq(amount, 0), a, amount)

def rot(+a: LabWord, +n: U32) -> LabWord:
  +amount = (n .&. 63 : U32)
  or(shl(a, amount), shr(a, (64 - amount : U32)))

def mod_low(fuel: Nat, +lo: U32, +m: U32, +r: U32) -> U32:
  match fuel:
    case 0n: r
    case 1n+p:
      next = ((r * 2 + (lo >> 31n : U32) : U32) % m : U32)
      mod_low(p, (lo << 1n : U32), m, next)

def mod_small(a: LabWord, +m: U32) -> U32:
  W{lo, hi} = a
  mod_low(32n, lo, m, (hi % m : U32))

def div_low(fuel: Nat, +lo: U32, +r: U32, +q: U32) -> U32 & U32:
  match fuel:
    case 0n: (q, r)
    case 1n+p:
      +next = (r * 2 + (lo >> 31n : U32) : U32)
      +digit = bit(U32.is_ge(next, 10))
      div_low(p, (lo << 1n : U32), (next - digit * 10 : U32), (q * 2 + digit : U32))

def div10_result(pair: U32 & U32, hi: U32) -> LabWord & U32:
  match pair:
    case (q, r): (W{q, hi}, r)

def div10(a: LabWord) -> LabWord & U32:
  W{lo, +hi} = a
  div10_result(div_low(32n, lo, (hi % 10 : U32), 0), (hi / 10 : U32))

def prefix(zero: Bool, text: String) -> String:
  match zero:
    case True{}: ""
    case False{}: text

def digits(fuel: Nat, pair: LabWord & U32) -> String:
  match fuel:
    case 0n: ""
    case 1n+p:
      match pair:
        case (+q, r):
          prefix(equal(q, W{0, 0}), digits(p, div10(q))) ++ U32.show(r)

def show(a: LabWord) -> String:
  digits(20n, div10(a))

"#;

fn literal(value: u64) -> String {
    format!("W{{{}, {}}}", value as u32, value >> 32)
}

fn operation(op: Op, x: &str, rhs: &str) -> String {
    let function = match op {
        Op::Add => "add",
        Op::Sub => "sub",
        Op::Mul => "mul",
        Op::Xor => "xor",
        Op::And => "and",
        Op::Or => "or",
        Op::Shl => "shl",
        Op::Shr => "shr",
        Op::SignedShr => "ashr",
        Op::RotateLeft => "rot",
    };
    if matches!(op, Op::Shl | Op::Shr | Op::SignedShr | Op::RotateLeft) {
        format!("{function}({x}, low({rhs}))")
    } else {
        format!("{function}({x}, {rhs})")
    }
}

/// Emit a total Bend program with two unsigned 32-bit limbs per model word.
/// Buffer calls use distinct input and result records with explicit affine word bindings.
pub fn source(case: &Case) -> String {
    case.validate().expect("Bend source needs a valid case");
    let mut source = RUNTIME.to_owned();
    if let Some(buffers) = &case.buffers {
        let inputs = (0..buffers.input.len())
            .map(|index| format!("word{index}: LabWord"))
            .collect::<Vec<_>>()
            .join(", ");
        let outputs = std::iter::once("value: LabWord".to_owned())
            .chain((0..buffers.output_len).map(|index| format!("word{index}: LabWord")))
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(
            source,
            "type LabInput is Data:\n  I{{{inputs}}}\n\ntype LabResult is Data:\n  R{{{outputs}}}\n"
        )
        .unwrap();
    }
    for (index, step) in case.steps.iter().enumerate() {
        if let Step::Loop { op, immediate, .. } = *step {
            let rhs = format!("xor(xor(y, {}), W{{i, 0}})", literal(immediate));
            writeln!(source, "def loop_{index}(fuel: Nat, +x: LabWord, +y: LabWord, +i: U32) -> LabWord:\n  match fuel:\n    case 0n: x\n    case 1n+p:\n      loop_{index}(p, {}, y, (i + 1 : U32))\n", operation(op, "x", &rhs)).unwrap();
        }
    }
    if let Some(buffers) = &case.buffers {
        source
            .push_str("def generated(+x0: LabWord, +y: LabWord, buffer: LabInput) -> LabResult:\n");
        let inputs = (0..buffers.input.len())
            .map(|index| format!("+input{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(source, "  I{{{inputs}}} = buffer").unwrap();
    } else {
        source.push_str("def generated(+x0: LabWord, +y: LabWord) -> LabWord:\n");
    }
    let mut outputs = case.buffers.as_ref().map_or_else(Vec::new, |buffers| {
        vec!["W{0, 0}".to_owned(); buffers.output_len]
    });
    for (index, step) in case.steps.iter().enumerate() {
        let x = format!("x{index}");
        if let Step::Store { index: slot } = *step {
            let output = format!("output{index}");
            writeln!(source, "  +{output} = {x}").unwrap();
            outputs[slot] = output;
        }
        let value = match *step {
            Step::Load { index } => format!("input{index}"),
            Step::Store { .. } => x.clone(),
            Step::Scalar { op, immediate } => {
                operation(op, &x, &format!("xor(y, {})", literal(immediate)))
            }
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
            } => {
                let compare = match condition {
                    Condition::Equal => "equal",
                    Condition::UnsignedLess => "less",
                    Condition::SignedLess => "signed_less",
                };
                let rhs = format!("xor(y, {})", literal(immediate));
                format!(
                    "choose({compare}({x}, xor(y, {})), {}, {})",
                    literal(pivot),
                    operation(then_op, &x, &rhs),
                    operation(else_op, &x, &rhs)
                )
            }
            Step::Switch {
                ref cases,
                default: (op, immediate),
            } => {
                let mut value = operation(op, &x, &format!("xor(y, {})", literal(immediate)));
                for &(label, op, immediate) in cases.iter().rev() {
                    value = format!(
                        "choose(equal({x}, {}), {}, {value})",
                        literal(label),
                        operation(op, &x, &format!("xor(y, {})", literal(immediate)))
                    );
                }
                value
            }
            Step::Loop { limit, .. } => format!(
                "loop_{index}(U32.to_nat(mod_small(y, {})), {x}, y, 0)",
                u64::from(limit) + 1
            ),
        };
        writeln!(source, "  +x{} = {value}", index + 1).unwrap();
    }
    let result = format!("xor(x{}, rot(y, 17))", case.steps.len());
    if let Some(buffers) = &case.buffers {
        writeln!(
            source,
            "  R{{{}}}\n",
            std::iter::once(result)
                .chain(outputs)
                .collect::<Vec<_>>()
                .join(", ")
        )
        .unwrap();
        let words = (0..=buffers.output_len)
            .map(|slot| format!("result{slot}"))
            .collect::<Vec<_>>();
        writeln!(
            source,
            "def print_result(result: LabResult) -> IO(Unit):\n  R{{{}}} = result\n  do IO<Unit>:",
            words.join(", ")
        )
        .unwrap();
        for word in words {
            writeln!(source, "    IO.print(show({word}))").unwrap();
        }
        source.push_str("\ndef main() -> IO(Unit):\n  do IO<Unit>:\n");
        let input = buffers
            .input
            .iter()
            .map(|word| literal(*word))
            .collect::<Vec<_>>()
            .join(", ");
        for [a, b] in &case.inputs {
            writeln!(
                source,
                "    print_result(generated({}, {}, I{{{input}}}))",
                literal(*a),
                literal(*b)
            )
            .unwrap();
        }
    } else {
        writeln!(
            source,
            "  {result}\n\ndef main() -> IO(Unit):\n  do IO<Unit>:"
        )
        .unwrap();
        for [a, b] in &case.inputs {
            writeln!(
                source,
                "    IO.print(show(generated({}, {})))",
                literal(*a),
                literal(*b)
            )
            .unwrap();
        }
    }
    source
}
