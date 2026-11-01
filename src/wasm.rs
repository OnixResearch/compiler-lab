use crate::case::Case;
use crate::evaluator::{Condition, Step};
use crate::integer::Op;
use anyhow::{Context, Result, bail};
use wasm_encoder::{
    BlockType, CodeSection, ExportKind, ExportSection, Function, FunctionSection, Instruction,
    MemArg, MemorySection, MemoryType, Module, TypeSection, ValType,
};
use wasmtime::{Config, Engine, Instance, Store, Strategy};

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
    let mut function = Function::new_with_locals_types(std::iter::repeat_n(
        ValType::I64,
        if has_loop { 3 } else { 0 },
    ));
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
            Step::Switch { ref cases, default } => {
                emit_switch(&mut function, cases, default);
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
        let mut targets = [depth; 256];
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
        function.instruction(&Instruction::BrTable((&targets[..width]).into(), depth));
        for (index, &(_, op, immediate)) in cases.iter().enumerate() {
            function.instruction(&Instruction::End);
            emit_scalar(function, op, immediate);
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
            emit_scalar(function, op, immediate);
            function.instruction(&Instruction::LocalSet(X));
            function.instruction(&Instruction::Br(1));
            function.instruction(&Instruction::End);
        }
    }
    emit_scalar(function, default.0, default.1);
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
    let instance = Instance::new(&mut store, &module, &[])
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
            Step::Scalar {
                op: Op::Add,
                immediate: u64::MAX,
            },
            Step::Branch {
                condition: Condition::SignedLess,
                pivot: 1 << 63,
                then_op: Op::RotateLeft,
                else_op: Op::SignedShr,
                immediate: 63,
            },
            Step::Loop {
                limit: MAX_LOOP_LIMIT,
                op: Op::Xor,
                immediate: 17,
            },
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
        let source = case(vec![Step::Scalar {
            op: Op::Add,
            immediate: 7,
        }]);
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
