//! Cranelift IR lowering, verification, interpreter execution, native JIT
//! compilation & execution, and differential fuzzing backend for `noble-ssa/0`.

use crate::noble_ssa::core::{
    DEFAULT_JIT_BENCH_TARGET_ITERS, InstrArgs, JitTimingMetrics, MAX_JIT_BENCH_SAMPLES,
    ResolvedOperand, SsaFunction, SsaInstr, SsaOp, StaticCostMetrics, compute_composite_cost,
    compute_static_cost, eval_reference, sha256_hex, summarize_jit_timing,
};
use anyhow::{Context, Result, anyhow, bail, ensure};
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
use serde::{Deserialize, Serialize};
use std::hint::black_box;
use std::time::Instant;

/// Maximum parameter arity directly invoked via typed `extern "C"` JIT trampolines.
/// Functions with `9..=16` parameters are still natively compiled and checked by
/// Cranelift's verifier, regalloc checker, codegen cost model, and CLIF interpreter.
pub const MAX_JIT_EXEC_ARITY: usize = 8;

/// Cranelift optimization level selection for `noble-ssa/0` scoring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum NobleOptLevel {
    None,
    #[default]
    Speed,
    SpeedAndSize,
}

impl NobleOptLevel {
    #[must_use]
    pub const fn as_clif_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Speed => "speed",
            Self::SpeedAndSize => "speed_and_size",
        }
    }
}

/// Typed classification of any differential mismatch or compiler failure caught
/// while fuzzing Cranelift with `noble-ssa/0` syntheses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscrepancyKind {
    ReferenceVsClifInterpreter,
    ReferenceVsJitNone,
    ReferenceVsJitOpt,
    JitNoneVsJitOpt,
    ClifVerificationError,
    CraneliftCompileError,
    ClifInterpreterError,
}

/// Structured neural differential fuzzing finding whenever a statically valid
/// `noble-ssa/0` synthesis causes Cranelift backends to disagree or fail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NeuralFuzzDiscrepancy {
    pub discrepancy_id: String,
    pub candidate_id: String,
    pub kind: DiscrepancyKind,
    pub vector_index: Option<usize>,
    pub inputs: Vec<i64>,
    pub reference_output: Option<i64>,
    pub backend_name: String,
    pub backend_output: Option<i64>,
    pub alpha_ssa_sha256: String,
    pub clif_blake3: String,
    pub machine_code_blake3: Option<String>,
    pub detail: String,
}

/// Lowered Cranelift IR & native machine-code cost metrics for one `noble-ssa/0` function.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CraneliftCostMetrics {
    pub compiler: String,
    pub target_triple: String,
    pub opt_level: NobleOptLevel,
    pub regalloc_checker: bool,
    pub clif_inst_count: u32,
    pub machine_code_bytes_none: u32,
    pub machine_code_bytes_opt: u32,
    pub machine_inst_count_none: u32,
    pub machine_inst_count_opt: u32,
    pub clif_blake3: String,
    pub machine_code_blake3_none: String,
    pub machine_code_blake3_opt: String,
    pub jit_executed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jit_timing: Option<JitTimingMetrics>,
}

/// Complete differential evaluation & cost-scoring output for one valid `SsaFunction`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DifferentialEvalOutcome {
    pub static_cost: StaticCostMetrics,
    pub cranelift_cost: Option<CraneliftCostMetrics>,
    pub composite_cost: f64,
    pub vectors_evaluated: usize,
    pub reference_outputs: Vec<i64>,
    pub discrepancies: Vec<NeuralFuzzDiscrepancy>,
}

/// Configuration for `evaluate_differential`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DifferentialConfig {
    pub opt_level: NobleOptLevel,
    pub regalloc_checker: bool,
    pub inject_fault_control: bool,
    pub jit_bench_samples: u32,
}

impl Default for DifferentialConfig {
    fn default() -> Self {
        Self {
            opt_level: NobleOptLevel::Speed,
            regalloc_checker: false,
            inject_fault_control: false,
            jit_bench_samples: 0,
        }
    }
}

struct JitMemoryGuard(Option<JITModule>);

impl Drop for JitMemoryGuard {
    fn drop(&mut self) {
        if let Some(module) = self.0.take() {
            // SAFETY: No function pointers derived from `module` outlive `CompiledJit`.
            unsafe { module.free_memory() };
        }
    }
}

enum NativeCallable {
    Arity0(unsafe extern "C" fn() -> i64),
    Arity1(unsafe extern "C" fn(i64) -> i64),
    Arity2(unsafe extern "C" fn(i64, i64) -> i64),
    Arity3(unsafe extern "C" fn(i64, i64, i64) -> i64),
    Arity4(unsafe extern "C" fn(i64, i64, i64, i64) -> i64),
    Arity5(unsafe extern "C" fn(i64, i64, i64, i64, i64) -> i64),
    Arity6(unsafe extern "C" fn(i64, i64, i64, i64, i64, i64) -> i64),
    Arity7(unsafe extern "C" fn(i64, i64, i64, i64, i64, i64, i64) -> i64),
    Arity8(unsafe extern "C" fn(i64, i64, i64, i64, i64, i64, i64, i64) -> i64),
    UninvokedHighArity,
}

