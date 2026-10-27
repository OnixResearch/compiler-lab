use crate::case::Case;
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
use anyhow::{Context, Result, bail};
use wasm_encoder::{
    BlockType, CodeSection, ExportKind, ExportSection, Function, FunctionSection, Instruction,
    Module, TypeSection, ValType,
};
use wasmtime::{Config, Engine, Instance, Store, Strategy};

pub const WASMTIME_VERSION: &str = "50.0.0";

const X: u32 = 0;
const Y: u32 = 1;
const COUNT: u32 = 2;
const INDEX: u32 = 3;
const RHS: u32 = 4;

/// Encode the case as a Core Wasm module without imports.
pub fn encode(case: &Case) -> Result<Vec<u8>> {
    case.validate()?;

    let mut types = TypeSection::new();
    types
        .ty()
        .function([ValType::I64, ValType::I64], [ValType::I64]);
    let mut functions = FunctionSection::new();
    functions.function(0);
    let mut exports = ExportSection::new();
    exports.export("generated", ExportKind::Func, 0);

    let has_loop = case
        .steps
        .iter()
        .any(|step| matches!(step, Step::Loop { .. }));
    let mut function = Function::new_with_locals_types(std::iter::repeat_n(
        ValType::I64,
        if has_loop { 3 } else { 0 },
    ));
    for step in &case.steps {
        match *step {
            Step::Scalar { op, immediate } => {
                emit_scalar(&mut function, op, immediate);
                function.instruction(&Instruction::LocalSet(X));
            }
            Step::Branch {
                condition,
                pivot,
                then_op,
                else_op,
                immediate,
            } => {
                function.instruction(&Instruction::LocalGet(X));
                emit_operand(&mut function, pivot);
                function.instruction(&match condition {
                    Condition::Equal => Instruction::I64Eq,
                    Condition::UnsignedLess => Instruction::I64LtU,
                    Condition::SignedLess => Instruction::I64LtS,
                });
                function.instruction(&Instruction::If(BlockType::Result(ValType::I64)));
                emit_scalar(&mut function, then_op, immediate);
                function.instruction(&Instruction::Else);
                emit_scalar(&mut function, else_op, immediate);
                function.instruction(&Instruction::End);
                function.instruction(&Instruction::LocalSet(X));
            }
            Step::Loop {
                limit,
                op,
                immediate,
            } => {
                function.instruction(&Instruction::LocalGet(Y));
                function.instruction(&Instruction::I64Const(i64::from(limit) + 1));
                function.instruction(&Instruction::I64RemU);
                function.instruction(&Instruction::LocalSet(COUNT));
                emit_operand(&mut function, immediate);
                function.instruction(&Instruction::LocalSet(RHS));
                function.instruction(&Instruction::I64Const(0));
                function.instruction(&Instruction::LocalSet(INDEX));
                function.instruction(&Instruction::Block(BlockType::Empty));
                function.instruction(&Instruction::Loop(BlockType::Empty));
                function.instruction(&Instruction::LocalGet(INDEX));
                function.instruction(&Instruction::LocalGet(COUNT));
                function.instruction(&Instruction::I64GeU);
                function.instruction(&Instruction::BrIf(1));
                function.instruction(&Instruction::LocalGet(X));
                function.instruction(&Instruction::LocalGet(RHS));
                function.instruction(&Instruction::LocalGet(INDEX));
                function.instruction(&Instruction::I64Xor);
                emit_op(&mut function, op);
                function.instruction(&Instruction::LocalSet(X));
                function.instruction(&Instruction::LocalGet(INDEX));
                function.instruction(&Instruction::I64Const(1));
                function.instruction(&Instruction::I64Add);
                function.instruction(&Instruction::LocalSet(INDEX));
                function.instruction(&Instruction::Br(0));
                function.instruction(&Instruction::End);
                function.instruction(&Instruction::End);
            }
        }
    }
    function.instruction(&Instruction::LocalGet(X));
    function.instruction(&Instruction::LocalGet(Y));
    function.instruction(&Instruction::I64Const(17));
    function.instruction(&Instruction::I64Rotl);
    function.instruction(&Instruction::I64Xor);
    function.instruction(&Instruction::End);

    let mut code = CodeSection::new();
    code.function(&function);
    let mut module = Module::new();
    module.section(&types);
    module.section(&functions);
    module.section(&exports);
    module.section(&code);
    Ok(module.finish())
}

