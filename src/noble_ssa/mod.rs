//! `noble-ssa/0` differential verification, Cranelift instruction-cost scoring,
//! and neural-fuzzing discrepancy receipt primitive.
//!
//! Structured as Functional Core + Imperative Shell:
//! - [`core`]: Pure parser, strict SSA checker, BV64 reference interpreter,
//!   deterministic SplitMix64 vector generator, alpha-normalization, and static
//!   cost model.
//! - [`cranelift`]: Cranelift IR lowering, IR verification, CLIF interpreter,
//!   native JIT (`none` + `speed`/`speed_and_size`), code-size/vcode metrics,
//!   and 4-way differential discrepancy detection.
//! - [`cli`]: `noble-ssa-score` and `noble-ssa-diff` CLI handlers and SHA-256
//!   sealed JSON receipt writers.

pub mod cli;
pub mod core;
pub mod cranelift;

pub use cli::{
    BaselineComparison, BaselineCounterexample, BatchCandidateInput, BatchCandidateSummary,
    DIFF_RECEIPT_SCHEMA, DiffOptions, DiffReceiptBody, DiffVerdict, SCORE_RECEIPT_SCHEMA,
    ScoreOptions, ScoreReceiptBody, ScoreRequest, ScoreVerdict, VectorPolicy, diff_noble_ssa_batch,
    run_diff, run_score, score_noble_ssa_sources,
};
pub use core::{
    DEFAULT_BV64_SEED, DEFAULT_JIT_BENCH_TARGET_ITERS, DEFAULT_N_HIDDEN, DEFAULT_N_PUBLIC,
    InstrArgs, JitTimingMetrics, MAX_BATCH_RECORDS, MAX_BV64_VECTORS, MAX_JIT_BENCH_SAMPLES,
    MAX_SSA_BYTES, MAX_SSA_INSTRS, MAX_SSA_PARAMS, OpArity, ResolvedOperand, SplitMix64, SsaError,
    SsaErrorCode, SsaFunction, SsaInstr, SsaOp, StaticCostMetrics, compute_composite_cost,
    compute_static_cost, eval_reference, generate_bv64_vectors, parse_noble_ssa, seal_json_object,
    sha256_hex, summarize_jit_timing, validate_no_host_path, verify_sealed_json,
};
pub use cranelift::{
    CraneliftCostMetrics, DifferentialConfig, DifferentialEvalOutcome, DiscrepancyKind,
    MAX_JIT_EXEC_ARITY, NeuralFuzzDiscrepancy, NobleOptLevel, evaluate_differential, lower_to_clif,
};

#[cfg(test)]
mod tests {
    use super::*;