impl NativeCallable {
    fn from_address(arity: usize, address: *const u8) -> Self {
        match arity {
            0 => Self::Arity0(
                // SAFETY: Verified CLIF signature matches C ABI `fn() -> i64`.
                unsafe { std::mem::transmute::<*const u8, unsafe extern "C" fn() -> i64>(address) },
            ),
            1 => Self::Arity1(
                // SAFETY: Verified CLIF signature matches C ABI `fn(i64) -> i64`.
                unsafe {
                    std::mem::transmute::<*const u8, unsafe extern "C" fn(i64) -> i64>(address)
                },
            ),
            2 => Self::Arity2(
                // SAFETY: Verified CLIF signature matches C ABI `fn(i64, i64) -> i64`.
                unsafe {
                    std::mem::transmute::<*const u8, unsafe extern "C" fn(i64, i64) -> i64>(address)
                },
            ),
            3 => Self::Arity3(
                // SAFETY: Verified CLIF signature matches C ABI for 3 `i64` args.
                unsafe {
                    std::mem::transmute::<*const u8, unsafe extern "C" fn(i64, i64, i64) -> i64>(
                        address,
                    )
                },
            ),
            4 => Self::Arity4(
                // SAFETY: Verified CLIF signature matches C ABI for 4 `i64` args.
                unsafe {
                    std::mem::transmute::<*const u8, unsafe extern "C" fn(i64, i64, i64, i64) -> i64>(
                        address,
                    )
                },
            ),
            5 => Self::Arity5(
                // SAFETY: Verified CLIF signature matches C ABI for 5 `i64` args.
                unsafe {
                    std::mem::transmute::<
                        *const u8,
                        unsafe extern "C" fn(i64, i64, i64, i64, i64) -> i64,
                    >(address)
                },
            ),
            6 => Self::Arity6(
                // SAFETY: Verified CLIF signature matches C ABI for 6 `i64` args.
                unsafe {
                    std::mem::transmute::<
                        *const u8,
                        unsafe extern "C" fn(i64, i64, i64, i64, i64, i64) -> i64,
                    >(address)
                },
            ),
            7 => Self::Arity7(
                // SAFETY: Verified CLIF signature matches C ABI for 7 `i64` args.
                unsafe {
                    std::mem::transmute::<
                        *const u8,
                        unsafe extern "C" fn(i64, i64, i64, i64, i64, i64, i64) -> i64,
                    >(address)
                },
            ),
            8 => Self::Arity8(
                // SAFETY: Verified CLIF signature matches C ABI for 8 `i64` args.
                unsafe {
                    std::mem::transmute::<
                        *const u8,
                        unsafe extern "C" fn(i64, i64, i64, i64, i64, i64, i64, i64) -> i64,
                    >(address)
                },
            ),
            _ => Self::UninvokedHighArity,
        }
    }

    fn call(&self, args: &[i64]) -> Result<Option<i64>> {
        match *self {
            Self::Arity0(f) => {
                // SAFETY: Signature arity is 0.
                Ok(Some(unsafe { f() }))
            }
            Self::Arity1(f) => {
                let [a0] = *args else {
                    bail!("expected 1 argument for Arity1, got {}", args.len());
                };
                // SAFETY: Signature arity is 1.
                Ok(Some(unsafe { f(a0) }))
            }
            Self::Arity2(f) => {
                let [a0, a1] = *args else {
                    bail!("expected 2 arguments for Arity2, got {}", args.len());
                };
                // SAFETY: Signature arity is 2.
                Ok(Some(unsafe { f(a0, a1) }))
            }
            Self::Arity3(f) => {
                let [a0, a1, a2] = *args else {
                    bail!("expected 3 arguments for Arity3, got {}", args.len());
                };
                // SAFETY: Signature arity is 3.
                Ok(Some(unsafe { f(a0, a1, a2) }))
            }
            Self::Arity4(f) => {
                let [a0, a1, a2, a3] = *args else {
                    bail!("expected 4 arguments for Arity4, got {}", args.len());
                };
                // SAFETY: Signature arity is 4.
                Ok(Some(unsafe { f(a0, a1, a2, a3) }))
            }
            Self::Arity5(f) => {
                let [a0, a1, a2, a3, a4] = *args else {
                    bail!("expected 5 arguments for Arity5, got {}", args.len());
                };
                // SAFETY: Signature arity is 5.
                Ok(Some(unsafe { f(a0, a1, a2, a3, a4) }))
            }
            Self::Arity6(f) => {
                let [a0, a1, a2, a3, a4, a5] = *args else {
                    bail!("expected 6 arguments for Arity6, got {}", args.len());
                };
                // SAFETY: Signature arity is 6.
                Ok(Some(unsafe { f(a0, a1, a2, a3, a4, a5) }))
            }
            Self::Arity7(f) => {
                let [a0, a1, a2, a3, a4, a5, a6] = *args else {
                    bail!("expected 7 arguments for Arity7, got {}", args.len());
                };
                // SAFETY: Signature arity is 7.
                Ok(Some(unsafe { f(a0, a1, a2, a3, a4, a5, a6) }))
            }
            Self::Arity8(f) => {
                let [a0, a1, a2, a3, a4, a5, a6, a7] = *args else {
                    bail!("expected 8 arguments for Arity8, got {}", args.len());
                };
                // SAFETY: Signature arity is 8.
                Ok(Some(unsafe { f(a0, a1, a2, a3, a4, a5, a6, a7) }))
            }
            Self::UninvokedHighArity => Ok(None),
        }
    }

