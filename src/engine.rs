use crate::case::{Case, MAX_LOOP_LIMIT};
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
use anyhow::{Context, Result, anyhow, bail};
use cranelift_codegen::data_value::DataValue;
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::{
    AbiParam, Function, InstBuilder, Signature, UserFuncName, Value, types,
};
use cranelift_codegen::isa::TargetFrontendConfig;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_interpreter::environment::FunctionStore;
use cranelift_interpreter::interpreter::{Interpreter, InterpreterState};
use cranelift_interpreter::step::ControlFlow;
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{Linkage, Module, default_libcall_names};

pub fn run(case: &Case, mode: &str) -> Result<Vec<u64>> {
    case.validate()?;
    match mode {
        "interpreter" => interpret(case),
        "none" | "speed" | "speed_and_size" => {
            Ok(NativeProgram::compile(case, mode)?.execute(&case.inputs))
        }
        _ => bail!("unknown Cranelift mode {mode:?}"),
    }
}

pub(crate) fn frontend_config() -> Result<TargetFrontendConfig> {
    let isa = cranelift_native::builder()
        .map_err(|error| anyhow!("unsupported native target: {error}"))?
        .finish(settings::Flags::new(settings::builder()))?;
    Ok(isa.frontend_config())
}

pub(crate) fn build_function(case: &Case, config: TargetFrontendConfig) -> Result<Function> {
    case.validate()?;
    let mut signature = Signature::new(config.default_call_conv);
    signature
        .params
        .extend([AbiParam::new(types::I64), AbiParam::new(types::I64)]);
    signature.returns.push(AbiParam::new(types::I64));
    let mut function = Function::with_name_signature(UserFuncName::user(0, 0), signature);
    let mut context = FunctionBuilderContext::new();
    {
        let mut builder = FunctionBuilder::new(&mut function, &mut context);
        let entry = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        builder.switch_to_block(entry);
        let mut x = builder.block_params(entry)[0];
        let y = builder.block_params(entry)[1];
        for step in &case.steps {
            match *step {
                Step::Scalar { op, immediate } => {
                    let rhs = operand(&mut builder, y, immediate);
                    x = emit_op(&mut builder, op, x, rhs);
                }
                Step::Branch {
                    condition,
                    pivot,
                    then_op,
                    else_op,
                    immediate,
                } => {
                    let then_block = builder.create_block();
                    let else_block = builder.create_block();
                    let merge = builder.create_block();
                    builder.append_block_param(merge, types::I64);
                    let comparison_rhs = operand(&mut builder, y, pivot);
                    let code = match condition {
                        Condition::Equal => IntCC::Equal,
                        Condition::UnsignedLess => IntCC::UnsignedLessThan,
                        Condition::SignedLess => IntCC::SignedLessThan,
                    };
                    let condition = builder.ins().icmp(code, x, comparison_rhs);
                    let rhs = operand(&mut builder, y, immediate);
                    builder
                        .ins()
                        .brif(condition, then_block, &[], else_block, &[]);
                    builder.switch_to_block(then_block);
                    let then_value = emit_op(&mut builder, then_op, x, rhs);
                    builder.ins().jump(merge, &[then_value.into()]);
                    builder.switch_to_block(else_block);
                    let else_value = emit_op(&mut builder, else_op, x, rhs);
                    builder.ins().jump(merge, &[else_value.into()]);
                    builder.switch_to_block(merge);
                    x = builder.block_params(merge)[0];
                }
                Step::Loop {
                    limit,
                    op,
                    immediate,
                } => {
                    let header = builder.create_block();
                    let body = builder.create_block();
                    let exit = builder.create_block();
                    builder.append_block_param(header, types::I64);
                    builder.append_block_param(header, types::I64);
                    builder.append_block_param(exit, types::I64);
                    let divisor = builder.ins().iconst(types::I64, i64::from(limit) + 1);
                    let count = builder.ins().urem(y, divisor);
                    let zero = builder.ins().iconst(types::I64, 0);
                    let rhs = operand(&mut builder, y, immediate);
                    builder.ins().jump(header, &[x.into(), zero.into()]);
                    builder.switch_to_block(header);
                    let accumulator = builder.block_params(header)[0];
                    let index = builder.block_params(header)[1];
                    let more = builder.ins().icmp(IntCC::UnsignedLessThan, index, count);
                    builder
                        .ins()
                        .brif(more, body, &[], exit, &[accumulator.into()]);
                    builder.switch_to_block(body);
                    let iteration_rhs = builder.ins().bxor(rhs, index);
                    let next_x = emit_op(&mut builder, op, accumulator, iteration_rhs);
                    let one = builder.ins().iconst(types::I64, 1);
                    let next_index = builder.ins().iadd(index, one);
                    builder
                        .ins()
                        .jump(header, &[next_x.into(), next_index.into()]);
                    builder.switch_to_block(exit);
                    x = builder.block_params(exit)[0];
                }
            }
        }
        let shift = builder.ins().iconst(types::I64, 17);
        let rotated_y = builder.ins().rotl(y, shift);
        let result = builder.ins().bxor(x, rotated_y);
        builder.ins().return_(&[result]);
        builder.seal_all_blocks();
        builder.finalize(config);
    }
    let flags = settings::Flags::new(settings::builder());
    cranelift_codegen::verify_function(&function, &flags)
        .map_err(|error| anyhow!("invalid generated CLIF: {error}"))?;
    Ok(function)
}