    const AFFINE_MIX_3: &str = "\
fn affine_mix_3(%a: i64, %b: i64, %c: i64) -> i64 {
  %t0 = i64.mul %a, 5
  %t1 = i64.add %t0, %b
  %out = i64.sub %t1, %c
  ret %out
}
";

    const ALL_17_OPS_FN: &str = "\
fn all_17_ops(%a: i64, %b: i64, %c: i64) -> i64 {
  %v0 = i64.add %a, %b
  %v1 = i64.sub %v0, %c
  %v2 = i64.mul %v1, 3
  %v3 = i64.and %v2, 0x00ff_ffff_ffff_ffff
  %v4 = i64.or %v3, %a
  %v5 = i64.xor %v4, %b
  %v6 = i64.shl %v5, %c
  %v7 = i64.shr %v6, %a
  %v8 = i64.lshr %v7, 5
  %v9 = i64.ashr %v8, %b
  %v10 = i64.eq %v9, %c
  %v11 = i64.lt %a, %b
  %v12 = i64.gt %b, %c
  %v13 = i64.ult %a, %c
  %v14 = i64.neg %v9
  %v15 = i64.not %v14
  %v16 = i64.xor %v10, %v11
  %v17 = i64.or %v16, %v12
  %v18 = i64.xor %v17, %v13
  %out = i64.select %v18, %v15, %v9
  ret %out
}
";

    #[test]
    fn parser_enforces_strict_ssa_and_exact_error_codes() {
        let redef = "\
fn f(%a: i64) -> i64 {
  %x = i64.add %a, 1
  %x = i64.add %x, 2
  ret %x
}
";
        assert_eq!(
            parse_noble_ssa(redef).unwrap_err().code,
            SsaErrorCode::Redef
        );

        let undef = "\
fn f(%a: i64) -> i64 {
  %x = i64.add %a, %missing
  ret %x
}
";
        assert_eq!(
            parse_noble_ssa(undef).unwrap_err().code,
            SsaErrorCode::UndefVar
        );

        let bad_op = "\
fn f(%a: i64) -> i64 {
  %x = i64.div %a, 2
  ret %x
}
";
        assert_eq!(
            parse_noble_ssa(bad_op).unwrap_err().code,
            SsaErrorCode::BadOp
        );

        let bad_arity = "\
fn f(%a: i64) -> i64 {
  %x = i64.add %a
  ret %x
}
";
        assert_eq!(
            parse_noble_ssa(bad_arity).unwrap_err().code,
            SsaErrorCode::BadOp
        );

        let missing_ret = "\
fn f(%a: i64) -> i64 {
  %x = i64.add %a, 1
}
";
        assert_eq!(
            parse_noble_ssa(missing_ret).unwrap_err().code,
            SsaErrorCode::MissingRet
        );
    }

    #[test]
    fn alpha_normalization_erases_surface_names_identically() {
        let renamed = "\
fn totally_different(%x: i64, %y: i64, %z: i64) -> i64 {
  %r0 = i64.mul %x, 5
  %r1 = i64.add %r0, %y
  %ans = i64.sub %r1, %z
  ret %ans
}
";
        let f1 = parse_noble_ssa(AFFINE_MIX_3).expect("valid affine_mix_3");
        let f2 = parse_noble_ssa(renamed).expect("valid renamed");
        assert_eq!(f1.alpha_normalized_source(), f2.alpha_normalized_source());
        assert_eq!(f1.alpha_normalized_sha256(), f2.alpha_normalized_sha256());
    }

    #[test]
    fn all_17_opcodes_match_across_reference_clif_interp_and_jit() {
        let receipt = score_noble_ssa_sources(&ScoreRequest {
            candidate_id: "all-17-ops",
            candidate_src: ALL_17_OPS_FN,
            baseline_src: None,
            vectors: VectorPolicy::default(),
            diff_cfg: DifferentialConfig {
                opt_level: NobleOptLevel::Speed,
                regalloc_checker: true,
                inject_fault_control: false,
                jit_bench_samples: 0,
            },
        })
        .expect("differential eval succeeds");

        assert!(receipt.ok, "expected PASS, got: {}", receipt.detail);
        assert_eq!(receipt.verdict, ScoreVerdict::Pass);
        assert_eq!(receipt.err_code, SsaErrorCode::None);
        assert_eq!(receipt.vectors_evaluated, 128);
        assert_eq!(receipt.discrepancy_count, 0);

        let clif = receipt.cranelift_cost.expect("cranelift metrics present");
        assert!(clif.jit_executed);
        assert!(clif.clif_inst_count >= 20);
        assert!(clif.machine_code_bytes_opt > 0);
        assert!(clif.machine_inst_count_opt > 0);
    }

    #[test]
    fn baseline_comparison_rewards_cost_reduction_and_rejects_mismatch() {
        let baseline = "\
fn slow_mix(%a: i64, %b: i64) -> i64 {
  %t0 = i64.mul %a, 2
  %t1 = i64.add %t0, 0
  %t2 = i64.xor %t1, 0
  %t3 = i64.add %t2, %b
  %t4 = i64.sub %t3, 0
  ret %t4
}
";
        let optimized = "\
fn fast_mix(%a: i64, %b: i64) -> i64 {
  %t0 = i64.shl %a, 1
  %out = i64.add %t0, %b
  ret %out
}
";
        let buggy = "\
fn wrong_mix(%a: i64, %b: i64) -> i64 {
  %t0 = i64.shl %a, 1
  %out = i64.sub %t0, %b
  ret %out
}
";

        let ok_receipt = score_noble_ssa_sources(&ScoreRequest {
            candidate_id: "fast-mix",
            candidate_src: optimized,
            baseline_src: Some(baseline),
            vectors: VectorPolicy::default(),
            diff_cfg: DifferentialConfig::default(),
        })
        .expect("score optimized");

        assert!(ok_receipt.ok);
        assert_eq!(ok_receipt.verdict, ScoreVerdict::Pass);
        let cmp = ok_receipt
            .baseline_comparison
            .expect("baseline comparison present");
        assert!(cmp.semantic_equivalent);
        assert!(cmp.strictly_better_cost);
        assert_eq!(cmp.ssa_op_delta, 3);
        assert_eq!(cmp.critical_path_delta, 3);
        assert!(cmp.composite_cost_reduction_ratio > 1.0);
        assert!(cmp.cost_reduction_pct > 0.0);

        let bad_receipt = score_noble_ssa_sources(&ScoreRequest {
            candidate_id: "wrong-mix",
            candidate_src: buggy,
            baseline_src: Some(baseline),
            vectors: VectorPolicy::default(),
            diff_cfg: DifferentialConfig::default(),
        })
        .expect("score buggy");

        assert!(!bad_receipt.ok);
        assert_eq!(bad_receipt.verdict, ScoreVerdict::BaselineMismatch);
        assert_eq!(bad_receipt.err_code, SsaErrorCode::BaselineMismatch);
        let bad_cmp = bad_receipt
            .baseline_comparison
            .expect("baseline comparison present on mismatch");
        assert!(!bad_cmp.semantic_equivalent);
        assert!(!bad_cmp.strictly_better_cost);
        assert!(bad_cmp.first_counterexample.is_some());
    }

    #[test]
    fn fault_control_triggers_neural_fuzz_discrepancy_and_fails_closed() {
        let receipt = score_noble_ssa_sources(&ScoreRequest {
            candidate_id: "fault-probe",
            candidate_src: AFFINE_MIX_3,
            baseline_src: None,
            vectors: VectorPolicy::default(),
            diff_cfg: DifferentialConfig {
                opt_level: NobleOptLevel::Speed,
                regalloc_checker: false,
                inject_fault_control: true,
                jit_bench_samples: 0,
            },
        })
        .expect("fault control run completes");

        assert!(!receipt.ok);
        assert_eq!(receipt.verdict, ScoreVerdict::NeuralFuzzDiscrepancy);
        assert_eq!(receipt.err_code, SsaErrorCode::FuzzDiscrepancy);
        assert!(receipt.discrepancy_count >= 1);
        assert!(
            receipt
                .discrepancies
                .iter()
                .any(|d| d.kind == DiscrepancyKind::ReferenceVsJitOpt)
        );
    }

    #[test]
    fn sealed_receipt_roundtrip_and_tamper_detection() {
        let receipt = score_noble_ssa_sources(&ScoreRequest {
            candidate_id: "seal-check",
            candidate_src: AFFINE_MIX_3,
            baseline_src: None,
            vectors: VectorPolicy::default(),
            diff_cfg: DifferentialConfig::default(),
        })
        .expect("score succeeds");

        let body = serde_json::to_string(&receipt).expect("serialize body");
        let (sealed, sha) = seal_json_object(&body).expect("seal json");
        assert_eq!(sha.len(), 64);
        assert!(verify_sealed_json(&sealed));

        let tampered = sealed.replace("\"PASS\"", "\"FAKE\"");
        assert!(!verify_sealed_json(&tampered));
    }

    #[test]
    fn batch_diff_aggregates_valid_invalid_and_cost_improvements() {
        let baseline = "\
fn slow_add(%a: i64, %b: i64) -> i64 {
  %t0 = i64.add %a, 0
  %t1 = i64.add %t0, %b
  %t2 = i64.xor %t1, 0
  ret %t2
}
";
        let records = vec![
            BatchCandidateInput {
                id: "cand-fast".to_owned(),
                candidate_ssa:
                    "fn fast(%a: i64, %b: i64) -> i64 {\n  %o = i64.add %a, %b\n  ret %o\n}\n"
                        .to_owned(),
                baseline_ssa: Some(baseline.to_owned()),
                vectors: None,
            },
            BatchCandidateInput {
                id: "cand-bad-syntax".to_owned(),
                candidate_ssa: "fn broken(%a: i64) -> i64 {\n  %o = i64.nope %a\n  ret %o\n}\n"
                    .to_owned(),
                baseline_ssa: None,
                vectors: None,
            },
        ];

        let diff = diff_noble_ssa_batch(
            &records,
            DEFAULT_BV64_SEED,
            DEFAULT_N_PUBLIC,
            DEFAULT_N_HIDDEN,
            DifferentialConfig::default(),
            false,
        )
        .expect("batch diff succeeds");

        assert!(diff.ok);
        assert_eq!(diff.verdict, DiffVerdict::Pass);
        assert_eq!(diff.total_candidates, 2);
        assert_eq!(diff.valid_ssa_count, 1);
        assert_eq!(diff.parse_error_count, 1);
        assert_eq!(diff.baseline_equivalent_count, 1);
        assert_eq!(diff.improved_cost_count, 1);
        assert_eq!(diff.discrepancy_count, 0);
        assert_eq!(diff.best_candidate_id.as_deref(), Some("cand-fast"));
    }

    #[test]
    fn const_bindings_parse_normalize_and_match_across_all_backends() {
        let with_const = "\
fn const_mix(%a: i64) -> i64 {
  %c0 = const 0
  %c1 = i64.const 0x10
  %c2 = const i64 -9223372036854775808
  %c3 = const 18446744073709551615
  %t0 = i64.add %a, %c0
  %t1 = i64.xor %t0, %c1
  %t2 = i64.add %t1, %c2
  %out = i64.xor %t2, %c3
  ret %out
}
";
        let canonical_const = "\
fn const_mix_renamed(%x: i64) -> i64 {
  %k0 = const 0
  %k1 = const 16
  %k2 = const -9223372036854775808
  %k3 = const -1
  %s0 = i64.add %x, %k0
  %s1 = i64.xor %s0, %k1
  %s2 = i64.add %s1, %k2
  %r = i64.xor %s2, %k3
  ret %r
}
";
        let f1 = parse_noble_ssa(with_const).expect("const forms parse");
        let f2 = parse_noble_ssa(canonical_const).expect("canonical const parses");
        assert_eq!(f1.alpha_normalized_source(), f2.alpha_normalized_source());
        assert_eq!(f1.alpha_normalized_sha256(), f2.alpha_normalized_sha256());

        let receipt = score_noble_ssa_sources(&ScoreRequest {
            candidate_id: "const-check",
            candidate_src: with_const,
            baseline_src: Some(canonical_const),
            vectors: VectorPolicy::default(),
            diff_cfg: DifferentialConfig {
                opt_level: NobleOptLevel::Speed,
                regalloc_checker: true,
                inject_fault_control: false,
                jit_bench_samples: 0,
            },
        })
        .expect("const differential eval succeeds");
        assert!(receipt.ok, "expected PASS, got: {}", receipt.detail);
        assert_eq!(receipt.discrepancy_count, 0);
        assert!(
            receipt
                .baseline_comparison
                .expect("baseline comparison")
                .semantic_equivalent
        );

        let reg_as_const = "\
fn bad_const(%a: i64) -> i64 {
  %c = const %a
  ret %c
}
";
        assert_eq!(
            parse_noble_ssa(reg_as_const).unwrap_err().code,
            SsaErrorCode::Parse
        );

        let extra_const_arg = "\
fn bad_const_arity(%a: i64) -> i64 {
  %c = const 1, 2
  ret %c
}
";
        assert_eq!(
            parse_noble_ssa(extra_const_arg).unwrap_err().code,
            SsaErrorCode::BadOp
        );
    }

    #[test]
    fn unsigned_and_ne_comparisons_match_reference_clif_and_jit_on_edge_cases() {
        let edges: [i64; 6] = [0, 1, 2, i64::MAX, i64::MIN, u64::MAX as i64];
        let mut pairs = Vec::new();
        for &a in &edges {
            for &b in &edges {
                pairs.push(vec![a, b]);
            }
        }

        type CmpFn = fn(i64, i64) -> bool;
        let specs: [(&str, CmpFn); 5] = [
            ("i64.ult", |a, b| (a as u64) < (b as u64)),
            ("i64.ule", |a, b| (a as u64) <= (b as u64)),
            ("i64.ugt", |a, b| (a as u64) > (b as u64)),
            ("i64.uge", |a, b| (a as u64) >= (b as u64)),
            ("i64.ne", |a, b| a != b),
        ];

        for (op_name, expected_fn) in specs {
            let src = format!(
                "fn cmp_op(%a: i64, %b: i64) -> i64 {{\n  %c = const 0\n  %r = {op_name} %a, %b\n  %out = i64.or %r, %c\n  ret %out\n}}\n"
            );
            let parsed = parse_noble_ssa(&src).expect("valid comparison kernel");
            for pair in &pairs {
                let got = eval_reference(&parsed, pair).expect("eval_reference");
                let want = i64::from(expected_fn(pair[0], pair[1]));
                assert_eq!(
                    got, want,
                    "{op_name} mismatch on ({}, {})",
                    pair[0], pair[1]
                );
            }

            let receipt = score_noble_ssa_sources(&ScoreRequest {
                candidate_id: op_name,
                candidate_src: &src,
                baseline_src: None,
                vectors: VectorPolicy {
                    explicit_vectors: Some(&pairs),
                    ..VectorPolicy::default()
                },
                diff_cfg: DifferentialConfig {
                    opt_level: NobleOptLevel::Speed,
                    regalloc_checker: true,
                    inject_fault_control: false,
                    jit_bench_samples: 0,
                },
            })
            .expect("differential score succeeds");
            assert!(
                receipt.ok,
                "{op_name} failed differential eval: {}",
                receipt.detail
            );
            assert_eq!(receipt.discrepancy_count, 0);
            assert_eq!(receipt.vectors_evaluated, pairs.len());
        }
    }

    #[test]
    fn summarize_jit_timing_is_pure_and_deterministic() {
        assert!(summarize_jit_timing(vec![], 10_000).is_none());
        assert!(summarize_jit_timing(vec![100], 0).is_none());

        let odd = summarize_jit_timing(vec![500, 100, 300, 200, 400], 1000).expect("odd summary");
        assert_eq!(odd.samples, 5);
        assert_eq!(odd.iters_per_sample, 1000);
        assert_eq!(odd.raw_samples_ns, vec![500, 100, 300, 200, 400]);
        assert_eq!(odd.median_ns, 300.0);
        assert_eq!(odd.p95_ns, 500.0);
        assert_eq!(odd.ns_per_iter_median, 0.3);

        let even = summarize_jit_timing(vec![400, 100, 300, 200], 100).expect("even summary");
        assert_eq!(even.median_ns, 250.0);
        assert_eq!(even.p95_ns, 400.0);
        assert_eq!(even.ns_per_iter_median, 2.5);
    }

    #[test]
    fn jit_bench_samples_is_opt_in_and_records_wall_clock_batches() {
        let disabled = score_noble_ssa_sources(&ScoreRequest {
            candidate_id: "jit-timing-off",
            candidate_src: AFFINE_MIX_3,
            baseline_src: None,
            vectors: VectorPolicy::default(),
            diff_cfg: DifferentialConfig::default(),
        })
        .expect("score without jit bench");
        assert!(
            disabled
                .cranelift_cost
                .as_ref()
                .expect("clif cost")
                .jit_timing
                .is_none()
        );
        let disabled_json = serde_json::to_string(&disabled).expect("serialize disabled");
        assert!(!disabled_json.contains("jit_timing"));

        let enabled = score_noble_ssa_sources(&ScoreRequest {
            candidate_id: "jit-timing-on",
            candidate_src: AFFINE_MIX_3,
            baseline_src: None,
            vectors: VectorPolicy::default(),
            diff_cfg: DifferentialConfig {
                opt_level: NobleOptLevel::Speed,
                regalloc_checker: false,
                inject_fault_control: false,
                jit_bench_samples: 5,
            },
        })
        .expect("score with jit bench");
        let timing = enabled
            .cranelift_cost
            .expect("clif cost")
            .jit_timing
            .expect("jit timing present");
        assert_eq!(timing.samples, 5);
        assert_eq!(timing.raw_samples_ns.len(), 5);
        assert!(timing.iters_per_sample >= DEFAULT_JIT_BENCH_TARGET_ITERS as u64);
        assert!(timing.median_ns >= 0.0);
        assert!(timing.p95_ns >= timing.median_ns);
    }
}