    fn call_batch(&self, vectors: &[Vec<i64>], reps: usize) -> Result<Option<i64>> {
        let mut acc = 0i64;
        match *self {
            Self::Arity0(f) => {
                for _ in 0..reps {
                    for _ in vectors {
                        // SAFETY: Signature arity is 0.
                        acc = acc.wrapping_add(black_box(unsafe { f() }));
                    }
                }
                Ok(Some(acc))
            }
            Self::Arity1(f) => {
                let mut rows = Vec::with_capacity(vectors.len());
                for args in vectors {
                    let [a0] = *args.as_slice() else {
                        bail!("expected 1 argument for Arity1, got {}", args.len());
                    };
                    rows.push(a0);
                }
                for _ in 0..reps {
                    for &a0 in &rows {
                        // SAFETY: Signature arity is 1.
                        acc = acc.wrapping_add(black_box(unsafe { f(black_box(a0)) }));
                    }
                }
                Ok(Some(acc))
            }
            Self::Arity2(f) => {
                let mut rows = Vec::with_capacity(vectors.len());
                for args in vectors {
                    let [a0, a1] = *args.as_slice() else {
                        bail!("expected 2 arguments for Arity2, got {}", args.len());
                    };
                    rows.push((a0, a1));
                }
                for _ in 0..reps {
                    for &(a0, a1) in &rows {
                        // SAFETY: Signature arity is 2.
                        acc =
                            acc.wrapping_add(black_box(unsafe { f(black_box(a0), black_box(a1)) }));
                    }
                }
                Ok(Some(acc))
            }
            Self::Arity3(f) => {
                let mut rows = Vec::with_capacity(vectors.len());
                for args in vectors {
                    let [a0, a1, a2] = *args.as_slice() else {
                        bail!("expected 3 arguments for Arity3, got {}", args.len());
                    };
                    rows.push((a0, a1, a2));
                }
                for _ in 0..reps {
                    for &(a0, a1, a2) in &rows {
                        // SAFETY: Signature arity is 3.
                        acc = acc.wrapping_add(black_box(unsafe {
                            f(black_box(a0), black_box(a1), black_box(a2))
                        }));
                    }
                }
                Ok(Some(acc))
            }
            Self::Arity4(f) => {
                let mut rows = Vec::with_capacity(vectors.len());
                for args in vectors {
                    let [a0, a1, a2, a3] = *args.as_slice() else {
                        bail!("expected 4 arguments for Arity4, got {}", args.len());
                    };
                    rows.push((a0, a1, a2, a3));
                }
                for _ in 0..reps {
                    for &(a0, a1, a2, a3) in &rows {
                        // SAFETY: Signature arity is 4.
                        acc = acc.wrapping_add(black_box(unsafe {
                            f(black_box(a0), black_box(a1), black_box(a2), black_box(a3))
                        }));
                    }
                }
                Ok(Some(acc))
            }
            Self::Arity5(f) => {
                let mut rows = Vec::with_capacity(vectors.len());
                for args in vectors {
                    let [a0, a1, a2, a3, a4] = *args.as_slice() else {
                        bail!("expected 5 arguments for Arity5, got {}", args.len());
                    };
                    rows.push((a0, a1, a2, a3, a4));
                }
                for _ in 0..reps {
                    for &(a0, a1, a2, a3, a4) in &rows {
                        // SAFETY: Signature arity is 5.
                        acc = acc.wrapping_add(black_box(unsafe {
                            f(
                                black_box(a0),
                                black_box(a1),
                                black_box(a2),
                                black_box(a3),
                                black_box(a4),
                            )
                        }));
                    }
                }
                Ok(Some(acc))
            }
            Self::Arity6(f) => {
                let mut rows = Vec::with_capacity(vectors.len());
                for args in vectors {
                    let [a0, a1, a2, a3, a4, a5] = *args.as_slice() else {
                        bail!("expected 6 arguments for Arity6, got {}", args.len());
                    };
                    rows.push((a0, a1, a2, a3, a4, a5));
                }
                for _ in 0..reps {
                    for &(a0, a1, a2, a3, a4, a5) in &rows {
                        // SAFETY: Signature arity is 6.
                        acc = acc.wrapping_add(black_box(unsafe {
                            f(
                                black_box(a0),
                                black_box(a1),
                                black_box(a2),
                                black_box(a3),
                                black_box(a4),
                                black_box(a5),
                            )
                        }));
                    }
                }
                Ok(Some(acc))
            }
            Self::Arity7(f) => {
                let mut rows = Vec::with_capacity(vectors.len());
                for args in vectors {
                    let [a0, a1, a2, a3, a4, a5, a6] = *args.as_slice() else {
                        bail!("expected 7 arguments for Arity7, got {}", args.len());
                    };
                    rows.push((a0, a1, a2, a3, a4, a5, a6));
                }
                for _ in 0..reps {
                    for &(a0, a1, a2, a3, a4, a5, a6) in &rows {
                        // SAFETY: Signature arity is 7.
                        acc = acc.wrapping_add(black_box(unsafe {
                            f(
                                black_box(a0),
                                black_box(a1),
                                black_box(a2),
                                black_box(a3),
                                black_box(a4),
                                black_box(a5),
                                black_box(a6),
                            )
                        }));
                    }
                }
                Ok(Some(acc))
            }
            Self::Arity8(f) => {
                let mut rows = Vec::with_capacity(vectors.len());
                for args in vectors {
                    let [a0, a1, a2, a3, a4, a5, a6, a7] = *args.as_slice() else {
                        bail!("expected 8 arguments for Arity8, got {}", args.len());
                    };
                    rows.push((a0, a1, a2, a3, a4, a5, a6, a7));
                }
                for _ in 0..reps {
                    for &(a0, a1, a2, a3, a4, a5, a6, a7) in &rows {
                        // SAFETY: Signature arity is 8.
                        acc = acc.wrapping_add(black_box(unsafe {
                            f(
                                black_box(a0),
                                black_box(a1),
                                black_box(a2),
                                black_box(a3),
                                black_box(a4),
                                black_box(a5),
                                black_box(a6),
                                black_box(a7),
                            )
                        }));
                    }
                }
                Ok(Some(acc))
            }
            Self::UninvokedHighArity => Ok(None),
        }
    }
}

