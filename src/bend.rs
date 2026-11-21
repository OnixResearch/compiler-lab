use crate::case::Case;
use crate::evaluator::{Condition, Operand, SLOTS, Step};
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

/// Helpers that only case schema 2 programs call. Every division keeps the dividend for a zero divisor.
const OBSERVED_RUNTIME: &str = r#"def negative(a: LabWord) -> Bool:
  U32.is_ge(high(a), 2147483648)

def neg(a: LabWord) -> LabWord:
  sub(W{0, 0}, a)

def is_zero(a: LabWord) -> Bool:
  equal(a, W{0, 0})

def magnitude(+a: LabWord) -> LabWord:
  choose(negative(a), neg(a), a)

def div_steps(fuel: Nat, +n: LabWord, +d: LabWord, +q: LabWord, +r: LabWord) -> LabWord & LabWord:
  match fuel:
    case 0n: (q, r)
    case 1n+p:
      +shifted = or(shl(r, 1), shr(n, 63))
      +fits = negative(r) || Bool.not(less(shifted, d))
      div_steps(p, shl(n, 1), d, or(shl(q, 1), W{bit(fits), 0}), choose(fits, sub(shifted, d), shifted))

def quotient(pair: LabWord & LabWord) -> LabWord:
  match pair:
    case (q, r): q

def remainder(pair: LabWord & LabWord) -> LabWord:
  match pair:
    case (q, r): r

def udiv(+a: LabWord, +b: LabWord) -> LabWord:
  choose(is_zero(b), a, quotient(div_steps(64n, a, b, W{0, 0}, W{0, 0})))

def urem(+a: LabWord, +b: LabWord) -> LabWord:
  choose(is_zero(b), a, remainder(div_steps(64n, a, b, W{0, 0}, W{0, 0})))

def signed_guard(+a: LabWord, +b: LabWord) -> Bool:
  is_zero(b) || (equal(a, W{0, 2147483648}) && equal(b, W{4294967295, 4294967295}))

def sdiv(+a: LabWord, +b: LabWord) -> LabWord:
  +q = quotient(div_steps(64n, magnitude(a), magnitude(b), W{0, 0}, W{0, 0}))
  choose(signed_guard(a, b), a, choose(Bool.xor(negative(a), negative(b)), neg(q), q))

def srem(+a: LabWord, +b: LabWord) -> LabWord:
  +r = remainder(div_steps(64n, magnitude(a), magnitude(b), W{0, 0}, W{0, 0}))
  choose(signed_guard(a, b), a, choose(negative(a), neg(r), r))

def umin(+a: LabWord, +b: LabWord) -> LabWord:
  choose(less(b, a), b, a)

def umax(+a: LabWord, +b: LabWord) -> LabWord:
  choose(less(a, b), b, a)

def smin(+a: LabWord, +b: LabWord) -> LabWord:
  choose(signed_less(b, a), b, a)

def smax(+a: LabWord, +b: LabWord) -> LabWord:
  choose(signed_less(a, b), b, a)

def pop32(+v: U32) -> U32:
  +a = (v - ((v >> 1n : U32) .&. 1431655765 : U32) : U32)
  +b = ((a .&. 858993459 : U32) + ((a >> 2n : U32) .&. 858993459 : U32) : U32)
  +c = ((b + (b >> 4n : U32) : U32) .&. 252645135 : U32)
  ((c * 16843009 : U32) >> 24n : U32)

def clz32(+v: U32) -> U32:
  +a = (v .|. (v >> 1n : U32) : U32)
  +b = (a .|. (a >> 2n : U32) : U32)
  +c = (b .|. (b >> 4n : U32) : U32)
  +d = (c .|. (c >> 8n : U32) : U32)
  (32 - pop32((d .|. (d >> 16n : U32) : U32)) : U32)

def ctz32(+v: U32) -> U32:
  pop32(((v .&. (0 - v : U32) : U32) - 1 : U32))

def clz(a: LabWord) -> LabWord:
  W{lo, +hi} = a
  W{(clz32(hi) + bit(U32.is_eq(hi, 0)) * clz32(lo) : U32), 0}

def ctz(a: LabWord) -> LabWord:
  W{+lo, hi} = a
  W{(ctz32(lo) + bit(U32.is_eq(lo, 0)) * ctz32(hi) : U32), 0}

def popcount(a: LabWord) -> LabWord:
  W{lo, hi} = a
  W{(pop32(lo) + pop32(hi) : U32), 0}

def bswap32(+v: U32) -> U32:
  ((v << 24n : U32) .|. ((v .&. 65280 : U32) << 8n : U32) .|. ((v >> 8n : U32) .&. 65280 : U32) .|. (v >> 24n : U32) : U32)

def bswap(a: LabWord) -> LabWord:
  W{lo, hi} = a
  W{bswap32(hi), bswap32(lo)}

def narrow_mask(+w: U32) -> LabWord:
  shr(W{4294967295, 4294967295}, (64 - w : U32))

def sext(a: LabWord, +w: U32) -> LabWord:
  ashr(shl(a, (64 - w : U32)), (64 - w : U32))