fn operand(builder: &mut FunctionBuilder<'_>, y: Value, immediate: u64) -> Value {
    let constant = builder.ins().iconst(types::I64, immediate as i64);
    builder.ins().bxor(y, constant)
}

fn emit_op(builder: &mut FunctionBuilder<'_>, op: Op, x: Value, rhs: Value) -> Value {
    match op {
        Op::Add => builder.ins().iadd(x, rhs),
        Op::Sub => builder.ins().isub(x, rhs),
        Op::Mul => builder.ins().imul(x, rhs),
        Op::Xor => builder.ins().bxor(x, rhs),
        Op::And => builder.ins().band(x, rhs),
        Op::Or => builder.ins().bor(x, rhs),
        Op::Shl | Op::Shr | Op::SignedShr | Op::RotateLeft => {
            let mask = builder.ins().iconst(types::I64, 63);
            let shift = builder.ins().band(rhs, mask);
            match op {
                Op::Shl => builder.ins().ishl(x, shift),
                Op::Shr => builder.ins().ushr(x, shift),
                Op::SignedShr => builder.ins().sshr(x, shift),
                Op::RotateLeft => builder.ins().rotl(x, shift),
                _ => unreachable!(),
            }
        }
    }
}

fn interpret(case: &Case) -> Result<Vec<u64>> {
    let function = build_function(case, frontend_config()?)?;
    let mut store = FunctionStore::default();
    store.add("generated".to_owned(), &function);
    let state = InterpreterState::default().with_function_store(store);
    // The bound includes every loop body and every input. Each body uses fewer than 16 instructions.
    let fuel = (64 + case.steps.len() as u64 * (u64::from(MAX_LOOP_LIMIT) + 1) * 16)
        * case.inputs.len() as u64;
    let mut interpreter = Interpreter::new(state).with_fuel(Some(fuel));
    let mut results = Vec::with_capacity(case.inputs.len());
    for &[a, b] in &case.inputs {
        let arguments = [DataValue::I64(a as i64), DataValue::I64(b as i64)];
        let flow = interpreter
            .call_by_name("generated", &arguments)
            .map_err(|error| anyhow!("Cranelift interpreter error: {error:?}"))?;
        match flow {
            ControlFlow::Return(values) => match values.as_slice() {
                [DataValue::I64(value)] => results.push(*value as u64),
                _ => bail!("interpreter returned values with an invalid signature: {values:?}"),
            },
            other => bail!("interpreter did not return: {other:?}"),
        }
    }
    Ok(results)
}

// This guard frees executable memory after the last call.
struct ExecutableMemory(Option<JITModule>);

