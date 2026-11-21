//! Lean sources for concrete kernel and compiler comparisons.
use crate::{
    case::Case,
    evaluator::{Condition, Operand, SLOTS, Step},
    integer::Op,
};
use std::fmt::Write;

pub const TOOLCHAIN: &str = "leanprover/lean4:v4.33.1";
pub const LIMITATION: &str =
    "Kernel agreement on concrete inputs does not verify the Lean compiler.";

fn operation(op: Op, x: &str, rhs: &str) -> String {
    match op {
        Op::Add => format!("({x} + {rhs})"),
        Op::Sub => format!("({x} - {rhs})"),
        Op::Mul => format!("({x} * {rhs})"),
        Op::Xor => format!("({x} ^^^ {rhs})"),
        Op::And => format!("({x} &&& {rhs})"),
        Op::Or => format!("({x} ||| {rhs})"),
        Op::Shl => format!("({x} <<< ({rhs} &&& 63))"),
        Op::Shr => format!("({x} >>> ({rhs} &&& 63))"),
        Op::SignedShr => format!("signedShift {x} {rhs}"),
        Op::RotateLeft => format!("rotateLeft {x} {rhs}"),
        Op::UnsignedDiv => format!("unsignedDiv {x} {rhs}"),
        Op::UnsignedRem => format!("unsignedRem {x} {rhs}"),
        Op::SignedDiv => format!("signedDiv {x} {rhs}"),
        Op::SignedRem => format!("signedRem {x} {rhs}"),
        Op::UnsignedMin => format!("(min {x} {rhs})"),
        Op::UnsignedMax => format!("(max {x} {rhs})"),
        Op::SignedMin => format!("signedMin {x} {rhs}"),
        Op::SignedMax => format!("signedMax {x} {rhs}"),
        Op::LeadingZeros => format!("leadingZeros64 {x}"),
        Op::TrailingZeros => format!("trailingZeros64 {x}"),
        Op::PopCount => format!("popCount64 {x}"),
        Op::ByteSwap => format!("byteSwap64 {x}"),
    }
}

/// The Lean expression for one operand source.
///
/// `saved` holds the slots that a Save step wrote. A slot that no Save step wrote holds zero.
fn operand_value(operand: Operand, immediate: u64, saved: &[bool; SLOTS]) -> String {
    match operand {
        Operand::Mixed => format!("(y ^^^ {immediate})"),
        Operand::Constant => format!("({immediate} : UInt64)"),
        Operand::Input => "y".to_owned(),
        Operand::First => "a".to_owned(),
        Operand::Saved(slot) if saved[slot] => format!("s{slot}"),
        Operand::Saved(_) => "(0 : UInt64)".to_owned(),
    }
}

/// The Lean expression for one narrow step, computed in the native fixed-width types.
///
/// The result is a UInt64 with the low `bits` bits sign-extended or zero-extended.
fn narrow(op: Op, bits: u32, signed: bool, rhs: &str) -> String {
    let (unsigned_type, signed_type) = match bits {
        8 => ("UInt8", "Int8"),
        16 => ("UInt16", "Int16"),
        32 => ("UInt32", "Int32"),
        _ => unreachable!("a narrow step has 8, 16, or 32 bits"),
    };
    let to_unsigned = format!("to{unsigned_type}");
    let to_signed = format!("to{signed_type}");
    let shift = bits - 1;
    let minimum = 1_u64 << (bits - 1);
    let all_ones = (1_u64 << bits) - 1;
    let value = match op {
        Op::Add => "n + r".to_owned(),
        Op::Sub => "n - r".to_owned(),
        Op::Mul => "n * r".to_owned(),
        Op::Xor => "n ^^^ r".to_owned(),
        Op::And => "n &&& r".to_owned(),
        Op::Or => "n ||| r".to_owned(),
        Op::Shl => format!("n <<< (r &&& {shift})"),
        Op::Shr => format!("n >>> (r &&& {shift})"),
        Op::SignedShr => format!("(n.{to_signed} >>> (r &&& {shift}).{to_signed}).{to_unsigned}"),
        Op::RotateLeft => format!(
            "let s := r &&& {shift}; if s == 0 then n else (n <<< s) ||| (n >>> ({bits} - s))"
        ),
        Op::UnsignedDiv => "if r == 0 then n else n / r".to_owned(),
        Op::UnsignedRem => "if r == 0 then n else n % r".to_owned(),
        Op::SignedDiv => format!(
            "if r == 0 || (n == {minimum} && r == {all_ones}) then n else (n.{to_signed} / r.{to_signed}).{to_unsigned}"
        ),
        Op::SignedRem => format!(
            "if r == 0 || (n == {minimum} && r == {all_ones}) then n else (n.{to_signed} % r.{to_signed}).{to_unsigned}"
        ),
        Op::UnsignedMin => "min n r".to_owned(),
        Op::UnsignedMax => "max n r".to_owned(),
        Op::SignedMin => format!("if r.{to_signed} < n.{to_signed} then r else n"),
        Op::SignedMax => format!("if n.{to_signed} < r.{to_signed} then r else n"),
        Op::LeadingZeros => {
            format!("(leadingZeros64 n.toUInt64 - {}).{to_unsigned}", 64 - bits)
        }
        Op::TrailingZeros => {
            format!(
                "(trailingZeros64 (n.toUInt64 ||| {})).{to_unsigned}",
                1_u64 << bits
            )
        }
        Op::PopCount => format!("(popCount64 n.toUInt64).{to_unsigned}"),
        Op::ByteSwap => format!("(byteSwap64 n.toUInt64 >>> {}).{to_unsigned}", 64 - bits),
    };
    let operands = if op.is_unary() {
        format!("let n := x.{to_unsigned}")
    } else {
        format!("let n := x.{to_unsigned}; let r := {rhs}.{to_unsigned}")
    };
    let extend = if signed {
        format!(".{to_signed}.toInt64.toUInt64")
    } else {
        ".toUInt64".to_owned()
    };
    format!("(({operands}; {value}) : {unsigned_type}){extend}")
}