/// Compile and execute the case with the exact Wasmtime strategy.
pub fn run(case: &Case, strategy: &str) -> Result<Vec<u64>> {
    let bytes = encode(case)?;
    run_encoded(case, &bytes, strategy)
}

/// Execute the supplied Core Wasm bytes with the case inputs.
pub fn run_encoded(case: &Case, bytes: &[u8], strategy: &str) -> Result<Vec<u64>> {
    case.validate()?;
    let selected = match strategy {
        "cranelift" => Strategy::Cranelift,
        "winch" => Strategy::Winch,
        _ => bail!("unknown Wasmtime strategy {strategy:?}"),
    };
    let mut config = Config::new();
    config.strategy(selected);
    let engine = Engine::new(&config)
        .map_err(runtime_error)
        .with_context(|| format!("cannot create Wasmtime {strategy} engine"))?;
    let module = wasmtime::Module::from_binary(&engine, bytes)
        .map_err(runtime_error)
        .with_context(|| format!("Wasmtime {strategy} compilation failed"))?;
    let mut store = Store::new(&engine, ());
    let instance = Instance::new(&mut store, &module, &[])
        .map_err(runtime_error)
        .with_context(|| format!("Wasmtime {strategy} instance creation failed"))?;
    let generated = instance
        .get_typed_func::<(i64, i64), i64>(&mut store, "generated")
        .map_err(runtime_error)
        .context("invalid generated Wasm function export")?;
    let mut results = Vec::with_capacity(case.inputs.len());
    for (index, &[a, b]) in case.inputs.iter().enumerate() {
        let result = generated
            .call(&mut store, (a as i64, b as i64))
            .map_err(runtime_error)
            .with_context(|| format!("Wasmtime {strategy} input {index} execution failed"))?;
        results.push(result as u64);
    }
    Ok(results)
}

fn runtime_error(error: wasmtime::Error) -> anyhow::Error {
    anyhow::Error::from_boxed(error.into_boxed_dyn_error())
}

fn emit_operand(function: &mut Function, immediate: u64) {
    function.instruction(&Instruction::LocalGet(Y));
    function.instruction(&Instruction::I64Const(immediate as i64));
    function.instruction(&Instruction::I64Xor);
}

fn emit_scalar(function: &mut Function, op: Op, immediate: u64) {
    function.instruction(&Instruction::LocalGet(X));
    emit_operand(function, immediate);
    emit_op(function, op);
}

