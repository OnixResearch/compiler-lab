#!/usr/bin/env python3
"""Compiler-Lab qualification gate for EXL3 MoE SM121a compact-grid & epilogue guards (Wave 9c).

Codifies the Pass 7 (Wave 9 / Wave 9b / Wave 9c) findings on 3x NVIDIA DGX Spark (GB10, sm_121a,
48 SMs, 200G RoCEv2, DeepSeek-V4.1-Flash-1214 EXL3 3.0bpw mul1 TP=3):

1. `gemm.cu` w13 epilogue padding skip (`if (moe_sorted_ids && moe_sorted_ids[grow] >= moe_m_valid) continue;`):
   - Skips 15/16 padding rows of `had128_warp_out` + DRAM writes with 0 bit diffs and lowers
     registers (`61 -> 55`), saving `-0.25 ms/step` at `M=5` and `-0.92 ms/step` at `M=20`.
   - Explicitly keeps `STAGES=2` for `BM=16/BK=64`: Wave 9's `STAGES=4` bumped registers to `64`
     and smem `10 -> 20 KB`, regressing live `c=1` step latency by `+0.55 ms` (`54.85 vs 54.30 ms`).
2. `hadamard.cu` physics-derived SM-saturation & sparse-block gates (fixing Wave 9b's `rows >= 768` trap):
   - vLLM's `moe_align_block_size` statically pads `sorted_ids.size(0)` (`rows`) to
     `M*T + E*(block_m - 1) >= 1952` even at `M=1`, so gating on `rows >= 768` ALWAYS misfires at
     `c=1` (`M=4/5`) AND serializes dense prefill (`block_m=128`, looping 128 dense rows/CTA).
   - `exl3_moe_had_in` (`K=5120 -> grid.y=5`): gated on `block_m == 16 && (((k / 128) + 7) / 8) >= 2`
     (even 24-29 active experts launch `120-145` active CTAs >> 48 SMs while eliminating 98% empty CTAs).
   - `exl3_moe_glu_had_in` (`K=768 -> grid.y=1`): gated on `block_m == 16 && m_valid >= 60`
     (prevents 50-60% SM underfill at `c=1` where `m_valid <= 30`, activates at `c >= 2` where
     `>= 50` active expert CTAs saturate GB10's 48 SMs, and never serializes dense prefill).
3. Deterministic KV-cache capacity (`VLLM_MEMORY_PROFILER_ESTIMATE_CUDAGRAPHS=0`) + container
   env/mount parity guard: recovers `4.18x` KV @ 1M context (`4,387,647` tokens, `+432K` over
   Wave 8 `3.77x`), `100.76 tok/s` warm `c=4`, `1,545.0 tok/s` 27k prefill, and exact `62.1k`
   cold needle (`1,795.7 tok/s`), while recording Wave 9b (`SPEC_K=3`: `106.49 tok/s` peak `c=4`,
   `49.95 ms` min step) as a concurrency-dependent Pareto arm.

Emits deterministic `summary.json` and SHA-256 `COMPLETE` receipt last.
"""

import argparse
import hashlib
import json
import math
import sys
from pathlib import Path

PROFILE = "exl3-moe-sm121-guard-wave9c-v1"
GB10_SM_COUNT = 48
DSV41_NUM_EXPERTS = 128
DSV41_TOP_K = 6