/// Helpers that only case schema 2 probes call.
///
/// Every division keeps the dividend for a zero divisor and for the overflowing signed quotient.
const OBSERVED_HELPERS: &str = r#"
def popCount64 (a : UInt64) : UInt64 :=
  let a := a - ((a >>> 1) &&& (0x5555555555555555 : UInt64))
  let a := (a &&& (0x3333333333333333 : UInt64)) + ((a >>> 2) &&& (0x3333333333333333 : UInt64))
  let a := (a + (a >>> 4)) &&& (0x0f0f0f0f0f0f0f0f : UInt64)
  (a * (0x0101010101010101 : UInt64)) >>> 56

def leadingZeros64 (a : UInt64) : UInt64 :=
  let a := a ||| (a >>> 1)
  let a := a ||| (a >>> 2)
  let a := a ||| (a >>> 4)
  let a := a ||| (a >>> 8)
  let a := a ||| (a >>> 16)
  let a := a ||| (a >>> 32)
  64 - popCount64 a

def trailingZeros64 (a : UInt64) : UInt64 :=
  popCount64 ((a &&& (0 - a)) - 1)

def byteSwap64 (a : UInt64) : UInt64 :=
  let a := ((a &&& (0x00ff00ff00ff00ff : UInt64)) <<< 8) ||| ((a >>> 8) &&& (0x00ff00ff00ff00ff : UInt64))
  let a := ((a &&& (0x0000ffff0000ffff : UInt64)) <<< 16) ||| ((a >>> 16) &&& (0x0000ffff0000ffff : UInt64))
  (a <<< 32) ||| (a >>> 32)

def unsignedDiv (a b : UInt64) : UInt64 :=
  if b == 0 then a else a / b

def unsignedRem (a b : UInt64) : UInt64 :=
  if b == 0 then a else a % b

def signedGuard (a b : UInt64) : Bool :=
  b == 0 || (a == 9223372036854775808 && b == 18446744073709551615)

def signedDiv (a b : UInt64) : UInt64 :=
  if signedGuard a b then a else (a.toInt64 / b.toInt64).toUInt64

def signedRem (a b : UInt64) : UInt64 :=
  if signedGuard a b then a else (a.toInt64 % b.toInt64).toUInt64

def signedMin (a b : UInt64) : UInt64 :=
  if b.toInt64 < a.toInt64 then b else a

def signedMax (a b : UInt64) : UInt64 :=
  if a.toInt64 < b.toInt64 then b else a
"#;

