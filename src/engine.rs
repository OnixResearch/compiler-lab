use crate::case::{Case, MAX_BUFFER_WORDS, MAX_LOOP_LIMIT, MAX_SWITCH_ARMS};
use crate::evaluator::{Condition, Operand, SLOTS, Step};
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
use cranelift_module::{Linkage, Module, ModuleError, default_libcall_names};

pub mod allocation_control;
mod compilation;
pub mod pressure;
pub use compilation::{
    CheckStatus, CompilationEvidence, CompilationFailure, CompilationProfile, NativeSettings,
    StackValueRange, ValueLocationRange,
};

pub fn run(case: &Case, mode: &str) -> Result<Vec<u64>> {
    case.validate()?;
    match mode {
        "interpreter" => interpret(case),
        "none"
        | "speed"
        | "speed_and_size"
        | "checked-none"
        | "checked-speed"
        | "checked-speed_and_size" => Ok(NativeProgram::compile(case, mode)?.execute(case)),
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
    let function = generate_function(case, config)?;
    verify_native_function(&function, &settings::Flags::new(settings::builder()), None)?;
    Ok(function)
}

fn generate_function(case: &Case, config: TargetFrontendConfig) -> Result<Function> {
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
        let zero = builder.ins().iconst(types::I64, 0);
        let mut live = LiveValues {
            first: x,
            slots: [zero; SLOTS],
        };
        let observed = case.observes_every_step();
        let mut checksum = zero;
        if let Some(buffers) = &case.buffers
            && buffers.output_len != 0
        {
            let output = builder.block_params(entry)[3];
            for index in 0..buffers.output_len {
                builder
                    .ins()
                    .store(MemFlagsData::trusted(), zero, output, (index * 8) as i32);
            }
        }
        for step in &case.steps {
            match *step {
                Step::Scalar {
                    op,
                    immediate,
                    operand,
                    wide,
                } => {
                    let rhs = live.operand(&mut builder, operand, immediate, y);
                    x = if wide {
                        emit_wide_op(&mut builder, op, x, rhs)
                    } else {
                        emit_op(&mut builder, op, x, rhs)
                    };
                }
                Step::Branch {
                    condition,
                    pivot,
                    then_op,
                    else_op,
                    immediate,
                    operand,
                    mask,
                    select,
                } => {
                    let comparison_rhs = mixed(&mut builder, y, pivot);
                    let condition = match condition {
                        Condition::Equal if mask != u64::MAX => {
                            let mask = builder.ins().iconst(types::I64, mask as i64);
                            let left = builder.ins().band(x, mask);
                            let right = builder.ins().band(comparison_rhs, mask);
                            builder.ins().icmp(IntCC::Equal, left, right)
                        }
                        Condition::Equal => builder.ins().icmp(IntCC::Equal, x, comparison_rhs),
                        Condition::UnsignedLess => {
                            builder
                                .ins()
                                .icmp(IntCC::UnsignedLessThan, x, comparison_rhs)
                        }
                        Condition::SignedLess => {
                            builder.ins().icmp(IntCC::SignedLessThan, x, comparison_rhs)
                        }
                    };
                    let rhs = live.operand(&mut builder, operand, immediate, y);
                    if select {
                        let then_value = emit_op(&mut builder, then_op, x, rhs);
                        let else_value = emit_op(&mut builder, else_op, x, rhs);
                        x = builder.ins().select(condition, then_value, else_value);
                    } else {
                        let then_block = builder.create_block();
                        let else_block = builder.create_block();
                        let merge = builder.create_block();
                        builder.append_block_param(merge, types::I64);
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
                        let rhs = mixed(&mut builder, y, immediate);
                        let value = emit_op(&mut builder, op, x, rhs);
                        builder.ins().jump(merge, &[value.into()]);
                    }
                    builder.switch_to_block(otherwise);
                    let rhs = mixed(&mut builder, y, default.1);
                    let value = emit_op(&mut builder, default.0, x, rhs);
                    builder.ins().jump(merge, &[value.into()]);
                    builder.switch_to_block(merge);
                    x = builder.block_params(merge)[0];
                }
                Step::Loop {
                    limit,
                    op,
                    immediate,
                    operand,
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
                    let rhs = live.operand(&mut builder, operand, immediate, y);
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
                Step::Narrow {
                    bits,
                    signed,
                    op,
                    immediate,
                    operand,
                } => {
                    let rhs = live.operand(&mut builder, operand, immediate, y);
                    x = emit_narrow_op(&mut builder, op, bits, signed, x, rhs);
                }
                Step::Save { slot } => live.slots[slot] = x,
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
            if observed {
                let seven = builder.ins().iconst(types::I64, 7);
                let rotated = builder.ins().rotl(checksum, seven);
                checksum = builder.ins().bxor(rotated, x);
            }
        }
        let shift = builder.ins().iconst(types::I64, 17);
        let rotated_y = builder.ins().rotl(y, shift);
        let result = builder
            .ins()
            .bxor(if observed { checksum } else { x }, rotated_y);
        builder.ins().return_(&[result]);
        builder.seal_all_blocks();
        builder.finalize(config);
    }
    Ok(function)
}

/// The SSA values besides the accumulator that a schema 2 operand can read.
struct LiveValues {
    first: Value,
    slots: [Value; SLOTS],
}

impl LiveValues {
    fn operand(
        &self,
        builder: &mut FunctionBuilder<'_>,
        operand: Operand,
        immediate: u64,
        y: Value,
    ) -> Value {
        match operand {
            Operand::Mixed => mixed(builder, y, immediate),
            Operand::Constant => builder.ins().iconst(types::I64, immediate as i64),
            Operand::Input => y,
            Operand::First => self.first,
            Operand::Saved(slot) => self.slots[slot],
        }
    }
}

fn verify_native_function(
    function: &Function,
    flags: &settings::Flags,
    mut evidence: Option<&mut CompilationEvidence>,
) -> Result<()> {
    if let Some(record) = evidence.as_deref_mut() {
        record.clif = function.display().to_string();
        record.clif_blake3 = blake3::hash(record.clif.as_bytes()).to_hex().to_string();
        record.stage = "ir_verification".to_owned();
    }
    let result = cranelift_codegen::verify_function(function, flags);
    if let Some(record) = evidence {
        record.ir_verification = if result.is_ok() {
            CheckStatus::Pass
        } else {
            CheckStatus::Fail
        };
    }
    result.map_err(|error| anyhow!("Invalid generated CLIF: {error}"))
}

/// The schema 1 right operand `y ^ immediate`.
fn mixed(builder: &mut FunctionBuilder<'_>, y: Value, immediate: u64) -> Value {
    let constant = builder.ins().iconst(types::I64, immediate as i64);
    builder.ins().bxor(y, constant)
}

/// An iconst for any integer type. The immediate of a narrow type holds only its low bits.
fn narrow_constant(builder: &mut FunctionBuilder<'_>, ty: types::Type, value: i64) -> Value {
    let bits = ty.bits();
    let value = if bits >= 64 {
        value
    } else {
        value & ((1_i64 << bits) - 1)
    };
    builder.ins().iconst(ty, value)
}

fn emit_op(builder: &mut FunctionBuilder<'_>, op: Op, x: Value, rhs: Value) -> Value {
    let ty = builder.func.dfg.value_type(x);
    match op {
        Op::Add => builder.ins().iadd(x, rhs),
        Op::Sub => builder.ins().isub(x, rhs),
        Op::Mul => builder.ins().imul(x, rhs),
        Op::Xor => builder.ins().bxor(x, rhs),
        Op::And => builder.ins().band(x, rhs),
        Op::Or => builder.ins().bor(x, rhs),
        Op::Shl | Op::Shr | Op::SignedShr | Op::RotateLeft => {
            let mask = builder.ins().iconst(ty, i64::from(ty.bits()) - 1);
            let shift = builder.ins().band(rhs, mask);
            match op {
                Op::Shl => builder.ins().ishl(x, shift),
                Op::Shr => builder.ins().ushr(x, shift),
                Op::SignedShr => builder.ins().sshr(x, shift),
                Op::RotateLeft => builder.ins().rotl(x, shift),
                _ => unreachable!(),
            }
        }
        Op::UnsignedDiv | Op::UnsignedRem | Op::SignedDiv | Op::SignedRem => {
            // A guard selects divisor one, so no division traps. A second select keeps x.
            let zero = builder.ins().iconst(ty, 0);
            let one = builder.ins().iconst(ty, 1);
            let mut guard = builder.ins().icmp(IntCC::Equal, rhs, zero);
            if matches!(op, Op::SignedDiv | Op::SignedRem) {
                let minimum = narrow_constant(builder, ty, i64::MIN >> (64 - ty.bits()));
                let negative_one = narrow_constant(builder, ty, -1);
                let at_minimum = builder.ins().icmp(IntCC::Equal, x, minimum);
                let by_negative_one = builder.ins().icmp(IntCC::Equal, rhs, negative_one);
                let overflow = builder.ins().band(at_minimum, by_negative_one);
                guard = builder.ins().bor(guard, overflow);
            }
            let divisor = builder.ins().select(guard, one, rhs);
            let value = match op {
                Op::UnsignedDiv => builder.ins().udiv(x, divisor),
                Op::UnsignedRem => builder.ins().urem(x, divisor),
                Op::SignedDiv => builder.ins().sdiv(x, divisor),
                _ => builder.ins().srem(x, divisor),
            };
            builder.ins().select(guard, x, value)
        }
        Op::UnsignedMin => builder.ins().umin(x, rhs),
        Op::UnsignedMax => builder.ins().umax(x, rhs),
        Op::SignedMin => builder.ins().smin(x, rhs),
        Op::SignedMax => builder.ins().smax(x, rhs),
        Op::LeadingZeros => builder.ins().clz(x),
        Op::TrailingZeros => builder.ins().ctz(x),
        Op::PopCount => builder.ins().popcnt(x),
        // Cranelift has no byte swap for one byte, which byte swap leaves unchanged.
        Op::ByteSwap if ty == types::I8 => x,
        Op::ByteSwap => builder.ins().bswap(x),
    }
}

/// Compute one 64-bit operation through i128 values, then keep the low word.
///
/// Division keeps its 64-bit lowering.
fn emit_wide_op(builder: &mut FunctionBuilder<'_>, op: Op, x: Value, rhs: Value) -> Value {
    let wide = |builder: &mut FunctionBuilder<'_>, value| builder.ins().uextend(types::I128, value);
    let value = match op {
        Op::Add
        | Op::Sub
        | Op::Mul
        | Op::Xor
        | Op::And
        | Op::Or
        | Op::UnsignedMin
        | Op::UnsignedMax
        | Op::PopCount => {
            let (x, rhs) = (wide(builder, x), wide(builder, rhs));
            match op {
                Op::UnsignedMin | Op::UnsignedMax => {
                    let code = if op == Op::UnsignedMin {
                        IntCC::UnsignedLessThan
                    } else {
                        IntCC::UnsignedGreaterThan
                    };
                    let keep = builder.ins().icmp(code, x, rhs);
                    builder.ins().select(keep, x, rhs)
                }
                _ => emit_op(builder, op, x, rhs),
            }
        }
        Op::SignedMin | Op::SignedMax => {
            let x = builder.ins().sextend(types::I128, x);
            let rhs = builder.ins().sextend(types::I128, rhs);
            let code = if op == Op::SignedMin {
                IntCC::SignedLessThan
            } else {
                IntCC::SignedGreaterThan
            };
            let keep = builder.ins().icmp(code, x, rhs);
            builder.ins().select(keep, x, rhs)
        }
        Op::Shl | Op::Shr | Op::SignedShr | Op::RotateLeft => {
            let mask = builder.ins().iconst(types::I64, 63);
            let shift = builder.ins().band(rhs, mask);
            let x = if op == Op::SignedShr {
                builder.ins().sextend(types::I128, x)
            } else {
                wide(builder, x)
            };
            match op {
                Op::Shl => builder.ins().ishl(x, shift),
                Op::Shr => builder.ins().ushr(x, shift),
                Op::SignedShr => builder.ins().sshr(x, shift),
                _ => {
                    // The high half of the 128-bit left shift returns the bits that a rotation wraps.
                    let sixty_four = builder.ins().iconst(types::I64, 64);
                    let back = builder.ins().isub(sixty_four, shift);
                    let left = builder.ins().ishl(x, shift);
                    let right = builder.ins().ushr(x, back);
                    builder.ins().bor(left, right)
                }
            }
        }
        Op::LeadingZeros => {
            let x = wide(builder, x);
            let count = builder.ins().clz(x);
            // Cranelift has no i128 constant, so the subtrahend extends an i64 constant.
            let sixty_four = builder.ins().iconst(types::I64, 64);
            let sixty_four = wide(builder, sixty_four);
            builder.ins().isub(count, sixty_four)
        }
        Op::TrailingZeros => {
            let x = wide(builder, x);
            let one = builder.ins().iconst(types::I64, 1);
            let sixty_four = builder.ins().iconst(types::I64, 64);
            let one = wide(builder, one);
            let bit = builder.ins().ishl(one, sixty_four);
            let x = builder.ins().bor(x, bit);
            builder.ins().ctz(x)
        }
        Op::ByteSwap => {
            let x = wide(builder, x);
            let swapped = builder.ins().bswap(x);
            let sixty_four = builder.ins().iconst(types::I64, 64);
            builder.ins().ushr(swapped, sixty_four)
        }
        Op::UnsignedDiv | Op::SignedDiv | Op::UnsignedRem | Op::SignedRem => {
            return emit_op(builder, op, x, rhs);
        }
    };
    builder.ins().ireduce(types::I64, value)
}

/// Apply one operation to iN values, then extend the result to i64.
fn emit_narrow_op(
    builder: &mut FunctionBuilder<'_>,
    op: Op,
    bits: u32,
    signed: bool,
    x: Value,
    rhs: Value,
) -> Value {
    let ty = types::Type::int(bits as u16).expect("A narrow step selects 8, 16, or 32 bits");
    let x = builder.ins().ireduce(ty, x);
    let rhs = builder.ins().ireduce(ty, rhs);
    let value = emit_op(builder, op, x, rhs);
    if signed {
        builder.ins().sextend(types::I64, value)
    } else {
        builder.ins().uextend(types::I64, value)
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
            // SAFETY: NativeProgram owns the module and keeps the entry points private, and
            // drop cannot start while a call borrows the owner.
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

#[derive(Clone, Copy)]
enum NativeSource<'a> {
    Case(&'a Case),
    Pressure,
}

impl<'a> NativeSource<'a> {
    fn case(self) -> Option<&'a Case> {
        match self {
            Self::Case(case) => Some(case),
            Self::Pressure => None,
        }
    }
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

    /// Capture actual verifier, allocation, CLIF, and native-code evidence.
    pub fn compile_with_evidence(case: &Case, mode: &str) -> Result<(Self, CompilationEvidence)> {
        Self::compile_evidence(NativeSource::Case(case), mode)
    }

    /// Compile the retained bounded register-pressure fixture.
    pub fn compile_pressure_with_evidence(mode: &str) -> Result<(Self, CompilationEvidence)> {
        Self::compile_evidence(NativeSource::Pressure, mode)
    }

    fn compile_evidence(
        source: NativeSource<'_>,
        mode: &str,
    ) -> Result<(Self, CompilationEvidence)> {
        let mut evidence = CompilationEvidence::new(source.case(), mode)?;
        match Self::compile_source(source, mode, false, false, Some(&mut evidence)) {
            Ok((program, _)) => Ok((program, evidence)),
            Err(error) => {
                if evidence.compilation == CheckStatus::NotReached {
                    evidence.compilation = CheckStatus::Fail;
                }
                evidence.detail = Some(format!("{error:#}"));
                Err(CompilationFailure {
                    evidence,
                    source: error,
                }
                .into())
            }
        }
    }

    fn compile_inner(
        case: &Case,
        optimization: &str,
        capture: bool,
        proof_capture: bool,
    ) -> Result<(Self, Option<NativeArtifact>)> {
        Self::compile_source(
            NativeSource::Case(case),
            optimization,
            capture,
            proof_capture,
            None,
        )
    }

    fn compile_source(
        source: NativeSource<'_>,
        mode: &str,
        capture: bool,
        proof_capture: bool,
        mut evidence: Option<&mut CompilationEvidence>,
    ) -> Result<(Self, Option<NativeArtifact>)> {
        let (profile, optimization) = CompilationProfile::from_mode(mode)?;
        if let Some(record) = evidence.as_deref_mut() {
            record.stage = "subject".to_owned();
        }
        let mut flags = settings::builder();
        flags.set("opt_level", optimization)?;
        flags.set("enable_verifier", "true")?;
        flags.set(
            "regalloc_checker",
            if profile.is_checked() {
                "true"
            } else {
                "false"
            },
        )?;
        flags.set("use_colocated_libcalls", "false")?;
        flags.set("is_pic", "false")?;
        if let Some(record) = evidence.as_deref_mut() {
            record.stage = "target".to_owned();
        }
        let mut builder = cranelift_native::builder().map_err(|error| {
            if let Some(record) = evidence.as_deref_mut() {
                record.compilation = CheckStatus::Unsupported;
            }
            anyhow!("unsupported native target: {error}")
        })?;
        if proof_capture && cfg!(target_arch = "x86_64") {
            builder.set("has_bmi2", "false")?;
        }
        let isa = builder.finish(settings::Flags::new(flags))?;
        if let Some(record) = evidence.as_deref_mut() {
            record.configure(isa.as_ref());
            record.stage = "clif_generation".to_owned();
        }
        let mut memory = ExecutableMemory(Some(JITModule::new(JITBuilder::with_isa(
            isa,
            default_libcall_names(),
        ))));
        let module = memory.0.as_mut().expect("module exists until guard drops");
        let function = match source {
            NativeSource::Case(case) => generate_function(case, module.isa().frontend_config())?,
            NativeSource::Pressure => pressure::build_function(module.isa().frontend_config())?,
        };
        verify_native_function(&function, module.isa().flags(), evidence.as_deref_mut())?;
        if let Some(record) = evidence.as_deref_mut() {
            record.stage = "native_compilation".to_owned();
        }
        let id = module.declare_function("generated", Linkage::Local, &function.signature)?;
        let mut context = module.make_context();
        context.func = function;
        context.set_disasm(evidence.is_some());
        let defined = if profile.is_checked() {
            let mut compiler_error = None;
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                compiler_error = module.define_function(id, &mut context).err();
            })) {
                Ok(()) => compiler_error.map_or(Ok(()), Err),
                Err(payload) => {
                    let diagnostic = payload
                        .downcast_ref::<String>()
                        .map(String::as_str)
                        .or_else(|| payload.downcast_ref::<&str>().copied())
                        .unwrap_or("The compiler panic payload is not text");
                    if let Some(record) = evidence.as_deref_mut() {
                        if diagnostic.starts_with("register allocation checker:") {
                            record.stage = "allocation_checker".to_owned();
                            record.allocation_checking = CheckStatus::Fail;
                        } else {
                            record.stage = "compiler_panic".to_owned();
                        }
                    }
                    bail!("Native CLIF compilation panic: {diagnostic}");
                }
            }
        } else {
            module.define_function(id, &mut context)
        };
        if let Err(error) = defined {
            if let Some(record) = evidence.as_deref_mut() {
                match &error {
                    ModuleError::Compilation(cranelift_codegen::CodegenError::Verifier(_)) => {
                        record.stage = "ir_verification".to_owned();
                        record.ir_verification = CheckStatus::Fail;
                    }
                    ModuleError::Compilation(cranelift_codegen::CodegenError::Regalloc(_)) => {
                        record.stage = "allocation_checker".to_owned();
                        record.allocation_checking = CheckStatus::Fail;
                    }
                    ModuleError::Compilation(cranelift_codegen::CodegenError::Unsupported(_)) => {
                        record.compilation = CheckStatus::Unsupported;
                    }
                    ModuleError::Compilation(
                        cranelift_codegen::CodegenError::ImplLimitExceeded
                        | cranelift_codegen::CodegenError::CodeTooLarge,
                    )
                    | ModuleError::Allocation { .. } => {
                        record.compilation = CheckStatus::Exhausted;
                    }
                    _ => {}
                }
            }
            return Err(error).context("native CLIF compilation failed");
        }
        if let Some(record) = evidence.as_deref_mut() {
            if profile.is_checked() {
                record.allocation_checking = CheckStatus::Pass;
            }
            record.stage = "native_finalization".to_owned();
        }
        let compiled = context.compiled_code().context("Native code is absent")?;
        if capture && !compiled.buffer.relocs().is_empty() {
            bail!("Native artifact capture does not support external relocations");
        }
        module
            .finalize_definitions()
            .context("native executable memory finalization failed")?;
        let address = module.get_finalized_function(id);
        let final_bytes = if capture || evidence.is_some() {
            // SAFETY: Finalization puts the initialized bytes of exactly this length in one live
            // allocation, and the slice stays local to its owner.
            Some(unsafe { std::slice::from_raw_parts(address, compiled.code_buffer().len()) })
        } else {
            None
        };
        if let Some(record) = evidence {
            record.disassembly = compiled.vcode.clone();
            record.machine_code_blake3 = Some(
                blake3::hash(final_bytes.expect("Capture needs code bytes"))
                    .to_hex()
                    .to_string(),
            );
            for (label, ranges) in &compiled.value_labels_ranges {
                for range in ranges {
                    let stack_offset = match range.loc {
                        cranelift_codegen::LabelValueLoc::CFAOffset(offset) => Some(offset),
                        cranelift_codegen::LabelValueLoc::Reg(_) => None,
                    };
                    record.value_locations.push(ValueLocationRange {
                        value_label: label.as_u32(),
                        start: range.start,
                        end: range.end,
                        location: format!("{:?}", range.loc),
                        stack_offset,
                    });
                    if let Some(offset) = stack_offset {
                        record.stack_value_ranges.push(StackValueRange {
                            value_label: label.as_u32(),
                            start: range.start,
                            end: range.end,
                            offset,
                        });
                    }
                }
            }
            record
                .value_locations
                .sort_by_key(|range| (range.value_label, range.start, range.end));
            record
                .stack_value_ranges
                .sort_by_key(|range| (range.value_label, range.start, range.end));
            record.compilation = CheckStatus::Pass;
            record.stage = "complete".to_owned();
        }
        let artifact = capture.then(|| NativeArtifact {
            code_address: address.addr(),
            bytes: final_bytes.expect("Capture needs code bytes").to_vec(),
            target: module.isa().triple().to_string(),
            optimization: optimization.to_owned(),
            compiler: compilation::COMPILER.to_owned(),
            flags: module.isa().flags().to_string(),
            isa_flags: module
                .isa()
                .isa_flags()
                .iter()
                .map(ToString::to_string)
                .collect(),
            call_convention: context.func.signature.call_conv.to_string(),
        });
        let function = if let Some(buffers) = source.case().and_then(|case| case.buffers.as_ref()) {
            NativeFunction::Buffered {
                // SAFETY: The finalized entry point uses the host C convention, with two
                // I64 words, two native pointers, and an I64 result.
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
            // SAFETY: Both scalar sources use the host C convention for two I64 words and
            // one I64 result, which have the same ABI representation as u64.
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
                    // SAFETY: The entry point uses the scalar host C ABI, and the borrow
                    // of self keeps the executable allocation live.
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
                    // SAFETY: The borrow keeps the buffered C entry point live.
                    //
                    // Case::validate bounds accesses to the checked shape of two initialized,
                    // aligned, disjoint arrays, and the output is exclusive to this call.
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

    const MODES: [&str; 7] = [
        "interpreter",
        "none",
        "speed",
        "speed_and_size",
        "checked-none",
        "checked-speed",
        "checked-speed_and_size",
    ];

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
                Step::branch(Condition::SignedLess, 0, Op::Add, Op::Sub, u64::MAX),
                Step::repeat(32, Op::RotateLeft, 64),
                Step::branch(
                    Condition::UnsignedLess,
                    u64::MAX,
                    Op::SignedShr,
                    Op::Shl,
                    65,
                ),
                Step::repeat(0, Op::Mul, 1),
                Step::repeat(3, Op::Add, u64::MAX),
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
                steps: vec![Step::scalar(op, 0)],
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
        case.steps = vec![Step::repeat(u32::MAX, Op::Add, 0)];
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

    #[test]
    fn pressure_loop_matches_wrapping_arithmetic_across_all_iteration_counts() {
        let mut case = generate(0, 3);
        case.steps.clear();
        case.inputs = [0, 1, 1 << 63, u64::MAX]
            .into_iter()
            .flat_map(|a| (0..8).map(move |count| [a, u64::MAX - count]))
            .collect();
        let expected: Vec<_> = case
            .inputs
            .iter()
            .map(|&[a, b]| pressure::reference(a, b))
            .collect();
        let (program, evidence) =
            NativeProgram::compile_pressure_with_evidence("checked-speed").unwrap();
        assert_eq!(program.execute(&case), expected);
        assert!(
            evidence.value_locations.iter().any(|stack| {
                stack.stack_offset.is_some()
                    && evidence.value_locations.iter().any(|register| {
                        register.value_label == stack.value_label
                            && register.stack_offset.is_none()
                            && register.start >= stack.end
                    })
            }),
            "The fixture must retain an actual spilled value and a later register range"
        );
    }

    #[test]
    fn allocation_control_rejects_a_different_live_value() {
        let control = allocation_control::run().unwrap();
        assert!(matches!(
            control.positive,
            allocation_control::CheckerOutcome::Pass
        ));
        assert!(matches!(
            control.damaged,
            allocation_control::CheckerOutcome::Rejected {
                intended_defect: true,
                ..
            }
        ));
        assert!(control.passed);
    }

    #[test]
    fn invalid_ir_retains_verifier_failure_before_allocation() {
        let case = generate(1, 3);
        let mut function = generate_function(&case, frontend_config().unwrap()).unwrap();
        function.signature.returns.push(AbiParam::new(types::I64));
        let flags = settings::Flags::new(settings::builder());
        let mut evidence = CompilationEvidence::new(Some(&case), "checked-none").unwrap();
        assert!(verify_native_function(&function, &flags, Some(&mut evidence)).is_err());
        assert_eq!(evidence.ir_verification, CheckStatus::Fail);
        assert_eq!(evidence.allocation_checking, CheckStatus::NotReached);
        assert_eq!(evidence.compilation, CheckStatus::NotReached);
    }
}