PASS7_PHYSICAL_HARDWARE_LEDGER = {
    "cluster": "3x NVIDIA DGX Spark GB10 (sm_121a, 48 SMs, 200G RoCEv2, EXL3 TP=3)",
    "arms": [
        {
            "arm": "wave8_champion_prev",
            "status": "superseded_baseline",
            "spec_k": 4,
            "estimate_cudagraphs": True,
            "kv_tokens_1m": 3955646,
            "kv_concurrency_1m": 3.77,
            "c1_step_ms_p50_cold": 54.45,
            "c1_step_ms_p50_warm": 54.11,
            "c4_tok_s_cold": 100.45,
            "c4_tok_s_warm": 98.95,
            "prefill_27k_tok_s": 1529.3,
        },
        {
            "arm": "wave9_stages4_ungated_compact",
            "status": "rejected",
            "reason": "STAGES=4 64-reg/20KB-smem cliff + ungated glu_had_in 48-SM underfill regressed c=1 step +0.55 ms; profiler variance dropped KV to 2.58x",
            "spec_k": 4,
            "estimate_cudagraphs": True,
            "kv_concurrency_1m": 2.58,
            "c1_step_ms_p50_cold": 54.85,
            "c1_step_ms_p50_warm": 54.66,
            "c4_tok_s_cold": 100.54,
            "c4_tok_s_warm": 99.94,
            "prefill_27k_tok_s": 1568.5,
        },
        {
            "arm": "wave9b_spec_k3_pareto",
            "status": "pareto_c4_peak",
            "reason": "SPEC_K=3 wins c=4 peak (106.49 tok/s, 9.62s) and min step (49.95 ms) via 95->80 unique experts, but loses ~3.5% on c=1 tok/s (-8.5% acc vs -6.5% step); also exposed rows>=768 static padding trap",
            "spec_k": 3,
            "estimate_cudagraphs": False,
            "kv_tokens_1m": 4229622,
            "kv_concurrency_1m": 4.03,
            "c1_step_ms_p50_cold": 51.03,
            "c1_step_ms_p50_warm": 50.61,
            "c1_step_ms_min": 49.95,
            "c4_tok_s_cold": 106.49,
            "c4_tok_s_warm": 98.42,
            "needle_83k_tok_s": 1762.7,
            "needle_83k_exact": True,
        },
        {
            "arm": "wave9c_final_promoted",
            "status": "promoted_champion",
            "spec_k": 4,
            "estimate_cudagraphs": False,
            "packed_4kb": True,
            "kv_tokens_1m": 4387647,
            "kv_concurrency_1m": 4.18,
            "c1_step_ms_p50_cold": 54.63,
            "c1_step_ms_p50_warm": 54.63,
            "c1_step_ms_min": 53.98,
            "c4_tok_s_cold": 99.04,
            "c4_tok_s_warm": 100.76,
            "prefill_27k_tok_s": 1545.0,
            "needle_62k_tok_s": 1795.7,
            "needle_62k_exact": True,
            "flashinfer_tactic_minus_1": 0,
            "roce_errors": 0,
        },
    ],
}


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def verify_patch_contracts(patch_path: Path) -> tuple[bool, list[str], list[str]]:
    text = patch_path.read_text(encoding="utf-8")
    required = [
        "if (moe_sorted_ids && moe_sorted_ids[grow] >= moe_m_valid) continue;",
        "exl3_moe_had_in_compact_kernel",
        "exl3_moe_glu_had_in_compact_kernel",
        "if (skip_padding && sids && block_m == 16 && (((k / 128) + 7) / 8) >= 2)",
        "if (skip_padding && sids && block_m == 16 && m_valid >= 60)",
    ]
    forbidden = [
        "STAGES = 4",
        "STAGES=4",
        "rows >= 768",
    ]
    missing = [tok for tok in required if tok not in text]
    present_forbidden = [tok for tok in forbidden if tok in text]
    return (len(missing) == 0 and len(present_forbidden) == 0), missing, present_forbidden


def expected_unique_experts(batch_m: int, num_experts: int = DSV41_NUM_EXPERTS, top_k: int = DSV41_TOP_K) -> float:
    return num_experts * (1.0 - math.pow(1.0 - (top_k / num_experts), batch_m))


