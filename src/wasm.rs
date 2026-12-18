use crate::case::Case;
use crate::evaluator::{Condition, Operand, SLOTS, Step};
use crate::integer::Op;
use anyhow::{Context, Result, bail};
use wasm_encoder::{
    BlockType, CodeSection, ExportKind, ExportSection, Function, FunctionSection, Instruction,
    MemArg, MemorySection, MemoryType, Module, TypeSection, ValType,
};
use wasmtime::{Config, Engine, Linker, Store, Strategy};

#[cfg(feature = "spacewasm")]
mod spacewasm;

pub const WASMTIME_VERSION: &str = "50.0.0";
pub const SPACEWASM_REVISION: &str = "778a37dd52c37af1a12179f9f7c4aa296c2e60c6";
pub const STRATEGIES: [&str; 3] = ["cranelift", "winch", "spacewasm"];

pub const BUFFER_INPUT_OFFSET: usize = 0;
pub const BUFFER_OUTPUT_OFFSET: usize = crate::case::MAX_BUFFER_WORDS * 8;

/// Return the engine, source identity, and execution category.
pub fn engine_identity(strategy: &str) -> Result<(&'static str, &'static str, &'static str)> {
    match strategy {
        "cranelift" | "winch" => Ok(("wasmtime", WASMTIME_VERSION, "jit_execution")),
        "spacewasm" if cfg!(feature = "spacewasm") => {
            Ok(("spacewasm", SPACEWASM_REVISION, "interpreter_execution"))
        }
        "spacewasm" => Err(crate::rust_backend::UnavailableTool {
            tool: "spacewasm".into(),
            detail: "The binary lacks the spacewasm feature.".into(),
        }
        .into()),
        _ => bail!("unknown Wasm strategy {strategy:?}"),
    }
}

const X: u32 = 0;
const Y: u32 = 1;
const COUNT: u32 = 2;
const INDEX: u32 = 3;
const RHS: u32 = 4;
// Case schema 2 adds these locals. The i64 locals come first, then the i32 locals.
const FIRST: u32 = 5;
const SLOT: u32 = 6;
const CHECKSUM: u32 = SLOT + SLOTS as u32;
const LEFT: u32 = CHECKSUM + 1;
const RIGHT: u32 = LEFT + 1;
const LEFT_32: u32 = RIGHT + 1;
const RIGHT_32: u32 = LEFT_32 + 1;
const GUARD: u32 = RIGHT_32 + 1;
const OBSERVED_I64_LOCALS: usize = (LEFT_32 - COUNT) as usize;
const OBSERVED_I32_LOCALS: usize = (GUARD + 1 - LEFT_32) as usize;

