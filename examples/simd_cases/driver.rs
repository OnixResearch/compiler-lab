use anyhow::{Context, Result, anyhow, bail, ensure};
use cranelift_codegen::ir::{self, InstBuilder, Opcode, condcodes::IntCC, types::{I8X16, I32X4}};
use cranelift_codegen::{settings, verify_function};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{Linkage, Module, ModuleError, default_libcall_names};
use serde_json::{Value, json};
use std::{env, fs, io::{self, Write}, path::Path};
use wasm_encoder as w;
use wasmparser::{Operator, Parser, Payload, Validator, WasmFeatures};

const ID: &str = "explicit-simd-driver/1 cranelift=0.137.0 wasmtime=50.0.0 wasmparser=0.261.0";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op { Add, Xor, Lt, Select, Shuffle }

struct Step { op: Op, args: [usize; 3], selectors: [u8; 4] }

fn plan(dir: &Path) -> Result<Vec<Step>> {
    let case: Value = serde_json::from_slice(&fs::read(dir.join("case.json"))?)?;
    ensure!(case["profile"] == "i32x4" && case["version"] == 1, "bad profile");
    let steps = case["steps"].as_array().context("missing steps")?;
    ensure!((1..=32).contains(&steps.len()), "bad step count");
    steps.iter().enumerate().map(|(index, s)| {
        let op = match s["op"].as_str() {
            Some("add") => Op::Add, Some("xor") => Op::Xor, Some("lt_s") => Op::Lt,
            Some("bitselect") => Op::Select, Some("shuffle") => Op::Shuffle,
            _ => bail!("bad operation"),
        };
        let refs = s["args"].as_array().context("missing references")?;
        ensure!(refs.len() == if op == Op::Select { 3 } else { 2 }, "bad arity");
        let mut args = [0; 3];
        for (slot, r) in args.iter_mut().zip(refs) {
            let n = r.as_u64().context("invalid reference")?;
            ensure!(n < (index + 2) as u64, "forward reference");
            *slot = n as usize;
        }
        let mut selectors = [0; 4];
        if op == Op::Shuffle {
            let lanes = s["lanes"].as_array().context("missing selectors")?;
            ensure!(lanes.len() == 4, "bad shuffle shape");
            for (slot, l) in selectors.iter_mut().zip(lanes) {
                *slot = l.as_u64().filter(|n| *n < 8).context("bad selector")? as u8;
            }
        }
        Ok(Step { op, args, selectors })
    }).collect()
}

fn byte_mask(mut lanes: [u8; 4], wrong: bool) -> [u8; 16] {
    if wrong { lanes.swap(0, 1); }
    std::array::from_fn(|i| lanes[i / 4] * 4 + (i % 4) as u8)
}

fn clif_function(
    sig: ir::Signature,
    steps: &[Step],
    wrong: bool,
    frontend: cranelift_codegen::isa::TargetFrontendConfig,
) -> ir::Function {
    let mut f = ir::Function::with_name_signature(ir::UserFuncName::user(0, 0), sig);
    let mut ctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut f, &mut ctx);
    let entry = b.create_block();
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    b.seal_block(entry);
    let input = b.block_params(entry)[0];
    let output = b.block_params(entry)[1];
    let flags = ir::MemFlagsData::new();
    let mut values = Vec::with_capacity(steps.len() + 2);
    for offset in [0, 16] { values.push(b.ins().load(I32X4, flags, input, offset)); }
    let mut first_shuffle = wrong;
    for (i, step) in steps.iter().enumerate() {
        let [a, c, m] = step.args.map(|arg| values[arg]);
        let value = match step.op {
            Op::Add => b.ins().iadd(a, c),
            Op::Xor => b.ins().bxor(a, c),
            Op::Lt => b.ins().icmp(IntCC::SignedLessThan, a, c),
            Op::Select => b.ins().bitselect(m, a, c),
            Op::Shuffle => {
                let bytes = byte_mask(step.selectors, std::mem::take(&mut first_shuffle));
                let mask = b.func.dfg.immediates.push(ir::ConstantData::from(bytes.to_vec()));
                let little = flags.with_endianness(ir::Endianness::Little);
                let left = b.ins().bitcast(I8X16, little, a);
                let right = b.ins().bitcast(I8X16, little, c);
                let shuffled = b.ins().shuffle(left, right, mask);
                b.ins().bitcast(I32X4, little, shuffled)
            }
        };
        b.ins().store(flags, value, output, i as i32 * 16);
        values.push(value);
    }
    b.ins().return_(&[]);
    b.finalize(frontend);
    f
}