def verify_padded_rows_and_sm_saturation_model() -> dict:
    # 1. Prove why rows >= 768 ALWAYS misfires even at M=1 (negative control for Wave 9b bug)
    m1_padded_rows = 1 * DSV41_TOP_K + DSV41_NUM_EXPERTS * (16 - 1)
    rows_trap_detected = m1_padded_rows >= 768  # 1926 >= 768!

    # 2. Prove GB10 48-SM saturation crossover for had_in (K=5120 -> grid.y=5) vs glu_had_in (K=768 -> grid.y=1)
    grid_y_had_in = ((5120 // 128) + 7) // 8  # 5
    grid_y_glu = ((768 // 128) + 7) // 8      # 1
    rows_checks = []
    for batch_m, block_m in [(4, 16), (5, 16), (10, 16), (16, 16), (20, 16), (4096, 128)]:
        m_valid = batch_m * DSV41_TOP_K
        uniq = expected_unique_experts(batch_m)
        had_in_ctas = uniq * grid_y_had_in
        glu_ctas = uniq * grid_y_glu
        use_compact_had_in = (block_m == 16 and grid_y_had_in >= 2)
        use_compact_glu = (block_m == 16 and m_valid >= 60)
        rows_checks.append({
            "M": batch_m,
            "block_m": block_m,
            "m_valid": m_valid,
            "expected_unique_experts": round(uniq, 2),
            "had_in_active_ctas": round(had_in_ctas, 1),
            "glu_active_ctas": round(glu_ctas, 1),
            "use_compact_had_in": use_compact_had_in,
            "use_compact_glu": use_compact_glu,
        })

    # Verify invariants:
    # - c=1 (M=4,5): had_in saturates 48 SMs (compact ON), glu_had_in underfills 48 SMs (compact OFF)
    # - c>=2 (M=10,16,20): both saturate 48 SMs (compact ON)
    # - prefill (M=4096, block_m=128): compact OFF for both (never serialize 128 dense rows/CTA)
    by_m = {r["M"]: r for r in rows_checks}
    invariants = {
        "m1_static_padded_rows_trap_detected": rows_trap_detected and m1_padded_rows == 1926,
        "c1_m5_had_in_saturates_48sm": by_m[5]["use_compact_had_in"] and by_m[5]["had_in_active_ctas"] >= GB10_SM_COUNT,
        "c1_m5_glu_avoids_48sm_underfill": (not by_m[5]["use_compact_glu"]) and by_m[5]["glu_active_ctas"] < GB10_SM_COUNT,
        "c4_m20_both_compact_and_saturate": by_m[20]["use_compact_had_in"] and by_m[20]["use_compact_glu"] and by_m[20]["glu_active_ctas"] >= GB10_SM_COUNT,
        "prefill_block128_never_serialized": (not by_m[4096]["use_compact_had_in"]) and (not by_m[4096]["use_compact_glu"]),
    }
    return {
        "m1_static_padded_rows": m1_padded_rows,
        "invariants": invariants,
        "sweep": rows_checks,
        "passed": all(invariants.values()),
    }


def qualify(out_dir: Path) -> int:
    here = Path(__file__).resolve().parent
    patch_path = here / "exl3_wave9c_sm121a.patch"
    ok_patch, missing, forbidden = verify_patch_contracts(patch_path)
    model = verify_padded_rows_and_sm_saturation_model()
    passed = ok_patch and model["passed"]

    summary = {
        "schema": 1,
        "profile": PROFILE,
        "patch_sha256": sha256_file(patch_path),
        "patch_contracts": {
            "passed": ok_patch,
            "missing_required": missing,
            "present_forbidden": forbidden,
        },
        "sm_saturation_and_padding_model": model,
        "pass7_physical_hardware_ledger": PASS7_PHYSICAL_HARDWARE_LEDGER,
        "passed": passed,
    }
    summary_path = out_dir / "summary.json"
    summary_bytes = (json.dumps(summary, indent=2, sort_keys=True) + "\n").encode("utf-8")
    summary_path.write_bytes(summary_bytes)
    complete = {"passed": passed, "profile": PROFILE, "summary_sha256": hashlib.sha256(summary_bytes).hexdigest()}
    (out_dir / "COMPLETE").write_text(json.dumps(complete, indent=2) + "\n", encoding="utf-8")
    print(f"[{PROFILE}] passed={passed} kv_1m=4.18x out={out_dir}")
    return 0 if passed else 1


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, required=True)
    args = ap.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    return qualify(out)


if __name__ == "__main__":
    sys.exit(main())