/// Encode the case as a Core Wasm module without imports.
pub fn encode(case: &Case) -> Result<Vec<u8>> {
    case.validate()?;
    let observed = case.observes_every_step();

    let mut types = TypeSection::new();
    types
        .ty()
        .function([ValType::I64, ValType::I64], [ValType::I64]);
    let mut functions = FunctionSection::new();
    functions.function(0);
    let mut exports = ExportSection::new();
    exports.export("generated", ExportKind::Func, 0);
    let mut memories = MemorySection::new();
    if case.buffers.is_some() {
        memories.memory(MemoryType {
            minimum: 1,
            maximum: Some(1),
            memory64: false,
            shared: false,
            page_size_log2: None,
        });
        exports.export("memory", ExportKind::Memory, 0);
    }

    let has_loop = case
        .steps
        .iter()
        .any(|step| matches!(step, Step::Loop { .. }));
    let (wide_locals, narrow_locals) = if observed {
        (OBSERVED_I64_LOCALS, OBSERVED_I32_LOCALS)
    } else {
        (if has_loop { 3 } else { 0 }, 0)
    };
    let mut function = Function::new_with_locals_types(
        std::iter::repeat_n(ValType::I64, wide_locals)
            .chain(std::iter::repeat_n(ValType::I32, narrow_locals)),
    );
    if observed {
        function.instruction(&Instruction::LocalGet(X));
        function.instruction(&Instruction::LocalSet(FIRST));
    }
    if let Some(buffers) = &case.buffers {
        for index in 0..buffers.output_len {
            function.instruction(&Instruction::I32Const(0));
            function.instruction(&Instruction::I64Const(0));
            function.instruction(&Instruction::I64Store(buffer_memarg(
                BUFFER_OUTPUT_OFFSET,
                index,
            )));
        }
    }
    for step in &case.steps {
        match *step {
            Step::Scalar {
                op,
                immediate,
                operand,
                ..
            } => {
                emit_scalar(&mut function, op, operand, immediate);
                function.instruction(&Instruction::LocalSet(X));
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
                if select {
                    // Wasm select takes the then value, the else value, and the condition.
                    emit_scalar(&mut function, then_op, operand, immediate);
                    emit_scalar(&mut function, else_op, operand, immediate);
                    emit_condition(&mut function, condition, pivot, mask);
                    function.instruction(&Instruction::Select);
                } else {
                    emit_condition(&mut function, condition, pivot, mask);
                    function.instruction(&Instruction::If(BlockType::Result(ValType::I64)));
                    emit_scalar(&mut function, then_op, operand, immediate);
                    function.instruction(&Instruction::Else);
                    emit_scalar(&mut function, else_op, operand, immediate);
                    function.instruction(&Instruction::End);
                }
                function.instruction(&Instruction::LocalSet(X));
            }
            Step::Switch { ref cases, default } => {
                emit_switch(&mut function, cases, default);
            }
            Step::Loop {
                limit,
                op,
                immediate,
                operand,
            } => {
                function.instruction(&Instruction::LocalGet(Y));
                function.instruction(&Instruction::I64Const(i64::from(limit) + 1));
                function.instruction(&Instruction::I64RemU);
                function.instruction(&Instruction::LocalSet(COUNT));
                emit_operand(&mut function, operand, immediate);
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
                emit_op(&mut function, Ty::I64, 64, op);
                function.instruction(&Instruction::LocalSet(X));
                function.instruction(&Instruction::LocalGet(INDEX));
                function.instruction(&Instruction::I64Const(1));
                function.instruction(&Instruction::I64Add);
                function.instruction(&Instruction::LocalSet(INDEX));
                function.instruction(&Instruction::Br(0));
                function.instruction(&Instruction::End);
                function.instruction(&Instruction::End);
            }
            Step::Load { index } => {
                function.instruction(&Instruction::I32Const(0));
                function.instruction(&Instruction::I64Load(buffer_memarg(
                    BUFFER_INPUT_OFFSET,
                    index,
                )));
                function.instruction(&Instruction::LocalSet(X));
            }
            Step::Store { index } => {
                function.instruction(&Instruction::I32Const(0));
                function.instruction(&Instruction::LocalGet(X));
                function.instruction(&Instruction::I64Store(buffer_memarg(
                    BUFFER_OUTPUT_OFFSET,
                    index,
                )));
            }
            Step::Save { slot } => {
                function.instruction(&Instruction::LocalGet(X));
                function.instruction(&Instruction::LocalSet(SLOT + slot as u32));
            }
            Step::Narrow {
                bits,
                signed,
                op,
                immediate,
                operand,
            } => {
                function.instruction(&Instruction::LocalGet(X));
                emit_operand(&mut function, operand, immediate);
                emit_narrow(&mut function, bits, signed, op);
                function.instruction(&Instruction::LocalSet(X));
            }
        }
        if observed {
            // h = rotl(h, 7) ^ x
            function.instruction(&Instruction::LocalGet(CHECKSUM));
            function.instruction(&Instruction::I64Const(7));
            function.instruction(&Instruction::I64Rotl);
            function.instruction(&Instruction::LocalGet(X));
            function.instruction(&Instruction::I64Xor);
            function.instruction(&Instruction::LocalSet(CHECKSUM));
        }
    }
    function.instruction(&Instruction::LocalGet(if observed { CHECKSUM } else { X }));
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
    if case.buffers.is_some() {
        module.section(&memories);
    }
    module.section(&exports);
    module.section(&code);
    Ok(module.finish())
}

fn emit_switch(function: &mut Function, cases: &[(u64, Op, u64)], default: (Op, u64)) {
    function.instruction(&Instruction::Block(BlockType::Empty));
    let bounds = cases
        .iter()
        .map(|arm| arm.0)
        .min()
        .zip(cases.iter().map(|arm| arm.0).max());
    if let Some((minimum, maximum)) = bounds.filter(|(minimum, maximum)| maximum - minimum < 256) {
        let width = (maximum - minimum + 1) as usize;
        let depth = cases.len() as u32;
        let mut targets = vec![depth; width];
        function.instruction(&Instruction::Block(BlockType::Empty));
        for (index, &(label, _, _)) in cases.iter().enumerate().rev() {
            function.instruction(&Instruction::Block(BlockType::Empty));
            targets[(label - minimum) as usize] = index as u32;
        }
        function.instruction(&Instruction::LocalGet(X));
        function.instruction(&Instruction::I64Const(minimum as i64));
        function.instruction(&Instruction::I64Sub);
        function.instruction(&Instruction::I64Const(width as i64));
        function.instruction(&Instruction::I64GeU);
        function.instruction(&Instruction::BrIf(depth));
        function.instruction(&Instruction::LocalGet(X));
        function.instruction(&Instruction::I64Const(minimum as i64));
        function.instruction(&Instruction::I64Sub);
        function.instruction(&Instruction::I32WrapI64);
        function.instruction(&Instruction::BrTable((&targets[..]).into(), depth));
        for (index, &(_, op, immediate)) in cases.iter().enumerate() {
            function.instruction(&Instruction::End);
            emit_scalar(function, op, Operand::Mixed, immediate);
            function.instruction(&Instruction::LocalSet(X));
            function.instruction(&Instruction::Br(depth - index as u32));
        }
        function.instruction(&Instruction::End);
    } else {
        for &(label, op, immediate) in cases {
            function.instruction(&Instruction::LocalGet(X));
            function.instruction(&Instruction::I64Const(label as i64));
            function.instruction(&Instruction::I64Eq);
            function.instruction(&Instruction::If(BlockType::Empty));
            emit_scalar(function, op, Operand::Mixed, immediate);
            function.instruction(&Instruction::LocalSet(X));
            function.instruction(&Instruction::Br(1));
            function.instruction(&Instruction::End);
        }
    }
    emit_scalar(function, default.0, Operand::Mixed, default.1);
    function.instruction(&Instruction::LocalSet(X));
    function.instruction(&Instruction::End);
}

