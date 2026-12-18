#!/usr/bin/env python3
"""Compiler-Lab qualification gate for FlashInfer MXFP8 autotune bucket coverage.

Prevents silent `tactic=-1` fallback performance cliffs (such as DeepSeek-V4.1's
sparse-attention `indexer.wq_b` `(M, 1280) x (1280, 4096)` projection being skipped
during warmup dummy runs due to short-context early return).

Audits any FlashInfer `autotune_configs.json` (or runs self-contained contract +
negative-control verification when no live cache path is passed).
"""

import argparse
import hashlib
import json
import re
import sys
from collections import defaultdict
from pathlib import Path

PROFILE = "flashinfer-mxfp8-autotune-guard-v1"

# DeepSeek-V4.1-Flash-1214 TP=3 expected MXFP8 weight shapes (K, N)
DSV41_TP3_EXPECTED_MXFP8_SHAPES: list[tuple[int, int]] = [
    (1280, 4096),   # indexer.wq_b (8 sparse indexer source layers — missed pre-Wave4!)
    (1280, 12288),  # attn.wq_b (TP=3 sharded)
    (15360, 5120),  # dense layer0 down_proj / mlp
    (3072, 5120),   # attn.wo_b / o_proj
    (5120, 1536),   # shared_experts gate_up
    (5120, 1792),   # fused_wqa_wkv (q_lora_rank=1280 + head_dim=512)
    (6144, 25600),  # dense layer0 gate_up
    (768, 5120),    # shared_experts down_proj
]

SHAPE_RE = re.compile(r"\(\((\d+),\s*(\d+)\),\s*\((\d+),\s*(\d+)\)")


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def parse_mxfp8_buckets(cache_obj: dict) -> dict[tuple[int, int], list[int]]:
    """Return mapping (K, N) -> sorted list of tuned M buckets for mxfp8_gemm."""
    buckets: dict[tuple[int, int], set[int]] = defaultdict(set)
    for key in cache_obj:
        if "mxfp8_gemm" not in key:
            continue
        m = SHAPE_RE.search(key)
        if not m:
            continue
        m_dim, k1, k2, n_dim = (int(m.group(i)) for i in range(1, 5))
        if k1 == k2:
            buckets[(k1, n_dim)].add(m_dim)
    return {shape: sorted(ms) for shape, ms in buckets.items()}


def audit_coverage(
    cache_obj: dict,
    expected_shapes: list[tuple[int, int]],
    min_buckets: int = 16,
    required_max_m: int = 4096,
) -> dict:
    buckets = parse_mxfp8_buckets(cache_obj)
    missing_shapes = []
    under_covered = []
    shape_report = {}
    for shape in expected_shapes:
        ms = buckets.get(shape, [])
        shape_key = f"{shape[0]}x{shape[1]}"
        shape_report[shape_key] = {
            "bucket_count": len(ms),
            "min_m": ms[0] if ms else None,
            "max_m": ms[-1] if ms else None,
        }
        if not ms:
            missing_shapes.append(shape_key)
        elif len(ms) < min_buckets or ms[-1] < required_max_m:
            under_covered.append(shape_key)
    return {
        "passed": len(missing_shapes) == 0 and len(under_covered) == 0,
        "missing_shapes": missing_shapes,
        "under_covered_shapes": under_covered,
        "shapes": shape_report,
    }


def build_synthetic_complete_cache() -> dict:
    m_buckets = [1, 2, 4, 8, 16, 32, 64, 128, 256, 384, 512, 768, 1024, 1280, 1536, 2048, 2560, 3072, 3584, 4096]
    obj = {}
    for k, n in DSV41_TP3_EXPECTED_MXFP8_SHAPES:
        for m in m_buckets:
            key = f"('mxfp8_gemm', 'CutlassMxfp8GemmRunner', (({m}, {k}), ({k}, {n}), (-1,), ({k * n // 32},)))"
            obj[key] = [0, 3]
    return obj


def qualify(out_dir: Path, cache_path: Path | None) -> int:
    patch_path = Path(__file__).resolve().parent / "indexer_wq_b_autotune.patch"
    patch_text = patch_path.read_text(encoding="utf-8")
    patch_ok = "AutoTuner.get().is_tuning_mode" in patch_text and "self._wq_b_proj(qr, qr_scale)" in patch_text

    # Negative control: drop (1280, 4096) and verify audit rejects it!
    synth_full = build_synthetic_complete_cache()
    synth_audit = audit_coverage(synth_full, DSV41_TP3_EXPECTED_MXFP8_SHAPES)
    synth_missing = {k: v for k, v in synth_full.items() if "(1280, 4096)" not in k}
    neg_audit = audit_coverage(synth_missing, DSV41_TP3_EXPECTED_MXFP8_SHAPES)
    neg_passed = (not neg_audit["passed"]) and ("1280x4096" in neg_audit["missing_shapes"])

    failures = []
    if not patch_ok:
        failures.append("indexer_wq_b_autotune.patch missing AutoTuner.get().is_tuning_mode guard")
    if not synth_audit["passed"]:
        failures.append(f"synthetic complete cache failed audit: {synth_audit}")
    if not neg_passed:
        failures.append(f"negative control failed to reject missing (1280, 4096): {neg_audit}")

    live_audit = None
    exec_class = "synthetic_contract"
    if cache_path is not None:
        raw = json.loads(cache_path.read_text(encoding="utf-8"))
        live_audit = audit_coverage(raw, DSV41_TP3_EXPECTED_MXFP8_SHAPES)
        exec_class = "physical_hardware"
        if not live_audit["passed"]:
            failures.append(
                f"live FlashInfer cache {cache_path} missing/under-covered shapes: "
                f"missing={live_audit['missing_shapes']} under={live_audit['under_covered_shapes']}"
            )

    summary = {
        "schema": 1,
        "profile": PROFILE,
        "execution_class": exec_class,
        "patch_sha256": sha256_file(patch_path),
        "patch_invariant_ok": patch_ok,
        "synthetic_complete_audit_ok": synth_audit["passed"],
        "negative_control": {
            "mutation": "remove all (1280, 4096) indexer.wq_b entries",
            "detected_missing": neg_audit["missing_shapes"],
            "passed": neg_passed,
        },
        "live_cache_path": str(cache_path) if cache_path else None,
        "live_cache_audit": live_audit,
        "passed": len(failures) == 0,
        "failures": failures,
    }

    sp = out_dir / "summary.json"
    sp.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    (out_dir / "COMPLETE").write_text(
        json.dumps({"passed": summary["passed"], "summary_sha256": sha256_file(sp)}, indent=2) + "\n",
        encoding="utf-8",
    )
    print(f"FlashInferAutotuneGuard qualification ({exec_class}): {'PASS' if summary['passed'] else 'FAIL'}")
    return 0 if summary["passed"] else 1


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--cache", type=Path, default=None, help="Path to real FlashInfer autotune_configs.json")
    args = ap.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    return qualify(out, args.cache)


if __name__ == "__main__":
    sys.exit(main())