fn benchmark_jit_callable(
    callable: &NativeCallable,
    vectors: &[Vec<i64>],
    samples: u32,
) -> Result<Option<JitTimingMetrics>> {
    if samples == 0 || vectors.is_empty() {
        return Ok(None);
    }
    ensure!(
        samples <= MAX_JIT_BENCH_SAMPLES,
        "jit_bench_samples {samples} exceeds maximum bound {MAX_JIT_BENCH_SAMPLES}"
    );
    let reps = DEFAULT_JIT_BENCH_TARGET_ITERS
        .div_ceil(vectors.len())
        .max(1);
    let iters_per_sample = (reps as u64).saturating_mul(vectors.len() as u64);
    // Warm up instruction cache and branch predictor before timed batches.
    if callable.call_batch(vectors, reps)?.is_none() {
        return Ok(None);
    }
    let mut raw_samples_ns = Vec::with_capacity(samples as usize);
    for _ in 0..samples {
        let start = Instant::now();
        let acc = callable.call_batch(vectors, reps)?;
        black_box(acc);
        let elapsed_ns = start.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
        raw_samples_ns.push(elapsed_ns);
    }
    Ok(summarize_jit_timing(raw_samples_ns, iters_per_sample))
}

struct CompiledJit {
    _memory: JitMemoryGuard,
    callable: NativeCallable,
    target_triple: String,
    machine_code_bytes: u32,
    machine_inst_count: u32,
    machine_code_blake3: String,
}

fn count_vcode_instructions(vcode: &str) -> u32 {
    vcode
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && !line.ends_with(':')
                && !line.starts_with(';')
                && !line.starts_with('#')
                && !line.starts_with("//")
        })
        .count() as u32
}