/// The operand that the emitted expression of one step reads.
///
/// A unary operation does not emit its operand, so a slot that only unary operations read stays unbound.
fn emitted_operand(step: &Step) -> Option<Operand> {
    match *step {
        Step::Scalar { op, operand, .. }
        | Step::Loop { op, operand, .. }
        | Step::Narrow { op, operand, .. }
            if !op.is_unary() =>
        {
            Some(operand)
        }
        Step::Branch {
            then_op,
            else_op,
            operand,
            ..
        } if !(then_op.is_unary() && else_op.is_unary()) => Some(operand),
        _ => None,
    }
}

/// Emit a total UInt64 probe with functional buffer state when present.
pub fn probe(case: &Case) -> String {
    case.validate().expect("Lean source needs a valid case");
    let observed = case.observes_every_step();
    // A load discards the scalar state. Do not emit unused let bindings.
    // Case schema 2 folds every step into the checksum, so every step stays live.
    let mut live_steps = [false; crate::case::MAX_STEPS];
    let mut needs_x = true;
    let mut needs_input = false;
    for (index, step) in case.steps.iter().enumerate().rev() {
        match step {
            Step::Store { .. } => {
                live_steps[index] = true;
                needs_x = true;
            }
            Step::Load { .. } => {
                live_steps[index] = needs_x || observed;
                needs_input |= needs_x || observed;
                needs_x = observed;
            }
            _ => live_steps[index] = needs_x,
        }
    }
    // A Save step binds its slot only when a later step reads that value.
    let mut read_saves = [false; crate::case::MAX_STEPS];
    let mut pending: [Option<usize>; SLOTS] = [None; SLOTS];
    for (index, step) in case.steps.iter().enumerate() {
        if let Step::Save { slot } = *step {
            pending[slot] = Some(index);
        } else if let Some(Operand::Saved(slot)) = emitted_operand(step) {
            if let Some(save) = pending[slot] {
                read_saves[save] = true;
            }
        }
    }
    let mut source = String::from(
        r#"import Std
set_option maxRecDepth 100000
set_option maxHeartbeats 4000000

def signedLess (a b : UInt64) : Bool :=
  decide ((a ^^^ 9223372036854775808) < (b ^^^ 9223372036854775808))

def signedShift (a b : UInt64) : UInt64 :=
  let n := b &&& 63
  if n == 0 then a
  else if a &&& 9223372036854775808 == 0 then a >>> n
  else (a >>> n) ||| (18446744073709551615 <<< (64 - n))

def rotateLeft (a b : UInt64) : UInt64 :=
  let n := b &&& 63
  (a <<< n) ||| (a >>> ((64 - n) &&& 63))
"#,
    );
    if observed {
        source.push_str(OBSERVED_HELPERS);
    }
    if let Some(buffers) = &case.buffers {
        let a = if needs_x { "a" } else { "_a" };
        let input = if needs_input { "input" } else { "_input" };
        writeln!(source, "@[noinline] def probe ({a} y : UInt64) ({input} : Array UInt64) : UInt64 × Array UInt64 :=").unwrap();
        writeln!(
            source,
            "  let output : Array UInt64 := Array.replicate {} 0",
            buffers.output_len
        )
        .unwrap();
    } else {
        source.push_str("@[noinline] def probe (a y : UInt64) : UInt64 :=\n");
    }
    if needs_x {
        source.push_str("  let x := a\n");
    }
    if observed {
        source.push_str("  let h : UInt64 := 0\n");
    }
    let mut saved = [false; SLOTS];
    for (index, step) in case.steps.iter().enumerate() {
        if !live_steps[index] {
            continue;
        }
        let expression = match *step {
            Step::Load { index } => Some(format!("input.getD {index} 0")),
            Step::Store { index } => {
                writeln!(source, "  let output := output.set! {index} x").unwrap();
                None
            }
            Step::Save { slot } => {
                saved[slot] = true;
                if read_saves[index] {
                    writeln!(source, "  let s{slot} := x").unwrap();
                }
                None
            }
            Step::Scalar {
                op,
                immediate,
                operand,
                ..
            } => Some(operation(
                op,
                "x",
                &operand_value(operand, immediate, &saved),
            )),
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
                let pivot = format!("(y ^^^ {pivot})");
                let condition = match condition {
                    Condition::Equal if mask != u64::MAX => {
                        format!("(x &&& ({mask} : UInt64)) == ({pivot} &&& ({mask} : UInt64))")
                    }
                    Condition::Equal => format!("x == {pivot}"),
                    Condition::UnsignedLess => format!("x < {pivot}"),
                    Condition::SignedLess => format!("signedLess x {pivot}"),
                };
                Some(format!(
                    "if {condition} then {} else {}",
                    operation(then_op, "x", &rhs),
                    operation(else_op, "x", &rhs)
                ))
            }
            Step::Switch {
                ref cases,
                default: (op, immediate),
            } => {
                let mut value = operation(op, "x", &format!("(y ^^^ {immediate})"));
                for &(label, op, immediate) in cases.iter().rev() {
                    value = format!(
                        "if x == {label} then {} else {value}",
                        operation(op, "x", &format!("(y ^^^ {immediate})"))
                    );
                }
                Some(value)
            }
            Step::Loop {
                limit,
                op,
                immediate,
                operand,
            } => {
                let rhs = if operand.is_mixed() {
                    format!("(y ^^^ {immediate} ^^^ UInt64.ofNat i)")
                } else {
                    format!(
                        "({} ^^^ UInt64.ofNat i)",
                        operand_value(operand, immediate, &saved)
                    )
                };
                let index = if op.is_unary() { "_i" } else { "i" };
                Some(format!(
                    "Nat.fold (y % {}).toNat (fun {index} _ x => {}) x",
                    u64::from(limit) + 1,
                    operation(op, "x", &rhs)
                ))
            }
            Step::Narrow {
                bits,
                signed,
                op,
                immediate,
                operand,
            } => Some(narrow(
                op,
                bits,
                signed,
                &operand_value(operand, immediate, &saved),
            )),
        };
        if let Some(expression) = expression {
            writeln!(source, "  let x := {expression}").unwrap();
        }
        if observed {
            source.push_str("  let h := rotateLeft h 7 ^^^ x\n");
        }
    }
    let observation = if observed { "h" } else { "x" };
    if case.buffers.is_some() {
        writeln!(source, "  ({observation} ^^^ rotateLeft y 17, output)\n").unwrap();
        source.push_str("def caseWords (a y : UInt64) (input : Array UInt64) : List UInt64 :=\n  let result := probe a y input\n  result.1 :: result.2.toList\n\n");
    } else {
        writeln!(source, "  {observation} ^^^ rotateLeft y 17\n").unwrap();
    }
    source
}