impl Drop for ExecutableMemory {
    fn drop(&mut self) {
        if let Some(module) = self.0.take() {
            // SAFETY: All calls end before this guard drops. No function or data pointer escapes.
            unsafe { module.free_memory() };
        }
    }
}

/// A native function and the memory that contains its code.
pub struct NativeProgram {
    memory: ExecutableMemory,
    function: unsafe extern "C" fn(u64, u64) -> u64,
}

/// Exact function bytes after JIT finalization. This record is not a proof.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeArtifact {
    pub code_address: usize,
    /// This range includes code, padding, and constant pools.
    pub bytes: Vec<u8>,
    pub target: String,
    pub optimization: String,
    pub compiler: String,
    pub flags: String,
    pub isa_flags: Vec<String>,
    pub call_convention: String,
}

impl NativeProgram {
    /// Compile and finalize native code without an artifact copy.
    pub fn compile(case: &Case, optimization: &str) -> Result<Self> {
        Ok(Self::compile_inner(case, optimization, false)?.0)
    }

    /// Compile native code and copy its final bytes.
    ///
    /// External relocations are not supported by this capture API.
    /// The API rejects them instead of omitting external code or data.
    pub fn compile_with_artifact(
        case: &Case,
        optimization: &str,
    ) -> Result<(Self, NativeArtifact)> {
        let (program, artifact) = Self::compile_inner(case, optimization, true)?;
        Ok((program, artifact.context("The native artifact is absent")?))
    }

    fn compile_inner(
        case: &Case,
        optimization: &str,
        capture: bool,
    ) -> Result<(Self, Option<NativeArtifact>)> {
        if !matches!(optimization, "none" | "speed" | "speed_and_size") {
            bail!("unknown native optimization mode {optimization:?}");
        }
        let mut flags = settings::builder();
        flags.set("opt_level", optimization)?;
        flags.set("enable_verifier", "true")?;
        flags.set("use_colocated_libcalls", "false")?;
        flags.set("is_pic", "false")?;
        let isa = cranelift_native::builder()
            .map_err(|error| anyhow!("unsupported native target: {error}"))?
            .finish(settings::Flags::new(flags))?;
        let mut memory = ExecutableMemory(Some(JITModule::new(JITBuilder::with_isa(
            isa,
            default_libcall_names(),
        ))));
        let module = memory.0.as_mut().expect("module exists until guard drops");
        let function = build_function(case, module.isa().frontend_config())?;
        let id = module.declare_function("generated", Linkage::Local, &function.signature)?;
        let mut context = module.make_context();
        context.func = function;
        module
            .define_function(id, &mut context)
            .context("native CLIF compilation failed")?;
        let compiled = context.compiled_code().context("Native code is absent")?;
        if capture && !compiled.buffer.relocs().is_empty() {
            bail!("Native artifact capture does not support external relocations");
        }
        module
            .finalize_definitions()
            .context("native executable memory finalization failed")?;
        let address = module.get_finalized_function(id);
        let artifact = capture.then(|| NativeArtifact {
            code_address: address.addr(),
            // SAFETY: JITModule allocates the complete code buffer. Finalization
            // resolves fixups before this copy. The module remains alive.
            bytes: unsafe {
                std::slice::from_raw_parts(address, compiled.code_buffer().len()).to_vec()
            },
            target: module.isa().triple().to_string(),
            optimization: optimization.to_owned(),
            compiler: "cranelift-codegen 0.137.0".to_owned(),
            flags: module.isa().flags().to_string(),
            isa_flags: module
                .isa()
                .isa_flags()
                .iter()
                .map(ToString::to_string)
                .collect(),
            call_convention: context.func.signature.call_conv.to_string(),
        });
        // SAFETY: The finalized host function has two i64 inputs and one i64
        // result with the C ABI. i64 and u64 have the same ABI representation.
        let function = unsafe { std::mem::transmute(address) };
        Ok((Self { memory, function }, artifact))
    }