/// Execute the case with the selected Wasm engine.
pub fn run(case: &Case, strategy: &str) -> Result<Vec<u64>> {
    let bytes = encode(case)?;
    run_encoded(case, &bytes, strategy)
}

/// Execute the supplied Core Wasm bytes with the case inputs.
pub fn run_encoded(case: &Case, bytes: &[u8], strategy: &str) -> Result<Vec<u64>> {
    case.validate()?;
    engine_identity(strategy)?;
    #[cfg(feature = "spacewasm")]
    if strategy == "spacewasm" {
        return spacewasm::run(case, bytes);
    }
    let selected = match strategy {
        "cranelift" => Strategy::Cranelift,
        "winch" => Strategy::Winch,
        _ => bail!("unknown Wasm strategy {strategy:?}"),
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
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap("host", "sub", |x: i64, y: i64| x.wrapping_sub(y))
        .map_err(runtime_error)
        .context("cannot bind the host sub import")?;
    let instance = linker
        .instantiate(&mut store, &module)
        .map_err(runtime_error)
        .with_context(|| format!("Wasmtime {strategy} instance creation failed"))?;
    let generated = instance
        .get_typed_func::<(i64, i64), i64>(&mut store, "generated")
        .map_err(runtime_error)
        .context("invalid generated Wasm function export")?;
    let memory = if case.buffers.is_some() {
        Some(
            instance
                .get_memory(&mut store, "memory")
                .context("buffered Wasm memory export is absent or invalid")?,
        )
    } else {
        None
    };
    let mut results = Vec::with_capacity(case.output_word_count());
    for (index, &[a, b]) in case.inputs.iter().enumerate() {
        if let Some(memory) = memory {
            initialize_wasmtime_buffers(case, memory, &mut store)?;
        }
        let result = generated
            .call(&mut store, (a as i64, b as i64))
            .map_err(runtime_error)
            .with_context(|| format!("Wasmtime {strategy} input {index} execution failed"))?;
        results.push(result as u64);
        if let Some(memory) = memory {
            append_wasmtime_output(case, memory, &store, &mut results)?;
        }
    }
    Ok(results)
}

/// Write the case input words to the exported linear memory.
pub fn initialize_wasmtime_buffers<T>(
    case: &Case,
    memory: wasmtime::Memory,
    store: &mut Store<T>,
) -> Result<()> {
    if let Some(buffers) = &case.buffers {
        for (index, word) in buffers.input.iter().enumerate() {
            memory
                .write(
                    &mut *store,
                    BUFFER_INPUT_OFFSET + index * 8,
                    &word.to_le_bytes(),
                )
                .context("Wasm input memory write failed")?;
        }
    }
    Ok(())
}

/// Append output words after the scalar result for one invocation.
pub fn append_wasmtime_output<T>(
    case: &Case,
    memory: wasmtime::Memory,
    store: &Store<T>,
    values: &mut Vec<u64>,
) -> Result<()> {
    if let Some(buffers) = &case.buffers {
        let data = memory.data(store);
        let output = data
            .get(BUFFER_OUTPUT_OFFSET..BUFFER_OUTPUT_OFFSET + buffers.output_len * 8)
            .context("Wasm output memory read failed")?;
        for word in output.as_chunks::<8>().0 {
            values.push(u64::from_le_bytes(*word));
        }
    }
    Ok(())
}

fn buffer_memarg(base: usize, index: usize) -> MemArg {
    MemArg {
        offset: (base + index * 8) as u64,
        align: 3,
        memory_index: 0,
    }
}

fn runtime_error(error: wasmtime::Error) -> anyhow::Error {
    anyhow::Error::from_boxed(error.into_boxed_dyn_error())
}

/// Push the schema 1 right operand `y ^ immediate`.
fn emit_mixed(function: &mut Function, immediate: u64) {
    function.instruction(&Instruction::LocalGet(Y));
    function.instruction(&Instruction::I64Const(immediate as i64));
    function.instruction(&Instruction::I64Xor);
}

/// Push the right operand. Only Mixed and Constant read the immediate.
fn emit_operand(function: &mut Function, operand: Operand, immediate: u64) {
    match operand {
        Operand::Mixed => emit_mixed(function, immediate),
        Operand::Constant => {
            function.instruction(&Instruction::I64Const(immediate as i64));
        }
        Operand::Input => {
            function.instruction(&Instruction::LocalGet(Y));
        }
        Operand::First => {
            function.instruction(&Instruction::LocalGet(FIRST));
        }
        Operand::Saved(slot) => {
            function.instruction(&Instruction::LocalGet(SLOT + slot as u32));
        }
    }
}

fn emit_scalar(function: &mut Function, op: Op, operand: Operand, immediate: u64) {
    function.instruction(&Instruction::LocalGet(X));
    emit_operand(function, operand, immediate);
    emit_op(function, Ty::I64, 64, op);
}

/// Push the branch condition, which compares x with `y ^ pivot`.
/// A masked Equal tests `((x ^ c) & mask) == 0`.
fn emit_condition(function: &mut Function, condition: Condition, pivot: u64, mask: u64) {
    function.instruction(&Instruction::LocalGet(X));
    emit_mixed(function, pivot);
    match condition {
        Condition::Equal if mask != u64::MAX => {
            function.instruction(&Instruction::I64Xor);
            function.instruction(&Instruction::I64Const(mask as i64));
            function.instruction(&Instruction::I64And);
            function.instruction(&Instruction::I64Eqz);
        }
        Condition::Equal => {
            function.instruction(&Instruction::I64Eq);
        }
        Condition::UnsignedLess => {
            function.instruction(&Instruction::I64LtU);
        }
        Condition::SignedLess => {
            function.instruction(&Instruction::I64LtS);
        }
    }
}

/// The Wasm integer type of one lowered operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ty {
    I32,
    I64,
}

