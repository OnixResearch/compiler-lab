use super::{BUFFER_INPUT_OFFSET, BUFFER_OUTPUT_OFFSET};
use crate::case::Case;
use crate::evaluator::Step;
use ::spacewasm::{
    CodeBuilder, CompilerOptions, Engine, ExportDesc, HostFunction, HostModule, InnerVec,
    Interpreter, InterpreterResult, InterpreterRunner, Module, Rc, Ref, ValType, Value, WasmRef,
    WasmStream,
};
use anyhow::{Context, Result, bail, ensure};
use spacewasm_util::RustSystemAllocator;
use std::ops::ControlFlow;
use std::sync::Mutex;

// Access to the upstream allocator must be serial. This does not replace the Rust allocator.
::spacewasm::global_allocator!(RustSystemAllocator, RustSystemAllocator);
static INTERPRETER_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug)]
struct ExecutionFailure {
    input: usize,
    result: InterpreterResult,
}

impl std::fmt::Display for ExecutionFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "spacewasm input {} failed: {:?}",
            self.input, self.result
        )
    }
}

impl std::error::Error for ExecutionFailure {}

struct BorrowedStream<'a>(Option<&'a [u8]>);

impl WasmStream for BorrowedStream<'_> {
    fn read(&mut self) -> Result<Option<InnerVec<u8>>, u8> {
        Ok(self
            .0
            .take()
            .filter(|bytes| !bytes.is_empty())
            .map(|bytes| {
                // SAFETY: The caller owns the slice until decoding ends. The pinned reader only reads it.
                unsafe {
                    InnerVec::from_raw_parts(bytes.as_ptr().cast_mut(), bytes.len(), bytes.len())
                }
            }))
    }

    // The caller retains the buffer. InnerVec does not release its memory.
    fn return_(&mut self, _chunk: InnerVec<u8>) {}
}

