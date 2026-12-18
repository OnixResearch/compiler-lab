#!/usr/bin/env python3
"""Compiler-Lab qualification gate for cuda_exl3 Wave 4 kernel hardening:
1. Fused swiglu_limit clamp in exl3_moe_glu_had_in (bit-exact vs unfused clamp_).
2. 2D-grid + skip_padding in exl3_moe_glu_had_in (bit-exact valid rows + NaN-poisoned
   padding-row invariance through downstream exl3_moe_gemm w2).
3. CUDA_EXL3_FP16_ACC MoE safety guard (expert_ids == nullptr check in gemm.cu).

Verifies correctness BEFORE timing on CUDA hardware (or emits explicit
unavailable_hardware_runtime offline) with adversarial negative controls.
"""

import argparse
import hashlib
import json
import sys
from pathlib import Path

PROFILE = "exl3-moe-glu-had-in-wave4-v2"


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def verify_patch_invariants(patch_text: str) -> dict:
    """Static verification that the patch carries all three kernel invariants."""
    checks = {
        "fused_swiglu_limit": "if (limit > 0.0f)" in patch_text and "fminf(fmaxf(uv, -limit), limit)" in patch_text,
        "glu_2d_grid_skip_padding": "skip_padding && sorted_ids && sorted_ids[row] >= m_valid" in patch_text,
        "fp16_acc_moe_guard": "h_acc_enabled() && split == 1 && m > 128 && expert_ids == nullptr" in patch_text,
    }
    return {"passed": all(checks.values()), "checks": checks}