impl Ty {
    fn pick(
        self,
        narrow: Instruction<'static>,
        wide: Instruction<'static>,
    ) -> Instruction<'static> {
        match self {
            Ty::I32 => narrow,
            Ty::I64 => wide,
        }
    }

    /// A constant of this type. An i32 constant keeps the low 32 bits.
    fn constant(self, value: i64) -> Instruction<'static> {
        match self {
            Ty::I32 => Instruction::I32Const(value as i32),
            Ty::I64 => Instruction::I64Const(value),
        }
    }

    /// The scratch locals that hold x and rhs.
    fn scratch(self) -> (u32, u32) {
        match self {
            Ty::I32 => (LEFT_32, RIGHT_32),
            Ty::I64 => (LEFT, RIGHT),
        }
    }
}

/// Replace x and rhs on the stack with `apply(op, x, rhs)`.
///
/// Core Wasm masks shift and rotate counts to the type width.
/// Division traps on a zero divisor and on the overflowing quotient. A guard
/// selects divisor one, so no division traps, and a second select keeps x.
/// `bits` is the operand width that sets the signed minimum of the guard.
fn emit_op(function: &mut Function, ty: Ty, bits: u32, op: Op) {
    use Instruction::*;
    let (left, right) = ty.scratch();
    match op {
        Op::Add
        | Op::Sub
        | Op::Mul
        | Op::Xor
        | Op::And
        | Op::Or
        | Op::Shl
        | Op::Shr
        | Op::SignedShr
        | Op::RotateLeft => {
            function.instruction(&match op {
                Op::Add => ty.pick(I32Add, I64Add),
                Op::Sub => ty.pick(I32Sub, I64Sub),
                Op::Mul => ty.pick(I32Mul, I64Mul),
                Op::Xor => ty.pick(I32Xor, I64Xor),
                Op::And => ty.pick(I32And, I64And),
                Op::Or => ty.pick(I32Or, I64Or),
                Op::Shl => ty.pick(I32Shl, I64Shl),
                Op::Shr => ty.pick(I32ShrU, I64ShrU),
                Op::SignedShr => ty.pick(I32ShrS, I64ShrS),
                _ => ty.pick(I32Rotl, I64Rotl),
            });
        }
        Op::UnsignedDiv | Op::UnsignedRem | Op::SignedDiv | Op::SignedRem => {
            function.instruction(&LocalSet(right));
            function.instruction(&LocalSet(left));
            function.instruction(&LocalGet(right));
            function.instruction(&ty.pick(I32Eqz, I64Eqz));
            if matches!(op, Op::SignedDiv | Op::SignedRem) {
                function.instruction(&LocalGet(left));
                function.instruction(&ty.constant(i64::MIN >> (64 - bits)));
                function.instruction(&ty.pick(I32Eq, I64Eq));
                function.instruction(&LocalGet(right));
                function.instruction(&ty.constant(-1));
                function.instruction(&ty.pick(I32Eq, I64Eq));
                function.instruction(&I32And);
                function.instruction(&I32Or);
            }
            function.instruction(&LocalSet(GUARD));
            function.instruction(&LocalGet(left));
            function.instruction(&LocalGet(left));
            function.instruction(&ty.constant(1));
            function.instruction(&LocalGet(right));
            function.instruction(&LocalGet(GUARD));
            function.instruction(&Select);
            function.instruction(&match op {
                Op::UnsignedDiv => ty.pick(I32DivU, I64DivU),
                Op::UnsignedRem => ty.pick(I32RemU, I64RemU),
                Op::SignedDiv => ty.pick(I32DivS, I64DivS),
                _ => ty.pick(I32RemS, I64RemS),
            });
            function.instruction(&LocalGet(GUARD));
            function.instruction(&Select);
        }
        Op::UnsignedMin | Op::UnsignedMax | Op::SignedMin | Op::SignedMax => {
            // Select x when x < rhs for a minimum, or when x > rhs for a maximum.
            function.instruction(&LocalSet(right));
            function.instruction(&LocalSet(left));
            function.instruction(&LocalGet(left));
            function.instruction(&LocalGet(right));
            function.instruction(&LocalGet(left));
            function.instruction(&LocalGet(right));
            function.instruction(&match op {
                Op::UnsignedMin => ty.pick(I32LtU, I64LtU),
                Op::UnsignedMax => ty.pick(I32GtU, I64GtU),
                Op::SignedMin => ty.pick(I32LtS, I64LtS),
                _ => ty.pick(I32GtS, I64GtS),
            });
            function.instruction(&Select);
        }
        Op::LeadingZeros | Op::TrailingZeros | Op::PopCount => {
            // The right operand has no effect.
            function.instruction(&Drop);
            function.instruction(&match op {
                Op::LeadingZeros => ty.pick(I32Clz, I64Clz),
                Op::TrailingZeros => ty.pick(I32Ctz, I64Ctz),
                _ => ty.pick(I32Popcnt, I64Popcnt),
            });
        }
        Op::ByteSwap => {
            // Core Wasm has no byte swap. Each round swaps adjacent groups of 8, then 16 bits.
            // A final rotation by half the width swaps the two halves.
            function.instruction(&Drop);
            function.instruction(&LocalSet(left));
            let rounds: &[(i64, i64)] = match ty {
                Ty::I32 => &[(0x00ff_00ff, 8)],
                Ty::I64 => &[(0x00ff_00ff_00ff_00ff, 8), (0x0000_ffff_0000_ffff, 16)],
            };
            for &(mask, shift) in rounds {
                function.instruction(&LocalGet(left));
                function.instruction(&ty.constant(mask));
                function.instruction(&ty.pick(I32And, I64And));
                function.instruction(&ty.constant(shift));
                function.instruction(&ty.pick(I32Shl, I64Shl));
                function.instruction(&LocalGet(left));
                function.instruction(&ty.constant(shift));
                function.instruction(&ty.pick(I32ShrU, I64ShrU));
                function.instruction(&ty.constant(mask));
                function.instruction(&ty.pick(I32And, I64And));
                function.instruction(&ty.pick(I32Or, I64Or));
                function.instruction(&LocalSet(left));
            }
            function.instruction(&LocalGet(left));
            function.instruction(&ty.pick(I32Const(16), I64Const(32)));
            function.instruction(&ty.pick(I32Rotl, I64Rotl));
        }
    }
}