pub(super) fn run(case: &Case, bytes: &[u8]) -> Result<Vec<u64>> {
    let _guard = INTERPRETER_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("spacewasm allocator lock failed"))?;
    let mut builder = CodeBuilder::new(CompilerOptions {
        allow_memory_grow: false,
        max_backpatch_iterations: None,
        max_code_pages: bytes.len().div_ceil(64).max(1),
    })
    .map_err(|error| anyhow::anyhow!("spacewasm code allocation failed: {error:?}"))?;
    let host = HostModule {
        name: "host".into(),
        globals: ::spacewasm::vec![],
        functions: ::spacewasm::vec![HostFunction::new(
            "sub",
            "II".into(),
            "I".into(),
            |_, args| {
                let Value::I64(x) = args[0] else {
                    return ControlFlow::Continue(None);
                };
                let Value::I64(y) = args[1] else {
                    return ControlFlow::Continue(None);
                };
                ControlFlow::Continue(Some(Value::I64(x.wrapping_sub(y))))
            },
        )],
        memory: ::spacewasm::vec![],
        table: ::spacewasm::vec![],
    };
    let mut engine = Engine::new(256, 1, ::spacewasm::vec![host])
        .map_err(|error| anyhow::anyhow!("spacewasm engine allocation failed: {error:?}"))?;
    let allocator = Rc::new(RustSystemAllocator)
        .map_err(|error| anyhow::anyhow!("spacewasm memory allocation failed: {error:?}"))?
        .into_wasm_memory_allocator();
    let module = Module::new::<64, 128>(
        "case",
        &mut BorrowedStream(Some(bytes)),
        &mut engine.store,
        &mut builder,
        allocator,
    )
    .map_err(|error| anyhow::anyhow!("spacewasm decode or validation failed: {error:?}"))?;
    ensure!(
        module.start.is_none(),
        "spacewasm case module has a start function"
    );
    let export = module
        .exports
        .iter()
        .find(|export| &export.name == "generated")
        .context("spacewasm generated export is absent")?;
    let ExportDesc::Func(function) = export.desc else {
        bail!("spacewasm generated export is not a function");
    };
    let Some(Ref::Module(index)) = module.get_func_ref(function) else {
        bail!("spacewasm generated export is not a local function");
    };
    let signature = &module.types[module.functions[index as usize].ty.0 as usize];
    ensure!(
        signature.params[..] == [ValType::I64, ValType::I64]
            && signature.returns[..] == [ValType::I64],
        "spacewasm generated export signature differs"
    );
    if case.buffers.is_some() {
        let export = module
            .exports
            .iter()
            .find(|export| &export.name == "memory")
            .context("spacewasm buffered memory export is absent")?;
        let ExportDesc::Mem(memory) = export.desc else {
            bail!("spacewasm buffered memory export is not memory");
        };
        ensure!(memory.0 == 0, "spacewasm buffered memory index differs");
    }
    let module = engine
        .push_module(module)
        .map_err(|error| anyhow::anyhow!("spacewasm module admission failed: {error:?}"))?;
    let function = WasmRef { module, index };
    let memory = case
        .buffers
        .as_ref()
        .map(|_| engine.store.get_memory(module).clone());
    // The bound includes loop bodies, output initialization, memory accesses, and returns.
    // Each step holds its checksum update and at most two operation lowerings. One
    // lowering, such as a byte swap or a guarded division, stays below OP_FUEL instructions.
    const STEP_FUEL: usize = 64;
    const OP_FUEL: usize = 48;
    let fuel = 256
        + case
            .buffers
            .as_ref()
            .map_or(0, |buffers| 16 * buffers.output_len)
        + case
            .steps
            .iter()
            .map(|step| match step {
                Step::Loop { limit, .. } => STEP_FUEL + (*limit as usize + 1) * (16 + OP_FUEL),
                Step::Switch { cases, .. } => STEP_FUEL + 16 * cases.len() + OP_FUEL,
                Step::Branch { .. } | Step::Narrow { .. } => STEP_FUEL + 2 * OP_FUEL,
                Step::Scalar { .. } => STEP_FUEL + OP_FUEL,
                Step::Load { .. } | Step::Store { .. } | Step::Save { .. } => STEP_FUEL,
            })
            .sum::<usize>();
    let mut values = Vec::with_capacity(case.output_word_count());
    for (input, &[a, b]) in case.inputs.iter().enumerate() {
        engine.reset();
        if let (Some(buffers), Some(memory)) = (&case.buffers, &memory) {
            for (index, word) in buffers.input.iter().enumerate() {
                memory
                    .store_u64(BUFFER_INPUT_OFFSET + index * 8, *word)
                    .map_err(|error| {
                        anyhow::anyhow!("spacewasm input {input} memory write failed: {error:?}")
                    })?;
            }
        }
        values.push(execute(
            &builder,
            &mut engine,
            function,
            input,
            [a, b],
            fuel,
        )?);
        if let (Some(buffers), Some(memory)) = (&case.buffers, &memory) {
            for index in 0..buffers.output_len {
                let word = memory
                    .load_u64(BUFFER_OUTPUT_OFFSET + index * 8)
                    .map_err(|error| {
                        anyhow::anyhow!("spacewasm input {input} memory read failed: {error:?}")
                    })?;
                values.push(word);
            }
        }
    }
    Ok(values)
}

