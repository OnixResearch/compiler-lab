use crate::case::{Case, MAX_BUFFER_WORDS, MAX_LOOP_LIMIT, MAX_SWITCH_ARMS};
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
use anyhow::{Context, Result, anyhow, bail};
use cranelift_codegen::data_value::DataValue;
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::{
    AbiParam, ExtFuncData, ExternalName, Function, InstBuilder, MemFlagsData, Signature,
    StackSlotData, StackSlotKind, UserExternalName, UserFuncName, Value, types,
};
use cranelift_codegen::isa::TargetFrontendConfig;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Switch};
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
            Ok(NativeProgram::compile(case, mode)?.execute(case))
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
    if case.buffers.is_some() {
        signature.params.extend([
            AbiParam::new(config.pointer_type()),
            AbiParam::new(config.pointer_type()),
        ]);
    }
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
        if let Some(buffers) = &case.buffers
            && buffers.output_len != 0
        {
            let output = builder.block_params(entry)[3];
            let zero = builder.ins().iconst(types::I64, 0);
            for index in 0..buffers.output_len {
                builder
                    .ins()
                    .store(MemFlagsData::trusted(), zero, output, (index * 8) as i32);
            }
        }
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
                Step::Switch { ref cases, default } => {
                    let merge = builder.create_block();
                    let otherwise = builder.create_block();
                    builder.append_block_param(merge, types::I64);
                    let mut switch = Switch::new();
                    let mut blocks = [None; MAX_SWITCH_ARMS];
                    for (slot, &(label, _, _)) in blocks.iter_mut().zip(cases) {
                        let block = builder.create_block();
                        *slot = Some(block);
                        switch.set_entry(u128::from(label), block);
                    }
                    switch.emit(&mut builder, x, otherwise);
                    for (slot, &(_, op, immediate)) in blocks.iter().zip(cases) {
                        builder.switch_to_block(slot.expect("Each switch arm has a block"));
                        let rhs = operand(&mut builder, y, immediate);
                        let value = emit_op(&mut builder, op, x, rhs);
                        builder.ins().jump(merge, &[value.into()]);
                    }
                    builder.switch_to_block(otherwise);
                    let rhs = operand(&mut builder, y, default.1);
                    let value = emit_op(&mut builder, default.0, x, rhs);
                    builder.ins().jump(merge, &[value.into()]);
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
                Step::Load { index } => {
                    let input = builder.block_params(entry)[2];
                    x = builder.ins().load(
                        types::I64,
                        MemFlagsData::trusted(),
                        input,
                        (index * 8) as i32,
                    );
                }
                Step::Store { index } => {
                    let output = builder.block_params(entry)[3];
                    builder
                        .ins()
                        .store(MemFlagsData::trusted(), x, output, (index * 8) as i32);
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
    let config = frontend_config()?;
    let function = build_function(case, config)?;
    let wrapper = case
        .buffers
        .as_ref()
        .map(|_| interpreter_wrapper(case, &function, config));
    let mut store = FunctionStore::default();
    store.add(function.name.to_string(), &function);
    let entry = if let Some(wrapper) = &wrapper {
        store.add(wrapper.name.to_string(), wrapper);
        wrapper.name.to_string()
    } else {
        function.name.to_string()
    };
    let state = InterpreterState::default().with_function_store(store);
    // The bound includes every loop body, buffer access, and input.
    let fuel = (128 + case.steps.len() as u64 * (u64::from(MAX_LOOP_LIMIT) + 1) * 16)
        * case.inputs.len() as u64;
    let mut interpreter = Interpreter::new(state).with_fuel(Some(fuel));
    let mut results = Vec::with_capacity(case.output_word_count());
    for &[a, b] in &case.inputs {
        let arguments = [DataValue::I64(a as i64), DataValue::I64(b as i64)];
        let flow = interpreter
            .call_by_name(&entry, &arguments)
            .map_err(|error| anyhow!("Cranelift interpreter error: {error:?}"))?;
        match flow {
            ControlFlow::Return(values) if values.len() == case.output_stride() => {
                for value in values {
                    match value {
                        DataValue::I64(value) => results.push(value as u64),
                        other => bail!("interpreter returned a non-i64 value: {other:?}"),
                    }
                }
            }
            other => bail!("interpreter did not return the declared words: {other:?}"),
        }
    }
    Ok(results)
}

fn interpreter_wrapper(
    case: &Case,
    generated: &Function,
    config: TargetFrontendConfig,
) -> Function {
    let buffers = case
        .buffers
        .as_ref()
        .expect("The wrapper needs buffer arguments");
    let mut signature = Signature::new(config.default_call_conv);
    signature
        .params
        .extend([AbiParam::new(types::I64), AbiParam::new(types::I64)]);
    signature
        .returns
        .resize(case.output_stride(), AbiParam::new(types::I64));
    let mut function = Function::with_name_signature(UserFuncName::user(0, 1), signature);
    let mut context = FunctionBuilderContext::new();
    let mut builder = FunctionBuilder::new(&mut function, &mut context);
    let entry = builder.create_block();
    builder.append_block_params_for_function_params(entry);
    builder.switch_to_block(entry);
    let a = builder.block_params(entry)[0];
    let b = builder.block_params(entry)[1];
    let slot = builder.create_sized_stack_slot(StackSlotData::new(
        StackSlotKind::ExplicitSlot,
        (MAX_BUFFER_WORDS * 16) as u32,
        3,
    ));
    let input = builder.ins().stack_addr(config.pointer_type(), slot, 0);
    let output =
        builder
            .ins()
            .stack_addr(config.pointer_type(), slot, (MAX_BUFFER_WORDS * 8) as i32);
    for (index, word) in buffers.input.iter().enumerate() {
        let value = builder.ins().iconst(types::I64, *word as i64);
        builder
            .ins()
            .store(MemFlagsData::trusted(), value, input, (index * 8) as i32);
    }
    let signature = builder.import_signature(generated.signature.clone());
    let name = builder
        .func
        .declare_imported_user_function(UserExternalName::new(0, 0));
    let function_ref = builder.import_function(ExtFuncData {
        name: ExternalName::user(name),
        signature,
        colocated: false,
        patchable: false,
    });
    let call = builder.ins().call(function_ref, &[a, b, input, output]);
    let mut results = Vec::with_capacity(case.output_stride());
    results.push(builder.inst_results(call)[0]);
    for index in 0..buffers.output_len {
        results.push(builder.ins().load(
            types::I64,
            MemFlagsData::trusted(),
            output,
            (index * 8) as i32,
        ));
    }
    builder.ins().return_(&results);
    builder.seal_all_blocks();
    builder.finalize(config);
    function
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
    function: NativeFunction,
}

enum NativeFunction {
    Scalar(unsafe extern "C" fn(u64, u64) -> u64),
    Buffered {
        function: unsafe extern "C" fn(u64, u64, *const u64, *mut u64) -> u64,
        input_len: usize,
        output_len: usize,
    },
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
        Ok(Self::compile_inner(case, optimization, false, false)?.0)
    }

    /// Compile native code and copy its final bytes.
    ///
    /// External relocations are not supported by this capture API.
    /// The API rejects them instead of omitting external code or data.
    pub fn compile_with_artifact(
        case: &Case,
        optimization: &str,
    ) -> Result<(Self, NativeArtifact)> {
        let (program, artifact) = Self::compile_inner(case, optimization, true, false)?;
        Ok((program, artifact.context("The native artifact is absent")?))
    }

    /// Capture proof-compatible native bytes without BMI2 on x86-64.
    pub fn compile_with_proof_artifact(
        case: &Case,
        optimization: &str,
    ) -> Result<(Self, NativeArtifact)> {
        let (program, artifact) = Self::compile_inner(case, optimization, true, true)?;
        Ok((program, artifact.context("The native artifact is absent")?))
    }

    fn compile_inner(
        case: &Case,
        optimization: &str,
        capture: bool,
        proof_capture: bool,
    ) -> Result<(Self, Option<NativeArtifact>)> {
        if !matches!(optimization, "none" | "speed" | "speed_and_size") {
            bail!("unknown native optimization mode {optimization:?}");
        }
        let mut flags = settings::builder();
        flags.set("opt_level", optimization)?;
        flags.set("enable_verifier", "true")?;
        flags.set("use_colocated_libcalls", "false")?;
        flags.set("is_pic", "false")?;
        let mut builder = cranelift_native::builder()
            .map_err(|error| anyhow!("unsupported native target: {error}"))?;
        if proof_capture && cfg!(target_arch = "x86_64") {
            builder.set("has_bmi2", "false")?;
        }
        let isa = builder.finish(settings::Flags::new(flags))?;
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
        let function = if let Some(buffers) = &case.buffers {
            NativeFunction::Buffered {
                // SAFETY: The validated CLIF signature has two words, two pointers,
                // and one word result. The owner retains the executable memory.
                function: unsafe {
                    std::mem::transmute::<
                        *const u8,
                        unsafe extern "C" fn(u64, u64, *const u64, *mut u64) -> u64,
                    >(address)
                },
                input_len: buffers.input.len(),
                output_len: buffers.output_len,
            }
        } else {
            // SAFETY: The validated scalar function uses the C ABI for two words
            // and one word result. i64 and u64 use the same ABI representation.
            NativeFunction::Scalar(unsafe {
                std::mem::transmute::<*const u8, unsafe extern "C" fn(u64, u64) -> u64>(address)
            })
        };
        Ok((Self { memory, function }, artifact))
    }

    /// Execute case inputs without compilation or an artifact copy.
    /// The buffer shape must equal the compiled shape.
    pub fn execute(&self, case: &Case) -> Vec<u64> {
        let _memory = &self.memory;
        let mut results = Vec::with_capacity(case.output_word_count());
        match self.function {
            NativeFunction::Scalar(function) => {
                assert!(
                    case.buffers.is_none(),
                    "The scalar function does not accept buffers"
                );
                for &[a, b] in &case.inputs {
                    // SAFETY: The compiler validates the signature and loop bounds.
                    results.push(unsafe { function(a, b) });
                }
            }
            NativeFunction::Buffered {
                function,
                input_len,
                output_len,
            } => {
                let buffers = case.buffers.as_ref().expect("The function needs buffers");
                assert_eq!(
                    (buffers.input.len(), buffers.output_len),
                    (input_len, output_len),
                    "The buffer shape differs from the compiled shape"
                );
                let mut output = [0u64; MAX_BUFFER_WORDS];
                for &[a, b] in &case.inputs {
                    // SAFETY: Distinct arrays supply the validated input and output lengths.
                    // The generated function resets outputs before every instruction.
                    results.push(unsafe {
                        function(a, b, buffers.input.as_ptr(), output.as_mut_ptr())
                    });
                    results.extend_from_slice(&output[..output_len]);
                }
            }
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
            buffers: None,
            contract: None,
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
                buffers: None,
                contract: None,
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
    fn switch_corpus_matches_each_execution_mode() {
        for (name, case) in crate::switch::corpus() {
            let expected = case.expected();
            for mode in MODES {
                assert_eq!(
                    run(&case, mode).unwrap(),
                    expected,
                    "switch {name}, mode {mode}"
                );
            }
        }
    }

    #[test]
    fn native_program_reuses_code_for_new_inputs() {
        let case = generate(7, 12);
        let inputs = [[0, 0], [u64::MAX, 63], [1 << 63, u64::MAX]];
        let mut other_inputs = case.clone();
        other_inputs.inputs = inputs.to_vec();
        for mode in ["none", "speed", "speed_and_size"] {
            let program = NativeProgram::compile(&case, mode).unwrap();
            assert_eq!(program.execute(&case), case.expected());
            assert_eq!(program.execute(&other_inputs), other_inputs.expected());
            let mut empty = case.clone();
            empty.inputs.clear();
            assert!(program.execute(&empty).is_empty());
            assert_eq!(program.execute(&other_inputs), other_inputs.expected());
        }
    }
}