    /// Execute inputs without compilation or an artifact copy.
    pub fn execute(&self, inputs: &[[u64; 2]]) -> Vec<u64> {
        // Retain the executable memory throughout every call.
        let _memory = &self.memory;
        let mut results = Vec::with_capacity(inputs.len());
        for &[a, b] in inputs {
            // SAFETY: The compiler validates loop limits and the signature.
            // The owner retains executable memory throughout every call.
            results.push(unsafe { (self.function)(a, b) });
        }
        results
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case::{SCHEMA, generate};

    const MODES: [&str; 4] = ["interpreter", "none", "speed", "speed_and_size"];

    #[test]
    fn branch_merges_and_loop_parameters_match_the_model() {
        let case = Case {
            schema: SCHEMA,
            seed: 0,
            inputs: vec![
                [0, 0],
                [u64::MAX, 1],
                [1 << 63, 32],
                [63, 64],
                [65, u64::MAX],
            ],
            steps: vec![
                Step::Branch {
                    condition: Condition::SignedLess,
                    pivot: 0,
                    then_op: Op::Add,
                    else_op: Op::Sub,
                    immediate: u64::MAX,
                },
                Step::Loop {
                    limit: 32,
                    op: Op::RotateLeft,
                    immediate: 64,
                },
                Step::Branch {
                    condition: Condition::UnsignedLess,
                    pivot: u64::MAX,
                    then_op: Op::SignedShr,
                    else_op: Op::Shl,
                    immediate: 65,
                },
                Step::Loop {
                    limit: 0,
                    op: Op::Mul,
                    immediate: 1,
                },
                Step::Loop {
                    limit: 3,
                    op: Op::Add,
                    immediate: u64::MAX,
                },
            ],
        };
        let expected = case.expected();
        for mode in MODES {
            assert_eq!(run(&case, mode).unwrap(), expected, "mode {mode}");
        }
    }

    #[test]
    fn scalar_boundaries_match_in_every_mode() {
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
            let case = Case {
                schema: SCHEMA,
                seed: 0,
                inputs: vec![
                    [0, 0],
                    [u64::MAX, 0],
                    [1 << 63, 1],
                    [3, 63],
                    [3, 64],
                    [3, 65],
                ],
                steps: vec![Step::Scalar { op, immediate: 0 }],
            };
            let expected = case.expected();
            for mode in MODES {
                assert_eq!(
                    run(&case, mode).unwrap(),
                    expected,
                    "op {op:?}, mode {mode}"
                );
            }
        }
    }

    #[test]
    fn invalid_cases_fail_in_every_mode() {
        let mut case = generate(0, 3);
        case.steps = vec![Step::Loop {
            limit: u32::MAX,
            op: Op::Add,
            immediate: 0,
        }];
        for mode in MODES {
            assert!(run(&case, mode).is_err());
        }
        assert!(run(&generate(0, 3), "invalid").is_err());
    }

    #[test]
    fn native_program_reuses_code_for_new_inputs() {
        let case = generate(7, 12);
        let inputs = [[0, 0], [u64::MAX, 63], [1 << 63, u64::MAX]];
        let mut other_inputs = case.clone();
        other_inputs.inputs = inputs.to_vec();
        for mode in ["none", "speed", "speed_and_size"] {
            let program = NativeProgram::compile(&case, mode).unwrap();
            assert_eq!(program.execute(&case.inputs), case.expected());
            assert_eq!(program.execute(&inputs), other_inputs.expected());
            assert!(program.execute(&[]).is_empty());
            assert_eq!(program.execute(&inputs), other_inputs.expected());
        }
    }

    #[test]
    fn artifact_capture_keeps_native_execution_separate() {
        let case = generate(1, 3);
        for mode in ["none", "speed", "speed_and_size"] {
            let (program, artifact) = NativeProgram::compile_with_artifact(&case, mode).unwrap();
            assert!(!artifact.bytes.is_empty());
            assert_ne!(artifact.code_address, 0);
            assert_eq!(artifact.optimization, mode);
            assert_eq!(program.execute(&case.inputs), case.expected());
        }
        assert!(NativeProgram::compile(&case, "interpreter").is_err());
        assert!(NativeProgram::compile_with_artifact(&case, "invalid").is_err());
    }
}