def narrow_guard(+n: LabWord, +r: LabWord, +w: U32) -> Bool:
  is_zero(r) || (equal(n, shl(W{1, 0}, (w - 1 : U32))) && equal(r, narrow_mask(w)))

def narrow_sdiv(+n: LabWord, +r: LabWord, +w: U32) -> LabWord:
  choose(narrow_guard(n, r, w), n, sdiv(sext(n, w), sext(r, w)))

def narrow_srem(+n: LabWord, +r: LabWord, +w: U32) -> LabWord:
  choose(narrow_guard(n, r, w), n, srem(sext(n, w), sext(r, w)))

def narrow_rot(+n: LabWord, +s: U32, +w: U32) -> LabWord:
  or(shl(n, s), shr(n, (w - s : U32)))

def narrow_finish(signed: Bool, +v: LabWord, +w: U32) -> LabWord:
  match signed:
    case True{}: sext(v, w)
    case False{}: and(v, narrow_mask(w))

def udiv32_if(zero: Bool, +a: U32, +b: U32) -> U32:
  match zero:
    case True{}: a
    case False{}: (a / b : U32)

def udiv32(+a: U32, +b: U32) -> U32:
  udiv32_if(U32.is_eq(b, 0), a, b)

def urem32_if(zero: Bool, +a: U32, +b: U32) -> U32:
  match zero:
    case True{}: a
    case False{}: (a % b : U32)

def urem32(+a: U32, +b: U32) -> U32:
  urem32_if(U32.is_eq(b, 0), a, b)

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
        Op::UnsignedDiv => "udiv",
        Op::SignedDiv => "sdiv",
        Op::UnsignedRem => "urem",
        Op::SignedRem => "srem",
        Op::UnsignedMin => "umin",
        Op::UnsignedMax => "umax",
        Op::SignedMin => "smin",
        Op::SignedMax => "smax",
        Op::LeadingZeros => return format!("clz({x})"),
        Op::TrailingZeros => return format!("ctz({x})"),
        Op::PopCount => return format!("popcount({x})"),
        Op::ByteSwap => return format!("bswap({x})"),
    };
    if matches!(op, Op::Shl | Op::Shr | Op::SignedShr | Op::RotateLeft) {
        format!("{function}({x}, low({rhs}))")
    } else {
        format!("{function}({x}, {rhs})")
    }
}

/// The Bend expression for one operand source.
///
/// `saved` holds the accumulator binding that each slot copied, or None while the slot holds zero.
fn operand_value(operand: Operand, immediate: u64, saved: &[Option<String>; SLOTS]) -> String {
    match operand {
        Operand::Mixed => format!("xor(y, {})", literal(immediate)),
        Operand::Constant => literal(immediate),
        Operand::Input => "y".to_owned(),
        Operand::First => "x0".to_owned(),
        Operand::Saved(slot) => saved[slot].clone().unwrap_or_else(|| literal(0)),
    }
}

/// A 32-bit narrow operation that the native U32 type computes directly.
fn native_u32(op: Op) -> bool {
    matches!(
        op,
        Op::Add
            | Op::Sub
            | Op::Mul
            | Op::Xor
            | Op::And
            | Op::Or
            | Op::Shl
            | Op::Shr
            | Op::UnsignedDiv
            | Op::UnsignedRem
            | Op::UnsignedMin
            | Op::UnsignedMax
    )
}

/// The U32 expression for a native 32-bit narrow operation on the U32 operands `n` and `r`.
fn native_u32_operation(op: Op, n: &str, r: &str) -> String {
    match op {
        Op::Add => format!("({n} + {r} : U32)"),
        Op::Sub => format!("({n} - {r} : U32)"),
        Op::Mul => format!("({n} * {r} : U32)"),
        Op::Xor => format!("({n} .^. {r} : U32)"),
        Op::And => format!("({n} .&. {r} : U32)"),
        Op::Or => format!("({n} .|. {r} : U32)"),
        Op::Shl => format!("({n} << U32.to_nat(({r} .&. 31 : U32)) : U32)"),
        Op::Shr => format!("({n} >> U32.to_nat(({r} .&. 31 : U32)) : U32)"),
        Op::UnsignedDiv => format!("udiv32({n}, {r})"),
        Op::UnsignedRem => format!("urem32({n}, {r})"),
        Op::UnsignedMin => format!("U32.min({n}, {r})"),
        Op::UnsignedMax => format!("U32.max({n}, {r})"),
        _ => unreachable!("{op:?} has no native U32 form"),
    }
}