fn check_clif(f: &ir::Function, steps: &[Step]) -> Result<()> {
    use Opcode::*;
    let mut actual = Vec::new();
    for block in f.layout.blocks() {
        for inst in f.layout.block_insts(block) {
            let op = match f.dfg.insts[inst].opcode() {
                Iadd => Op::Add, Bxor => Op::Xor, Bitselect => Op::Select,
                Shuffle => Op::Shuffle,
                Icmp if matches!(f.dfg.insts[inst], ir::InstructionData::IntCompare { cond: IntCC::SignedLessThan, .. }) => Op::Lt,
                Bitcast if matches!(f.dfg.value_type(f.dfg.first_result(inst)), I32X4 | I8X16) => continue,
                Load | Store | Return => continue,
                other => bail!("unexpected CLIF opcode {other}"),
            };
            let expected_type = if op == Op::Shuffle { I8X16 } else { I32X4 };
            ensure!(f.dfg.value_type(f.dfg.first_result(inst)) == expected_type, "incorrect CLIF vector type");
            actual.push(op);
        }
    }
    ensure!(actual.into_iter().eq(steps.iter().map(|s| s.op)), "CLIF opcode sequence mismatch");
    Ok(())
}

fn feature_file(path: &Path, replay: bool, value: Value) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(&value)?;
    if replay { ensure!(fs::read(path)? == bytes, "identity_drift: target or features changed"); }
    else { fs::write(path, bytes)?; }
    Ok(())
}

fn clif(dir: &Path, steps: &[Step], input: &[u8], mode: &str) -> Result<()> {
    ensure!(cfg!(target_endian = "little"), "unsupported_target: CLIF requires a little-endian host");
    let isa = cranelift_native::builder().map_err(|e| anyhow!("unsupported_target: {e}"))?
        .finish(settings::Flags::new(settings::builder()))?;
    let replay = mode == "replay";
    feature_file(&dir.join("clif-target.json"), replay, json!({
        "target": isa.triple().to_string(), "settings": isa.flags().to_string(),
        "isa": isa.isa_flags().iter().map(ToString::to_string).collect::<Vec<_>>()
    }))?;
    let mut module = JITModule::new(JITBuilder::with_isa(isa, default_libcall_names()));
    let mut signature = module.make_signature();
    let pointer = module.isa().frontend_config().pointer_type();
    signature.params.extend([ir::AbiParam::new(pointer), ir::AbiParam::new(pointer)]);
    let text = dir.join("program.clif");
    let f = if replay {
        let mut functions = cranelift_reader::parse_functions(&fs::read_to_string(text)?)?;
        ensure!(functions.len() == 1, "invalid_emission: expected one CLIF function");
        functions.pop().unwrap()
    } else {
        let f = clif_function(
            signature.clone(),
            steps,
            mode == "wrong-shuffle",
            module.isa().frontend_config(),
        );
        fs::write(text, f.display().to_string())?;
        f
    };
    ensure!(f.signature == signature, "invalid_emission: unexpected CLIF ABI");
    verify_function(&f, module.isa()).context("invalid_emission: CLIF verification")?;
    check_clif(&f, steps).context("invalid_emission: CLIF inspection")?;
    let id = module.declare_function("simd_case", Linkage::Local, &signature)?;
    let mut ctx = module.make_context();
    ctx.func = f;
    module.define_function(id, &mut ctx).map_err(|e| {
        if matches!(e, ModuleError::Compilation(cranelift_codegen::CodegenError::Unsupported(_))) {
            anyhow!("unsupported_target: {e}")
        } else { anyhow!("compilation_failed: {e}") }
    })?;
    let code = ctx.compiled_code().context("missing compiled code")?;
    ensure!(code.buffer.relocs().is_empty(), "unexpected CLIF relocations");
    let machine = dir.join("program.code");
    if replay { ensure!(fs::read(machine)? == code.code_buffer(), "identity_drift: JIT code changed"); }
    else { fs::write(machine, code.code_buffer())?; }
    module.finalize_definitions()?;
    // The verified signature is a pair of scalar pointers. Each row owns 32
    // input bytes and one 16-byte output slot per retained step.
    let run: unsafe extern "C" fn(*const u8, *mut u8) = unsafe { std::mem::transmute(module.get_finalized_function(id)) };
    let mut output = [0xcd; 32 * 16];
    let output = &mut output[..steps.len() * 16];
    let mut stdout = io::stdout().lock();
    for row in input.chunks_exact(32) {
        output.fill(0xcd);
        unsafe { run(row.as_ptr(), output.as_mut_ptr()); }
        stdout.write_all(output)?;
    }
    unsafe { module.free_memory(); }
    Ok(stdout.flush()?)
}