fn input_array(case: &Case) -> String {
    let mut source = String::from("#[");
    for (index, value) in case
        .buffers
        .as_ref()
        .expect("buffer source needs buffers")
        .input
        .iter()
        .enumerate()
    {
        if index > 0 {
            source.push_str(", ");
        }
        write!(source, "{value}").unwrap();
    }
    source.push(']');
    source
}

/// Emit one concrete result list in the model's return-then-output order.
pub fn concrete_output(case: &Case, index: usize) -> String {
    let [a, b] = case.inputs[index];
    if case.buffers.is_some() {
        format!("caseWords {a} {b} {}", input_array(case))
    } else {
        format!("[probe {a} {b}]")
    }
}

/// Emit the same probe and an interpreter/native entry point.
pub fn source(case: &Case) -> String {
    let mut source = probe(case);
    source.push_str("def main : IO Unit := do\n");
    if case.buffers.is_some() {
        writeln!(
            source,
            "  let input : Array UInt64 := {}",
            input_array(case)
        )
        .unwrap();
    }
    for [a, b] in &case.inputs {
        if case.buffers.is_some() {
            writeln!(
                source,
                "  for word in caseWords {a} {b} input do\n    IO.println word.toNat"
            )
            .unwrap();
        } else {
            writeln!(source, "  IO.println (probe {a} {b}).toNat").unwrap();
        }
    }
    source
}