/// Lower a validated `SsaFunction` into Cranelift IR (`Function`).
pub fn lower_to_clif(func: &SsaFunction, config: TargetFrontendConfig) -> Result<Function> {
    let mut signature = Signature::new(config.default_call_conv);
    for _ in 0..func.params.len() {
        signature.params.push(AbiParam::new(types::I64));
    }
    signature.returns.push(AbiParam::new(types::I64));

    let mut clif_fn = Function::with_name_signature(UserFuncName::user(0, 0), signature);
    let mut builder_ctx = FunctionBuilderContext::new();
    {
        let mut builder = FunctionBuilder::new(&mut clif_fn, &mut builder_ctx);
        let entry = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        builder.switch_to_block(entry);

        let param_vals: Vec<Value> = builder.block_params(entry).to_vec();
        let mut instr_vals: Vec<Value> = Vec::with_capacity(func.instrs.len());

        let resolve_val = |builder: &mut FunctionBuilder<'_>,
                           opnd: ResolvedOperand,
                           params: &[Value],
                           instrs: &[Value]|
         -> Result<Value> {
            match opnd {
                ResolvedOperand::Param(i) => params
                    .get(i)
                    .copied()
                    .ok_or_else(|| anyhow!("CLIF lowering: param index {i} out of bounds")),
                ResolvedOperand::Instr(i) => instrs
                    .get(i)
                    .copied()
                    .ok_or_else(|| anyhow!("CLIF lowering: instr index {i} out of bounds")),
                ResolvedOperand::Imm(imm) => Ok(builder.ins().iconst(types::I64, imm)),
            }
        };

        let arity_err = |ins: &SsaInstr| {
            anyhow!(
                "CLIF lowering: internal arity mismatch for {}",
                ins.op.as_str()
            )
        };
        let expect_const = |ins: &SsaInstr| -> Result<i64> {
            match ins.args {
                InstrArgs::Const(imm) => Ok(imm),
                InstrArgs::Unary(_) | InstrArgs::Binary(_, _) | InstrArgs::Ternary(_, _, _) => {
                    Err(arity_err(ins))
                }
            }
        };
        let expect_unary = |ins: &SsaInstr| -> Result<ResolvedOperand> {
            match ins.args {
                InstrArgs::Unary(a) => Ok(a),
                InstrArgs::Const(_) | InstrArgs::Binary(_, _) | InstrArgs::Ternary(_, _, _) => {
                    Err(arity_err(ins))
                }
            }
        };
        let expect_binary = |ins: &SsaInstr| -> Result<(ResolvedOperand, ResolvedOperand)> {
            match ins.args {
                InstrArgs::Binary(a, b) => Ok((a, b)),
                InstrArgs::Const(_) | InstrArgs::Unary(_) | InstrArgs::Ternary(_, _, _) => {
                    Err(arity_err(ins))
                }
            }
        };
        let expect_ternary =
            |ins: &SsaInstr| -> Result<(ResolvedOperand, ResolvedOperand, ResolvedOperand)> {
                match ins.args {
                    InstrArgs::Ternary(a, b, c) => Ok((a, b, c)),
                    InstrArgs::Const(_) | InstrArgs::Unary(_) | InstrArgs::Binary(_, _) => {
                        Err(arity_err(ins))
                    }
                }
            };

        for ins in &func.instrs {
            let val = match ins.op {
                SsaOp::Const => {
                    let imm = expect_const(ins)?;
                    builder.ins().iconst(types::I64, imm)
                }
                SsaOp::Add => {
                    let (a, b) = expect_binary(ins)?;
                    let va = resolve_val(&mut builder, a, &param_vals, &instr_vals)?;
                    let vb = resolve_val(&mut builder, b, &param_vals, &instr_vals)?;
                    builder.ins().iadd(va, vb)
                }
                SsaOp::Sub => {
                    let (a, b) = expect_binary(ins)?;
                    let va = resolve_val(&mut builder, a, &param_vals, &instr_vals)?;
                    let vb = resolve_val(&mut builder, b, &param_vals, &instr_vals)?;
                    builder.ins().isub(va, vb)
                }
                SsaOp::Mul => {
                    let (a, b) = expect_binary(ins)?;
                    let va = resolve_val(&mut builder, a, &param_vals, &instr_vals)?;
                    let vb = resolve_val(&mut builder, b, &param_vals, &instr_vals)?;
                    builder.ins().imul(va, vb)
                }
                SsaOp::And => {
                    let (a, b) = expect_binary(ins)?;
                    let va = resolve_val(&mut builder, a, &param_vals, &instr_vals)?;
                    let vb = resolve_val(&mut builder, b, &param_vals, &instr_vals)?;
                    builder.ins().band(va, vb)
                }
                SsaOp::Or => {
                    let (a, b) = expect_binary(ins)?;
                    let va = resolve_val(&mut builder, a, &param_vals, &instr_vals)?;
                    let vb = resolve_val(&mut builder, b, &param_vals, &instr_vals)?;
                    builder.ins().bor(va, vb)
                }
                SsaOp::Xor => {
                    let (a, b) = expect_binary(ins)?;
                    let va = resolve_val(&mut builder, a, &param_vals, &instr_vals)?;
                    let vb = resolve_val(&mut builder, b, &param_vals, &instr_vals)?;
                    builder.ins().bxor(va, vb)
                }
                SsaOp::Shl => {
                    let (a, b) = expect_binary(ins)?;
                    let va = resolve_val(&mut builder, a, &param_vals, &instr_vals)?;
                    let vb = resolve_val(&mut builder, b, &param_vals, &instr_vals)?;
                    let mask = builder.ins().iconst(types::I64, 63);
                    let shift = builder.ins().band(vb, mask);
                    builder.ins().ishl(va, shift)
                }
                SsaOp::Shr | SsaOp::Lshr => {
                    let (a, b) = expect_binary(ins)?;
                    let va = resolve_val(&mut builder, a, &param_vals, &instr_vals)?;
                    let vb = resolve_val(&mut builder, b, &param_vals, &instr_vals)?;
                    let mask = builder.ins().iconst(types::I64, 63);
                    let shift = builder.ins().band(vb, mask);
                    builder.ins().ushr(va, shift)
                }
                SsaOp::Ashr => {
                    let (a, b) = expect_binary(ins)?;
                    let va = resolve_val(&mut builder, a, &param_vals, &instr_vals)?;
                    let vb = resolve_val(&mut builder, b, &param_vals, &instr_vals)?;
                    let mask = builder.ins().iconst(types::I64, 63);
                    let shift = builder.ins().band(vb, mask);
                    builder.ins().sshr(va, shift)
                }
                SsaOp::Eq => {
                    let (a, b) = expect_binary(ins)?;
                    let va = resolve_val(&mut builder, a, &param_vals, &instr_vals)?;
                    let vb = resolve_val(&mut builder, b, &param_vals, &instr_vals)?;
                    let cmp = builder.ins().icmp(IntCC::Equal, va, vb);
                    builder.ins().uextend(types::I64, cmp)
                }
                SsaOp::Ne => {
                    let (a, b) = expect_binary(ins)?;
                    let va = resolve_val(&mut builder, a, &param_vals, &instr_vals)?;
                    let vb = resolve_val(&mut builder, b, &param_vals, &instr_vals)?;
                    let cmp = builder.ins().icmp(IntCC::NotEqual, va, vb);
                    builder.ins().uextend(types::I64, cmp)
                }
                SsaOp::Lt => {
                    let (a, b) = expect_binary(ins)?;
                    let va = resolve_val(&mut builder, a, &param_vals, &instr_vals)?;
                    let vb = resolve_val(&mut builder, b, &param_vals, &instr_vals)?;
                    let cmp = builder.ins().icmp(IntCC::SignedLessThan, va, vb);
                    builder.ins().uextend(types::I64, cmp)
                }
                SsaOp::Gt => {
                    let (a, b) = expect_binary(ins)?;
                    let va = resolve_val(&mut builder, a, &param_vals, &instr_vals)?;
                    let vb = resolve_val(&mut builder, b, &param_vals, &instr_vals)?;
                    let cmp = builder.ins().icmp(IntCC::SignedGreaterThan, va, vb);
                    builder.ins().uextend(types::I64, cmp)
                }
                SsaOp::Ult => {
                    let (a, b) = expect_binary(ins)?;
                    let va = resolve_val(&mut builder, a, &param_vals, &instr_vals)?;
                    let vb = resolve_val(&mut builder, b, &param_vals, &instr_vals)?;
                    let cmp = builder.ins().icmp(IntCC::UnsignedLessThan, va, vb);
                    builder.ins().uextend(types::I64, cmp)
                }
                SsaOp::Ule => {
                    let (a, b) = expect_binary(ins)?;
                    let va = resolve_val(&mut builder, a, &param_vals, &instr_vals)?;
                    let vb = resolve_val(&mut builder, b, &param_vals, &instr_vals)?;
                    let cmp = builder.ins().icmp(IntCC::UnsignedLessThanOrEqual, va, vb);
                    builder.ins().uextend(types::I64, cmp)
                }
                SsaOp::Ugt => {
                    let (a, b) = expect_binary(ins)?;
                    let va = resolve_val(&mut builder, a, &param_vals, &instr_vals)?;
                    let vb = resolve_val(&mut builder, b, &param_vals, &instr_vals)?;
                    let cmp = builder.ins().icmp(IntCC::UnsignedGreaterThan, va, vb);
                    builder.ins().uextend(types::I64, cmp)
                }
                SsaOp::Uge => {
                    let (a, b) = expect_binary(ins)?;
                    let va = resolve_val(&mut builder, a, &param_vals, &instr_vals)?;
                    let vb = resolve_val(&mut builder, b, &param_vals, &instr_vals)?;
                    let cmp = builder
                        .ins()
                        .icmp(IntCC::UnsignedGreaterThanOrEqual, va, vb);
                    builder.ins().uextend(types::I64, cmp)
                }
                SsaOp::Neg => {
                    let a = expect_unary(ins)?;
                    let va = resolve_val(&mut builder, a, &param_vals, &instr_vals)?;
                    builder.ins().ineg(va)
                }
                SsaOp::Not => {
                    let a = expect_unary(ins)?;
                    let va = resolve_val(&mut builder, a, &param_vals, &instr_vals)?;
                    builder.ins().bnot(va)
                }
                SsaOp::Select => {
                    let (cond, t, e) = expect_ternary(ins)?;
                    let vc = resolve_val(&mut builder, cond, &param_vals, &instr_vals)?;
                    let vt = resolve_val(&mut builder, t, &param_vals, &instr_vals)?;
                    let ve = resolve_val(&mut builder, e, &param_vals, &instr_vals)?;
                    let zero = builder.ins().iconst(types::I64, 0);
                    let is_nz = builder.ins().icmp(IntCC::NotEqual, vc, zero);
                    builder.ins().select(is_nz, vt, ve)
                }
            };
            instr_vals.push(val);
        }

        let ret_val = resolve_val(&mut builder, func.ret_operand, &param_vals, &instr_vals)?;
        builder.ins().return_(&[ret_val]);
        builder.seal_all_blocks();
        builder.finalize(config);
    }

    Ok(clif_fn)
}