fn emit_wasm(steps: &[Step], wrong: bool) -> Vec<u8> {
    use w::Instruction::*;
    let mut module = w::Module::new();
    let mut types = w::TypeSection::new();
    types.ty().function([], []);
    let mut functions = w::FunctionSection::new();
    functions.function(0);
    let mut memory = w::MemorySection::new();
    memory.memory(w::MemoryType { minimum: 1, maximum: Some(1), memory64: false, shared: false, page_size_log2: None });
    let mut exports = w::ExportSection::new();
    exports.export("memory", w::ExportKind::Memory, 0).export("run", w::ExportKind::Func, 0);
    let mut f = w::Function::new([(steps.len() as u32 + 2, w::ValType::V128)]);
    let mem = |offset| w::MemArg { offset, align: 4, memory_index: 0 };
    for local in 0..2 {
        f.instruction(&I32Const(0)).instruction(&V128Load(mem(u64::from(local) * 16))).instruction(&LocalSet(local));
    }
    let mut first_shuffle = wrong;
    for (i, step) in steps.iter().enumerate() {
        let [a, b, mask] = step.args.map(|arg| arg as u32);
        f.instruction(&I32Const(0)).instruction(&LocalGet(a)).instruction(&LocalGet(b));
        let opcode = match step.op {
            Op::Add => I32x4Add, Op::Xor => V128Xor, Op::Lt => I32x4LtS,
            Op::Select => { f.instruction(&LocalGet(mask)); V128Bitselect }
            Op::Shuffle => I8x16Shuffle(byte_mask(step.selectors, std::mem::take(&mut first_shuffle))),
        };
        f.instruction(&opcode);
        f.instruction(&LocalTee(i as u32 + 2)).instruction(&V128Store(mem(32 + i as u64 * 16)));
    }
    f.instruction(&End);
    let mut code = w::CodeSection::new();
    code.function(&f);
    module.section(&types).section(&functions).section(&memory).section(&exports).section(&code);
    module.finish()
}

fn check_wasm(bytes: &[u8], steps: &[Step]) -> Result<()> {
    Validator::new_with_features(WasmFeatures::SIMD).validate_all(bytes)?;
    let mut actual = Vec::new();
    for payload in Parser::new(0).parse_all(bytes) {
        if let Payload::CodeSectionEntry(body) = payload? {
            let mut ops = body.get_operators_reader()?;
            while !ops.eof() {
                actual.push(match ops.read()? {
                    Operator::I32x4Add => Op::Add, Operator::V128Xor => Op::Xor,
                    Operator::I32x4LtS => Op::Lt, Operator::V128Bitselect => Op::Select,
                    Operator::I8x16Shuffle { .. } => Op::Shuffle,
                    Operator::I32Const { .. } | Operator::LocalGet { .. } | Operator::LocalSet { .. }
                    | Operator::LocalTee { .. } | Operator::V128Load { .. } | Operator::V128Store { .. }
                    | Operator::End => continue,
                    op => bail!("unexpected Core Wasm operator {op:?}"),
                });
            }
        }
    }
    ensure!(actual.into_iter().eq(steps.iter().map(|s| s.op)), "Wasm opcode sequence mismatch");
    Ok(())
}

