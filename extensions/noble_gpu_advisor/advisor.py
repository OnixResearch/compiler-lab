#!/usr/bin/env python3
"""Noble Multi-Silicon GPU Schedule Advisor & Shift-Left TCB Gate Auditor.

Generalizes Wave 18-20 physical silicon findings across Apple M2 Ultra (SPIR-V 1.5
/ Metal 3.1) and NVIDIA Blackwell GB10 (PTX 8.8) into a reusable, zero-dependency
compiler-lab extension:
  1. Pareto Q4 GEMV/GEMM & 4-Head GQA Q4-KV kernel schedule selection.
  2. Static read-only storage buffer classification (`ld.global.nc.*` safety).
  3. Reusable TCB ratchet (`PROT_EXEC <= 1`, `unsafe == 0`, `compile_fail >= 3`)
     and triple-target Noble Store v2 `/health` attestation auditor.
"""

import argparse
from dataclasses import dataclass
import json
from pathlib import Path
import sys
from typing import Any


MIN_UNIVERSAL_SHADERS_PER_TARGET = 81
MIN_UNIVERSAL_FN_NODES = 243
MIN_CASTORE_ENVELOPES = 301
MIN_FN_CHAINS = 12
MIN_FN_FUSIONS = 6
MAX_PROT_EXEC_SITES = 1
MIN_COMPILE_FAIL_PROOFS = 3


class AuditError(ValueError):
    """Raised when a TCB or Noble Store attestation check fails closed."""


def require(cond: bool, msg: str) -> None:
    if not cond:
        raise AuditError(msg)


def _is_hex64(val: Any) -> bool:
    return (
        isinstance(val, str)
        and len(val) == 64
        and all(c in "0123456789abcdef" for c in val)
    )


def _find_key(obj: Any, target: str) -> Any:
    if isinstance(obj, dict):
        if target in obj:
            return obj[target]
        for child in obj.values():
            found = _find_key(child, target)
            if found is not None:
                return found
    return None


@dataclass(frozen=True)
class KernelSchedule:
    arch_id: int
    name: str
    tile_n: int
    tile_b: int
    tile_k: int
    sram_bytes: int
    grid_n_div: int
    grid_b_div: int
    use_ld_global_nc: bool


def select_gemm_schedule(
    silicon: str,
    batch: int,
    *,
    is_moe: bool = False,
    is_lm_head: bool = False,
) -> KernelSchedule:
    """Return the Wave 18-20 Pareto Q4 GEMV/GEMM schedule for `(silicon, batch)`."""
    if batch < 1:
        raise ValueError("batch must be >= 1")
    if silicon == "m2-ultra":
        if batch == 1:
            return KernelSchedule(42, "noble_q4_gemv_uvec4_8lane_2row", 2, 1, 64, 0, 2, 1, False)
        if (is_moe and batch <= 4) or (not is_moe and batch <= 8):
            return KernelSchedule(43, "noble_q4_gemm_batch_uvec4_bf16", 4, 8, 64, 0, 4, 8, False)
        if batch <= 9:
            return KernelSchedule(48, "noble_q4_gemm_batch16_uvec4_bf16_v3", 4, 16, 64, 0, 4, 16, False)
        if batch <= 48:
            return KernelSchedule(69, "noble_coopmat_q4_gemm_b16_32x16x128_v3", 32, 16, 128, 17_408, 32, 16, False)
        return KernelSchedule(53, "noble_coopmat_q4_gemm_64x64x64_8sg_v4", 64, 64, 64, 21_504, 64, 64, False)
    if silicon == "blackwell-gb10":
        if batch == 1:
            if is_lm_head:
                return KernelSchedule(2042, "noble_q4_gemv_uvec4_8lane_2row_ptx", 2, 1, 64, 0, 2, 1, True)
            return KernelSchedule(2017, "noble_q4_gemv_uvec4_2row_bf16_ptx", 2, 1, 64, 0, 2, 1, True)
        if batch <= 15:
            return KernelSchedule(2048, "noble_q4_gemm_batch16_uvec4_ptx", 4, 16, 64, 0, 4, 16, True)
        return KernelSchedule(2053, "noble_tensorcore_q4_gemm_64x64x64_v2_ptx", 64, 64, 64, 20_480, 64, 64, True)
    raise ValueError(f"unsupported silicon target `{silicon}`")


def select_gqa_schedule(silicon: str, batch: int, kv_len: int) -> KernelSchedule:
    """Return the Wave 20 GQA Q4-KV attention schedule (`arch 45` vs `arch 70`)."""
    if batch < 1 or kv_len < 1:
        raise ValueError("batch and kv_len must be >= 1")
    if silicon == "m2-ultra":
        if batch >= 32 and kv_len >= 512:
            return KernelSchedule(70, "noble_gqa_attn_4h_q4kv_batch_d128", 4, 1, 128, 0, 4, 1, False)
        return KernelSchedule(45, "noble_gqa_attn_flash8_q4kv_batch_d128", 1, 1, 128, 1_024, 1, 1, False)
    if silicon == "blackwell-gb10":
        if batch >= 32 and kv_len >= 512:
            return KernelSchedule(2070, "noble_gqa_attn_4h_q4kv_batch_d128_ptx", 4, 1, 128, 0, 4, 1, True)
        return KernelSchedule(2045, "noble_gqa_attn_flash8_q4kv_batch_d128_ptx", 1, 1, 128, 1_024, 1, 1, True)
    raise ValueError(f"unsupported silicon target `{silicon}`")


