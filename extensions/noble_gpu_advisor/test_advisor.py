#!/usr/bin/env python3
"""Unit tests for compiler-lab's Noble Multi-Silicon GPU Schedule Advisor & TCB Auditor."""

import unittest

from advisor import (
    AuditError,
    audit_noble_health,
    audit_tcb_ratchet,
    classify_ptx_readonly_buffers,
    select_gemm_schedule,
    select_gqa_schedule,
)


def _valid_health() -> dict:
    return {
        "status": "ok",
        "model_id": "noble/qwen3-4b-4bit",
        "noble_store": {
            "castore_envelopes_verified": 295,
            "manifest_blake3": "745829f0315b0a944123d85b0cc0fa1366280d4fac76a6ea62c38a8efbb44bc3",
        },
        "attestation": {
            "fn_nodes_bound_to_nfat": 237,
            "composed_fn_chains_admitted": 12,
            "fn_fusions_admitted": 6,
            "lean4_axioms_standard_only": True,
            "lms_pinned_nfat_match": True,
            "lms_pinned_metal_nfat_match": True,
            "lms_pinned_ptx_nfat_match": True,
            "lms_pinned_gpu_vc_cert_match": True,
            "tamper_self_test_rejected": True,
            "fn_chain_tamper_self_test_rejected": True,
            "amx_wx_rx_executed": True,
            "amx_wx_int4_lut_max_abs_err": 0,
            "amx_wx_xnor_1bit_max_abs_err": 0,
            "metal_nfat_v3_blake3": "08f0af876707a74c44e2270ea5ae0ddd54de618be30e80120da2ea32f6e7e99c",
            "gpu_vcgen_lean_cert_blake3": "7cc4abc512e778b409f9ad60a3cba005e341542bd930e3eacb3a5ab054ba9c25",
        },
    }


class NobleGpuAdvisorTests(unittest.TestCase):
    def test_m2_ultra_and_gb10_gemm_schedules(self) -> None:
        self.assertEqual(select_gemm_schedule("m2-ultra", 1).arch_id, 42)
        self.assertEqual(select_gemm_schedule("m2-ultra", 16).arch_id, 69)
        self.assertEqual(select_gemm_schedule("m2-ultra", 32).arch_id, 69)
        self.assertEqual(select_gemm_schedule("m2-ultra", 64).arch_id, 53)
        self.assertEqual(select_gemm_schedule("m2-ultra", 64).grid_n_div, 64)
        self.assertEqual(select_gemm_schedule("blackwell-gb10", 1, is_lm_head=False).arch_id, 2017)
        self.assertEqual(select_gemm_schedule("blackwell-gb10", 1, is_lm_head=True).arch_id, 2042)
        self.assertEqual(select_gemm_schedule("blackwell-gb10", 32).arch_id, 2053)
        self.assertEqual(select_gemm_schedule("blackwell-gb10", 32).grid_n_div, 64)

    def test_gqa_4h_crossover_matches_silicon_measurements(self) -> None:
        self.assertEqual(select_gqa_schedule("m2-ultra", 32, 256).arch_id, 45)
        self.assertEqual(select_gqa_schedule("m2-ultra", 32, 512).arch_id, 70)
        self.assertEqual(select_gqa_schedule("blackwell-gb10", 16, 1024).arch_id, 2045)
        self.assertEqual(select_gqa_schedule("blackwell-gb10", 32, 128).arch_id, 2045)
        self.assertEqual(select_gqa_schedule("blackwell-gb10", 32, 512).arch_id, 2070)

    def test_ptx_readonly_buffer_classification(self) -> None:
        res = classify_ptx_readonly_buffers(7, {5})
        self.assertEqual(res["ld_global_nc_safe"], [0, 1, 2, 3, 4, 6])
        self.assertEqual(res["ld_global_coherent_required"], [5])

    def test_tcb_ratchet_and_health_auditor_fail_closed(self) -> None:
        good_tcb = {
            "tcb_rx_ratchet_passed": True,
            "prot_exec_sites": 1,
            "unsafe_in_admission": 0,
            "compile_fail_forgery_proofs": 3,
            "noble_lang_tcb_loc_delta": 0,
        }
        self.assertTrue(audit_tcb_ratchet(good_tcb)["tcb_passed"])

        bad_tcb = dict(good_tcb, prot_exec_sites=2)
        with self.assertRaises(AuditError):
            audit_tcb_ratchet(bad_tcb)

        res = audit_noble_health(_valid_health())
        self.assertTrue(res["health_passed"])
        self.assertEqual(res["fn_nodes_bound_to_nfat"], 237)

        tampered = _valid_health()
        tampered["attestation"]["lean4_axioms_standard_only"] = False
        with self.assertRaises(AuditError):
            audit_noble_health(tampered)


if __name__ == "__main__":
    unittest.main()