/// The word expression for a narrow operation on the masked words `n` and `r`.
fn narrow_operation(op: Op, bits: u32, n: &str, r: &str) -> String {
    let shift = format!("(low({r}) .&. {} : U32)", bits - 1);
    match op {
        Op::Shl => format!("shl({n}, {shift})"),
        Op::Shr => format!("shr({n}, {shift})"),
        Op::SignedShr => format!("ashr(sext({n}, {bits}), {shift})"),
        Op::RotateLeft => format!("narrow_rot({n}, {shift}, {bits})"),
        Op::SignedDiv => format!("narrow_sdiv({n}, {r}, {bits})"),
        Op::SignedRem => format!("narrow_srem({n}, {r}, {bits})"),
        Op::SignedMin => format!("smin(sext({n}, {bits}), sext({r}, {bits}))"),
        Op::SignedMax => format!("smax(sext({n}, {bits}), sext({r}, {bits}))"),
        Op::LeadingZeros => format!("sub(clz({n}), {})", literal(u64::from(64 - bits))),
        Op::TrailingZeros => format!("ctz(or({n}, {}))", literal(1 << bits)),
        Op::ByteSwap => format!("shr(bswap({n}), {})", 64 - bits),
        _ => operation(op, n, r),
    }
}

/// Emit a total Bend program with two unsigned 32-bit limbs per model word.
/// Buffer calls use distinct input and result records with explicit affine word bindings.
pub fn source(case: &Case) -> String {
    case.validate().expect("Bend source needs a valid case");
    let observed = case.observes_every_step();
    let mut source = RUNTIME.to_owned();
    if observed {
        source.push_str(OBSERVED_RUNTIME);
    }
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
        if let Step::Loop {
            op,
            immediate,
            operand,
            ..
        } = *step
        {
            if operand.is_mixed() {
                let rhs = format!("xor(xor(y, {}), W{{i, 0}})", literal(immediate));
                writeln!(source, "def loop_{index}(fuel: Nat, +x: LabWord, +y: LabWord, +i: U32) -> LabWord:\n  match fuel:\n    case 0n: x\n    case 1n+p:\n      loop_{index}(p, {}, y, (i + 1 : U32))\n", operation(op, "x", &rhs)).unwrap();
            } else {
                // The loop receives the operand value, so it reads no slot or input itself.
                writeln!(source, "def loop_{index}(fuel: Nat, +x: LabWord, +v: LabWord, +i: U32) -> LabWord:\n  match fuel:\n    case 0n: x\n    case 1n+p:\n      loop_{index}(p, {}, v, (i + 1 : U32))\n", operation(op, "x", "xor(v, W{i, 0})")).unwrap();
            }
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
    if observed {
        source.push_str("  +h0 = {W{0, 0} : LabWord}\n");
    }
    let mut outputs = case.buffers.as_ref().map_or_else(Vec::new, |buffers| {
        vec!["W{0, 0}".to_owned(); buffers.output_len]
    });
    let mut saved: [Option<String>; SLOTS] = Default::default();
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
            Step::Save { slot } => {
                saved[slot] = Some(x.clone());
                x.clone()
            }
            Step::Scalar {
                op,
                immediate,
                operand,
                ..
            } => operation(op, &x, &operand_value(operand, immediate, &saved)),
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
                let pivot = format!("xor(y, {})", literal(pivot));
                let compare = match condition {
                    Condition::Equal if mask != u64::MAX => {
                        let mask = literal(mask);
                        format!("equal(and({x}, {mask}), and({pivot}, {mask}))")
                    }
                    Condition::Equal => format!("equal({x}, {pivot})"),
                    Condition::UnsignedLess => format!("less({x}, {pivot})"),
                    Condition::SignedLess => format!("signed_less({x}, {pivot})"),
                };
                let rhs = operand_value(operand, immediate, &saved);
                format!(
                    "choose({compare}, {}, {})",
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
            Step::Loop {
                limit,
                immediate,
                operand,
                ..
            } => {
                let carried = if operand.is_mixed() {
                    "y".to_owned()
                } else {
                    operand_value(operand, immediate, &saved)
                };
                format!(
                    "loop_{index}(U32.to_nat(mod_small(y, {})), {x}, {carried}, 0)",
                    u64::from(limit) + 1
                )
            }
            Step::Narrow {
                bits,
                signed,
                op,
                immediate,
                operand,
            } => {
                let (n, r) = (format!("n{index}"), format!("r{index}"));
                let rhs = operand_value(operand, immediate, &saved);
                let signed = if signed { "True{}" } else { "False{}" };
                if bits == 32 && native_u32(op) {
                    writeln!(source, "  +{n} = low({x})\n  +{r} = low({rhs})").unwrap();
                    format!(
                        "narrow_finish({signed}, W{{{}, 0}}, 32)",
                        native_u32_operation(op, &n, &r)
                    )
                } else {
                    writeln!(
                        source,
                        "  +{n} = and({x}, narrow_mask({bits}))\n  +{r} = and({rhs}, narrow_mask({bits}))"
                    )
                    .unwrap();
                    format!(
                        "narrow_finish({signed}, {}, {bits})",
                        narrow_operation(op, bits, &n, &r)
                    )
                }
            }
        };
        writeln!(source, "  +x{} = {value}", index + 1).unwrap();
        if observed {
            writeln!(
                source,
                "  +h{} = xor(rot(h{index}, 7), x{})",
                index + 1,
                index + 1
            )
            .unwrap();
        }
    }
    let steps = case.steps.len();
    let result = if observed {
        format!("xor(h{steps}, rot(y, 17))")
    } else {
        format!("xor(x{steps}, rot(y, 17))")
    };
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