def classify_ptx_readonly_buffers(num_buffers: int, written_buffers: set[int]) -> dict[str, list[int]]:
    """Mirror `nssa_gpu_ptx.rs::collect_written_bufs()` for `ld.global.nc.*` safety."""
    if num_buffers < 0:
        raise ValueError("num_buffers must be >= 0")
    for idx in written_buffers:
        if idx < 0 or idx >= num_buffers:
            raise ValueError(f"written buffer index {idx} out of bounds for {num_buffers}")
    readonly = [i for i in range(num_buffers) if i not in written_buffers]
    readwrite = sorted(written_buffers)
    return {
        "ld_global_nc_safe": readonly,
        "ld_global_coherent_required": readwrite,
    }


def audit_tcb_ratchet(tcb: dict[str, Any]) -> dict[str, Any]:
    """Fail-closed verifier for the subtractive TCB ratchet contract."""
    require(isinstance(tcb, dict), "TCB report must be a JSON object")
    require(tcb.get("tcb_rx_ratchet_passed") is True, "tcb_rx_ratchet did not pass")
    prot_exec = tcb.get("prot_exec_sites")
    require(type(prot_exec) is int and prot_exec <= MAX_PROT_EXEC_SITES,
            f"prot_exec_sites={prot_exec} exceeds cap {MAX_PROT_EXEC_SITES}")
    unsafe_adm = tcb.get("unsafe_in_admission")
    require(type(unsafe_adm) is int and unsafe_adm == 0,
            f"unsafe_in_admission={unsafe_adm} must be 0")
    cf_proofs = tcb.get("compile_fail_forgery_proofs")
    require(type(cf_proofs) is int and cf_proofs >= MIN_COMPILE_FAIL_PROOFS,
            f"compile_fail_forgery_proofs={cf_proofs} < {MIN_COMPILE_FAIL_PROOFS}")
    loc_delta = tcb.get("noble_lang_tcb_loc_delta", 0)
    require(type(loc_delta) is int and loc_delta <= 0,
            f"noble_lang_tcb_loc_delta={loc_delta} > 0 (TCB growth forbidden)")
    return {
        "tcb_passed": True,
        "prot_exec_sites": prot_exec,
        "unsafe_in_admission": unsafe_adm,
        "compile_fail_forgery_proofs": cf_proofs,
        "noble_lang_tcb_loc_delta": loc_delta,
    }


def audit_noble_health(health: dict[str, Any]) -> dict[str, Any]:
    """Fail-closed verifier for a live Noble Store v2 `/health` JSON snapshot."""
    require(isinstance(health, dict), "health snapshot must be a JSON object")
    require(health.get("status") == "ok", f"health status={health.get('status')!r} != 'ok'")
    att = health.get("attestation")
    require(isinstance(att, dict), "health missing `attestation` object")

    for flag in (
        "lean4_axioms_standard_only",
        "lms_pinned_nfat_match",
        "lms_pinned_metal_nfat_match",
        "lms_pinned_ptx_nfat_match",
        "lms_pinned_gpu_vc_cert_match",
        "tamper_self_test_rejected",
        "fn_chain_tamper_self_test_rejected",
        "amx_wx_rx_executed",
    ):
        require(att.get(flag) is True, f"attestation flag `{flag}` is not true")

    require(att.get("amx_wx_int4_lut_max_abs_err") == 0, "AMX INT4 LUT error != 0")
    require(att.get("amx_wx_xnor_1bit_max_abs_err") == 0, "AMX XNOR 1-bit error != 0")

    envelopes = _find_key(health, "castore_envelopes_verified")
    require(type(envelopes) is int and envelopes >= MIN_CASTORE_ENVELOPES,
            f"castore_envelopes_verified={envelopes} < {MIN_CASTORE_ENVELOPES}")
    fn_nodes = att.get("fn_nodes_bound_to_nfat")
    require(type(fn_nodes) is int and fn_nodes >= MIN_UNIVERSAL_FN_NODES,
            f"fn_nodes_bound_to_nfat={fn_nodes} < {MIN_UNIVERSAL_FN_NODES}")
    chains = att.get("composed_fn_chains_admitted")
    require(type(chains) is int and chains >= MIN_FN_CHAINS,
            f"composed_fn_chains_admitted={chains} < {MIN_FN_CHAINS}")
    fusions = att.get("fn_fusions_admitted")
    require(type(fusions) is int and fusions >= MIN_FN_FUSIONS,
            f"fn_fusions_admitted={fusions} < {MIN_FN_FUSIONS}")

    manifest_b3 = _find_key(health, "manifest_blake3")
    require(_is_hex64(manifest_b3), "missing valid 64-hex `manifest_blake3`")
    for key in (
        "metal_nfat_v3_blake3",
        "gpu_vcgen_lean_cert_blake3",
    ):
        require(_is_hex64(att.get(key)), f"attestation missing valid 64-hex `{key}`")

    return {
        "health_passed": True,
        "model_id": health.get("model_id"),
        "manifest_blake3": manifest_b3,
        "castore_envelopes_verified": envelopes,
        "fn_nodes_bound_to_nfat": fn_nodes,
        "composed_fn_chains_admitted": chains,
        "fn_fusions_admitted": fusions,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--audit-health", type=Path, help="Path to a Noble /health JSON snapshot")
    parser.add_argument("--silicon", choices=["m2-ultra", "blackwell-gb10"], default="m2-ultra")
    parser.add_argument("--batch", type=int, default=16)
    parser.add_argument("--kv-len", type=int, default=512)
    args = parser.parse_args(argv)

    out: dict[str, Any] = {
        "schema": "compiler-lab.noble-gpu-advisor.v1",
        "gemm": select_gemm_schedule(args.silicon, args.batch).__dict__,
        "gqa": select_gqa_schedule(args.silicon, args.batch, args.kv_len).__dict__,
    }
    if args.audit_health is not None:
        health = json.loads(args.audit_health.read_bytes())
        out["health_audit"] = audit_noble_health(health)
    print(json.dumps(out, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
