//! CLI handlers, sealed JSON receipt emitters, and batch neural-differential
//! fuzzing sweeps for `noble-ssa/0`.

use crate::noble_ssa::core::{
    DEFAULT_BV64_SEED, DEFAULT_N_HIDDEN, DEFAULT_N_PUBLIC, JitTimingMetrics, MAX_BATCH_RECORDS,
    MAX_BV64_VECTORS, SsaErrorCode, StaticCostMetrics, generate_bv64_vectors, parse_noble_ssa,
    round6, seal_json_object, sha256_hex, validate_no_host_path,
};
use crate::noble_ssa::cranelift::{
    CraneliftCostMetrics, DifferentialConfig, NeuralFuzzDiscrepancy, NobleOptLevel,
    evaluate_differential,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

pub const SCORE_RECEIPT_SCHEMA: &str = "compiler-lab.noble-ssa-score/v1";
pub const DIFF_RECEIPT_SCHEMA: &str = "compiler-lab.noble-ssa-diff/v1";

#[derive(clap::Args, Debug, Clone)]
pub struct ScoreOptions {
    /// Path to candidate `noble-ssa/0` source file (or `-` for stdin).
    #[arg(long)]
    pub candidate: PathBuf,
    /// Optional path to baseline `noble-ssa/0` source file for equivalence & cost-reduction scoring.
    #[arg(long)]
    pub baseline: Option<PathBuf>,
    /// Optional path to JSON file supplying explicit BV64 input vectors.
    #[arg(long)]
    pub vectors: Option<PathBuf>,
    /// Deterministic SplitMix64 seed used when `--vectors` is omitted.
    #[arg(long, default_value_t = DEFAULT_BV64_SEED)]
    pub seed: u64,
    /// Number of deterministic public BV64 vectors when `--vectors` is omitted.
    #[arg(long, default_value_t = DEFAULT_N_PUBLIC, value_parser = clap::value_parser!(usize))]
    pub n_public: usize,
    /// Number of deterministic hidden BV64 vectors when `--vectors` is omitted.
    #[arg(long, default_value_t = DEFAULT_N_HIDDEN, value_parser = clap::value_parser!(usize))]
    pub n_hidden: usize,
    /// Primary Cranelift optimization level for native codegen cost scoring.
    #[arg(long, value_enum, default_value_t = NobleOptLevel::Speed)]
    pub opt_level: NobleOptLevel,
    /// Enable Cranelift's regalloc2 checker during native compilation.
    #[arg(long)]
    pub regalloc_checker: bool,
    /// Short identifier recorded in the receipt (must not contain host paths).
    #[arg(long, default_value = "candidate")]
    pub candidate_id: String,
    /// Optional output directory for `noble_ssa_receipt.json` and `COMPLETE` marker.
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Deterministic negative-control fault injection (perturbs JIT output on vector 0).
    #[arg(long)]
    pub inject_fault_control: bool,
    /// Number of wall-clock Cranelift JIT execution benchmark samples (`0` = disabled).
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u32).range(0..=10_000))]
    pub jit_bench_samples: u32,
}