/// The form of one i32 operand that a narrow operation reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Extension {
    /// Any bits above the width. The low bits of the result do not read them.
    Any,
    Zero,
    Sign,
    /// A shift count below the width.
    Count,
}

/// Convert the i32 on the stack to the extension for a width below 32 bits.
///
/// A 32-bit value needs no conversion, because i32 shifts mask the count to five bits.
/// Sign extension uses a shift pair, because spacewasm lacks the sign-extension instructions.
fn emit_extension(function: &mut Function, bits: u32, extension: Extension) {
    if bits == 32 {
        return;
    }
    let unused = (32 - bits) as i32;
    match extension {
        Extension::Any => {}
        Extension::Zero => {
            function.instruction(&Instruction::I32Const(((1_u32 << bits) - 1) as i32));
            function.instruction(&Instruction::I32And);
        }
        Extension::Sign => {
            function.instruction(&Instruction::I32Const(unused));
            function.instruction(&Instruction::I32Shl);
            function.instruction(&Instruction::I32Const(unused));
            function.instruction(&Instruction::I32ShrS);
        }
        Extension::Count => {
            function.instruction(&Instruction::I32Const(bits as i32 - 1));
            function.instruction(&Instruction::I32And);
        }
    }
}

/// Replace the i64 values x and rhs on the stack with `apply_narrow(op, bits, signed, x, rhs)`.
///
/// The operation runs on i32 values. Below 32 bits, each operand first takes the
/// extension that the operation reads.
fn emit_narrow(function: &mut Function, bits: u32, signed: bool, op: Op) {
    use Instruction::*;
    let below = bits < 32;
    let (x_form, rhs_form) = match op {
        Op::Add | Op::Sub | Op::Mul | Op::Xor | Op::And | Op::Or | Op::TrailingZeros => {
            (Extension::Any, Extension::Any)
        }
        Op::Shl => (Extension::Any, Extension::Count),
        Op::Shr | Op::RotateLeft => (Extension::Zero, Extension::Count),
        Op::SignedShr => (Extension::Sign, Extension::Count),
        Op::UnsignedDiv | Op::UnsignedRem | Op::UnsignedMin | Op::UnsignedMax => {
            (Extension::Zero, Extension::Zero)
        }
        Op::SignedDiv | Op::SignedRem | Op::SignedMin | Op::SignedMax => {
            (Extension::Sign, Extension::Sign)
        }
        Op::LeadingZeros | Op::PopCount | Op::ByteSwap => (Extension::Zero, Extension::Any),
    };
    function.instruction(&I32WrapI64);
    function.instruction(&LocalSet(RIGHT_32));
    function.instruction(&I32WrapI64);
    emit_extension(function, bits, x_form);
    if op == Op::TrailingZeros && below {
        // The bit at the width stops the count at the width.
        function.instruction(&I32Const(1 << bits));
        function.instruction(&I32Or);
    }
    function.instruction(&LocalGet(RIGHT_32));
    emit_extension(function, bits, rhs_form);
    if op == Op::RotateLeft && below {
        // (n << s) | (n >> (bits - s)). A zero count shifts n right by bits, which clears it.
        function.instruction(&LocalSet(RIGHT_32));
        function.instruction(&LocalSet(LEFT_32));
        function.instruction(&LocalGet(LEFT_32));
        function.instruction(&LocalGet(RIGHT_32));
        function.instruction(&I32Shl);
        function.instruction(&LocalGet(LEFT_32));
        function.instruction(&I32Const(bits as i32));
        function.instruction(&LocalGet(RIGHT_32));
        function.instruction(&I32Sub);
        function.instruction(&I32ShrU);
        function.instruction(&I32Or);
    } else {
        emit_op(function, Ty::I32, bits, op);
    }
    if below {
        match op {
            Op::LeadingZeros => {
                function.instruction(&I32Const((32 - bits) as i32));
                function.instruction(&I32Sub);
            }
            Op::ByteSwap => {
                function.instruction(&I32Const((32 - bits) as i32));
                function.instruction(&I32ShrU);
            }
            _ => {}
        }
    }
    if signed {
        emit_extension(function, bits, Extension::Sign);
        function.instruction(&I64ExtendI32S);
    } else {
        emit_extension(function, bits, Extension::Zero);
        function.instruction(&I64ExtendI32U);
    }
}