fn wasm(dir: &Path, steps: &[Step], input: &[u8], mode: &str) -> Result<()> {
    let replay = mode == "replay" || mode.starts_with("replay-");
    let path = dir.join("program.wasm");
    let bytes = if replay { fs::read(path)? } else {
        let mut bytes = emit_wasm(steps, mode == "wrong-shuffle");
        if mode == "invalid-wasm" { bytes.pop(); }
        fs::write(path, &bytes)?;
        bytes
    };
    let disabled = matches!(mode, "no-simd" | "replay-no-simd");
    let engine_disabled = matches!(mode, "engine-no-simd" | "replay-engine-no-simd");
    feature_file(&dir.join("wasm-target.json"), replay, json!({
        "validator_simd": !disabled, "engine_simd": !engine_disabled, "relaxed_simd": false,
        "engine": "wasmtime-cranelift/50.0.0",
        "target": format!("{}-{}", env::consts::ARCH, env::consts::OS), "fuel_per_row": 10000,
        "host_cpu_features": cranelift_native::builder().ok().and_then(|builder| {
            builder.finish(settings::Flags::new(settings::builder())).ok()
        }).map(|isa| isa.isa_flags().iter().map(ToString::to_string).collect::<Vec<_>>())
    }))?;
    check_wasm(&bytes, steps).context("invalid_emission: Wasm validation or opcode inspection")?;
    if disabled {
        let rejection = Validator::new_with_features(WasmFeatures::empty()).validate_all(&bytes);
        if let Err(error) = rejection { bail!("feature_rejected: {error}"); }
        bail!("invalid_emission: SIMD-disabled validation accepted the module");
    }
    let mut config = wasmtime::Config::new();
    config.strategy(wasmtime::Strategy::Cranelift).wasm_simd(!engine_disabled).wasm_relaxed_simd(false).consume_fuel(true);
    let engine = wasmtime::Engine::new(&config).map_err(|e| anyhow!("unsupported_target: {e}"))?;
    let module = wasmtime::Module::from_binary(&engine, &bytes).map_err(|e| anyhow!("engine_rejected: {e}"))?;
    ensure!(!engine_disabled, "invalid_emission: the SIMD-disabled engine accepted the module");
    let mut store = wasmtime::Store::new(&engine, ());
    let instance = wasmtime::Instance::new(&mut store, &module, &[]).map_err(|e| anyhow!("engine_rejected: {e}"))?;
    let memory = instance.get_memory(&mut store, "memory").context("missing Wasm memory")?;
    let run = instance.get_typed_func::<(), ()>(&mut store, "run").map_err(|e| anyhow!("engine_rejected: {e}"))?;
    let output = [0xcd; 32 * 16];
    let output = &output[..steps.len() * 16];
    let mut stdout = io::stdout().lock();
    let mut observed = [0; 32 * 16];
    let observed = &mut observed[..output.len()];
    for row in input.chunks_exact(32) {
        store.set_fuel(10000).map_err(|e| anyhow!("engine_rejected: {e}"))?;
        memory.write(&mut store, 0, row).map_err(|e| anyhow!("execution_failed: {e}"))?;
        memory.write(&mut store, 32, output).map_err(|e| anyhow!("execution_failed: {e}"))?;
        run.call(&mut store, ()).map_err(|e| anyhow!("execution_failed: {e:#}"))?;
        memory.read(&store, 32, observed).map_err(|e| anyhow!("execution_failed: {e}"))?;
        stdout.write_all(observed)?;
    }
    Ok(stdout.flush()?)
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args == ["--version"] { println!("{ID}"); return Ok(()); }
    let [backend, mode, path] = args.as_slice() else { bail!("usage: explicit-simd-driver BACKEND MODE BUNDLE"); };
    let dir = Path::new(path);
    let steps = plan(dir)?;
    let input = fs::read(dir.join("inputs.bin"))?;
    ensure!((32..=1024).contains(&input.len()) && input.len() % 32 == 0, "invalid input byte count");
    match (backend.as_str(), mode.as_str()) {
        ("clif", "emit" | "wrong-shuffle" | "replay") => clif(dir, &steps, &input, mode),
        ("wasm", "emit" | "wrong-shuffle" | "no-simd" | "invalid-wasm" | "engine-no-simd"
            | "replay" | "replay-no-simd" | "replay-invalid-wasm" | "replay-engine-no-simd") => wasm(dir, &steps, &input, mode),
        _ => bail!("unknown backend or mode"),
    }
}