def qualify(out_dir: Path) -> int:
    patch_path = Path(__file__).resolve().parent / "fused_swiglu_limit.patch"
    patch_text = patch_path.read_text(encoding="utf-8")
    static_check = verify_patch_invariants(patch_text)
    summary = {
        "schema": 2,
        "profile": PROFILE,
        "patch_sha256": sha256_file(patch_path),
        "static_patch_invariants": static_check,
        "execution_class": "unavailable_hardware_runtime",
        "cases": [],
        "skip_padding_nan_poison_cases": [],
        "negative_control": None,
        "passed": False,
        "failures": [],
    }
    if not static_check["passed"]:
        summary["failures"].append(f"static patch invariants failed: {static_check['checks']}")

    try:
        import cuda_exl3.ops  # noqa: F401
        import torch

        if not torch.cuda.is_available():
            raise RuntimeError("CUDA not available")
    except Exception as exc:
        summary["failures"].append(f"CUDA cuda_exl3._C unavailable locally: {type(exc).__name__}")
        sp = out_dir / "summary.json"
        sp.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
        (out_dir / "COMPLETE").write_text(
            json.dumps({"passed": False, "summary_sha256": sha256_file(sp)}, indent=2) + "\n",
            encoding="utf-8",
        )
        print("Exl3SwigluClamp qualification: UNAVAILABLE locally (requires CUDA + cuda_exl3._C)")
        return 0 if static_check["passed"] else 1

    op = torch.ops.cuda_exl3_C.exl3_moe_glu_had_in
    gemm_op = torch.ops.cuda_exl3_C.exl3_moe_gemm
    schema = str(op.default._schema)
    summary["execution_class"] = "physical_hardware"
    summary["schema_str"] = schema
    if "limit" not in schema:
        summary["failures"].append("compiled exl3_moe_glu_had_in schema lacks `limit` argument")
    else:
        torch.manual_seed(42)
        for dtype_name, dtype in (("bfloat16", torch.bfloat16), ("float16", torch.float16)):
            for rows in (32, 128, 1024):
                k, bm, E = 1024, 16, 64
                x = torch.randn((rows, 2 * k), dtype=dtype, device="cuda") * 8.0
                suh = torch.randn((E, 1, k), dtype=torch.float16, device="cuda")
                eids = torch.randint(0, E, (rows // bm,), dtype=torch.int32, device="cuda")
                nr = torch.tensor([rows], dtype=torch.int32, device="cuda")
                out_fused = torch.empty((rows, k), dtype=torch.float16, device="cuda")
                out_ref = torch.empty((rows, k), dtype=torch.float16, device="cuda")
                op(x, out_fused, suh, eids, nr, bm, 10.0)
                x_ref = x.clone()
                x_ref[:, :k].clamp_(max=10.0)
                x_ref[:, k:].clamp_(min=-10.0, max=10.0)
                op(x_ref, out_ref, suh, eids, nr, bm, 0.0)
                torch.cuda.synchronize()
                exact = bool(torch.equal(out_fused, out_ref))
                max_err = float((out_fused.float() - out_ref.float()).abs().max().item())
                summary["cases"].append(
                    {
                        "dtype": dtype_name,
                        "rows": rows,
                        "k": k,
                        "limit": 10.0,
                        "exact": exact,
                        "max_abs_err": max_err,
                        "passed": exact and max_err == 0.0,
                    }
                )
                if not (exact and max_err == 0.0):
                    summary["failures"].append(f"parity mismatch for {dtype_name} rows={rows}: {max_err}")
                if summary["negative_control"] is None:
                    corrupt = out_fused.clone().view(torch.uint16)
                    corrupt[-1, -1] ^= 1
                    detected = not bool(torch.equal(corrupt.view(torch.float16), out_ref))
                    summary["negative_control"] = {
                        "mutation": "flip 1 LSB in final FP16 element",
                        "passed": detected,
                    }
                    if not detected:
                        summary["failures"].append("negative control failed to detect 1-bit flip")

        if "skip_padding" in schema:
            E, H, I, T, bm = 32, 5120, 1024, 6, 16
            suh2 = torch.randn((E, 1, I), device="cuda", dtype=torch.float16) * 0.5
            trellis2 = torch.randint(0, 65535, (E, I // 16, H // 16, 64), device="cuda", dtype=torch.uint16)
            svh2 = torch.ones((E, H), device="cuda", dtype=torch.float16)
            for M in (4, 5, 16, 20):
                n_blk = min(E, M * T)
                rows = n_blk * bm
                sids = torch.full((rows,), M * T + 99, device="cuda", dtype=torch.int32)
                for k_idx in range(M * T):
                    r = (k_idx % n_blk) * bm + (k_idx // n_blk)
                    sids[r] = k_idx
                eids = torch.arange(n_blk, device="cuda", dtype=torch.int32) % E
                nr = torch.tensor([rows], device="cuda", dtype=torch.int32)
                inter = torch.randn((rows, 2 * I), device="cuda", dtype=torch.bfloat16) * 15.0
                pad_mask = sids >= (M * T)
                valid_mask = ~pad_mask
                inter[pad_mask] = 0
                a2_ref = torch.zeros((rows, I), device="cuda", dtype=torch.float16)
                op(inter, a2_ref, suh2, eids, nr, bm, 10.0, sids, M * T, False)
                a2_skip = torch.full((rows, I), float("nan"), device="cuda", dtype=torch.float16)
                op(inter, a2_skip, suh2, eids, nr, bm, 10.0, sids, M * T, True)
                err_valid = float((a2_ref[valid_mask].float() - a2_skip[valid_mask].float()).abs().max().item())
                pad_untouched = bool(torch.isnan(a2_skip[pad_mask]).all().item())
                out_ref = gemm_op(
                    a2_ref.unsqueeze(0), trellis2, suh2, svh2, eids, nr, [H], 0, bm, torch.bfloat16, sids, None, M, T
                )
                out_skip = gemm_op(
                    a2_skip.unsqueeze(0), trellis2, suh2, svh2, eids, nr, [H], 0, bm, torch.bfloat16, sids, None, M, T
                )
                w2_finite = bool(torch.isfinite(out_skip[valid_mask]).all().item())
                w2_err = float((out_ref[valid_mask].float() - out_skip[valid_mask].float()).abs().max().item())
                ok = err_valid == 0.0 and pad_untouched and w2_finite and w2_err == 0.0
                summary["skip_padding_nan_poison_cases"].append(
                    {
                        "M": M,
                        "rows": rows,
                        "valid_rows": M * T,
                        "valid_max_abs_err": err_valid,
                        "padding_nan_untouched": pad_untouched,
                        "w2_finite": w2_finite,
                        "w2_max_abs_err": w2_err,
                        "passed": ok,
                    }
                )
                if not ok:
                    summary["failures"].append(f"skip_padding NaN-poison parity failed at M={M}")

    summary["passed"] = len(summary["failures"]) == 0
    sp = out_dir / "summary.json"
    sp.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    (out_dir / "COMPLETE").write_text(
        json.dumps({"passed": summary["passed"], "summary_sha256": sha256_file(sp)}, indent=2) + "\n",
        encoding="utf-8",
    )
    print(f"Exl3SwigluClamp qualification: {'PASS' if summary['passed'] else 'FAIL'}")
    return 0 if summary["passed"] else 1


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, required=True)
    args = ap.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    return qualify(out)


if __name__ == "__main__":
    sys.exit(main())