fn emit_op(function: &mut Function, op: Op) {
    // Core Wasm masks i64 shift and rotate counts to six bits.
    function.instruction(&match op {
        Op::Add => Instruction::I64Add,
        Op::Sub => Instruction::I64Sub,
        Op::Mul => Instruction::I64Mul,
        Op::Xor => Instruction::I64Xor,
        Op::And => Instruction::I64And,
        Op::Or => Instruction::I64Or,
        Op::Shl => Instruction::I64Shl,
        Op::Shr => Instruction::I64ShrU,
        Op::SignedShr => Instruction::I64ShrS,
        Op::RotateLeft => Instruction::I64Rotl,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case::{MAX_INPUTS, MAX_LOOP_LIMIT, MAX_STEPS, SCHEMA, generate};

    const OPS: [Op; 10] = [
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

    fn case(steps: Vec<Step>) -> Case {
        let boundaries = [
            0,
            1,
            31,
            32,
            33,
            63,
            64,
            65,
            i64::MAX as u64,
            1 << 63,
            u64::MAX,
        ];
        let mut inputs = Vec::new();
        for a in boundaries {
            for b in boundaries {
                inputs.push([a, b]);
            }
        }
        Case {
            schema: SCHEMA,
            seed: 0,
            inputs,
            steps,
        }
    }

    fn assert_model(case: &Case) {
        let expected = case.expected();
        for strategy in ["cranelift", "winch"] {
            assert_eq!(
                run(case, strategy).unwrap(),
                expected,
                "strategy {strategy}, steps {:?}",
                case.steps
            );
        }
    }

    #[test]
    fn encoded_execution_uses_the_supplied_module() {
        let source = case(vec![Step::Scalar {
            op: Op::Add,
            immediate: 7,
        }]);
        let bytes = encode(&source).unwrap();
        let mut inputs = source.clone();
        inputs.steps.clear();
        assert_ne!(source.expected(), inputs.expected());
        for strategy in ["cranelift", "winch"] {
            assert_eq!(
                run_encoded(&inputs, &bytes, strategy).unwrap(),
                source.expected()
            );
            assert!(run_encoded(&inputs, b"invalid Wasm", strategy).is_err());
        }
    }

    #[test]
    fn empty_function_preserves_parameter_bits_and_final_rotate() {
        assert_model(&case(vec![]));
    }

    #[test]
    fn scalar_operations_match_wrapping_and_shift_boundaries() {
        for op in OPS {
            assert_model(&case(vec![Step::Scalar { op, immediate: 0 }]));
        }
        assert_model(&case(vec![
            Step::Scalar {
                op: Op::Add,
                immediate: u64::MAX,
            },
            Step::Scalar {
                op: Op::SignedShr,
                immediate: 1 << 63,
            },
            Step::Scalar {
                op: Op::RotateLeft,
                immediate: u64::MAX,
            },
        ]));
    }

    #[test]
    fn branches_match_signed_unsigned_and_equal_boundaries() {
        for condition in [
            Condition::Equal,
            Condition::UnsignedLess,
            Condition::SignedLess,
        ] {
            for pivot in [0, 1 << 63] {
                assert_model(&case(vec![Step::Branch {
                    condition,
                    pivot,
                    then_op: Op::Add,
                    else_op: Op::Sub,
                    immediate: u64::MAX,
                }]));
            }
        }
    }

    #[test]
    fn loops_match_zero_one_and_maximum_counts_for_every_operation() {
        for op in OPS {
            assert_model(&case(vec![Step::Loop {
                limit: MAX_LOOP_LIMIT,
                op,
                immediate: 1 << 63,
            }]));
        }
        assert_model(&case(vec![
            Step::Loop {
                limit: 0,
                op: Op::Add,
                immediate: u64::MAX,
            },
            Step::Loop {
                limit: 1,
                op: Op::Sub,
                immediate: u64::MAX,
            },
            Step::Loop {
                limit: MAX_LOOP_LIMIT,
                op: Op::Xor,
                immediate: 17,
            },
            Step::Loop {
                limit: MAX_LOOP_LIMIT,
                op: Op::Add,
                immediate: 63,
            },
        ]));
    }

    #[test]
    fn mixed_control_flow_matches_the_model_at_the_step_limit() {
        for seed in [0, u64::MAX] {
            assert_model(&generate(seed, MAX_STEPS));
        }
    }

    #[test]
    fn invalid_cases_fail_before_strategy_selection_or_compilation() {
        let valid = case(vec![]);
        let mut invalid = Vec::new();
        let mut wrong_schema = valid.clone();
        wrong_schema.schema = SCHEMA + 1;
        invalid.push(wrong_schema);
        let mut no_inputs = valid.clone();
        no_inputs.inputs.clear();
        invalid.push(no_inputs);
        let mut extra_inputs = valid.clone();
        extra_inputs.inputs = vec![[0, 0]; MAX_INPUTS + 1];
        invalid.push(extra_inputs);
        let mut extra_steps = valid.clone();
        extra_steps.steps = vec![
            Step::Scalar {
                op: Op::Add,
                immediate: 0
            };
            MAX_STEPS + 1
        ];
        invalid.push(extra_steps);
        let mut extra_iterations = valid;
        extra_iterations.steps.push(Step::Loop {
            limit: MAX_LOOP_LIMIT + 1,
            op: Op::Add,
            immediate: 0,
        });
        invalid.push(extra_iterations);
        for case in invalid {
            let expected = case.validate().unwrap_err().to_string();
            assert_eq!(encode(&case).unwrap_err().to_string(), expected);
            for strategy in ["cranelift", "winch", "unknown"] {
                assert_eq!(run(&case, strategy).unwrap_err().to_string(), expected);
                assert_eq!(
                    run_encoded(&case, b"invalid Wasm", strategy)
                        .unwrap_err()
                        .to_string(),
                    expected
                );
            }
        }
    }

    #[test]
    fn unknown_strategies_fail_without_automatic_selection() {
        let case = case(vec![]);
        for strategy in ["", "auto", "Cranelift", "llvm", "winch "] {
            let error = run(&case, strategy).unwrap_err().to_string();
            assert!(error.contains("unknown Wasmtime strategy"), "{error}");
            let error = run_encoded(&case, b"invalid Wasm", strategy)
                .unwrap_err()
                .to_string();
            assert!(error.contains("unknown Wasmtime strategy"), "{error}");
        }
    }
}