/// Emit ordinary kernel theorems without native_decide.
pub fn theorems(case: &Case, indexes: impl IntoIterator<Item = usize>) -> String {
    let mut source = probe(case);
    let expected = case.expected();
    for index in indexes {
        let [a, b] = case.inputs[index];
        if case.buffers.is_some() {
            let start = index * case.output_stride();
            let words = &expected[start..start + case.output_stride()];
            writeln!(
                source,
                "theorem input_{index} : {} = {words:?} := by decide",
                concrete_output(case, index)
            )
            .unwrap();
        } else {
            writeln!(
                source,
                "theorem input_{index} : probe {a} {b} = {} := by decide",
                expected[index]
            )
            .unwrap();
        }
    }
    source
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case::{Buffers, OBSERVED_SCHEMA, SCHEMA, generate, generate_observed};

    /// Schema 2 cases that reach every operation at every width and every operand kind.
    fn observed_corpus() -> Vec<Case> {
        let inputs = vec![
            [0, 0],
            [1, u64::MAX],
            [u64::MAX, 1],
            [1 << 63, u64::MAX],
            [0x80, 0xFF],
            [0x8000_0000, 0xFFFF_FFFF],
            [0x1234_5678_9ABC_DEF0, 63],
        ];
        let case = |inputs: Vec<[u64; 2]>, steps: Vec<Step>| Case {
            schema: OBSERVED_SCHEMA,
            seed: 2,
            inputs,
            steps,
            buffers: None,
            contract: None,
        };
        let narrow = |bits, signed, op, immediate, operand| Step::Narrow {
            bits,
            signed,
            op,
            immediate,
            operand,
        };
        let scalar = |op, immediate, operand| Step::Scalar {
            op,
            immediate,
            operand,
            wide: false,
        };
        let mut cases = Vec::new();
        for op in Op::ALL {
            cases.push(case(
                inputs.clone(),
                vec![
                    Step::Save { slot: 0 },
                    scalar(op, 0xFFFF_FFFF_FFFF_FF80, Operand::Constant),
                    scalar(op, 0, Operand::First),
                    scalar(op, 0, Operand::Saved(0)),
                    scalar(op, 0, Operand::Input),
                    narrow(8, true, op, u64::MAX, Operand::Mixed),
                    narrow(16, false, op, 0x8000, Operand::Constant),
                    narrow(32, true, op, 0, Operand::Input),
                    narrow(8, false, op, 0, Operand::Saved(0)),
                    narrow(16, true, op, 0, Operand::First),
                    narrow(32, false, op, 0xFFFF_FFFF, Operand::Constant),
                    Step::Loop {
                        limit: 5,
                        op,
                        immediate: 3,
                        operand: Operand::Saved(1),
                    },
                    Step::Branch {
                        condition: Condition::Equal,
                        pivot: 0,
                        then_op: op,
                        else_op: Op::Add,
                        immediate: 0x7F,
                        operand: Operand::Constant,
                        mask: 0xFF,
                        select: false,
                    },
                ],
            ));
        }
        // The overflowing signed quotient at each width must keep the dividend.
        for op in [Op::SignedDiv, Op::SignedRem] {
            for bits in [8, 16, 32] {
                let minimum = 1_u64 << (bits - 1);
                cases.push(case(
                    vec![[minimum, 0], [minimum | 0xFFFF_FFFF_0000_0000, 0], [0, 0]],
                    vec![narrow(bits, true, op, u64::MAX, Operand::Constant)],
                ));
            }
            cases.push(case(
                vec![[1 << 63, 0], [0, 0]],
                vec![scalar(op, u64::MAX, Operand::Constant)],
            ));
        }
        cases.extend([generate_observed(7, 24), generate_observed(8, 48)]);
        cases
    }

    #[test]
    #[ignore = "Needs the local Lean 4.33.1 toolchain and a C compiler"]
    fn real_modes_and_emitter_fault() {
        use crate::{
            process::{ProcessStatus, run_command},
            source_backend::parse_values,
        };
        use std::{fs, process::Command, time::Duration};
        let root = tempfile::tempdir().unwrap();
        let timeout = Duration::from_secs(120);
        let invoke = |tool: &str, arguments: &[&str]| {
            let mut command = Command::new(tool);
            command
                .current_dir(root.path())
                .env("ELAN_TOOLCHAIN", TOOLCHAIN)
                .args(arguments);
            run_command(&mut command, timeout).unwrap()
        };
        fs::write(root.path().join("lean-toolchain"), TOOLCHAIN).unwrap();
        let mut cases = vec![generate(0, 3), generate(45, 8), generate(u64::MAX, 3)];
        cases.extend(observed_corpus());
        let inputs: Vec<_> = [0, 1, u64::MAX, 1 << 63]
            .into_iter()
            .flat_map(|a| [0, 63, 64, 127, u64::MAX].into_iter().map(move |b| [a, b]))
            .collect();
        for op in [
            Op::Add,
            Op::Sub,
            Op::Mul,
            Op::Xor,
            Op::And,
            Op::Or,
            Op::Shl,
            Op::Shr,
            Op::SignedShr,
            Op::RotateLeft,
        ] {
            cases.push(Case {
                buffers: None,
                contract: None,
                schema: SCHEMA,
                seed: 45,
                inputs: inputs.clone(),
                steps: vec![Step::scalar(op, 0)],
            });
            cases.push(Case {
                buffers: None,
                contract: None,
                schema: SCHEMA,
                seed: 45,
                inputs: inputs.clone(),
                steps: vec![Step::repeat(32, op, 63)],
            });
        }
        for condition in [
            Condition::Equal,
            Condition::UnsignedLess,
            Condition::SignedLess,
        ] {
            cases.push(Case {
                buffers: None,
                contract: None,
                schema: SCHEMA,
                seed: 45,
                inputs: inputs.clone(),
                steps: vec![Step::branch(condition, 1 << 63, Op::Add, Op::SignedShr, 0)],
            });
        }
        // These shapes follow Xoranth's "Switch lowering in GCC" examples.
        let switch_shapes = [
            Vec::new(),
            vec![0, 1, 2, 3, 4],
            vec![97, 98, 99, 100, 101],
            vec![0, 7, 14, 21, 34],
            vec![0, 8, 16, 24, 40],
            vec![1, 2, 3, 4, 5, 100],
            vec![
                0, 1, 2, 3, 21, 22, 23, 24, 42, 43, 44, 45, 63, 64, 65, 66, 84, 85, 86, 87,
            ],
            vec![0, 2, 4, 5, 8, 9, 17, 19, 21],
            vec![u64::MAX - 1, u64::MAX, 1 << 63, (1 << 63) + 1, 1 << 32],
            (0..32).collect(),
        ];
        let switch_ops = [
            Op::Add,
            Op::Sub,
            Op::Mul,
            Op::Xor,
            Op::And,
            Op::Or,
            Op::Shl,
            Op::Shr,
            Op::SignedShr,
            Op::RotateLeft,
        ];
        for labels in switch_shapes {
            let mut selectors = vec![0, u64::MAX];
            for label in &labels {
                selectors.extend([label.wrapping_sub(1), *label, label.wrapping_add(1)]);
            }
            selectors.sort_unstable();
            selectors.dedup();
            let switch = Step::Switch {
                cases: labels
                    .iter()
                    .enumerate()
                    .map(|(index, &label)| {
                        (
                            label,
                            switch_ops[index % switch_ops.len()],
                            u64::MAX.wrapping_sub(index as u64),
                        )
                    })
                    .collect(),
                default: (Op::RotateLeft, 63),
            };
            let switch_case = Case {
                buffers: None,
                contract: None,
                schema: SCHEMA,
                seed: 48,
                inputs: selectors
                    .into_iter()
                    .enumerate()
                    .map(|(index, x)| [x, [0, 63, 64, u64::MAX][index % 4]])
                    .collect(),
                steps: vec![switch.clone()],
            };
            cases.push(switch_case.clone());
            cases.push(Case {
                buffers: Some(Buffers {
                    input: vec![u64::MAX, 1 << 63],
                    output_len: 3,
                }),
                steps: vec![
                    Step::Store { index: 0 },
                    switch.clone(),
                    Step::Store { index: 1 },
                    Step::Load { index: 1 },
                    switch,
                    Step::Store { index: 0 },
                ],
                ..switch_case
            });
        }
        let buffer_case = Case {
            schema: SCHEMA,
            seed: 45,
            contract: None,
            inputs: inputs.clone(),
            buffers: Some(Buffers {
                input: (0..16)
                    .map(|index| if index == 15 { 1 << 63 } else { index as u64 })
                    .collect(),
                output_len: 16,
            }),
            steps: vec![
                Step::Store { index: 0 },
                Step::Load { index: 0 },
                Step::Store { index: 15 },
                Step::scalar(Op::Add, u64::MAX),
                Step::Store { index: 15 },
                Step::Load { index: 15 },
                Step::repeat(32, Op::SignedShr, 63),
                Step::branch(Condition::SignedLess, 1 << 63, Op::RotateLeft, Op::Sub, 63),
                Step::Store { index: 7 },
            ],
        };
        cases.push(buffer_case);
        cases.push(Case {
            schema: SCHEMA,
            seed: 45,
            contract: None,
            inputs: inputs.clone(),
            buffers: Some(Buffers {
                input: Vec::new(),
                output_len: 0,
            }),
            steps: Vec::new(),
        });
        cases.push(Case {
            schema: SCHEMA,
            seed: 45,
            contract: None,
            inputs: inputs.clone(),
            buffers: Some(Buffers {
                input: vec![u64::MAX, 1 << 63],
                output_len: 2,
            }),
            steps: vec![
                Step::scalar(Op::Mul, 17),
                Step::Load { index: 0 },
                Step::scalar(Op::Add, 1),
                Step::Load { index: 1 },
                Step::Store { index: 0 },
            ],
        });
        let output_fault_case = Case {
            schema: SCHEMA,
            seed: 45,
            contract: None,
            inputs: vec![[7, 3], [0, 0]],
            buffers: Some(Buffers {
                input: Vec::new(),
                output_len: 3,
            }),
            steps: vec![Step::Store { index: 0 }],
        };
        cases.push(output_fault_case.clone());
        for (case_index, case) in cases.iter().enumerate() {
            let expected = case.expected();
            fs::write(
                root.path().join("Kernel.lean"),
                theorems(case, 0..case.inputs.len()),
            )
            .unwrap();
            fs::write(root.path().join("case.lean"), source(case)).unwrap();
            let kernel = invoke("lean", &["Kernel.lean"]);
            assert_eq!(
                kernel.status,
                ProcessStatus::Success,
                "kernel case {case_index}: {kernel:?}"
            );
            let interpreter = invoke("lean", &["--run", "case.lean"]);
            assert_eq!(
                interpreter.status,
                ProcessStatus::Success,
                "interpreter case {case_index}: {interpreter:?}"
            );
            assert_eq!(
                parse_values(&interpreter.stdout, expected.len()).unwrap(),
                expected,
                "interpreter case {case_index}"
            );
            let c = invoke("lean", &["-c", "case.c", "case.lean"]);
            assert_eq!(
                c.status,
                ProcessStatus::Success,
                "C output case {case_index}: {c:?}"
            );
            for level in ["-O0", "-O2"] {
                let compile = invoke("leanc", &[level, "case.c", "-o", "native"]);
                assert_eq!(
                    compile.status,
                    ProcessStatus::Success,
                    "native {level} case {case_index}: {compile:?}"
                );
                let native = invoke(root.path().join("native").to_str().unwrap(), &[]);
                assert_eq!(
                    native.status,
                    ProcessStatus::Success,
                    "native {level} case {case_index}: {native:?}"
                );
                assert_eq!(
                    parse_values(&native.stdout, expected.len()).unwrap(),
                    expected,
                    "native {level} case {case_index}"
                );
            }
        }
        let fault_case = Case {
            buffers: None,
            contract: None,
            schema: SCHEMA,
            seed: 45,
            inputs: vec![[u64::MAX, 63]],
            steps: vec![Step::scalar(Op::Shl, 0)],
        };
        let fault = theorems(&fault_case, [0])
            .replace("(x <<< ((y ^^^ 0) &&& 63))", "(x >>> ((y ^^^ 0) &&& 63))");
        fs::write(root.path().join("Fault.lean"), fault).unwrap();
        let rejected = invoke("lean", &["Fault.lean"]);
        assert_eq!(
            rejected.status,
            ProcessStatus::Failure,
            "The kernel must reject the emitter fault: {rejected:?}"
        );
        assert!(
            rejected.stdout.contains("decide") || rejected.stderr.contains("decide"),
            "{rejected:?}"
        );
        let fault = theorems(&output_fault_case, 0..output_fault_case.inputs.len())
            .replace("output.set! 0 x", "output.set! 0 y");
        fs::write(root.path().join("OutputFault.lean"), fault).unwrap();
        let rejected = invoke("lean", &["OutputFault.lean"]);
        assert_eq!(
            rejected.status,
            ProcessStatus::Failure,
            "The kernel must reject an output-only fault: {rejected:?}"
        );
        let fault = source(&output_fault_case).replace("output.set! 0 x", "output.set! 0 y");
        fs::write(root.path().join("OutputFault.lean"), fault).unwrap();
        let interpreter = invoke("lean", &["--run", "OutputFault.lean"]);
        assert_eq!(
            interpreter.status,
            ProcessStatus::Success,
            "{interpreter:?}"
        );
        let values =
            parse_values(&interpreter.stdout, output_fault_case.output_word_count()).unwrap();
        let expected = output_fault_case.expected();
        assert_eq!(
            values[0], expected[0],
            "The return value must not hide the output-only fault"
        );
        assert_ne!(
            values[1], expected[1],
            "The changed output word must be observable"
        );
    }
}