#[derive(clap::Args, Debug, Clone)]
pub struct DiffOptions {
    /// Path to JSONL batch file of `noble-ssa/0` syntheses (or `-` for stdin).
    #[arg(long)]
    pub batch_jsonl: PathBuf,
    /// Deterministic SplitMix64 seed for records that omit explicit `vectors`.
    #[arg(long, default_value_t = DEFAULT_BV64_SEED)]
    pub seed: u64,
    /// Number of deterministic public BV64 vectors when a record omits `vectors`.
    #[arg(long, default_value_t = DEFAULT_N_PUBLIC)]
    pub n_public: usize,
    /// Number of deterministic hidden BV64 vectors when a record omits `vectors`.
    #[arg(long, default_value_t = DEFAULT_N_HIDDEN)]
    pub n_hidden: usize,
    /// Primary Cranelift optimization level for native codegen cost scoring.
    #[arg(long, value_enum, default_value_t = NobleOptLevel::Speed)]
    pub opt_level: NobleOptLevel,
    /// Enable Cranelift's regalloc2 checker during native compilation.
    #[arg(long)]
    pub regalloc_checker: bool,
    /// Also fail closed if any batch candidate has parse errors or baseline mismatches.
    #[arg(long)]
    pub strict_all_pass: bool,
    /// Optional output directory for `noble_ssa_diff_receipt.json` and `COMPLETE` marker.
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Deterministic negative-control fault injection on the first valid candidate.
    #[arg(long)]
    pub inject_fault_control: bool,
    /// Number of wall-clock Cranelift JIT execution benchmark samples per function (`0` = disabled).
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u32).range(0..=10_000))]
    pub jit_bench_samples: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScoreVerdict {
    #[serde(rename = "PASS")]
    Pass,
    #[serde(rename = "PARSE_ERROR")]
    ParseError,
    #[serde(rename = "BASELINE_MISMATCH")]
    BaselineMismatch,
    #[serde(rename = "NEURAL_FUZZ_DISCREPANCY")]
    NeuralFuzzDiscrepancy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffVerdict {
    #[serde(rename = "PASS")]
    Pass,
    #[serde(rename = "NEURAL_FUZZ_DISCREPANCY")]
    NeuralFuzzDiscrepancy,
    #[serde(rename = "STRICT_REJECT")]
    StrictReject,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaselineCounterexample {
    pub vector_index: usize,
    pub inputs: Vec<i64>,
    pub baseline_output: i64,
    pub candidate_output: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaselineComparison {
    pub baseline_alpha_sha256: String,
    pub semantic_equivalent: bool,
    pub first_counterexample: Option<BaselineCounterexample>,
    pub baseline_static_cost: StaticCostMetrics,
    pub baseline_cranelift_cost: Option<CraneliftCostMetrics>,
    pub baseline_composite_cost: f64,
    pub ssa_op_delta: i64,
    pub ssa_op_reduction_ratio: f64,
    pub critical_path_delta: i64,
    pub critical_path_reduction_ratio: f64,
    pub machine_code_bytes_delta: i64,
    pub machine_code_bytes_ratio: f64,
    pub machine_inst_delta: i64,
    pub machine_inst_ratio: f64,
    pub composite_cost_reduction_ratio: f64,
    pub cost_reduction_pct: f64,
    pub strictly_better_cost: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScoreReceiptBody {
    pub schema: String,
    pub candidate_id: String,
    pub ok: bool,
    pub verdict: ScoreVerdict,
    pub err_code: SsaErrorCode,
    pub detail: String,
    pub function_name: Option<String>,
    pub param_count: Option<usize>,
    pub candidate_source_sha256: String,
    pub alpha_ssa_sha256: Option<String>,
    pub vectors_evaluated: usize,
    pub static_cost: Option<StaticCostMetrics>,
    pub cranelift_cost: Option<CraneliftCostMetrics>,
    pub composite_cost: Option<f64>,
    pub baseline_comparison: Option<BaselineComparison>,
    pub discrepancy_count: usize,
    pub discrepancies: Vec<NeuralFuzzDiscrepancy>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BatchCandidateInput {
    pub id: String,
    pub candidate_ssa: String,
    #[serde(default)]
    pub baseline_ssa: Option<String>,
    #[serde(default)]
    pub vectors: Option<Vec<Vec<i64>>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BatchCandidateSummary {
    pub id: String,
    pub ok: bool,
    pub verdict: ScoreVerdict,
    pub err_code: SsaErrorCode,
    pub alpha_ssa_sha256: Option<String>,
    pub ssa_op_count: Option<u32>,
    pub ssa_critical_path_depth: Option<u32>,
    pub machine_code_bytes_opt: Option<u32>,
    pub machine_inst_count_opt: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_machine_code_bytes_opt: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_machine_inst_count_opt: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_inst_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_counterexample: Option<BaselineCounterexample>,
    pub composite_cost: Option<f64>,
    pub semantic_equivalent: Option<bool>,
    pub composite_cost_reduction_ratio: Option<f64>,
    pub strictly_better_cost: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jit_timing: Option<JitTimingMetrics>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_jit_timing: Option<JitTimingMetrics>,
    pub discrepancy_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiffReceiptBody {
    pub schema: String,
    pub ok: bool,
    pub verdict: DiffVerdict,
    pub total_candidates: usize,
    pub valid_ssa_count: usize,
    pub parse_error_count: usize,
    pub baseline_compared_count: usize,
    pub baseline_equivalent_count: usize,
    pub baseline_mismatch_count: usize,
    pub improved_cost_count: usize,
    pub discrepancy_count: usize,
    pub mean_cost_reduction_ratio: Option<f64>,
    pub best_cost_reduction_ratio: Option<f64>,
    pub best_candidate_id: Option<String>,
    pub discrepancies: Vec<NeuralFuzzDiscrepancy>,
    pub per_candidate: Vec<BatchCandidateSummary>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum VectorFileFormat {
    Flat(Vec<Vec<i64>>),
    Wrapped {
        vectors: Vec<Vec<i64>>,
    },
    Partitioned {
        public_vectors: Vec<Vec<i64>>,
        hidden_vectors: Vec<Vec<i64>>,
    },
}

fn read_text_or_stdin(path: &Path) -> Result<String> {
    if path == Path::new("-") {
        let mut buf = String::new();
        io::stdin()
            .read_to_string(&mut buf)
            .context("Read noble-ssa input from stdin")?;
        Ok(buf)
    } else {
        fs::read_to_string(path).with_context(|| format!("Read {}", path.display()))
    }
}

fn load_vectors_file(path: &Path) -> Result<Vec<Vec<i64>>> {
    let raw = fs::read_to_string(path).with_context(|| format!("Read {}", path.display()))?;
    let parsed: VectorFileFormat = serde_json::from_str(&raw)
        .with_context(|| format!("Parse vectors JSON {}", path.display()))?;
    let vectors = match parsed {
        VectorFileFormat::Flat(v) => v,
        VectorFileFormat::Wrapped { vectors } => vectors,
        VectorFileFormat::Partitioned {
            mut public_vectors,
            hidden_vectors,
        } => {
            public_vectors.extend(hidden_vectors);
            public_vectors
        }
    };
    ensure!(
        !vectors.is_empty(),
        "Supplied vectors file contains zero vectors"
    );
    ensure!(
        vectors.len() <= MAX_BV64_VECTORS,
        "Supplied vector count {} exceeds maximum bound {MAX_BV64_VECTORS}",
        vectors.len()
    );
    Ok(vectors)
}

fn ratio_u32(base: u32, cand: u32) -> f64 {
    let b = f64::from(base.max(1));
    let c = f64::from(cand.max(1));
    round6(b / c)
}

/// Vector selection policy for `score_noble_ssa_sources` and `diff_noble_ssa_batch`.
#[derive(Debug, Clone, Copy)]
pub struct VectorPolicy<'a> {
    pub explicit_vectors: Option<&'a [Vec<i64>]>,
    pub seed: u64,
    pub n_public: usize,
    pub n_hidden: usize,
}

impl Default for VectorPolicy<'_> {
    fn default() -> Self {
        Self {
            explicit_vectors: None,
            seed: DEFAULT_BV64_SEED,
            n_public: DEFAULT_N_PUBLIC,
            n_hidden: DEFAULT_N_HIDDEN,
        }
    }
}

/// Typed scoring request avoiding long positional argument lists.
#[derive(Debug, Clone, Copy)]
pub struct ScoreRequest<'a> {
    pub candidate_id: &'a str,
    pub candidate_src: &'a str,
    pub baseline_src: Option<&'a str>,
    pub vectors: VectorPolicy<'a>,
    pub diff_cfg: DifferentialConfig,
}

/// Core pure-API scorer invoked by both CLI subcommands and Rust tests.
pub fn score_noble_ssa_sources(req: &ScoreRequest<'_>) -> Result<ScoreReceiptBody> {
    let candidate_id = req.candidate_id;
    let candidate_src = req.candidate_src;
    let baseline_src = req.baseline_src;
    let explicit_vectors = req.vectors.explicit_vectors;
    let seed = req.vectors.seed;
    let n_public = req.vectors.n_public;
    let n_hidden = req.vectors.n_hidden;
    let diff_cfg = req.diff_cfg;
    validate_no_host_path(candidate_id).map_err(|e| anyhow::anyhow!("{e}"))?;
    let candidate_source_sha256 = sha256_hex(candidate_src.as_bytes());

    let cand_fn = match parse_noble_ssa(candidate_src) {
        Ok(func) => func,
        Err(err) => {
            return Ok(ScoreReceiptBody {
                schema: SCORE_RECEIPT_SCHEMA.to_owned(),
                candidate_id: candidate_id.to_owned(),
                ok: false,
                verdict: ScoreVerdict::ParseError,
                err_code: err.code,
                detail: err.to_string(),
                function_name: None,
                param_count: None,
                candidate_source_sha256,
                alpha_ssa_sha256: None,
                vectors_evaluated: 0,
                static_cost: None,
                cranelift_cost: None,
                composite_cost: None,
                baseline_comparison: None,
                discrepancy_count: 0,
                discrepancies: Vec::new(),
            });
        }
    };

    let alpha_sha = cand_fn.alpha_normalized_sha256();
    let vectors: Vec<Vec<i64>> = match explicit_vectors {
        Some(supplied) => {
            if supplied.len() > MAX_BV64_VECTORS {
                bail!(
                    "vector count {} exceeds maximum bound {MAX_BV64_VECTORS}",
                    supplied.len()
                );
            }
            for (idx, row) in supplied.iter().enumerate() {
                if row.len() != cand_fn.params.len() {
                    return Ok(ScoreReceiptBody {
                        schema: SCORE_RECEIPT_SCHEMA.to_owned(),
                        candidate_id: candidate_id.to_owned(),
                        ok: false,
                        verdict: ScoreVerdict::ParseError,
                        err_code: SsaErrorCode::ArityMismatch,
                        detail: format!(
                            "vector {idx} has {} inputs, candidate {} expects {}",
                            row.len(),
                            cand_fn.name,
                            cand_fn.params.len()
                        ),
                        function_name: Some(cand_fn.name),
                        param_count: Some(cand_fn.params.len()),
                        candidate_source_sha256,
                        alpha_ssa_sha256: Some(alpha_sha),
                        vectors_evaluated: 0,
                        static_cost: None,
                        cranelift_cost: None,
                        composite_cost: None,
                        baseline_comparison: None,
                        discrepancy_count: 0,
                        discrepancies: Vec::new(),
                    });
                }
            }
            supplied.to_vec()
        }
        None => generate_bv64_vectors(cand_fn.params.len(), seed, n_public, n_hidden)
            .map_err(|e| anyhow::anyhow!("{e}"))?,
    };

    let cand_eval = evaluate_differential(candidate_id, &cand_fn, &vectors, diff_cfg)?;
    let mut all_discrepancies = cand_eval.discrepancies;

    let mut baseline_comparison = None;
    let mut baseline_mismatch_detail: Option<String> = None;

    if let Some(base_src) = baseline_src {
        let base_fn = match parse_noble_ssa(base_src) {
            Ok(func) => func,
            Err(err) => {
                return Ok(ScoreReceiptBody {
                    schema: SCORE_RECEIPT_SCHEMA.to_owned(),
                    candidate_id: candidate_id.to_owned(),
                    ok: false,
                    verdict: ScoreVerdict::ParseError,
                    err_code: err.code,
                    detail: format!("baseline parse error: {err}"),
                    function_name: Some(cand_fn.name),
                    param_count: Some(cand_fn.params.len()),
                    candidate_source_sha256,
                    alpha_ssa_sha256: Some(alpha_sha),
                    vectors_evaluated: cand_eval.vectors_evaluated,
                    static_cost: Some(cand_eval.static_cost),
                    cranelift_cost: cand_eval.cranelift_cost,
                    composite_cost: Some(cand_eval.composite_cost),
                    baseline_comparison: None,
                    discrepancy_count: all_discrepancies.len(),
                    discrepancies: all_discrepancies,
                });
            }
        };
        if base_fn.params.len() != cand_fn.params.len() {
            return Ok(ScoreReceiptBody {
                schema: SCORE_RECEIPT_SCHEMA.to_owned(),
                candidate_id: candidate_id.to_owned(),
                ok: false,
                verdict: ScoreVerdict::ParseError,
                err_code: SsaErrorCode::ArityMismatch,
                detail: format!(
                    "baseline expects {} params, candidate expects {}",
                    base_fn.params.len(),
                    cand_fn.params.len()
                ),
                function_name: Some(cand_fn.name),
                param_count: Some(cand_fn.params.len()),
                candidate_source_sha256,
                alpha_ssa_sha256: Some(alpha_sha),
                vectors_evaluated: cand_eval.vectors_evaluated,
                static_cost: Some(cand_eval.static_cost),
                cranelift_cost: cand_eval.cranelift_cost,
                composite_cost: Some(cand_eval.composite_cost),
                baseline_comparison: None,
                discrepancy_count: all_discrepancies.len(),
                discrepancies: all_discrepancies,
            });
        }

        // Baseline runs cleanly without fault injection so fault controls isolate candidate checks.
        let base_cfg = DifferentialConfig {
            inject_fault_control: false,
            ..diff_cfg
        };
        let base_id = format!("{candidate_id}::baseline");
        let base_eval = evaluate_differential(&base_id, &base_fn, &vectors, base_cfg)?;
        all_discrepancies.extend(base_eval.discrepancies);

        let mut first_counterexample = None;
        for (idx, (&b_out, &c_out)) in base_eval
            .reference_outputs
            .iter()
            .zip(cand_eval.reference_outputs.iter())
            .enumerate()
        {
            if b_out != c_out {
                first_counterexample = Some(BaselineCounterexample {
                    vector_index: idx,
                    inputs: vectors[idx].clone(),
                    baseline_output: b_out,
                    candidate_output: c_out,
                });
                baseline_mismatch_detail = Some(format!(
                    "semantic mismatch vs baseline on vector {idx} ({:?}): expected {b_out}, got {c_out}",
                    vectors[idx]
                ));
                break;
            }
        }
        let semantic_equivalent = first_counterexample.is_none();

        let cand_bytes = cand_eval
            .cranelift_cost
            .as_ref()
            .map_or(0, |c| c.machine_code_bytes_opt);
        let base_bytes = base_eval
            .cranelift_cost
            .as_ref()
            .map_or(0, |c| c.machine_code_bytes_opt);
        let cand_insts = cand_eval
            .cranelift_cost
            .as_ref()
            .map_or(0, |c| c.machine_inst_count_opt);
        let base_insts = base_eval
            .cranelift_cost
            .as_ref()
            .map_or(0, |c| c.machine_inst_count_opt);

        let composite_ratio = round6(base_eval.composite_cost / cand_eval.composite_cost.max(1.0));
        let cost_reduction_pct =
            round6((1.0 - (cand_eval.composite_cost / base_eval.composite_cost.max(1.0))) * 100.0);
        let strictly_better_cost =
            semantic_equivalent && cand_eval.composite_cost < base_eval.composite_cost;

        baseline_comparison = Some(BaselineComparison {
            baseline_alpha_sha256: base_fn.alpha_normalized_sha256(),
            semantic_equivalent,
            first_counterexample,
            baseline_static_cost: base_eval.static_cost,
            baseline_cranelift_cost: base_eval.cranelift_cost,
            baseline_composite_cost: base_eval.composite_cost,
            ssa_op_delta: i64::from(base_eval.static_cost.ssa_op_count)
                - i64::from(cand_eval.static_cost.ssa_op_count),
            ssa_op_reduction_ratio: ratio_u32(
                base_eval.static_cost.ssa_op_count,
                cand_eval.static_cost.ssa_op_count,
            ),
            critical_path_delta: i64::from(base_eval.static_cost.ssa_critical_path_depth)
                - i64::from(cand_eval.static_cost.ssa_critical_path_depth),
            critical_path_reduction_ratio: ratio_u32(
                base_eval.static_cost.ssa_critical_path_depth,
                cand_eval.static_cost.ssa_critical_path_depth,
            ),
            machine_code_bytes_delta: i64::from(base_bytes) - i64::from(cand_bytes),
            machine_code_bytes_ratio: ratio_u32(base_bytes, cand_bytes),
            machine_inst_delta: i64::from(base_insts) - i64::from(cand_insts),
            machine_inst_ratio: ratio_u32(base_insts, cand_insts),
            composite_cost_reduction_ratio: composite_ratio,
            cost_reduction_pct,
            strictly_better_cost,
        });
    }

    let (ok, verdict, err_code, detail) = if !all_discrepancies.is_empty() {
        (
            false,
            ScoreVerdict::NeuralFuzzDiscrepancy,
            SsaErrorCode::FuzzDiscrepancy,
            format!(
                "detected {} Cranelift differential discrepancy finding(s)",
                all_discrepancies.len()
            ),
        )
    } else if let Some(msg) = baseline_mismatch_detail {
        (
            false,
            ScoreVerdict::BaselineMismatch,
            SsaErrorCode::BaselineMismatch,
            msg,
        )
    } else {
        (
            true,
            ScoreVerdict::Pass,
            SsaErrorCode::None,
            "verified".to_owned(),
        )
    };

    Ok(ScoreReceiptBody {
        schema: SCORE_RECEIPT_SCHEMA.to_owned(),
        candidate_id: candidate_id.to_owned(),
        ok,
        verdict,
        err_code,
        detail,
        function_name: Some(cand_fn.name),
        param_count: Some(cand_fn.params.len()),
        candidate_source_sha256,
        alpha_ssa_sha256: Some(alpha_sha),
        vectors_evaluated: cand_eval.vectors_evaluated,
        static_cost: Some(cand_eval.static_cost),
        cranelift_cost: cand_eval.cranelift_cost,
        composite_cost: Some(cand_eval.composite_cost),
        baseline_comparison,
        discrepancy_count: all_discrepancies.len(),
        discrepancies: all_discrepancies,
    })
}

/// Core batch neural-differential fuzzing & scoring sweep.
pub fn diff_noble_ssa_batch(
    records: &[BatchCandidateInput],
    seed: u64,
    n_public: usize,
    n_hidden: usize,
    diff_cfg: DifferentialConfig,
    strict_all_pass: bool,
) -> Result<DiffReceiptBody> {
    ensure!(
        records.len() <= MAX_BATCH_RECORDS,
        "batch record count {} exceeds maximum bound {MAX_BATCH_RECORDS}",
        records.len()
    );

    let mut valid_ssa_count = 0usize;
    let mut parse_error_count = 0usize;
    let mut baseline_compared_count = 0usize;
    let mut baseline_equivalent_count = 0usize;
    let mut baseline_mismatch_count = 0usize;
    let mut improved_cost_count = 0usize;
    let mut discrepancies = Vec::new();
    let mut per_candidate = Vec::with_capacity(records.len());
    let mut ratio_sum = 0.0f64;
    let mut ratio_count = 0usize;
    let mut best_ratio: Option<f64> = None;
    let mut best_candidate_id: Option<String> = None;
    let mut injected_once = false;

    for record in records {
        let should_inject = diff_cfg.inject_fault_control && !injected_once;
        let rec_cfg = DifferentialConfig {
            inject_fault_control: should_inject,
            ..diff_cfg
        };
        let receipt = score_noble_ssa_sources(&ScoreRequest {
            candidate_id: &record.id,
            candidate_src: &record.candidate_ssa,
            baseline_src: record.baseline_ssa.as_deref(),
            vectors: VectorPolicy {
                explicit_vectors: record.vectors.as_deref(),
                seed,
                n_public,
                n_hidden,
            },
            diff_cfg: rec_cfg,
        })?;
        if receipt.verdict == ScoreVerdict::ParseError {
            parse_error_count += 1;
        } else {
            valid_ssa_count += 1;
            if should_inject {
                injected_once = true;
            }
        }

        let mut sem_eq = None;
        let mut comp_ratio = None;
        let mut strictly_better = None;
        let mut base_bytes = None;
        let mut base_insts = None;
        let mut inst_ratio = None;
        let mut first_cex = None;
        let mut base_jit_timing = None;

        if let Some(cmp) = &receipt.baseline_comparison {
            baseline_compared_count += 1;
            sem_eq = Some(cmp.semantic_equivalent);
            comp_ratio = Some(cmp.composite_cost_reduction_ratio);
            strictly_better = Some(cmp.strictly_better_cost);
            base_bytes = cmp
                .baseline_cranelift_cost
                .as_ref()
                .map(|c| c.machine_code_bytes_opt);
            base_insts = cmp
                .baseline_cranelift_cost
                .as_ref()
                .map(|c| c.machine_inst_count_opt);
            base_jit_timing = cmp
                .baseline_cranelift_cost
                .as_ref()
                .and_then(|c| c.jit_timing.clone());
            inst_ratio = Some(cmp.machine_inst_ratio);
            first_cex = cmp.first_counterexample.clone();
            if cmp.semantic_equivalent {
                baseline_equivalent_count += 1;
                ratio_sum += cmp.composite_cost_reduction_ratio;
                ratio_count += 1;
                let is_best = match best_ratio {
                    None => true,
                    Some(prev) => cmp.composite_cost_reduction_ratio > prev,
                };
                if is_best {
                    best_ratio = Some(cmp.composite_cost_reduction_ratio);
                    best_candidate_id = Some(record.id.clone());
                }
                if cmp.strictly_better_cost {
                    improved_cost_count += 1;
                }
            } else {
                baseline_mismatch_count += 1;
            }
        }

        discrepancies.extend(receipt.discrepancies);
        per_candidate.push(BatchCandidateSummary {
            id: record.id.clone(),
            ok: receipt.ok,
            verdict: receipt.verdict,
            err_code: receipt.err_code,
            alpha_ssa_sha256: receipt.alpha_ssa_sha256,
            ssa_op_count: receipt.static_cost.map(|c| c.ssa_op_count),
            ssa_critical_path_depth: receipt.static_cost.map(|c| c.ssa_critical_path_depth),
            machine_code_bytes_opt: receipt
                .cranelift_cost
                .as_ref()
                .map(|c| c.machine_code_bytes_opt),
            machine_inst_count_opt: receipt
                .cranelift_cost
                .as_ref()
                .map(|c| c.machine_inst_count_opt),
            baseline_machine_code_bytes_opt: base_bytes,
            baseline_machine_inst_count_opt: base_insts,
            machine_inst_ratio: inst_ratio,
            first_counterexample: first_cex,
            composite_cost: receipt.composite_cost,
            semantic_equivalent: sem_eq,
            composite_cost_reduction_ratio: comp_ratio,
            strictly_better_cost: strictly_better,
            jit_timing: receipt
                .cranelift_cost
                .as_ref()
                .and_then(|c| c.jit_timing.clone()),
            baseline_jit_timing: base_jit_timing,
            discrepancy_count: receipt.discrepancy_count,
        });
    }

    let mean_cost_reduction_ratio = if ratio_count > 0 {
        Some(round6(ratio_sum / (ratio_count as f64)))
    } else {
        None
    };

    let (ok, verdict) = if !discrepancies.is_empty() {
        (false, DiffVerdict::NeuralFuzzDiscrepancy)
    } else if strict_all_pass && (parse_error_count > 0 || baseline_mismatch_count > 0) {
        (false, DiffVerdict::StrictReject)
    } else {
        (true, DiffVerdict::Pass)
    };

    Ok(DiffReceiptBody {
        schema: DIFF_RECEIPT_SCHEMA.to_owned(),
        ok,
        verdict,
        total_candidates: records.len(),
        valid_ssa_count,
        parse_error_count,
        baseline_compared_count,
        baseline_equivalent_count,
        baseline_mismatch_count,
        improved_cost_count,
        discrepancy_count: discrepancies.len(),
        mean_cost_reduction_ratio,
        best_cost_reduction_ratio: best_ratio,
        best_candidate_id,
        discrepancies,
        per_candidate,
    })
}

fn write_sealed_receipt(out_dir: &Path, filename: &str, sealed_json: &str, ok: bool) -> Result<()> {
    fs::create_dir_all(out_dir).with_context(|| format!("Create {}", out_dir.display()))?;
    let receipt_path = out_dir.join(filename);
    fs::write(&receipt_path, sealed_json.as_bytes())
        .with_context(|| format!("Write {}", receipt_path.display()))?;
    let complete_path = out_dir.join("COMPLETE");
    if ok {
        fs::write(&complete_path, b"COMPLETE\n")
            .with_context(|| format!("Write {}", complete_path.display()))?;
    } else if complete_path.exists() {
        let _ = fs::remove_file(&complete_path);
    }
    Ok(())
}

/// CLI entry point for `compiler-lab noble-ssa-score`.
pub fn run_score(options: &ScoreOptions) -> Result<bool> {
    let candidate_src = read_text_or_stdin(&options.candidate)?;
    let baseline_src = match &options.baseline {
        Some(path) => {
            Some(fs::read_to_string(path).with_context(|| format!("Read {}", path.display()))?)
        }
        None => None,
    };
    let explicit_vectors = match &options.vectors {
        Some(path) => Some(load_vectors_file(path)?),
        None => None,
    };
    let diff_cfg = DifferentialConfig {
        opt_level: options.opt_level,
        regalloc_checker: options.regalloc_checker,
        inject_fault_control: options.inject_fault_control,
        jit_bench_samples: options.jit_bench_samples,
    };
    let receipt = score_noble_ssa_sources(&ScoreRequest {
        candidate_id: &options.candidate_id,
        candidate_src: &candidate_src,
        baseline_src: baseline_src.as_deref(),
        vectors: VectorPolicy {
            explicit_vectors: explicit_vectors.as_deref(),
            seed: options.seed,
            n_public: options.n_public,
            n_hidden: options.n_hidden,
        },
        diff_cfg,
    })?;

    let body_json = serde_json::to_string(&receipt).context("Serialize noble-ssa score receipt")?;
    let (sealed_json, _) = seal_json_object(&body_json).map_err(|e| anyhow::anyhow!("{e}"))?;
    if let Some(out_dir) = &options.out {
        write_sealed_receipt(out_dir, "noble_ssa_receipt.json", &sealed_json, receipt.ok)?;
    }
    let mut stdout = io::stdout().lock();
    stdout.write_all(sealed_json.as_bytes())?;
    stdout.flush()?;
    Ok(receipt.ok)
}

/// CLI entry point for `compiler-lab noble-ssa-diff`.
pub fn run_diff(options: &DiffOptions) -> Result<bool> {
    let raw = read_text_or_stdin(&options.batch_jsonl)?;
    let mut records = Vec::new();
    for (line_idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        ensure!(
            records.len() < MAX_BATCH_RECORDS,
            "batch JSONL exceeds maximum bound {MAX_BATCH_RECORDS}"
        );
        let rec: BatchCandidateInput = serde_json::from_str(trimmed)
            .with_context(|| format!("Parse batch JSONL record at line {}", line_idx + 1))?;
        records.push(rec);
    }
    let diff_cfg = DifferentialConfig {
        opt_level: options.opt_level,
        regalloc_checker: options.regalloc_checker,
        inject_fault_control: options.inject_fault_control,
        jit_bench_samples: options.jit_bench_samples,
    };
    let receipt = diff_noble_ssa_batch(
        &records,
        options.seed,
        options.n_public,
        options.n_hidden,
        diff_cfg,
        options.strict_all_pass,
    )?;

    let body_json = serde_json::to_string(&receipt).context("Serialize noble-ssa diff receipt")?;
    let (sealed_json, _) = seal_json_object(&body_json).map_err(|e| anyhow::anyhow!("{e}"))?;
    if let Some(out_dir) = &options.out {
        write_sealed_receipt(
            out_dir,
            "noble_ssa_diff_receipt.json",
            &sealed_json,
            receipt.ok,
        )?;
    }
    let mut stdout = io::stdout().lock();
    stdout.write_all(sealed_json.as_bytes())?;
    stdout.flush()?;
    Ok(receipt.ok)
}