#[cfg(test)]
mod tests {
    use wasmtime::Instance;

    use super::*;
    use crate::case::{
        GenerationProfile, MAX_INPUTS, MAX_LOOP_LIMIT, MAX_STEPS, OBSERVED_SCHEMA, SCHEMA,
        generate, generate_with_profile,
    };
    use crate::integer::NARROW_BITS;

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
            buffers: None,
            contract: None,
        }
    }

    fn assert_model(case: &Case) {
        let expected = case.expected();
        for strategy in STRATEGIES
            .into_iter()
            .filter(|strategy| *strategy != "spacewasm" || cfg!(feature = "spacewasm"))
        {
            assert_eq!(
                run(case, strategy).unwrap(),
                expected,
                "strategy {strategy}, steps {:?}",
                case.steps
            );
        }
    }

    #[test]
    fn switch_corpus_matches_every_strategy() {
        for (_, case) in crate::switch::corpus() {
            assert_model(&case);
        }
    }

    #[test]
    fn buffered_operations_match_flattened_words_in_every_strategy() {
        let mut source = case(vec![
            Step::Store { index: 15 },
            Step::Load { index: 0 },
            Step::Store { index: 0 },
            Step::Load { index: 15 },
            Step::scalar(Op::Add, u64::MAX),
            Step::branch(
                Condition::SignedLess,
                1 << 63,
                Op::RotateLeft,
                Op::SignedShr,
                63,
            ),
            Step::repeat(MAX_LOOP_LIMIT, Op::Xor, 17),
            Step::Store { index: 14 },
        ]);
        source.buffers = Some(crate::case::Buffers {
            input: (0..crate::case::MAX_BUFFER_WORDS)
                .map(|index| {
                    if index == 0 {
                        u64::MAX
                    } else {
                        1u64 << (index + 48)
                    }
                })
                .collect(),
            output_len: crate::case::MAX_BUFFER_WORDS,
        });
        let bytes = encode(&source).unwrap();
        let expected = source.expected();
        assert_eq!(expected.len(), source.output_word_count());
        for strategy in STRATEGIES
            .into_iter()
            .filter(|strategy| *strategy != "spacewasm" || cfg!(feature = "spacewasm"))
        {
            assert_eq!(
                run_encoded(&source, &bytes, strategy).unwrap(),
                expected,
                "{strategy}"
            );
        }
    }

    #[test]
    fn buffered_execution_reads_current_input_memory() {
        let mut source = case(vec![Step::Load { index: 0 }, Step::Store { index: 0 }]);
        source.buffers = Some(crate::case::Buffers {
            input: vec![0],
            output_len: 2,
        });
        let bytes = encode(&source).unwrap();
        source.buffers.as_mut().unwrap().input[0] = u64::MAX;
        for strategy in STRATEGIES
            .into_iter()
            .filter(|strategy| *strategy != "spacewasm" || cfg!(feature = "spacewasm"))
        {
            assert_eq!(
                run_encoded(&source, &bytes, strategy).unwrap(),
                source.expected()
            );
        }
    }

    #[test]
    fn buffered_function_resets_output_on_every_wasmtime_call() {
        let mut source = case(vec![Step::Store { index: 0 }]);
        source.inputs.truncate(2);
        source.buffers = Some(crate::case::Buffers {
            input: vec![],
            output_len: 2,
        });
        let bytes = encode(&source).unwrap();
        for strategy in [Strategy::Cranelift, Strategy::Winch] {
            let mut config = Config::new();
            config.strategy(strategy);
            let engine = Engine::new(&config).unwrap();
            let module = wasmtime::Module::from_binary(&engine, &bytes).unwrap();
            let mut store = Store::new(&engine, ());
            let instance = Instance::new(&mut store, &module, &[]).unwrap();
            let function = instance
                .get_typed_func::<(i64, i64), i64>(&mut store, "generated")
                .unwrap();
            let memory = instance.get_memory(&mut store, "memory").unwrap();
            let mut values = Vec::new();
            for &[a, b] in &source.inputs {
                memory
                    .write(&mut store, BUFFER_OUTPUT_OFFSET, &[255; 16])
                    .unwrap();
                values.push(function.call(&mut store, (a as i64, b as i64)).unwrap() as u64);
                append_wasmtime_output(&source, memory, &store, &mut values).unwrap();
            }
            assert_eq!(values, source.expected());
        }
    }

    #[test]
    fn empty_buffers_preserve_scalar_results() {
        let mut source = case(vec![]);
        source.buffers = Some(crate::case::Buffers {
            input: vec![],
            output_len: 0,
        });
        assert_model(&source);
    }

    #[test]
    fn buffered_memory_failures_do_not_return_values() {
        fn memory_module(pages: u64, body: &[Instruction<'_>]) -> Vec<u8> {
            let mut types = TypeSection::new();
            types
                .ty()
                .function([ValType::I64, ValType::I64], [ValType::I64]);
            let mut functions = FunctionSection::new();
            functions.function(0);
            let mut memories = MemorySection::new();
            memories.memory(MemoryType {
                minimum: pages,
                maximum: Some(pages),
                memory64: false,
                shared: false,
                page_size_log2: None,
            });
            let mut exports = ExportSection::new();
            exports.export("generated", ExportKind::Func, 0);
            exports.export("memory", ExportKind::Memory, 0);
            let mut function = Function::new([]);
            for instruction in body {
                function.instruction(instruction);
            }
            function.instruction(&Instruction::End);
            let mut code = CodeSection::new();
            code.function(&function);
            let mut module = Module::new();
            module.section(&types);
            module.section(&functions);
            module.section(&memories);
            module.section(&exports);
            module.section(&code);
            module.finish()
        }
        let mut source = case(vec![]);
        source.inputs.truncate(1);
        let missing_memory = encode(&source).unwrap();
        let no_memory = memory_module(0, &[Instruction::LocalGet(0)]);
        let invalid_access = memory_module(
            1,
            &[
                Instruction::I32Const(65536),
                Instruction::I64Load(buffer_memarg(0, 0)),
            ],
        );
        for strategy in STRATEGIES
            .into_iter()
            .filter(|strategy| *strategy != "spacewasm" || cfg!(feature = "spacewasm"))
        {
            source.buffers = Some(crate::case::Buffers {
                input: vec![1],
                output_len: 1,
            });
            assert!(run_encoded(&source, &missing_memory, strategy).is_err());
            assert!(run_encoded(&source, &no_memory, strategy).is_err());
            assert!(run_encoded(&source, &invalid_access, strategy).is_err());
            source.buffers.as_mut().unwrap().input.clear();
            assert!(run_encoded(&source, &no_memory, strategy).is_err());
        }
    }

    #[test]
    fn encoded_execution_uses_the_supplied_module() {
        let source = case(vec![Step::scalar(Op::Add, 7)]);
        let bytes = encode(&source).unwrap();
        let mut inputs = source.clone();
        inputs.steps.clear();
        assert_ne!(source.expected(), inputs.expected());
        for strategy in STRATEGIES
            .into_iter()
            .filter(|strategy| *strategy != "spacewasm" || cfg!(feature = "spacewasm"))
        {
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
            assert_model(&case(vec![Step::scalar(op, 0)]));
        }
        assert_model(&case(vec![
            Step::scalar(Op::Add, u64::MAX),
            Step::scalar(Op::SignedShr, 1 << 63),
            Step::scalar(Op::RotateLeft, u64::MAX),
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
                assert_model(&case(vec![Step::branch(
                    condition,
                    pivot,
                    Op::Add,
                    Op::Sub,
                    u64::MAX,
                )]));
            }
        }
    }

    #[test]
    fn loops_match_zero_one_and_maximum_counts_for_every_operation() {
        for op in OPS {
            assert_model(&case(vec![Step::repeat(MAX_LOOP_LIMIT, op, 1 << 63)]));
        }
        assert_model(&case(vec![
            Step::repeat(0, Op::Add, u64::MAX),
            Step::repeat(1, Op::Sub, u64::MAX),
            Step::repeat(MAX_LOOP_LIMIT, Op::Xor, 17),
            Step::repeat(MAX_LOOP_LIMIT, Op::Add, 63),
        ]));
    }

    #[test]
    fn mixed_control_flow_matches_the_model_at_the_step_limit() {
        for seed in [0, u64::MAX] {
            assert_model(&generate(seed, MAX_STEPS));
        }
    }

    fn observed(steps: Vec<Step>) -> Case {
        let mut source = case(steps);
        source.schema = OBSERVED_SCHEMA;
        source
    }

    /// Two steps that set x to the word that `last` makes.
    fn reset(last: Step) -> [Step; 2] {
        [
            Step::Scalar {
                op: Op::And,
                immediate: 0,
                operand: Operand::Constant,
                wide: false,
            },
            last,
        ]
    }

    fn constant(immediate: u64) -> Step {
        Step::Scalar {
            op: Op::Or,
            immediate,
            operand: Operand::Constant,
            wide: false,
        }
    }

    #[test]
    fn schema_2_operations_match_every_operand_kind() {
        for op in Op::ALL {
            let scalar = |operand, immediate| Step::Scalar {
                op,
                immediate,
                operand,
                wide: false,
            };
            assert_model(&observed(vec![
                Step::Save { slot: 3 },
                scalar(Operand::Constant, 0),
                scalar(Operand::Constant, u64::MAX),
                scalar(Operand::Constant, 1 << 63),
                scalar(Operand::Input, 0),
                scalar(Operand::First, 0),
                scalar(Operand::Saved(3), 0),
                scalar(Operand::Saved(0), 0),
                scalar(Operand::Mixed, 7),
                Step::Loop {
                    limit: MAX_LOOP_LIMIT,
                    op,
                    immediate: 5,
                    operand: Operand::First,
                },
            ]));
        }
    }

    #[test]
    fn narrow_steps_match_every_width_operation_and_extension() {
        for bits in NARROW_BITS {
            let mask = (1_u64 << bits) - 1;
            let minimum = 1_u64 << (bits - 1);
            for op in Op::ALL {
                let mut steps = Vec::new();
                for signed in [false, true] {
                    for x in [None, Some(minimum), Some(mask)] {
                        for (operand, immediate) in [
                            (Operand::Constant, 0),
                            (Operand::Constant, u64::MAX),
                            (Operand::Constant, minimum),
                            (Operand::Constant, mask),
                            (Operand::Constant, u64::from(bits) + 3),
                            (Operand::Input, 0),
                        ] {
                            steps.extend(reset(match x {
                                Some(word) => constant(word),
                                None => Step::Scalar {
                                    op: Op::Or,
                                    immediate: 0,
                                    operand: Operand::First,
                                    wide: false,
                                },
                            }));
                            steps.push(Step::Narrow {
                                bits,
                                signed,
                                op,
                                immediate,
                                operand,
                            });
                        }
                    }
                }
                assert_model(&observed(steps));
            }
        }
    }

    #[test]
    fn masked_equal_and_select_branches_match_the_model() {
        for condition in [
            Condition::Equal,
            Condition::UnsignedLess,
            Condition::SignedLess,
        ] {
            let masks: &[u64] = if condition == Condition::Equal {
                &[u64::MAX, 0xff, 0, 1 << 63]
            } else {
                &[u64::MAX]
            };
            let mut steps = Vec::new();
            for &mask in masks {
                for select in [false, true] {
                    for pivot in [0, 1 << 63] {
                        steps.push(Step::Branch {
                            condition,
                            pivot,
                            then_op: Op::SignedDiv,
                            else_op: Op::ByteSwap,
                            immediate: u64::MAX,
                            operand: Operand::Constant,
                            mask,
                            select,
                        });
                        steps.push(Step::Branch {
                            condition,
                            pivot,
                            then_op: Op::RotateLeft,
                            else_op: Op::UnsignedRem,
                            immediate: 0,
                            operand: Operand::First,
                            mask,
                            select,
                        });
                    }
                }
            }
            assert_model(&observed(steps));
        }
    }

    #[test]
    fn generated_schema_2_cases_match_the_model() {
        for seed in [0, 1, 2, u64::MAX] {
            assert_model(&generate_with_profile(
                seed,
                MAX_STEPS,
                GenerationProfile::ScalarV2,
            ));
        }
    }

    #[test]
    fn invalid_cases_fail_before_strategy_selection_or_compilation() {
        let valid = case(vec![]);
        let mut invalid = Vec::new();
        let mut wrong_schema = valid.clone();
        wrong_schema.schema = OBSERVED_SCHEMA + 1;
        invalid.push(wrong_schema);
        let mut no_inputs = valid.clone();
        no_inputs.inputs.clear();
        invalid.push(no_inputs);
        let mut extra_inputs = valid.clone();
        extra_inputs.inputs = vec![[0, 0]; MAX_INPUTS + 1];
        invalid.push(extra_inputs);
        let mut extra_steps = valid.clone();
        extra_steps.steps = vec![Step::scalar(Op::Add, 0); MAX_STEPS + 1];
        invalid.push(extra_steps);
        let mut extra_iterations = valid;
        extra_iterations
            .steps
            .push(Step::repeat(MAX_LOOP_LIMIT + 1, Op::Add, 0));
        invalid.push(extra_iterations);
        for case in invalid {
            let expected = case.validate().unwrap_err().to_string();
            assert_eq!(encode(&case).unwrap_err().to_string(), expected);
            for strategy in ["cranelift", "winch", "spacewasm", "unknown"] {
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
    #[cfg(not(feature = "spacewasm"))]
    fn absent_interpreter_feature_does_not_select_another_engine() {
        let error = run(&case(vec![]), "spacewasm").unwrap_err();
        let unavailable = error
            .downcast_ref::<crate::rust_backend::UnavailableTool>()
            .unwrap();
        assert_eq!(unavailable.tool, "spacewasm");
    }
}