fn execute(
    builder: &CodeBuilder,
    engine: &mut Engine,
    function: WasmRef,
    input: usize,
    arguments: [u64; 2],
    fuel: usize,
) -> Result<u64> {
    engine
        .invoke(
            function,
            &[
                Value::I64(arguments[0] as i64),
                Value::I64(arguments[1] as i64),
            ],
        )
        .map_err(|error| anyhow::anyhow!("spacewasm input {input} invocation failed: {error:?}"))?;
    match Interpreter.run(builder.pages(), engine, fuel) {
        InterpreterResult::Finished => {}
        result => return Err(ExecutionFailure { input, result }.into()),
    };
    let Some(Value::I64(value)) = engine.result.map(|result| result.to_value(ValType::I64)) else {
        bail!("spacewasm input {input} did not return one i64 value");
    };
    Ok(value as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasm_encoder::{
        CodeSection, ExportKind, ExportSection, Function, FunctionSection, Instruction, TypeSection,
    };

    fn module(body: &[Instruction<'_>], result: wasm_encoder::ValType) -> Vec<u8> {
        let mut types = TypeSection::new();
        types
            .ty()
            .function([wasm_encoder::ValType::I64; 2], [result]);
        let mut functions = FunctionSection::new();
        functions.function(0);
        let mut exports = ExportSection::new();
        exports.export("generated", ExportKind::Func, 0);
        let mut function = Function::new([]);
        for instruction in body {
            function.instruction(instruction);
        }
        function.instruction(&Instruction::End);
        let mut code = CodeSection::new();
        code.function(&function);
        let mut module = wasm_encoder::Module::new();
        module.section(&types);
        module.section(&functions);
        module.section(&exports);
        module.section(&code);
        module.finish()
    }

    fn case() -> Case {
        Case {
            schema: crate::case::SCHEMA,
            seed: 0,
            inputs: vec![[0, 0]],
            steps: vec![],
            buffers: None,
            contract: None,
        }
    }

    #[test]
    fn buffered_function_resets_output_on_every_interpreter_call() -> Result<()> {
        let _guard = INTERPRETER_LOCK
            .lock()
            .map_err(|_| anyhow::anyhow!("spacewasm allocator lock failed"))?;
        let mut source = case();
        source.inputs = vec![[7, 0], [9, 0]];
        source.steps = vec![Step::Store { index: 0 }];
        source.buffers = Some(crate::case::Buffers {
            input: vec![],
            output_len: 2,
        });
        let bytes = super::super::encode(&source).unwrap();
        let mut builder = CodeBuilder::new(CompilerOptions {
            allow_memory_grow: false,
            max_backpatch_iterations: None,
            max_code_pages: bytes.len().div_ceil(64).max(1),
        })
        .unwrap();
        let mut engine = Engine::new(256, 1, ::spacewasm::Vec::zero()).unwrap();
        let allocator = Rc::new(RustSystemAllocator)
            .unwrap()
            .into_wasm_memory_allocator();
        let module = Module::new::<64, 128>(
            "case",
            &mut BorrowedStream(Some(&bytes)),
            &mut engine.store,
            &mut builder,
            allocator,
        )
        .unwrap();
        let module = engine.push_module(module).unwrap();
        let memory = engine.store.get_memory(module).clone();
        let function = WasmRef { module, index: 0 };
        let mut values = Vec::new();
        for &[a, b] in &source.inputs {
            engine.reset();
            memory.store_u64(BUFFER_OUTPUT_OFFSET, u64::MAX).unwrap();
            memory
                .store_u64(BUFFER_OUTPUT_OFFSET + 8, u64::MAX)
                .unwrap();
            engine
                .invoke(function, &[Value::I64(a as i64), Value::I64(b as i64)])
                .unwrap();
            assert_eq!(
                Interpreter.run(builder.pages(), &mut engine, 1024),
                InterpreterResult::Finished
            );
            let Some(Value::I64(value)) = engine.result.map(|value| value.to_value(ValType::I64))
            else {
                panic!("spacewasm did not return an i64");
            };
            values.push(value as u64);
            values.push(memory.load_u64(BUFFER_OUTPUT_OFFSET).unwrap());
            values.push(memory.load_u64(BUFFER_OUTPUT_OFFSET + 8).unwrap());
        }
        assert_eq!(values, source.expected());
        Ok(())
    }

    #[test]
    fn infinite_execution_and_traps_fail_without_another_engine() {
        let infinite = module(
            &[
                Instruction::Loop(wasm_encoder::BlockType::Empty),
                Instruction::Br(0),
                Instruction::End,
                Instruction::I64Const(0),
            ],
            wasm_encoder::ValType::I64,
        );
        let trapped = module(&[Instruction::Unreachable], wasm_encoder::ValType::I64);
        for (bytes, expected) in [
            (infinite, InterpreterResult::OutOfFuel),
            (
                trapped,
                InterpreterResult::Trap(::spacewasm::TrapReason::Unreachable),
            ),
        ] {
            let error = run(&case(), &bytes).unwrap_err();
            let failure = error.downcast_ref::<ExecutionFailure>().unwrap();
            assert_eq!(failure.input, 0);
            assert_eq!(failure.result, expected);
        }
    }

    #[test]
    fn paused_host_execution_does_not_return_a_partial_value() -> Result<()> {
        use ::spacewasm::{HostFunction, HostFunctionBreak, HostModule};
        use std::ops::ControlFlow;
        use wasm_encoder::{EntityType, ImportSection};

        let _guard = INTERPRETER_LOCK
            .lock()
            .map_err(|_| anyhow::anyhow!("spacewasm allocator lock failed"))?;
        let hosts = ::spacewasm::vec![HostModule {
            name: "host".into(),
            globals: ::spacewasm::vec![],
            functions: ::spacewasm::vec![HostFunction::new(
                "pause",
                "".into(),
                "I".into(),
                |_, _| ControlFlow::Break(HostFunctionBreak::Pause),
            )],
            memory: ::spacewasm::Vec::zero(),
            table: ::spacewasm::Vec::zero(),
        }];
        let mut types = TypeSection::new();
        types.ty().function([], [wasm_encoder::ValType::I64]);
        types.ty().function(
            [wasm_encoder::ValType::I64; 2],
            [wasm_encoder::ValType::I64],
        );
        let mut imports = ImportSection::new();
        imports.import("host", "pause", EntityType::Function(0));
        let mut functions = FunctionSection::new();
        functions.function(1);
        let mut function = Function::new([]);
        function.instruction(&Instruction::Call(0));
        function.instruction(&Instruction::End);
        let mut code = CodeSection::new();
        code.function(&function);
        let mut bytes = wasm_encoder::Module::new();
        bytes.section(&types);
        bytes.section(&imports);
        bytes.section(&functions);
        bytes.section(&code);
        let bytes = bytes.finish();
        let mut builder = CodeBuilder::new(CompilerOptions {
            allow_memory_grow: false,
            max_backpatch_iterations: None,
            max_code_pages: bytes.len().div_ceil(64).max(1),
        })
        .unwrap();
        let mut engine = Engine::new(256, 1, hosts).unwrap();
        let allocator = Rc::new(RustSystemAllocator)
            .unwrap()
            .into_wasm_memory_allocator();
        let module = Module::new::<64, 128>(
            "case",
            &mut BorrowedStream(Some(&bytes)),
            &mut engine.store,
            &mut builder,
            allocator,
        )
        .unwrap();
        let module = engine.push_module(module).unwrap();
        let error = execute(
            &builder,
            &mut engine,
            WasmRef { module, index: 0 },
            7,
            [0, 0],
            1024,
        )
        .unwrap_err();
        let failure = error.downcast_ref::<ExecutionFailure>().unwrap();
        assert_eq!(failure.input, 7);
        assert_eq!(failure.result, InterpreterResult::Pause);
        assert!(engine.result.is_none());
        Ok(())
    }

    #[test]
    fn invalid_bodies_and_wrong_result_types_do_not_return_values() {
        for result in [wasm_encoder::ValType::I64, wasm_encoder::ValType::I32] {
            let bytes = module(&[Instruction::I32Const(7)], result);
            assert!(run(&case(), &bytes).is_err());
        }
    }
}