fn count_clif_insts(function: &Function) -> u32 {
    function
        .layout
        .blocks()
        .map(|block| function.layout.block_insts(block).count() as u32)
        .sum()
}

fn run_clif_interpreter(function: &Function, vectors: &[Vec<i64>]) -> Result<Vec<i64>> {
    let mut store = FunctionStore::default();
    let entry = function.name.to_string();
    store.add(entry.clone(), function);
    let state = InterpreterState::default().with_function_store(store);
    let inst_count = u64::from(count_clif_insts(function)).max(1);
    let fuel = inst_count
        .saturating_mul(16)
        .saturating_add(128)
        .saturating_mul((vectors.len() as u64).max(1));
    let mut interpreter = Interpreter::new(state).with_fuel(Some(fuel));
    let mut results = Vec::with_capacity(vectors.len());
    for vec_args in vectors {
        let dv_args: Vec<DataValue> = vec_args.iter().copied().map(DataValue::I64).collect();
        let flow = interpreter
            .call_by_name(&entry, &dv_args)
            .map_err(|error| anyhow!("Cranelift interpreter error: {error:?}"))?;
        match flow {
            ControlFlow::Return(values) if values.len() == 1 => match &values[0] {
                DataValue::I64(val) => results.push(*val),
                other => bail!("Cranelift interpreter returned non-i64 value: {other:?}"),
            },
            other => bail!("Cranelift interpreter returned unexpected flow: {other:?}"),
        }
    }
    Ok(results)
}

fn compile_jit(
    func: &SsaFunction,
    opt_level: NobleOptLevel,
    regalloc_checker: bool,
) -> Result<CompiledJit> {
    let mut flags = settings::builder();
    flags.set("opt_level", opt_level.as_clif_str())?;
    flags.set("enable_verifier", "true")?;
    flags.set(
        "regalloc_checker",
        if regalloc_checker { "true" } else { "false" },
    )?;
    flags.set("use_colocated_libcalls", "false")?;
    flags.set("is_pic", "false")?;
    let isa = cranelift_native::builder()
        .map_err(|error| anyhow!("unsupported native target: {error}"))?
        .finish(settings::Flags::new(flags))?;
    let target_triple = isa.triple().to_string();
    let mut guard = JitMemoryGuard(Some(JITModule::new(JITBuilder::with_isa(
        isa,
        default_libcall_names(),
    ))));
    let module = guard
        .0
        .as_mut()
        .ok_or_else(|| anyhow!("JIT module missing prior to compilation"))?;
    let clif_fn = lower_to_clif(func, module.isa().frontend_config())?;
    cranelift_codegen::verify_function(&clif_fn, module.isa().flags())
        .map_err(|error| anyhow!("Cranelift IR verification failed: {error:?}"))?;

    let id = module.declare_function("noble_ssa_entry", Linkage::Local, &clif_fn.signature)?;
    let mut context = module.make_context();
    context.func = clif_fn;
    context.set_disasm(true);

    let compile_result = if regalloc_checker {
        let mut inner_err = None;
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            inner_err = module.define_function(id, &mut context).err();
        })) {
            Ok(()) => inner_err.map_or(Ok(()), Err),
            Err(payload) => {
                let msg = payload
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| payload.downcast_ref::<&str>().copied())
                    .unwrap_or("non-text panic payload");
                bail!("Cranelift compilation panic: {msg}");
            }
        }
    } else {
        module.define_function(id, &mut context)
    };
    compile_result.context("Cranelift native JIT compilation failed")?;

    let compiled = context
        .compiled_code()
        .context("Cranelift compiled code buffer missing")?;
    let code_len = compiled.code_buffer().len();
    let machine_inst_count = compiled
        .vcode
        .as_deref()
        .map(count_vcode_instructions)
        .unwrap_or(0);

    module
        .finalize_definitions()
        .context("Cranelift native JIT finalization failed")?;
    let address = module.get_finalized_function(id);
    // SAFETY: Finalized code buffer has length `code_len` and stays valid while `guard` lives.
    let final_bytes = unsafe { std::slice::from_raw_parts(address, code_len) };
    let machine_code_blake3 = blake3::hash(final_bytes).to_hex().to_string();
    let callable = NativeCallable::from_address(func.params.len(), address);

    Ok(CompiledJit {
        _memory: guard,
        callable,
        target_triple,
        machine_code_bytes: code_len as u32,
        machine_inst_count,
        machine_code_blake3,
    })
}

struct DiscrepancyInput<'a> {
    candidate_id: &'a str,
    kind: DiscrepancyKind,
    vector_index: Option<usize>,
    inputs: Vec<i64>,
    reference_output: Option<i64>,
    backend_name: &'a str,
    backend_output: Option<i64>,
    alpha_ssa_sha256: &'a str,
    clif_blake3: &'a str,
    machine_code_blake3: Option<String>,
    detail: String,
}

