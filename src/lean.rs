//! Lean sources for concrete kernel and compiler comparisons.
use crate::{
    case::Case,
    evaluator::{Condition, Step},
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
    }
}

/// Emit a total UInt64 probe with functional buffer state when present.
pub fn probe(case: &Case) -> String {
    case.validate().expect("Lean source needs a valid case");
    // A load discards the scalar state. Do not emit unused let bindings.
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
                live_steps[index] = needs_x;
                needs_input |= needs_x;
                needs_x = false;
            }
            _ => live_steps[index] = needs_x,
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
    for (index, step) in case.steps.iter().enumerate() {
        if !live_steps[index] {
            continue;
        }
        let expression = match *step {
            Step::Load { index } => format!("input.getD {index} 0"),
            Step::Store { index } => {
                writeln!(source, "  let output := output.set! {index} x").unwrap();
                continue;
            }
            Step::Scalar { op, immediate } => operation(op, "x", &format!("(y ^^^ {immediate})")),
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
            } => {
                let rhs = format!("(y ^^^ {immediate})");
                let pivot = format!("(y ^^^ {pivot})");
                let condition = match condition {
                    Condition::Equal => format!("x == {pivot}"),
                    Condition::UnsignedLess => format!("x < {pivot}"),
                    Condition::SignedLess => format!("signedLess x {pivot}"),
                };
                format!(
                    "if {condition} then {} else {}",
                    operation(then_op, "x", &rhs),
                    operation(else_op, "x", &rhs)
                )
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
                value
            }
            Step::Loop {
                limit,
                op,
                immediate,
            } => format!(
                "Nat.fold (y % {}).toNat (fun i _ x => {}) x",
                u64::from(limit) + 1,
                operation(op, "x", &format!("(y ^^^ {immediate} ^^^ UInt64.ofNat i)"))
            ),
        };
        writeln!(source, "  let x := {expression}").unwrap();
    }
    if case.buffers.is_some() {
        source.push_str("  (x ^^^ rotateLeft y 17, output)\n\n");
        source.push_str("def caseWords (a y : UInt64) (input : Array UInt64) : List UInt64 :=\n  let result := probe a y input\n  result.1 :: result.2.toList\n\n");
    } else {
        source.push_str("  x ^^^ rotateLeft y 17\n\n");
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
    use crate::case::{Buffers, SCHEMA, generate};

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
                steps: vec![Step::Scalar { op, immediate: 0 }],
            });
            cases.push(Case {
                buffers: None,
                contract: None,
                schema: SCHEMA,
                seed: 45,
                inputs: inputs.clone(),
                steps: vec![Step::Loop {
                    limit: 32,
                    op,
                    immediate: 63,
                }],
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
                steps: vec![Step::Branch {
                    condition,
                    pivot: 1 << 63,
                    then_op: Op::Add,
                    else_op: Op::SignedShr,
                    immediate: 0,
                }],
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
                Step::Scalar {
                    op: Op::Add,
                    immediate: u64::MAX,
                },
                Step::Store { index: 15 },
                Step::Load { index: 15 },
                Step::Loop {
                    limit: 32,
                    op: Op::SignedShr,
                    immediate: 63,
                },
                Step::Branch {
                    condition: Condition::SignedLess,
                    pivot: 1 << 63,
                    then_op: Op::RotateLeft,
                    else_op: Op::Sub,
                    immediate: 63,
                },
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
                Step::Scalar {
                    op: Op::Mul,
                    immediate: 17,
                },
                Step::Load { index: 0 },
                Step::Scalar {
                    op: Op::Add,
                    immediate: 1,
                },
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
            steps: vec![Step::Scalar {
                op: Op::Shl,
                immediate: 0,
            }],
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