fn make_discrepancy(input: DiscrepancyInput<'_>) -> NeuralFuzzDiscrepancy {
    let id_material = format!(
        "{}|{:?}|{:?}|{:?}|{:?}|{}|{:?}",
        input.alpha_ssa_sha256,
        input.kind,
        input.vector_index,
        input.inputs,
        input.reference_output,
        input.backend_name,
        input.backend_output
    );
    let discrepancy_id = sha256_hex(id_material.as_bytes());
    NeuralFuzzDiscrepancy {
        discrepancy_id,
        candidate_id: input.candidate_id.to_owned(),
        kind: input.kind,
        vector_index: input.vector_index,
        inputs: input.inputs,
        reference_output: input.reference_output,
        backend_name: input.backend_name.to_owned(),
        backend_output: input.backend_output,
        alpha_ssa_sha256: input.alpha_ssa_sha256.to_owned(),
        clif_blake3: input.clif_blake3.to_owned(),
        machine_code_blake3: input.machine_code_blake3,
        detail: input.detail,
    }
}

/// Evaluate a statically valid `SsaFunction` differentially across:
/// 1. Pure BV64 reference interpreter (`eval_reference`)
/// 2. Cranelift IR interpreter (`cranelift-interpreter`)
/// 3. Cranelift native JIT at `opt_level = none`
/// 4. Cranelift native JIT at `config.opt_level`
///
/// Any disagreement or backend failure is returned as a structured
/// `NeuralFuzzDiscrepancy` finding.
pub fn evaluate_differential(
    candidate_id: &str,
    func: &SsaFunction,
    vectors: &[Vec<i64>],
    config: DifferentialConfig,
) -> Result<DifferentialEvalOutcome> {
    let static_cost = compute_static_cost(func);
    let alpha_sha = func.alpha_normalized_sha256();

    let mut reference_outputs = Vec::with_capacity(vectors.len());
    for vec_args in vectors {
        reference_outputs.push(eval_reference(func, vec_args)?);
    }

    let mut discrepancies = Vec::new();

    // Build and verify canonical CLIF function.
    let frontend_cfg = crate::engine::frontend_config()?;
    let clif_fn = lower_to_clif(func, frontend_cfg)?;
    let clif_text = clif_fn.display().to_string();
    let clif_blake3 = blake3::hash(clif_text.as_bytes()).to_hex().to_string();
    let clif_inst_count = count_clif_insts(&clif_fn);

    let default_flags = settings::Flags::new(settings::builder());
    if let Err(ver_err) = cranelift_codegen::verify_function(&clif_fn, &default_flags) {
        discrepancies.push(make_discrepancy(DiscrepancyInput {
            candidate_id,
            kind: DiscrepancyKind::ClifVerificationError,
            vector_index: None,
            inputs: Vec::new(),
            reference_output: None,
            backend_name: "cranelift-verifier",
            backend_output: None,
            alpha_ssa_sha256: &alpha_sha,
            clif_blake3: &clif_blake3,
            machine_code_blake3: None,
            detail: format!("Cranelift IR verification failed on valid noble-ssa/0: {ver_err:?}"),
        }));
        return Ok(DifferentialEvalOutcome {
            static_cost,
            cranelift_cost: None,
            composite_cost: compute_composite_cost(static_cost, 0, 0),
            vectors_evaluated: vectors.len(),
            reference_outputs,
            discrepancies,
        });
    }

    // Backend 2: Cranelift IR Interpreter.
    match run_clif_interpreter(&clif_fn, vectors) {
        Ok(interp_outs) => {
            for (idx, (&ref_v, &interp_v)) in
                reference_outputs.iter().zip(interp_outs.iter()).enumerate()
            {
                if ref_v != interp_v {
                    discrepancies.push(make_discrepancy(DiscrepancyInput {
                        candidate_id,
                        kind: DiscrepancyKind::ReferenceVsClifInterpreter,
                        vector_index: Some(idx),
                        inputs: vectors[idx].clone(),
                        reference_output: Some(ref_v),
                        backend_name: "cranelift-interpreter",
                        backend_output: Some(interp_v),
                        alpha_ssa_sha256: &alpha_sha,
                        clif_blake3: &clif_blake3,
                        machine_code_blake3: None,
                        detail: format!(
                            "vector {idx}: reference={ref_v} != cranelift-interpreter={interp_v}"
                        ),
                    }));
                    break;
                }
            }
        }
        Err(err) => {
            discrepancies.push(make_discrepancy(DiscrepancyInput {
                candidate_id,
                kind: DiscrepancyKind::ClifInterpreterError,
                vector_index: None,
                inputs: Vec::new(),
                reference_output: None,
                backend_name: "cranelift-interpreter",
                backend_output: None,
                alpha_ssa_sha256: &alpha_sha,
                clif_blake3: &clif_blake3,
                machine_code_blake3: None,
                detail: format!("{err:#}"),
            }));
        }
    }

    // Backend 3: Cranelift Native JIT (opt_level = none).
    let jit_none = match compile_jit(func, NobleOptLevel::None, config.regalloc_checker) {
        Ok(jit) => jit,
        Err(err) => {
            discrepancies.push(make_discrepancy(DiscrepancyInput {
                candidate_id,
                kind: DiscrepancyKind::CraneliftCompileError,
                vector_index: None,
                inputs: Vec::new(),
                reference_output: None,
                backend_name: "cranelift-jit-none",
                backend_output: None,
                alpha_ssa_sha256: &alpha_sha,
                clif_blake3: &clif_blake3,
                machine_code_blake3: None,
                detail: format!("{err:#}"),
            }));
            return Ok(DifferentialEvalOutcome {
                static_cost,
                cranelift_cost: None,
                composite_cost: compute_composite_cost(static_cost, 0, 0),
                vectors_evaluated: vectors.len(),
                reference_outputs,
                discrepancies,
            });
        }
    };

    // Backend 4: Cranelift Native JIT (requested opt_level).
    let jit_opt_separate = if config.opt_level == NobleOptLevel::None {
        None
    } else {
        match compile_jit(func, config.opt_level, config.regalloc_checker) {
            Ok(jit) => Some(jit),
            Err(err) => {
                let backend_label = format!("cranelift-jit-{}", config.opt_level.as_clif_str());
                discrepancies.push(make_discrepancy(DiscrepancyInput {
                    candidate_id,
                    kind: DiscrepancyKind::CraneliftCompileError,
                    vector_index: None,
                    inputs: Vec::new(),
                    reference_output: None,
                    backend_name: &backend_label,
                    backend_output: None,
                    alpha_ssa_sha256: &alpha_sha,
                    clif_blake3: &clif_blake3,
                    machine_code_blake3: None,
                    detail: format!("{err:#}"),
                }));
                return Ok(DifferentialEvalOutcome {
                    static_cost,
                    cranelift_cost: None,
                    composite_cost: compute_composite_cost(static_cost, 0, 0),
                    vectors_evaluated: vectors.len(),
                    reference_outputs,
                    discrepancies,
                });
            }
        }
    };

    let jit_opt = jit_opt_separate.as_ref().unwrap_or(&jit_none);

    let mut jit_executed = false;
    let mut found_jit_none_diff = false;
    let mut found_jit_opt_diff = false;
    let mut found_none_vs_opt_diff = false;

    for (idx, (vec_args, &ref_v)) in vectors.iter().zip(reference_outputs.iter()).enumerate() {
        let none_out = jit_none.callable.call(vec_args)?;
        let mut opt_out = jit_opt.callable.call(vec_args)?;
        if config.inject_fault_control
            && idx == 0
            && let Some(val) = opt_out
        {
            opt_out = Some(val ^ 1);
        }

        if let (Some(n_val), Some(o_val)) = (none_out, opt_out) {
            jit_executed = true;
            if n_val != ref_v && !found_jit_none_diff {
                found_jit_none_diff = true;
                discrepancies.push(make_discrepancy(DiscrepancyInput {
                    candidate_id,
                    kind: DiscrepancyKind::ReferenceVsJitNone,
                    vector_index: Some(idx),
                    inputs: vec_args.clone(),
                    reference_output: Some(ref_v),
                    backend_name: "cranelift-jit-none",
                    backend_output: Some(n_val),
                    alpha_ssa_sha256: &alpha_sha,
                    clif_blake3: &clif_blake3,
                    machine_code_blake3: Some(jit_none.machine_code_blake3.clone()),
                    detail: format!(
                        "vector {idx}: reference={ref_v} != cranelift-jit-none={n_val}"
                    ),
                }));
            }
            if o_val != ref_v && !found_jit_opt_diff {
                found_jit_opt_diff = true;
                let backend_label = format!("cranelift-jit-{}", config.opt_level.as_clif_str());
                discrepancies.push(make_discrepancy(DiscrepancyInput {
                    candidate_id,
                    kind: DiscrepancyKind::ReferenceVsJitOpt,
                    vector_index: Some(idx),
                    inputs: vec_args.clone(),
                    reference_output: Some(ref_v),
                    backend_name: &backend_label,
                    backend_output: Some(o_val),
                    alpha_ssa_sha256: &alpha_sha,
                    clif_blake3: &clif_blake3,
                    machine_code_blake3: Some(jit_opt.machine_code_blake3.clone()),
                    detail: format!("vector {idx}: reference={ref_v} != {backend_label}={o_val}"),
                }));
            }
            if n_val != o_val && !found_none_vs_opt_diff {
                found_none_vs_opt_diff = true;
                let backend_label = format!("cranelift-jit-{}", config.opt_level.as_clif_str());
                discrepancies.push(make_discrepancy(DiscrepancyInput {
                    candidate_id,
                    kind: DiscrepancyKind::JitNoneVsJitOpt,
                    vector_index: Some(idx),
                    inputs: vec_args.clone(),
                    reference_output: Some(n_val),
                    backend_name: &backend_label,
                    backend_output: Some(o_val),
                    alpha_ssa_sha256: &alpha_sha,
                    clif_blake3: &clif_blake3,
                    machine_code_blake3: Some(jit_opt.machine_code_blake3.clone()),
                    detail: format!(
                        "vector {idx}: cranelift-jit-none={n_val} != {backend_label}={o_val}"
                    ),
                }));
            }
        }
    }

    let jit_timing = if jit_executed {
        benchmark_jit_callable(&jit_opt.callable, vectors, config.jit_bench_samples)?
    } else {
        None
    };

    let cranelift_cost = CraneliftCostMetrics {
        compiler: "cranelift-codegen 0.137.0".to_owned(),
        target_triple: jit_opt.target_triple.clone(),
        opt_level: config.opt_level,
        regalloc_checker: config.regalloc_checker,
        clif_inst_count,
        machine_code_bytes_none: jit_none.machine_code_bytes,
        machine_code_bytes_opt: jit_opt.machine_code_bytes,
        machine_inst_count_none: jit_none.machine_inst_count,
        machine_inst_count_opt: jit_opt.machine_inst_count,
        clif_blake3,
        machine_code_blake3_none: jit_none.machine_code_blake3.clone(),
        machine_code_blake3_opt: jit_opt.machine_code_blake3.clone(),
        jit_executed,
        jit_timing,
    };

    let composite_cost = compute_composite_cost(
        static_cost,
        cranelift_cost.machine_inst_count_opt,
        cranelift_cost.machine_code_bytes_opt,
    );

    Ok(DifferentialEvalOutcome {
        static_cost,
        cranelift_cost: Some(cranelift_cost),
        composite_cost,
        vectors_evaluated: vectors.len(),
        reference_outputs,
        discrepancies,
    })
}
