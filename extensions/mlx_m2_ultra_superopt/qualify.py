#!/usr/bin/env python3
"""Compiler-Lab qualification gate for Apple M2 Ultra (G14D B1) Honeykrisp omarchy-mlx v0.7.58 superoptimization.

Codifies the physical-hardware Mac Pro (britton-mac-pro, Apple M2 Ultra G14D B1, 76 AGX cores,
189 GiB unified memory @ 800 GB/s, Linux 7.3.7 aarch64, Mesa 26.2.6 Honeykrisp Vulkan 1.4.354)
superoptimization sweep upgrading omarchy-mlx v0.7.55 -> v0.7.58:

1. Minimal causal knob pair (`MLX_OMARCHY_SDPA_ONLINE_ROPE=1` + `MLX_OMARCHY_BATCH_WORK=100000`)
   plus `prefill_step_size=2048` (with `CHUNK=512` exact prefix-cache reuse):
   - Vulkan submits/tok:           `7.0 -> 1.0` (`7x` fewer Honeykrisp `vkQueueSubmit` ioctls)
   - Vulkan compute dispatches/tok: `329 -> 257` (`-72` dispatches/tok = `-2`/layer across 36L)
   - Vulkan extra flushes/tok:     `43.0 -> 1.0` (`43x` reduction)
   - Qwen3-4B-4bit short decode:   `71.7 -> 91.6 tok/s` (`+27.8%` vs v0.7.55, `+30.5%` vs v0.7.58 default)
   - Qwen3-4B-4bit short prefill:  `48.3 -> 106.1 tok/s` (`2.20x` faster TTFT vs v0.7.55)
   - Qwen3-4B-4bit long prefill:   `408.6 -> 478.2 tok/s` (`+17.0%`, `1696` tok prompt)
   - Qwen3-4B-4bit long decode:    `65.6 -> 79.3 tok/s` (`+20.9%`, `1696` tok context)
   - Exact prefix-cache reuse:     `reused=1536/1697`, `exact=True` for both `pf_step=512` (`3.83x`)
     and `pf_step=2048` (`3.72x`); 3/3 multi-prompt runs `det=True` with identical SHA-256.
2. Trace counter ABI contract (`v0.7.55 -> v0.7.58`):
   - `mlx_omarchy_trace_snapshot_abi_size()` grew from `10 * u64` (`80` B) in `v0.7.55` to
     `11 * u64` (`88` B) in `v0.7.58` while preserving `counters[4] == vk_compute_dispatches`.
3. Honeykrisp Vulkan `maxStorageBufferRange` (`2 GiB - 1` = `2,147,483,647` B) MoE sharding gate
   & DeepSeek-V4.1-Flash-1214 kernel speedup (`E=384, topk=6, H=5120, I=2304`, Q4 `g=64`):
   - Fused `w13` (`4.53 GB`) and unsharded single `gate_proj` (`2.26 GB`) exceed Honeykrisp's
     `2 GiB - 1` single-binding limit; sharding into `3 x 128`-expert banks (`755 MB/bank`) fits.
   - 40-layer MoE `gather_qmm` (`v0.7.55 -> v0.7.58 + BATCH_WORK=100000`, bit-exact `sum4=-668160.000`):
     - `M=1`:  `71.6 -> 19.4 ms` (`3.69x`, `246 GB/s`)
     - `M=4`:  `222.5 -> 44.6 ms` (`4.99x`, `428 GB/s`; `44.0 ms` / `434 GB/s` with gather flags)
     - `M=5`:  `270.1 -> 51.5 ms` (`5.24x`, `433 GB/s`; `51.1 ms` / `436 GB/s` with gather flags)
     - `M=16`: `769.1 -> 133.2 ms` (`5.77x`, `430 GB/s`; `132.6 ms` / `432 GB/s` with gather flags)
     - `M=64`: `2943.3 -> 491.7 ms` (`5.99x`, `207 GB/s`)
   - Dense Q4 `M=16` cliff eliminated (`wo_b`: `3.95 -> 1.89 ms` `2.09x`, `engram_wkv`: `5.45 -> 2.85 ms`
     `1.91x`, `lm_head`: `13.67 -> 7.18 ms` `1.90x`).
4. Honest rejection ledger retained:
   - `v0.7.55 + MLX_OMARCHY_SDPA_ONLINE_ROPE=1`: rejected (`SIGSEGV` exit 139 on batched decode &
     short greedy SHA divergence `e586d25f9be2 != 59fd4ca9811d`).
   - `MLX_OMARCHY_ENABLE_COMPILE=1` (`-5.0%`), `MLX_OMARCHY_SDPA_FLASH_STEEL=1` (`-15.4%`),
     `MLX_OMARCHY_NORM_PAIR128=1` (`-7.5%`), `MLX_OMARCHY_BATCH_NODES=4096` (`-15.4%` long prefill),
     `MLX_OMARCHY_VRAM_WEIGHTS=1` (no-op on unified memory).

Emits deterministic `summary.json` and SHA-256 `COMPLETE` marker written last.
"""

import argparse
import hashlib
import json
import sys
from pathlib import Path

PROFILE = "mlx-m2-ultra-stage2-borealis-multimodel-v4"
TARGET_RELEASE = "0.7.58"
TARGET_WHEEL_VERSION = "0.32.4.dev202612181808+53062f88"
TARGET_WHEEL_SHA256 = "f197f0850fdba01a57adeff40f9521444018c4d33765025e3f2bd2194a49c77e"
STAGE1_COOPMAT_ICD_VERSION = "0.7.40-5"
STAGE1_COOPMAT_ICD_GIT_SHA = "439dc032d7"
STAGE1_COOPMAT_ICD_SHA256 = "a1ed1771880d4568c3af124a77157ebb2e89265e40e85460eb0d56476b113562"
STAGE2_BOREALIS_ICD_GIT_SHA = "d3ab9bb2a0"
STAGE2_BOREALIS_ICD_SHA256 = "6515134dc43a7976983a8b16355f7aeebb80068f96975eeeeda98e6324ca3cbc"
BASELINE_RELEASE = "0.7.55"
BASELINE_WHEEL_VERSION = "0.32.4.dev202611272152+d75a3d0a"
V55_TRACE_ABI_BYTES = 10 * 8
V58_TRACE_ABI_BYTES = 11 * 8
TRACE_DISPATCH_INDEX = 4
HONEYKRISP_MAX_STORAGE_BUFFER_RANGE = (1 << 31) - 1  # 2,147,483,647 bytes
BOREALIS_MAX_STORAGE_BUFFER_RANGE = (1 << 32) - 1    # 4,294,967,295 bytes (G14D UINT32_MAX)
M2_ULTRA_UNIFIED_RAM_GIB = 189.0
M2_ULTRA_BANDWIDTH_GBS = 800.0
HONEYKRISP_MEASURED_STREAM_GBS = 547.6
HONEYKRISP_REPORTED_TOTAL_MEMORY_BYTES = 66_571_993_088  # 62.00 GiB linux-asahi VA cap

SWEEP_LEDGER = {
    "hardware": {
        "host": "britton-mac-pro",
        "device_name": "Apple M2 Ultra (G14D B1)",
        "chip_compatible": "apple,j180d apple,t6022 apple,arm-platform",
        "agx_gpu_cores": 76,
        "cpu_cores": 24,
        "unified_memory_gib": M2_ULTRA_UNIFIED_RAM_GIB,
        "memory_bandwidth_gbs": M2_ULTRA_BANDWIDTH_GBS,
        "driver": "Mesa 26.2.6 Honeykrisp",
        "vulkan_api": "1.4.354",
        "max_storage_buffer_range_bytes": HONEYKRISP_MAX_STORAGE_BUFFER_RANGE,
        "reported_vulkan_total_memory_bytes": HONEYKRISP_REPORTED_TOTAL_MEMORY_BYTES,
    },
    "qwen3_4b_4bit_arms": [
        {
            "arm": "00_v0.7.55_baseline",
            "release": BASELINE_RELEASE,
            "dec_s_tps": 71.7,
            "pf_s_tps": 48.3,
            "pf_l_tps": 408.6,
            "dec_l_tps": 65.6,
            "sha_s": "59fd4ca9811d",
            "sha_l": "a3a1586d2d9e",
            "promoted": False,
        },
        {
            "arm": "01_v0.7.58_default",
            "release": TARGET_RELEASE,
            "dec_s_tps": 70.2,
            "pf_s_tps": 102.9,
            "pf_l_tps": 408.2,
            "dec_l_tps": 64.5,
            "submits_per_tok": 7.0,
            "dispatches_per_tok": 329.0,
            "flushes_per_tok": 43.0,
            "sha_s": "d738596821d5",
            "sha_l": "36fe31b12412",
            "promoted": False,
        },
        {
            "arm": "A1_sdpa_online_rope",
            "release": TARGET_RELEASE,
            "env": {"MLX_OMARCHY_SDPA_ONLINE_ROPE": "1"},
            "dec_s_tps": 81.0,
            "pf_s_tps": 104.0,
            "pf_l_tps": 409.8,
            "dec_l_tps": 71.7,
            "sha_s": "59fd4ca9811d",
            "sha_l": "36fe31b12412",
            "promoted": False,
        },
        {
            "arm": "B1_batch_work_60k",
            "release": TARGET_RELEASE,
            "env": {"MLX_OMARCHY_BATCH_WORK": "60000"},
            "dec_s_tps": 76.9,
            "pf_s_tps": 105.0,
            "pf_l_tps": 453.3,
            "dec_l_tps": 71.5,
            "sha_s": "d738596821d5",
            "sha_l": "36fe31b12412",
            "promoted": False,
        },
        {
            "arm": "E0_v0.7.58_champion",
            "release": TARGET_RELEASE,
            "env": {
                "MLX_OMARCHY_SDPA_ONLINE_ROPE": "1",
                "MLX_OMARCHY_BATCH_WORK": "100000",
                "MLX_SERVE_PREFILL_STEP_SIZE": "2048",
            },
            "dec_s_tps": 91.6,
            "pf_s_tps": 106.1,
            "pf_l_tps": 478.2,
            "dec_l_tps": 79.3,
            "submits_per_tok": 1.0,
            "dispatches_per_tok": 257.0,
            "flushes_per_tok": 1.0,
            "sha_s": "59fd4ca9811d",
            "sha_l": "36fe31b12412",
            "prefix_reuse_exact": True,
            "prefix_reuse_tokens": 1536,
            "prefix_reuse_speedup": 3.72,
            "promoted": True,
        },
    ],
    "causal_ablations": [
        {"arm": "E6_no_fold", "knob": "MLX_OMARCHY_FOLD=0", "dec_s_tps": 59.4, "delta_pct": -35.15},
        {"arm": "E9_no_fused_chain", "knob": "MLX_OMARCHY_FUSED_CHAIN=0", "dec_s_tps": 59.6, "delta_pct": -34.93},
    ],
    "rejected_variants": [
        {
            "variant": "v0.7.55_sdpa_online_rope",
            "reason": "SIGSEGV (exit 139) in batched decode & short greedy SHA divergence (e586d25f9be2 != 59fd4ca9811d)",
        },
        {"variant": "03_enable_compile", "reason": "regressed decode 70.2 -> 66.7 tok/s (-5.0%)"},
        {"variant": "D11_sdpa_flash_steel", "reason": "regressed decode 91.1 -> 77.1 tok/s (-15.4%)"},
        {"variant": "D16_norm_pair_sg", "reason": "regressed decode 91.1 -> 84.3 tok/s (-7.5%)"},
        {"variant": "B5_batch_nodes_4096", "reason": "regressed long prefill 457.8 -> 387.4 tok/s (-15.4%)"},
        {"variant": "12_vram_weights", "reason": "no gain on unified memory (70.0 vs 70.2 tok/s)"},
        {
            "variant": "in_memory_fp16_cast_on_bf16_qwen3",
            "reason": "mixed tradeoff: +15.8% prefill (425.4->492.5) and +6.0% short decode, but -44.8% long-context decode (73.9->40.8) because fused online SDPA decode is BF16-specialized",
        },
        {
            "variant": "borealis_27_0_on_stock_linux_asahi_7_3_7",
            "reason": "enumerates CoopMat + 4 GiB SSBO cleanly, but linux-asahi drm/asahi rejects Borealis 27.0 extended compute vkQueueSubmit with EINVAL; requires paired linux-aurora kernel",
        },
    ],
    "stage1_coopmat_icd_439dc032d7": {
        "driver_info": "Mesa 26.3.0-devel (git-439dc032d7)",
        "cooperative_matrix_f16_8": 1,
        "cooperative_matrix_bf16_8": 1,
        "cooperative_matrix_f32_8": 1,
        "stream_add_768mb_gbs": 529.8,
        "stock_fp16_gemm_4096_tflops": 5.43,
        "coopmat_fp16_gemm_4096_tflops": 16.50,
        "stock_bf16_gemm_4096_tflops": 2.09,
        "coopmat_bf16_gemm_4096_tflops": 15.17,
        "qwen3_short_25t_pf_tps": 158.2,
        "qwen3_short_25t_dec_tps": 89.8,
        "qwen3_long_1696t_pf_tps": 746.9,
        "qwen3_long_1696t_dec_tps": 78.6,
        "qwen3_prefix_cold_ms": 2575.0,
        "qwen3_prefix_warm_ms": 639.2,
        "qwen3_prefix_speedup_x": 4.03,
        "qwen3_prefix_exact": True,
        "qwen3_deterministic": True,
        "dsv41_dense_engram_wkv_m16_ms": 1.06,
        "dsv41_dense_lm_head_m16_ms": 3.41,
        "dsv41_dense_lm_head_m256_ms": 18.55,
        "dsv41_moe_40l_m1_ms": 18.7,
        "dsv41_moe_40l_m4_ms": 42.8,
        "dsv41_moe_40l_m4_gbs": 446.0,
        "dsv41_moe_40l_m5_ms": 50.4,
        "dsv41_moe_40l_m16_ms": 131.9,
        "dsv41_moe_40l_m64_ms": 487.5,
    },
    "deepseek_v41_moe_40l_ms": {
        "M1": {"v55": 71.6, "v58_default": 19.5, "v58_bw100k": 19.4, "v58_bw100k_gbs": 246.0},
        "M4": {"v55": 222.5, "v58_default": 51.8, "v58_bw100k": 44.6, "v58_bw100k_gbs": 428.0},
        "M5": {"v55": 270.1, "v58_default": 59.4, "v58_bw100k": 51.5, "v58_bw100k_gbs": 433.0},
        "M16": {"v55": 769.1, "v58_default": 166.0, "v58_bw100k": 133.2, "v58_bw100k_gbs": 430.0},
        "M64": {"v55": 2943.3, "v58_default": 520.1, "v58_bw100k": 491.7, "v58_bw100k_gbs": 207.0},
    },
    "deepseek_v41_dense_q4_m16_ms": {
        "wo_b_5120x8192": {"v55": 3.95, "v58_tuned": 1.89},
        "engram_wkv_25600x6144": {"v55": 5.45, "v58_tuned": 2.85},
        "lm_head_129280x5120": {"v55": 13.67, "v58_tuned": 7.18},
    },
    "apple_nvme_engram_odirect": {
        "device": "/dev/nvme0n1p6",
        "fs_type": "ext4",
        "qd1_4kb_p50_us": 84.7,
        "qd1_4kb_p95_us": 248.2,
        "qd1_4kb_p99_us": 258.1,
        "engram_12x4kb_t6_p50_us": 371.2,
        "engram_12x4kb_t6_p95_us": 464.8,
        "engram_12x4kb_t6_eff_iops": 32331,
    },
    "stage2_borealis_live_d3ab9bb2a0": {
        "kernel_release": "7.3.0-21-1-ARCH",
        "onixos_generation": "/nix/store/52r4q3lpad5qh5r9i8hqjcx2gn1in16v-onixos-system-britton-mac-pro",
        "driver": "Borealis",
        "driver_info": "Mesa 27.0.0-devel (git-d3ab9bb2a0), Borealis",
        "vulkan_api_version": "1.4.370",
        "kernel_per_client_limit_mib": 174254,
        "unreclaimable_gpu_heap_gib": 126.68,
        "live_single_client_alloc_gib": 112.0,
        "live_single_client_readback_ok": True,
        "max_storage_buffer_gib": 4.0,
        "single_3_5gib_ssbo_ok": True,
        "bf16_4096_tflops": 15.36,
        "fp16_4096_tflops": 17.14,
        "prod_http_128tok_wall_ms": 1422.3,
        "prod_http_128tok_tps": 90.0,
        "prod_sse_first_frame_ms": 0.6,
        "prod_prefix_3621_cold_ms": 7807.2,
        "prod_prefix_3621_warm_ms": 881.0,
        "prod_prefix_3621_speedup_x": 8.86,
        "batch_generate_b1_tps": 36.7,
        "batch_generate_b4_tps": 92.0,
        "batch_generate_b8_tps": 156.1,
        "batch_generate_b16_tps": 154.6,
        "batch_generate_b32_tps": 176.7,
        "batch_generate_b8_prompt_tps": 779.6,
        "nvme_kv_cold_prefill_ms": 7158.7,
        "nvme_kv_save_ms": 245.6,
        "nvme_kv_load_ms": 0.4,
        "nvme_kv_size_mb": 508.9,
        "nvme_kv_warm_gen16_ms": 357.2,
        "nvme_kv_speedup_x": 20.02,
    },
    "stage2_borealis_multimodel_v5": {
        "onixos_generation": "/nix/store/w4f1fszz3m9ghj507amdg13drqys27pa-onixos-system-britton-mac-pro",
        "borealis_hw_knobs": [
            "MLX_OMARCHY_QUEUE_PRIORITY=high",
            "MLX_OMARCHY_CPU_UCLAMP=1",
            "MLX_OMARCHY_SDPA_ONLINE_ROPE=1",
            "MLX_OMARCHY_SDPA_ONLINE_ROPE_SPLIT=1",
            "MLX_OMARCHY_SDPA_FLASH_STEEL=1",
            "MLX_OMARCHY_FUSED_CHAIN=1",
            "MLX_OMARCHY_CHAIN_KICK_EARLY=1",
            "MLX_OMARCHY_BATCH_WORK=100000",
        ],
        "resident_models_count": 3,
        "total_active_memory_gb": 37.279,
        "qwen3_4b_direct_warm_tps": 100.76,
        "qwen3_4b_http_b1_tps": 94.05,
        "qwen3_4b_http_b8_tps": 151.51,
        "qwen3_6_35b_a3b_http_b1_tps": 76.38,
        "qwen3_6_35b_a3b_sse_first_frame_ms": 0.9,
        "qwen3_coder_30b_a3b_http_b1_tps": 50.58,
        "qwen3_coder_30b_a3b_http_b8_tps": 100.11,
        "qwen3_coder_30b_a3b_fold0_required": True,
        "concurrent_3model_aggregate_tps": 105.22,
        "async_post_restart_nvme_kv_5934t_ms": 924.0,
        "async_post_restart_nvme_kv_speedup_x": 9.07,
        "negative_controls": {
            "qwen3_moe_fold1_segfaults_at_libmlx_0xe332fc": True,
            "kv_bits_quantized_matmul_unsupported_on_omarchy_vulkan": True,
            "spec_decode_0_6b_on_4b_regresses_vs_direct": True,
        },
    },
    "stage3_full_silicon_hw_perf_v5": {
        "onixos_generation": "/nix/store/na2d522ii4nj50xvbd232wqwahq2v2q8-onixos-system-britton-mac-pro",
        "kernel_params": [
            "aurora.client_mem_limit_pct=90",
            "aurora.mem_limit_pct=90",
            "aurora.legacy_rx_util_min=1024",
            "aurora.compute_preempt=0",
            "transparent_hugepage=always",
            "nvme_apple.flush_interval=0",
        ],
        "gpu_submit_retire_before_us": 195.6,
        "gpu_submit_retire_after_us": 157.8,
        "gpu_stream_peak_gbs": 625.0,
        "gpu_stream_add_512mib_gbs": 618.2,
        "gpu_8192_fp16_tflops": 18.41,
        "gpu_8192_fp32_tflops": 15.29,
        "amx_4cluster_peak_micro_fp16_tflops": 12.79,
        "amx_4cluster_peak_micro_fp32_tflops": 6.24,
        "amx_4cluster_rust_prepack_fp16_tflops": 10.487,
        "amx_4cluster_rust_prepack_bf16_tflops": 10.465,
        "amx_4cluster_rust_prepack_bf16_f32_tflops": 5.726,
        "amx_4cluster_rust_prepack_fp32_tflops": 3.52,
        "amx_4cluster_rust_prepack_int8_i16_tops": 11.525,
        "amx_4cluster_rust_prepack_int8_i32_tops": 6.063,
        "amx_4cluster_rust_prepack_int4_lut_i16_tops": 11.840,
        "amx_4cluster_rust_prepack_int4_lut_i32_tops": 6.137,
        "amx_4cluster_rust_prepack_xnor_1bit_i16_tops": 149.233,
        "amx_4cluster_rust_prepack_xnor_1bit_i32_tops": 87.122,
        "amx_4cluster_rust_fp32_max_abs_err": 0.0,
        "amx_4cluster_rust_bf16_f32_max_abs_err": 0.0,
        "amx_4cluster_rust_int8_i32_max_abs_err": 0.0,
        "amx_4cluster_rust_int8_i16_max_abs_err": 0.0,
        "amx_4cluster_rust_int4_lut_max_abs_err": 0.0,
        "amx_4cluster_rust_xnor_1bit_max_abs_err": 0.0,
        "hetero_gpu_plus_4xamx_8192_fp16_tflops": 27.20,
        "hetero_gpu_plus_4xamx_8192_fp16_speedup_vs_gpu": 1.483,
        "hetero_gpu_plus_4xamx_8192_bf16_tflops": 25.50,
        "hetero_gpu_plus_4xamx_8192_bf16_speedup_vs_gpu": 1.573,
        "hetero_gpu_plus_4xamx_8192_bf16_f32_tflops": 21.66,
        "hetero_gpu_plus_4xamx_8192_bf16_f32_speedup_vs_gpu": 1.335,
        "hetero_gpu_plus_4xamx_8192_fp32_tflops": 18.10,
        "hetero_gpu_plus_4xamx_8192_fp32_speedup_vs_gpu": 1.184,
        "cpu_16p_stream_copy_gbs": 305.3,
        "nvme_odirect_seq_read_gbs": 5.7,
        "nvme_iostats_disabled_qd1_4kb_p50_us": 83.9,
        "boot_time_before_s": 94.868,
        "boot_time_after_s": 20.501,
        "vendorfw_devices_online": [
            "xhci_hcd 0001:03:00.0 (ASMedia USB3.1/USB4 fw 0x121170181119)",
            "xhci_hcd 0001:05:00.0 (ASMedia USB3.1/USB4 fw 0x121170181119)",
            "avd 287080000.avd (/dev/video11, /dev/media1, hw v30010, HEVC/H264/VP9->NV12)",
            "avd 2287080000.avd (/dev/video10, /dev/media0, hw v30010, HEVC/H264/VP9->NV12)",
            "brcmfmac 0001:08:00.0 (wld0 Wi-Fi 6E BCM4388/4)",
        ],
        "net_rmem_wmem_max_bytes": 67108864,
        "net_dev_max_backlog": 16384,
        "net_lan_tcp_before_rps_mbps": 874.8,
        "net_lan_tcp_after_rps_ecore_00f00f_mbps": 938.5,
        "irqbalance_banned_cpulist": "4-11,16-23",
        "irqbalance_banned_mods": ["nvme-apple", "406408000.mbox-recv", "406408000.mbox-send"],
        "dual_ane_t6021_requires_stage1_m1n1_reserved_memory": True,
        "negative_controls": {
            "vendorfw_systemd_private_network_drops_tmpfs_mount_ns": True,
            "hk_cdm_flush_narrow_copy_u128_regresses_q4_gemv": True,
            "ane_t6021_cannot_hotbind_without_m1n1_reserved_memory_handoff": True,
            "apple_aic2_broadcasts_external_irqs_requiring_rps_xps_software_steering": True,
            "amx_matfp_has_no_skip_z_requiring_4cycle_fma32_z_zero": True,
        },
    },
    "stage4_hyperopt_inference_v6": {
        "onixos_generation": "/nix/store/2xdppb85s19g055h9wrswivhj82g1k0y-onixos-system-britton-mac-pro",
        "package_store_path": "/nix/store/7cnn2s188vwh4saf2id5qbda204rh2jp-mac-pro-mlx-serve",
        "fast_paths": [
            "pure_gpu_zero_join_vector_rope_shared_cos_sin",
            "2d_coopmat_qlinear_m_router_split8_pad128",
            "zero_logprobs_slice_and_zero_extract_batch_generator",
            "zero_logsumexp_single_pass_prefill_fast_b1_step",
            "tcp_nodelay_backlog_128_and_kv_chunk_64",
        ],
        "batch_submits_per_step_stock_b32": 112.5,
        "batch_submits_per_step_v6": 3.34,
        "b1_sse_first_frame_ms": 0.39,
        "b1_sse_decode_tps": 106.07,
        "b1_http_128t_e2e_tps": 92.90,
        "b1_fast_step_ttft_before_ms": 100.2,
        "b1_fast_step_ttft_after_ms": 91.7,
        "b1_opt_in_fused_gate_up_tps": 108.89,
        "short_prefix_85t_cold_ms": 423.8,
        "short_prefix_85t_warm_ms": 327.8,
        "http_batch_b8_tps": 233.2,
        "http_batch_b16_tps": 318.2,
        "http_batch_b32_tps": 381.8,
        "http_batch_b64_tps": 434.8,
        "http_batch_b128_tps": 837.2,
        "http_batch_b256_tps": 1097.8,
        "http_batch_b256_prompt_tps": 965.2,
        "http_batch_b256_peak_memory_gb": 22.47,
        "uniform_direct_b128_tps": 1060.7,
        "uniform_direct_b256_tps": 1391.5,
        "negative_controls": {
            "kv_direct_inplace_sdpa_regsm_regresses_b1_and_drifts_sha": True,
            "3d_quantized_linear_serializes_m1_gemv_5_4x_slower_than_2d_coopmat": True,
            "generation_batch_list_logprobs_and_extract_cache_emit_b_plus_36b_submits": True,
            "wave_a_mx_fast_qmm_q4_top1_regresses_2_1x_to_8_3x_at_b8_to_b256": True,
            "wave_a_mx_fast_greedy_quantized_argmax_adds_145mb_with_no_speedup": True,
            "wave_a_mx_fast_rope_rms_norm_noise_level_under_fused_chain": True,
        },
    },
    "stage5_noble_pcc_npkg_v3_m2_ultra": {
        "noble_lang_commit": "f96eec5ba0292b57deb34d441838627bd4792aaf",
        "tcb_hygiene_gates_passed": 17,
        "tcb_hygiene_gates_total": 17,
        "tcb_loc_growth": 0,
        "lean435_section7_theorems": 5,
        "lean435_axioms_subset_standard": True,
        "npkg_v3_bytes": 31320,
        "npkg_v3_replayed_symbols": 2,
        "npkg_v3_native_m2_ultra_admit_ms": 56.83,
        "npkg_v3_native_m2_ultra_spec_verified": True,
        "npkg_v3_native_m2_ultra_admitted": True,
        "npkg_v3_tamper_rejected_fail_closed": True,
        "amx_v2_int4_lut_code_bytes": 596,
        "amx_v2_int4_lut_max_abs_err": 0,
        "amx_v2_int4_lut_4cluster_tops": 6.068,
        "amx_v2_xnor_1bit_code_bytes": 492,
        "amx_v2_xnor_1bit_max_abs_err": 0,
        "amx_v2_xnor_1bit_4cluster_tops": 70.620,
        "borealis_coopmat_nfat_v3_arch_id": 6,
        "borealis_coopmat_spirv15_bytes": 1752,
        "borealis_coopmat_spirv15_blake3": "520a70c84f60cf226b8a90afdf1317f45890d5a5b678073b6c81bb68c7638176",
        "borealis_coopmat_vulkan_pipeline_ok": True,
        "borealis_coopmat_int64_max_abs_err": 0.0,
        "borealis_coopmat_frac128_max_abs_err": 0.0,
        "borealis_coopmat_1024_tflops": 5.129,
    },
    "stage6_noble_coopmat32_q4_darwin_mesh_live": {
        "noble_lang_commit": "3de9276fd0509c39f38927c2437430fb552079df",
        "onix_darwin_commit": "a88ab0dd4ab202c6e63088367f56cd74b3d20f88",
        "onix_core_commit": "20cb61116859b7ebef2d4614f7e5541faff48a4e",
        "onixos_generation": "/nix/store/aw5gp0r8clzvkn29p7m64yr7gs8a71vr-onixos-system-britton-mac-pro",
        "onixos_generation_blake3": "874c5a5189eca0a7073c8b77a57f176918c2ddc7127d34a2cc869ffc0d116a72",
        "tcb_hygiene_gates_passed": 18,
        "tcb_hygiene_gates_total": 18,
        "tcb_loc_growth": 0,
        "lean435_section8_theorems": 4,
        "lean435_callee_saved_cbz_guard_bound": True,
        "khronos_spirv_val_all_3_shaders_pass": True,
        "gauntlet_live_attacks_blocked": 4,
        "gauntlet_live_attacks_total": 4,
        "gauntlet_admit_ms": 55.51,
        "gauntlet_amx_int4_lut_4cluster_tops": 6.521,
        "gauntlet_neon_16p_int4_lut_tops": 0.445,
        "gauntlet_amx_xnor_1bit_4cluster_tops": 100.691,
        "gauntlet_neon_16p_xnor_1bit_tops": 0.989,
        "borealis_coopmat_32x32_arch_id": 7,
        "borealis_coopmat_32x32_spirv_bytes": 4196,
        "borealis_coopmat_32x32_max_abs_err": 0.0,
        "borealis_coopmat_32x32_1024_tflops": 12.931,
        "borealis_coopmat_32x32_2048_tflops": 13.570,
        "borealis_coopmat_32x32_4096_tflops": 13.709,
        "borealis_glsl_shared_16x16_1024_tflops": 3.275,
        "borealis_coopmat_q4_arch_id": 8,
        "borealis_coopmat_q4_spirv_bytes": 2860,
        "borealis_coopmat_q4_group_size": 64,
        "borealis_coopmat_q4_max_abs_err": 0.0,
        "borealis_coopmat_q4_2048x2048x4096_tflops": 2.292,
        "onix_darwin_npkg_v3_wx_loader_verified": True,
        "mesh_llm_private_inference_active": True,
        "mesh_llm_model_id": "mac-pro/qwen3-4b-4bit",
        "mesh_llm_e2e_warm_tok_s": 60.52,
        "mesh_llm_failed_systemd_units": 0,
    },
    "stage7_noble_pure_qwen3_npkg_v3_superopt_live": {
        "noble_lang_v1_commit": "6e3a1a890e056ccb66acfe8bc61b22b018019732",
        "noble_lang_superopt_commit": "3c7a3c41ee58056aa563dc041165666c8ece8cd3",
        "onix_darwin_commit": "6ced03f8253f5f19ba213b9c6520029ae330d969",
        "onix_core_commit": "609bb2c87d9c5543754077dcd145bb1e27269970",
        "onixos_generation": "/nix/store/d2f7r11bwzlaq8cg27lvbszry61fgci2-onixos-system-britton-mac-pro",
        "package_store_path": "/nix/store/bdvh47ik1nz5942vycdc43m7n3bcnn0g-onix-noble-qwen3-serve",
        "tcb_hygiene_gates_passed": 19,
        "tcb_hygiene_gates_total": 19,
        "tcb_loc_growth": 0,
        "lean435_sections_9_to_11_theorems": 9,
        "khronos_spirv_val_all_24_shaders_pass": True,
        "npkg_v3_bytes": 32248,
        "npkg_v3_blake3": "9c7c2dc99dcd12f6ff4503e82026aca2a343bdf139b0c59b14a58ef70518e3e9",
        "nfat_v3_bytes": 167984,
        "nfat_v3_blake3": "cc6e3805fd8d674edd947fdb40558da741a9712fc0d595dfad233c58b40492d5",
        "boot_lean4_replay_ms": 72.20,
        "boot_tamper_rejected_fail_closed": True,
        "boot_amx_wx_rx_err": 0,
        "v1_b1_decode_tps": 111.58,
        "v1_prefill_35t_ms": 246.4,
        "v1_gqa_attn_seq180_ms": 5.117,
        "superopt_b1_decode_35t_tps": 145.03,
        "superopt_mesh_live_35t_tps": 144.62,
        "superopt_b1_decode_138t_tps": 140.10,
        "superopt_mesh_live_138t_tps": 139.58,
        "superopt_prefill_35t_ms": 132.5,
        "superopt_prefill_138t_ms": 504.7,
        "superopt_gqa_flash8_seq35_ms": 0.417,
        "superopt_gqa_flash8_seq180_ms": 0.901,
        "superopt_fused_gate_up_swiglu_8lane_ms": 2.231,
        "superopt_fused_gate_up_swiglu_gbs": 426.7,
        "superopt_mesh_model_id": "noble/qwen3-4b-4bit",
        "superopt_failed_systemd_units": 0,
    },
    "stage8_noble_tensor_compiler_generic_dual_model_live": {
        "noble_lang_commit": "5fa017e9",
        "onix_darwin_commit": "4a0fcdd",
        "onix_core_commit": "5fb3ffeb",
        "onixos_generation": "/nix/store/08xr4zjc996ajm4rmk2lsc7sp72blbdk-onixos-system-britton-mac-pro",
        "binary_store_path": "/nix/store/8bvgajij1zbdnpgyvxb25hsykyvd8ndn-onix-noble-qwen3-serve",
        "tcb_hygiene_gates_passed": 19,
        "tcb_loc_growth": 0,
        "lean435_section12_parametric_theorems": 4,
        "khronos_spirv_val_nfat_29_shaders_pass": True,
        "khronos_spirv_val_compiler_matrix_kernels": 53,
        "nfat_v3_bytes": 194680,
        "nfat_v3_blake3": "22487313051639723b6dfe1dcf1dc9e80d370bb4b4226a4b2da4e5a43d6c1235",
        "npkg_v3_bytes": 32248,
        "npkg_v3_blake3": "789d81b90e0149b687dd9349c57a33d98369ed39fdc18bb6f1b55ccfe6695919",
        "boot_lean4_replay_ms": 71.86,
        "boot_tamper_rejected_fail_closed": True,
        "boot_amx_wx_rx_err": 0,
        "qwen3_4b_mesh_live_flashdecoding_tps": 146.03,
        "qwen3_4b_mesh_live_digit_nonce_tps": 145.54,
        "qwen3_8b_zero_recompile_b1_decode_tps": 91.89,
        "qwen3_8b_zero_recompile_prefill_33t_ms": 226.0,
        "qwen3_8b_effective_e2e_gbs": 394.2,
        "qwen3_8b_fused_mlp_8lane_gbs": 519.1,
        "qwen3_8b_untied_lm_head_active": True,
        "qwen3_8b_compiler_rmsnorm_arch_id": 34,
        "failed_systemd_units": 0,
    },
    "stage9_noble_all5_35shader_moe_spec_q4kv_live": {
        "noble_lang_commit": "e3314943",
        "onix_darwin_commit": "f5d897d",
        "onix_core_commit": "acbc0025",
        "rsi_lab_commit": "6f6af276",
        "onixos_generation": "/nix/store/q9krxck2ldcm31aqhfg2xvy16h3d5syg-onixos-system-britton-mac-pro",
        "binary_store_path": "/nix/store/3b61w0ri75p77cc4m3n54s7sjbgwff91-onix-noble-qwen3-serve",
        "tcb_hygiene_gates_passed": 20,
        "tcb_loc_growth": 0,
        "lean435_section13_theorems": 4,
        "khronos_spirv_val_nfat_35_shaders_pass": True,
        "khronos_spirv_val_compiler_matrix_kernels": 57,
        "nfat_v3_bytes": 242468,
        "nfat_v3_blake3": "561ad0757184689ee07012d51f787a42862375af09615a1ca889deb85d3a294b",
        "npkg_v3_bytes": 32248,
        "npkg_v3_blake3": "e6ff7a0a8d3fb89fa5604c7a4d8fd612a435417e6add5ca2de6f5ccadebe2141",
        "phase1_qwen3_coder_30b_moe_experts": 128,
        "phase1_qwen3_coder_30b_moe_topk": 8,
        "phase1_qwen3_coder_30b_moe_weight_chunks": 6,
        "phase1_qwen3_coder_30b_moe_fp32kv_tps": 86.41,
        "phase1_qwen3_coder_30b_moe_mesh_q4kv_tps": 84.43,
        "phase1_qwen3_coder_30b_moe_q4kv_bytes": 150994944,
        "phase2_spec_decode_4b_mean_accepted": 2.94,
        "phase2_spec_decode_8b_mean_accepted": 3.03,
        "phase2_spec_decode_greedy_parity_exact": True,
        "phase3_q2_4096_max_abs_err": 0.0,
        "phase3_q2_4096_effective_gbs": 200.1,
        "phase3_ternary158_4096_max_abs_err": 0.0,
        "phase3_ternary158_4096_effective_gbs": 188.5,
        "phase3_qwen3_4b_mesh_q4kv_tps": 143.64,
        "phase3_q4kv_compression_vs_fp32_x": 5.33,
        "phase4_verify_and_exec_valid_http": 200,
        "phase4_verify_and_exec_tampered_http": 403,
        "phase4_verify_and_exec_amx_err": 0,
        "phase5_rlvr_autotune_fp32kv_promoted": "uniform_16lane_1row",
        "phase5_rlvr_autotune_fp32kv_tps": 147.83,
        "phase5_rlvr_autotune_q4kv_promoted": "auto_cost_model_8l_mlp",
        "phase5_rlvr_autotune_q4kv_tps": 144.13,
        "failed_systemd_units": 0,
    },
    "stage10_noble_waves123_43shader_100x_gen53_live": {
        "noble_lang_commit": "59190aac",
        "onix_darwin_commit": "22ae36d",
        "onix_core_commit": "71b97827",
        "rsi_lab_commit": "2e5563a4",
        "onixos_generation": "/nix/store/psdaxr4n1nmpi7y6z280xf4fiabx5g0w-onixos-system-britton-mac-pro",
        "binary_store_path": "/nix/store/maxssl6xz6y4jxidcjhf6wyb8cy5wlwm-onix-noble-qwen3-serve",
        "tcb_hygiene_gates_passed": 20,
        "tcb_loc_growth": 0,
        "lean435_section14_theorems": 5,
        "khronos_spirv_val_nfat_43_shaders_pass": True,
        "khronos_spirv_val_compiler_matrix_kernels": 57,
        "nfat_v3_bytes": 334000,
        "nfat_v3_blake3": "7587e4320bcc10be17ee51e90a39cf3dcc6eec34e55d14f8654d243f26867210",
        "npkg_v3_bytes": 32248,
        "npkg_v3_blake3": "9da7cc195016b1a1fc7c117740bfc5335bf5269780532c2c295bf81b646c8fb7",
        "wave1a_fused_moe_30b_fp32kv_tps": 106.21,
        "wave1a_fused_moe_30b_q4kv_4096_tps": 104.23,
        "wave1a_fused_moe_30b_mesh_live_tps": 98.85,
        "wave1a_fused_moe_dispatch_reduction_x": 2.91,
        "wave1b_cont_batch_qwen3_4b_b4_tps": 248.42,
        "wave1b_cont_batch_qwen3_4b_b16_tps": 233.09,
        "wave1b_cont_batch_coder_30b_b16_tps": 147.62,
        "wave1b_all_batches_exact_b1_parity": True,
        "wave1c_radix_q4kv_mesh_cold_pf_ms": 514.7,
        "wave1c_radix_q4kv_mesh_warm_pf_ms": 37.2,
        "wave1c_radix_q4kv_hit_tokens": 128,
        "wave1c_radix_q4kv_parity_exact": True,
        "wave2_suffix_spec_qwen3_4b_tps": 172.67,
        "wave2_suffix_spec_mesh_live_tps": 163.28,
        "wave2_suffix_spec_mean_accepted": 3.41,
        "wave2_suffix_spec_parity_b1_exact": True,
        "wave3_q2_moe_30b_weights_gb": 9.25,
        "wave3_q2_moe_30b_requant_s": 10.42,
        "wave3_q2_moe_30b_tps": 100.89,
        "wave3_rsi_rlvr_ledger_blake3": "e0b82b3664021db7af84b5f826c0bf8cfcfcb65beb7218cc90c9c2744f9233b4",
        "wave3_rsi_rlvr_4b_promoted_tps": 144.14,
        "wave3_rsi_rlvr_30b_promoted_tps": 104.08,
        "wave3_verify_exec_valid_http": 200,
        "wave3_verify_exec_tampered_http": 403,
        "failed_systemd_units": 0,
    },
    "stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12": {
        "noble_lang_commit": "70e4e3c1",
        "onix_darwin_commit": "3527a75",
        "onix_core_commit": "c178a61d",
        "rsi_lab_commit": "2e5563a4",
        "onixos_generation": "/nix/store/nfyrj8iwl221325n0n0xndzbwxcdph1q-onixos-system-britton-mac-pro",
        "binary_store_path": "/nix/store/vvm6np5y37ji9gc8gzjagl1vcr7irnh8-onix-noble-qwen3-serve",
        "tcb_hygiene_gates_passed": 20,
        "tcb_loc_growth": 0,
        "lean435_section15_theorems": 4,
        "khronos_spirv_val_nfat_48_shaders_pass": True,
        "khronos_spirv_val_compiler_matrix_kernels": 57,
        "nfat_v3_bytes": 368076,
        "nfat_v3_blake3": "b82367a0cea27d59ad33ef1100b4b2c8b6bed22b88a23540ad1b6114b49783c1",
        "npkg_v3_bytes": 32248,
        "npkg_v3_blake3": "10e690eea496d362f67d48f35a2f02c9bf827ba1042bf63ef6d7a1b9db925328",
        "deepseek_v2_lite_fp32kv_tps": 133.43,
        "deepseek_v2_lite_q4kv_rlvr_tps": 132.34,
        "deepseek_v2_lite_suffix_spec_tps": 157.13,
        "deepseek_v2_lite_suffix_spec_mean_accepted": 3.41,
        "deepseek_v2_lite_suffix_spec_parity_exact": True,
        "deepseek_v2_lite_radix_cold_pf_ms": 303.2,
        "deepseek_v2_lite_radix_warm_pf_ms": 71.2,
        "deepseek_v2_lite_q2_moe_weights_gb": 4.88,
        "deepseek_v2_lite_q2_moe_tps": 134.55,
        "coopmat_v1_qwen3_4b_b16_tps": 123.67,
        "coopmat_v2_coalesced_16x16x32_qwen3_4b_b16_tps": 228.03,
        "coopmat_v2_coalesced_16x16x32_qwen3_4b_exact_b1_parity": True,
        "coopmat_v1_deepseek_b16_tps": 156.22,
        "coopmat_v2_coalesced_16x16x32_deepseek_b16_tps": 201.86,
        "rsi_rlvr_gen54_4b_30b_ledger_blake3": "8e5c2b6b214e6fe214a531efe7ca91d5326aaacb99ead6b2ec58705d63bea644",
        "rsi_rlvr_gen54_deepseek_ledger_blake3": "aa5ea9e31f4f31942c7e844747a062db1644920e13e816be1619d88f332a850b",
        "rsi_rlvr_gen54_verify_exec_valid_http": 200,
        "rsi_rlvr_gen54_verify_exec_tampered_http": 403,
        "live_mesh_llm_noble_models": 3,
        "failed_systemd_units": 0,
        "spark_wave12_exl3_m1_all_ms_wave11": 0.1248,
        "spark_wave12_exl3_m1_all_ms_wave12": 0.1194,
        "spark_wave12_exl3_m16_all_ms_wave11": 1.2810,
        "spark_wave12_exl3_m16_all_ms_wave12": 1.2471,
        "spark_wave12_exl3_w13_max_abs_diff": 0.0,
        "spark_wave12_dspark_lm_head_m1_gbs": 235.0,
        "spark_wave12_dspark_lm_head_m8_ms_wave11": 1.1728,
        "spark_wave12_dspark_lm_head_m8_ms_wave12": 0.9569,
        "spark_wave12_dspark_lm_head_m16_ms_wave11": 2.2387,
        "spark_wave12_dspark_lm_head_m16_ms_wave12": 1.4028,
        "spark_wave12_dspark_lm_head_top1_pct": 100.0,
    },
    "stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10": {
        "noble_lang_commit": "d2029fd0",
        "onix_darwin_commit": "db0c9f4",
        "onix_core_commit": "8769aa7c",
        "onixos_generation": "/nix/store/j01pl7hwlhzi0cz3xkvd4ghbd75dlkf6-onixos-system-britton-mac-pro",
        "binary_store_path": "/nix/store/715f66q4dskghr217fpqy2z2zpasdj62-onix-noble-qwen3-serve",
        "tcb_hygiene_gates_passed": 20,
        "tcb_loc_growth": 0,
        "lean435_section17_theorems": 2,
        "nssa_gpu_production_shaders": 18,
        "nfat_v3_total_shaders": 53,
        "nssa_gpu_backends": 3,  # SPIR-V 1.5, Apple Metal 3.1 MSL, NVIDIA PTX 8.8 sm_121a
        "khronos_spirv_val_nfat_53_shaders_pass": True,
        "khronos_spirv_val_compiler_matrix_kernels": 57,
        "nfat_v3_bytes": 386788,
        "nfat_v3_blake3": "045a90a5b8b79416f4a1fa36e208004366ec4460adda01ad5bfc1788fad51105",
        "npkg_v3_bytes": 32248,
        "npkg_v3_blake3": "c03a181222c2eacf11301bcab2c8a09c28107d7b6a71af25",
        "deepseek_unabsorbed_fp32_kv_mb_2048": 1080.0,
        "deepseek_absorbed_latent_fp32_kv_mb_2048": 121.5,
        "deepseek_absorbed_latent_kv_mb_4096": 243.0,
        "deepseek_old_q4_kv_mb_4096": 405.0,
        "deepseek_absorbed_vs_fp32_exact_token_parity": True,
        "deepseek_absorbed_b1_to_b16_exact_b1_parity": True,
        "deepseek_absorbed_b1_to_b16_all_slots_identical": True,
        "deepseek_absorbed_b1_vanilla_tps": 141.91,
        "deepseek_absorbed_b8_agg_tps": 201.25,
        "deepseek_absorbed_b16_agg_tps": 200.69,
        "deepseek_absorbed_radix_cold_pf_ms": 381.9,
        "deepseek_absorbed_radix_warm_pf_ms": 78.1,
        "deepseek_suffix_spec_max_draft": 7,
        "deepseek_suffix_spec_mean_acc_d7": 2.89,
        "deepseek_suffix_spec_mean_acc_d3": 2.43,
        "qwen3_4b_b8_agg_tps": 237.58,
        "qwen3_4b_b8_exact_b1_parity": True,
        "qwen3_4b_radix_cold_pf_ms": 383.5,
        "qwen3_4b_radix_warm_pf_ms": 29.0,
        "qwen3_coder_30b_b8_agg_tps": 147.17,
        "qwen3_coder_30b_b1_to_b16_exact_b1_parity": True,
        "gb10_ptxas_sm121a_kernels_passed": 19,
        "gb10_ptxas_sm121a_kernels_total": 19,
        "gb10_mma_m16n8k16_64x64x128_max_abs_err": 8.34e-7,
        "gb10_mma_m16n8k16_1024_tflops": 8.18,
        "gb10_mla_absorption_54_57_max_abs_err": 2.83e-7,
        "live_mesh_llm_noble_models": 3,
        "failed_systemd_units": 0,
    },
    "stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56": {
        "noble_lang_commit": "6a73b914",
        "onix_darwin_commit": "58e986d",
        "onix_core_commit": "2fc32657",
        "onixos_generation": "/nix/store/sawfyibyq75785kvdi05g858qfl4fm63-onixos-system-britton-mac-pro",
        "onixos_generation_number": 56,
        "package_store_path": "/nix/store/dk49iybkc1vl7bmrdxdm8wy1gsnflij9-onix-noble-qwen3-serve",
        "tcb_hygiene_gates_passed": 20,
        "tcb_loc_growth": 0,
        "lean435_section18_theorems": 3,
        "nssa_gpu_production_shaders": 28,
        "nfat_v3_spirv_total_shaders": 53,
        "metal_nfat_v3_total_shaders": 29,
        "metal_nfat_v3_nssa_gpu_shaders": 28,
        "metal_nfat_v3_simdgroup_matrix_gemm_arch_id": 1053,
        "metal_nfat_v3_bytes": 201480,
        "metal_nfat_v3_blake3": "8610cd64869938d872dd042ae6ccb46be74cb9719db3a351b1b24fc9ada5fdf1",
        "spirv_nfat_v3_bytes": 357044,
        "spirv_nfat_v3_blake3": "d30793f1bd0b3bbc8e2dfbe06bce6c01c56f8376534b0eecaaeed0ae8c87dccb",
        "dual_pinned_npkg_v3_bytes": 32248,
        "dual_pinned_npkg_v3_blake3": "b0f3a55718c1399467c544dbbee37e2c936e7faee7625accc7543ff015172510",
        "lms_pinned_metal_nfat_match": True,
        "khronos_spirv_val_nfat_53_shaders_pass": True,
        "khronos_spirv_val_compiler_matrix_kernels": 57,
        "gxx16_strict_cpp17_werror_msl31_shaders_passed": 29,
        "gxx16_strict_cpp17_werror_msl31_shaders_total": 29,
        "gb10_ptxas_sm121a_kernels_passed": 29,
        "gb10_ptxas_sm121a_kernels_total": 29,
        "gb10_live_arch11_max_abs_err": 1.07e-6,
        "gb10_live_arch40_max_abs_err": 1.18e-5,
        "gb10_live_arch43_max_abs_err": 2.43e-6,
        "m2_ultra_verify_metal_bundle_lean4_replay_ms": 71.48,
        "m2_ultra_verify_metal_bundle_amx_wx_executed": True,
        "m2_ultra_verify_metal_bundle_amx_err": 0,
        "m2_ultra_verify_metal_bundle_tamper_rejected": True,
        "m2_ultra_qwen3_4b_nssa_gpu_tps": 146.10,
        "m2_ultra_qwen3_4b_parity_b1_and_radix": True,
        "m2_ultra_deepseek_v2_lite_nssa_gpu_tps": 150.63,
        "m2_ultra_deepseek_v2_lite_http_live_tps": 184.1,
        "m2_ultra_deepseek_v2_lite_parity_b1_and_radix": True,
        "m2_ultra_qwen3_coder_30b_nssa_gpu_tps": 106.17,
        "m2_ultra_qwen3_coder_30b_parity_b1_and_radix": True,
        "live_forgery_1byte_http_status": 403,
        "live_mesh_llm_noble_models": 3,
        "failed_systemd_units": 0,
        "macos_host_hardware_online": False,
    },
    "stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57": {
        "noble_lang_commit": "020a3e93",
        "onix_darwin_commit": "a84a2ff",
        "onix_core_commit": "d179dd7b",
        "onixos_generation": "/nix/store/w00794i24qrpimcx9m4c75m00d2wg87a-onixos-system-britton-mac-pro",
        "onixos_generation_number": 57,
        "package_store_path": "/nix/store/gddj9rbzgvrwrsyarxbj777rpppgiskv-onix-noble-qwen3-serve",
        "tcb_hygiene_gates_passed": 20,
        "tcb_loc_growth": 0,
        "lean435_section19_theorems": 3,
        "nssa_gpu_compute_shaders": 49,
        "hw_matrix_tile_shaders": 4,
        "universal_3target_total_shaders": 159,
        "noble_store_mode": "native-noble-store",
        "noble_store_backend": "snix",
        "noble_store_logical_prefix": "/noble/universal-gpu/v3",
        "noble_store_manifest_blake3": "5c417af5fe26550070593c7944214fb240f41aa55b10f4eca750f28a920e6e7d",
        "noble_store_castore_envelopes_verified": 46,
        "noble_store_chunked_base_checkpoint_chunks": 36,
        "noble_store_total_logical_bytes": 3400923,
        "triple_pinned_npkg_v3_bytes": 32248,
        "triple_pinned_npkg_v3_blake3": "f17fc7b7a5a4bff2983e4f49a647f3cfb69d2c9173165dff53476f54f8a38751",
        "spirv_nfat_v3_slices": 53,
        "spirv_nfat_v3_bytes": 264452,
        "spirv_nfat_v3_blake3": "d7aa440be7bb3debae07f90a4038310811d7717dba7cebfa7c3a42a876fad0a7",
        "metal_nfat_v3_slices": 53,
        "metal_nfat_v3_bytes": 409384,
        "metal_nfat_v3_blake3": "701f1519579f4da3787413818482f7af63fc819bfa73f2564c00287cd7e5ed74",
        "ptx_nfat_v3_slices": 53,
        "ptx_nfat_v3_bytes": 357183,
        "ptx_nfat_v3_blake3": "872a43cbd6faa83f0ed621d51a4b3a80bbc3c2ef0ecd565c0f27ec984ee07fe0",
        "gpu_vcgen_lean_cert_bytes": 9463,
        "gpu_vcgen_lean_cert_blake3": "0102bb287c39589743bd8b3cd57e04d8b043b8a2079b5e427b495d8fa8a0b498",
        "lms_pinned_all_3_targets_and_vc_cert_match": True,
        "khronos_spirv_val_nfat_53_shaders_pass": True,
        "khronos_spirv_val_compiler_matrix_kernels": 57,
        "gxx16_strict_cpp17_werror_msl31_shaders_passed": 53,
        "gxx16_strict_cpp17_werror_msl31_shaders_total": 53,
        "gb10_ptxas_sm121a_kernels_passed": 53,
        "gb10_ptxas_sm121a_kernels_total": 53,
        "gb10_live_device_name": "NVIDIA GB10",
        "gb10_live_compute_capability": "sm_121",
        "gb10_live_ptx_modules_loaded": 53,
        "gb10_live_swiglu_arch2013_max_abs_err": 2.3841858e-7,
        "gb10_live_q2_gemv_arch2035_max_abs_err": 3.8146973e-6,
        "gb10_live_batch16_q4_arch2048_max_abs_err": 2.2888184e-5,
        "gb10_live_ptx_tamper_rejected": True,
        "gb10_live_lean4_replay_ms": 169.28,
        "m2_ultra_verify_metal_bundle_hostile_store_verified": True,
        "m2_ultra_verify_metal_bundle_lean4_replay_ms": 72.14,
        "m2_ultra_verify_metal_bundle_amx_wx_executed": True,
        "m2_ultra_verify_metal_bundle_amx_err": 0,
        "m2_ultra_verify_metal_bundle_tamper_rejected": True,
        "m2_ultra_live_http_qwen3_4b_tps": 181.68,
        "m2_ultra_live_http_qwen3_coder_30b_tps": 121.76,
        "m2_ultra_live_http_deepseek_v2_lite_tps": 130.61,
        "m2_ultra_qwen3_4b_fib_parity_b1_and_radix": True,
        "m2_ultra_deepseek_v2_lite_fib_parity_b1_and_radix": True,
        "m2_ultra_qwen3_coder_30b_add_parity_b1_and_radix": True,
        "m2_ultra_disagg_mla_latent_kv_compression_ratio": 35.07,
        "m2_ultra_disagg_mla_latent_kv_valid_http": 200,
        "m2_ultra_disagg_mla_latent_kv_tampered_http": 403,
        "live_forgery_1byte_http_status": 403,
        "live_verify_and_exec_valid_http_status": 200,
        "live_mesh_llm_noble_models": 3,
        "failed_systemd_units": 0,
        "macos_host_hardware_online": False,
    },
    "stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58": {
        "noble_lang_commit": "020a3e93",
        "onix_darwin_commit": "52700d2",
        "onix_core_commit": "7f6e1d2b",
        "onixos_generation": "/nix/store/kaya613igykx46ffvr4d88j05x03p1wd-onixos-system-britton-mac-pro",
        "onixos_generation_number": 58,
        "package_store_path": "/nix/store/a89kwj6y51qm644b714ncw1iri8dkw6f-onix-noble-qwen3-serve",
        "package_binary_bytes": 2810448,
        "net_closure_delta_bytes": 11192,
        "same_binary_and_noble_store_dual_silicon": True,
        "gb10_device_name": "NVIDIA GB10 (sm_121 Noble PTX 8.8)",
        "gb10_zero_dep_cuda_driver": True,
        "gb10_all_arenas_pure_device_mem_cuMemAlloc_v2": True,
        "gb10_qwen3_4b_initial_managed_tps": 54.96,
        "gb10_qwen3_4b_device_mem_sm121_schedule_tps": 74.65,
        "gb10_qwen3_4b_suffix_spec_add_tps": 80.53,
        "gb10_qwen3_4b_radix_cold_pf_ms": 381.5,
        "gb10_qwen3_4b_radix_warm_pf_ms": 38.3,
        "gb10_qwen3_4b_parity_b1_and_radix": True,
        "gb10_qwen3_4b_token_identical_to_m2_ultra": True,
        "gb10_qwen3_4b_b8_agg_tps": 90.57,
        "gb10_deepseek_v2_lite_mla_absorb_q4_tps": 95.22,
        "gb10_deepseek_v2_lite_mla_absorb_q4_parity_b1_and_radix": True,
        "gb10_deepseek_v2_lite_mla_absorb_q4_b16_agg_tps": 131.33,
        "gb10_deepseek_v2_lite_mla_absorb_q4_all_slots_identical": True,
        "gb10_deepseek_v2_lite_mla_absorb_q2_moe_weights_gb": 4.88,
        "gb10_deepseek_v2_lite_mla_absorb_q2_moe_tps": 101.86,
        "gb10_deepseek_v2_lite_mla_absorb_q2_moe_parity_b1_and_radix": True,
        "gb10_deepseek_v2_lite_live_http_tps": 75.25,
        "gb10_sub4bit_q2_max_abs_err": 0.0,
        "gb10_sub4bit_ternary158_max_abs_err": 0.0,
        "cross_silicon_m2_ultra_to_gb10_disagg_mla_latent_kv_compression_x": 35.07,
        "cross_silicon_m2_ultra_to_gb10_disagg_mla_latent_kv_valid_http": 200,
        "cross_silicon_m2_ultra_to_gb10_disagg_mla_latent_kv_tampered_http": 403,
        "local_size_contract_bugs_fixed_on_silicon": 4,
        "m2_ultra_gen58_qwen3_4b_live_http_tps": 179.86,
        "m2_ultra_gen58_qwen3_coder_30b_live_http_tps": 121.24,
        "m2_ultra_gen58_deepseek_v2_lite_live_http_tps": 130.35,
        "m2_ultra_honest_rejection_0_6b_draft_on_30b_moe_tps": 49.88,
        "m2_ultra_30b_moe_vanilla_auto_tps": 104.51,
        "failed_systemd_units": 0,
        "macos_host_hardware_online": False,
    },
    "stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59": {
        "noble_lang_commit": "b964b6b6",
        "onix_darwin_commit": "b4c8647",
        "onix_core_commit": "757fcfaf",
        "onixos_generation": "/nix/store/pgwxd54afbxdq723hjkdwwm5rd69lyyb-onixos-system-britton-mac-pro",
        "onixos_generation_number": 59,
        "package_store_path": "/nix/store/d73nh3y28i9k6ry4cs78y48hb2k873m8-onix-noble-qwen3-serve",
        "package_binary_bytes": 2882720,
        "net_closure_delta_bytes": 72272,
        "tcb_hygiene_gates_passed": 20,
        "tcb_loc_growth": 0,
        "lean435_vc_cert_passed": True,
        "gb10_ptxas_sm121a_kernels_passed": 53,
        "gb10_live_ptx_modules_loaded": 53,
        "gb10_live_coopmat_q4_arch2053_max_abs_err": 1.1444092e-5,
        "gb10_qwen3_4b_no_graph_tps": 75.46,
        "gb10_qwen3_4b_cuda_graph_tps": 81.47,
        "gb10_qwen3_4b_burst8_parity_exact": True,
        "gb10_qwen3_4b_b8_scalar_tps": 93.76,
        "gb10_qwen3_4b_b8_tensor_core_arch2053_tps": 132.32,
        "gb10_qwen3_4b_b16_scalar_tps": 90.44,
        "gb10_qwen3_4b_b16_tensor_core_arch2053_tps": 218.77,
        "gb10_qwen3_4b_b16_prefill_scalar_ms": 4722.6,
        "gb10_qwen3_4b_b16_prefill_tensor_core_ms": 2055.2,
        "gb10_deepseek_v2_lite_no_graph_tps": 94.84,
        "gb10_deepseek_v2_lite_cuda_graph_tps": 101.96,
        "gb10_deepseek_v2_lite_q2_moe_cuda_graph_tps": 109.47,
        "gb10_deepseek_v2_lite_b16_scalar_tps": 135.83,
        "gb10_deepseek_v2_lite_b16_tensor_core_arch2053_tps": 163.30,
        "gb10_deepseek_v2_lite_radix_warm_pf_ms": 32.6,
        "gb10_deepseek_v2_lite_suffix_spec_parity_b1_and_radix": True,
        "m2_ultra_qwen3_4b_burst1_tps": 146.36,
        "m2_ultra_qwen3_4b_burst8_tps": 150.59,
        "m2_ultra_qwen3_4b_burst8_parity_exact": True,
        "m2_ultra_deepseek_v2_lite_burst1_tps": 148.48,
        "m2_ultra_deepseek_v2_lite_burst8_tps": 152.26,
        "m2_ultra_deepseek_v2_lite_burst8_parity_exact": True,
        "m2_ultra_qwen3_coder_30b_burst1_tps": 104.19,
        "m2_ultra_qwen3_coder_30b_burst8_tps": 105.93,
        "m2_ultra_qwen3_coder_30b_burst8_parity_exact": True,
        "disagg_gb10_to_m2_ultra_live_layers": 27,
        "disagg_gb10_to_m2_ultra_q8_compression_x": 35.07,
        "disagg_gb10_to_m2_ultra_q8_import_ms": 0.18,
        "disagg_gb10_to_m2_ultra_q8_decode_tps": 153.92,
        "disagg_gb10_to_m2_ultra_q8_exact_match_vs_local_m2u": True,
        "disagg_gb10_to_m2_ultra_fp32_compression_x": 8.89,
        "disagg_gb10_to_m2_ultra_fp32_import_ms": 0.03,
        "disagg_gb10_to_m2_ultra_fp32_decode_tps": 153.97,
        "disagg_gb10_to_m2_ultra_fp32_exact_match_vs_local_m2u": True,
        "disagg_gb10_to_m2_ultra_tamper_1byte_http": 403,
        "m2_ultra_gen59_live_ports_ok": 3,
        "failed_systemd_units": 0,
        "deepseek_v4_1_flash_weights_present_on_spark_e442": False,
        "macos_host_hardware_online": False,
    },
    "stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60": {
        "noble_lang_commit": "63120a16",
        "onix_darwin_commit": "ef660e3",
        "onix_core_commit": "fb6bfaf3",
        "onixos_generation": "/nix/store/x21l65zlnxd1adczcd3p3y88b1bhbgg8-onixos-system-britton-mac-pro",
        "onixos_generation_number": 60,
        "package_store_path": "/nix/store/a91p9rgrc6da30g87v17d806fvfacv5q-onix-noble-qwen3-serve",
        "package_binary_bytes": 3060072,
        "net_closure_delta_bytes": 177352,
        "tcb_hygiene_gates_passed": 20,
        "tcb_loc_growth": 0,
        "lean435_vc_cert_passed": True,
        "noble_store_manifest_schema": "noble-universal-gpu-store-manifest/v2",
        "noble_store_manifest_blake3": "3e7026a64ed6009a",
        "noble_store_castore_envelopes_verified": 217,
        "noble_store_standalone_fn_nodes": 159,
        "noble_store_composed_fn_chains": 12,
        "noble_store_single_kernel_hotswap_dedup_reused": 158,
        "noble_store_fn_1byte_tamper_rejected": True,
        "noble_store_chain_1byte_tamper_rejected": True,
        "live_compose_valid_http": 200,
        "live_compose_1char_tamper_http": 403,
        "live_compose_unadmitted_fn_http": 403,
        "gb10_qwen3_4b_4warp_64x64_arch2053_max_abs_err": 1.1444092e-5,
        "gb10_qwen3_4b_b8_4warp_tps": 157.68,
        "gb10_qwen3_4b_b16_4warp_tps": 269.32,
        "gb10_qwen3_4b_b16_speedup_vs_scalar_x": 2.98,
        "gb10_qwen3_4b_1m_target_tokens": 1048576,
        "gb10_qwen3_4b_1m_full_kv_fp16_gb": 144.0,
        "gb10_qwen3_4b_1m_noble_kv_q4_mb": 13.5,
        "gb10_qwen3_4b_1m_kv_compression_x": 10923.0,
        "gb10_qwen3_4b_1m_peak_vram_gb": 2.12,
        "gb10_qwen3_4b_1m_seg_tok_s": 1021.3,
        "gb10_qwen3_4b_1m_nan_count": 0,
        "gb10_qwen3_4b_1m_base_pass_pct": 0.0,
        "gb10_qwen3_4b_1m_noble_pass_pct": 100.0,
        "gb10_qwen3_06b_64k_seg_tok_s": 4236.9,
        "gb10_qwen3_06b_64k_peak_vram_gb": 0.32,
        "m2_ultra_qwen3_4b_512k_target_tokens": 524288,
        "m2_ultra_qwen3_4b_512k_full_kv_fp16_gb": 72.0,
        "m2_ultra_qwen3_4b_512k_noble_kv_q4_mb": 13.5,
        "m2_ultra_qwen3_4b_512k_kv_compression_x": 5461.0,
        "m2_ultra_qwen3_4b_512k_peak_vram_gb": 2.12,
        "m2_ultra_qwen3_4b_512k_seg_tok_s": 682.8,
        "m2_ultra_qwen3_4b_512k_nan_count": 0,
        "m2_ultra_qwen3_4b_512k_base_pass_pct": 0.0,
        "m2_ultra_qwen3_4b_512k_noble_pass_pct": 100.0,
        "m2_ultra_qwen3_06b_64k_seg_tok_s": 4158.1,
        "m2_ultra_gen60_live_ports_ok": 3,
        "failed_systemd_units": 0,
    },
    "stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61": {
        "noble_lang_commit": "3e668b55",
        "onix_darwin_commit": "ad75bf5",
        "onix_core_commit": "74b33e0b",
        "onixos_generation": "/nix/store/gia5spvxisj6pmkhas0km01jp4ghvlsx-onixos-system-britton-mac-pro",
        "onixos_generation_number": 61,
        "package_store_path": "/nix/store/qw4vb2h73pvd3jb8qfv7jfwpzd30fmna-onix-noble-qwen3-serve",
        "package_binary_bytes": 3286816,
        "net_closure_delta_bytes": 226744,
        "tcb_hygiene_gates_passed": 20,
        "tcb_loc_growth": 0,
        "lean435_vc_cert_passed": True,
        "khronos_spirv_val_shaders_passed": 55,
        "gb10_ptxas_sm121a_shaders_passed": 55,
        "gb10_live_ptx_modules_loaded": 55,
        "noble_store_manifest_schema": "noble-universal-gpu-store-manifest/v2",
        "noble_store_manifest_blake3": "9d19ee3c3a10accd",
        "noble_store_castore_envelopes_verified": 223,
        "noble_store_standalone_fn_nodes": 165,
        "noble_store_composed_fn_chains": 12,
        "noble_store_fn_fusions_verified": 6,
        "noble_store_single_kernel_hotswap_dedup_reused": 164,
        "live_hotswap_bad_contract_http": 403,
        "live_hotswap_bad_spirv_http": 403,
        "live_hotswap_valid_http": 200,
        "live_hotswap_swap_compile_ms": 3.63,
        "live_hotswap_zero_downtime": True,
        "live_hotswap_reused_castore_nodes": 164,
        "live_hotswap_updated_chains": 3,
        "live_hotswap_unchanged_chains": 9,
        "live_hotswap_post_chat_exact_42": True,
        "p2p_store_delta_sync_m2u_to_gb10_reused": 186,
        "p2p_store_delta_sync_m2u_to_gb10_fetched": 1,
        "p2p_store_delta_sync_m2u_to_gb10_dedup_pct": 99.47,
        "p2p_store_delta_sync_m2u_to_gb10_bytes": 2199,
        "p2p_store_delta_sync_m2u_to_gb10_ms": 20.87,
        "disagg_openai_chat_gb10_to_m2u_zero_reprefill": True,
        "disagg_openai_chat_gb10_to_m2u_wire_bytes": 520344,
        "disagg_openai_chat_gb10_to_m2u_import_ms": 0.30,
        "disagg_openai_chat_gb10_to_m2u_decode_tps": 152.61,
        "disagg_openai_chat_gb10_to_m2u_exact_parity": True,
        "gb10_qwen3_4b_arch2053_v2_max_abs_err": 1.1444092e-5,
        "gb10_qwen3_4b_b8_arch2053_v2_tps": 263.71,
        "gb10_qwen3_4b_b16_arch2053_v2_tps": 442.30,
        "gb10_qwen3_4b_4m_target_tokens": 4194304,
        "gb10_qwen3_4b_4m_full_kv_fp16_gb": 576.0,
        "gb10_qwen3_4b_4m_noble_kv_q4_mb": 13.5,
        "gb10_qwen3_4b_4m_kv_compression_x": 43691.0,
        "gb10_qwen3_4b_4m_peak_vram_gb": 2.12,
        "gb10_qwen3_4b_4m_seg_tok_s": 1601.0,
        "gb10_qwen3_4b_4m_cum_time_s": 2632.4,
        "gb10_qwen3_4b_4m_nan_count": 0,
        "gb10_qwen3_4b_4m_base_pass_pct": 0.0,
        "gb10_qwen3_4b_4m_static_prefix_pass_pct": 0.0,
        "gb10_qwen3_4b_4m_noble_dynamic_pass_pct": 100.0,
        "gb10_qwen3_4b_4m_dynamic_needles_recalled": 5,
        "gb10_qwen3_4b_4m_arch60_gpu_dispatches": 180,
        "m2_ultra_qwen3_4b_1m_target_tokens": 1048576,
        "m2_ultra_qwen3_4b_1m_full_kv_fp16_gb": 144.0,
        "m2_ultra_qwen3_4b_1m_noble_kv_q4_mb": 13.5,
        "m2_ultra_qwen3_4b_1m_kv_compression_x": 10923.0,
        "m2_ultra_qwen3_4b_1m_peak_vram_gb": 2.12,
        "m2_ultra_qwen3_4b_1m_seg_tok_s": 1012.5,
        "m2_ultra_qwen3_4b_1m_cum_time_s": 1039.7,
        "m2_ultra_qwen3_4b_1m_nan_count": 0,
        "m2_ultra_qwen3_4b_1m_base_pass_pct": 0.0,
        "m2_ultra_qwen3_4b_1m_static_prefix_pass_pct": 0.0,
        "m2_ultra_qwen3_4b_1m_noble_dynamic_pass_pct": 100.0,
        "m2_ultra_gen61_live_ports_ok": 3,
        "failed_systemd_units": 0,
    },
    "stage19_noble_wave16_universal_live_inference_gen62": {
        "noble_lang_commit": "43f53c1d",
        "onix_darwin_commit": "6550a8a",
        "onix_core_commit": "154cd34c",
        "onixos_generation": "/nix/store/m6j4l8523xaxp3vv8l8m7xfqm7kcmf7b-onixos-system-britton-mac-pro",
        "onixos_generation_number": 62,
        "package_store_path": "/nix/store/c2g3svm5828npxdsd3aw9i2sj34pywbv-onix-noble-qwen3-serve",
        "package_binary_bytes": 3291776,
        "net_closure_delta_bytes": 4960,
        "tcb_hygiene_gates_passed": 21,
        "tcb_loc_growth": 0,
        "lean435_vc_cert_passed": True,
        "khronos_spirv_val_shaders_passed": 58,
        "gb10_ptxas_sm121a_shaders_passed": 58,
        "gb10_live_ptx_modules_loaded": 58,
        "noble_store_manifest_schema": "noble-universal-gpu-store-manifest/v2",
        "noble_store_manifest_blake3": "07d1e072030a5be7",
        "noble_store_castore_envelopes_verified": 232,
        "noble_store_standalone_fn_nodes": 174,
        "noble_store_composed_fn_chains": 12,
        "noble_store_fn_fusions_verified": 6,
        "track16a_live_oversized_chat_prompt_tokens": 6223,
        "track16a_live_oversized_chat_budget_slots": 4096,
        "track16a_live_oversized_chat_laps_scored": 3,
        "track16a_live_oversized_chat_promoted_spans": 6,
        "track16a_live_oversized_chat_promoted_slots": 192,
        "track16a_live_oversized_chat_peak_attn_mass": 9.5194,
        "track16a_live_oversized_chat_overwritten_ring_recall": True,
        "track16b_m2u_deepseek_v2_lite_b16_baseline_tps": 217.56,
        "track16b_m2u_deepseek_v2_lite_b16_wave16_tps": 403.67,
        "track16b_m2u_deepseek_v2_lite_b16_gain_pct": 85.5,
        "track16b_m2u_deepseek_v2_lite_b16_exact_b1_parity": True,
        "track16b_m2u_qwen3_coder_30b_b16_baseline_tps": 145.75,
        "track16b_m2u_qwen3_coder_30b_b16_wave16_tps": 321.18,
        "track16b_m2u_qwen3_coder_30b_b16_gain_pct": 120.4,
        "track16b_m2u_qwen3_coder_30b_b16_exact_b1_parity": True,
        "track16b_gb10_deepseek_v2_lite_b1_tps": 57.84,
        "track16b_gb10_deepseek_v2_lite_b16_tps": 294.39,
        "track16b_gb10_deepseek_v2_lite_b16_scaling_x": 5.09,
        "track16b_gb10_deepseek_v2_lite_b16_exact_b1_parity": True,
        "track16c_gqa_q4_disagg_gb10_to_m2u_prompt_tokens": 505,
        "track16c_gqa_q4_disagg_gb10_to_m2u_wire_bytes": 27924480,
        "track16c_gqa_q4_disagg_gb10_to_m2u_import_ms": 1.11,
        "track16c_gqa_q4_disagg_gb10_to_m2u_zero_reprefill": True,
        "track16c_gqa_q4_disagg_gb10_to_m2u_exact_parity": True,
        "track16c_gqa_q4_disagg_1byte_tamper_http": 403,
        "track16c_auto_threshold_short_26t_local_routed": False,
        "track16c_auto_threshold_long_505t_remote_routed": True,
        "track16c_auto_threshold_long_exact_parity": True,
        "track16d_live_qwen3_4b_novel_burst8_tps": 142.79,
        "track16d_live_qwen3_4b_suffix_spec_tps": 177.18,
        "track16d_live_qwen3_30b_moe_code_tps": 118.02,
        "track16d_live_deepseek_v2_lite_novel_burst8_tps": 147.30,
        "track16d_live_deepseek_v2_lite_suffix_spec_tps": 167.39,
        "m2_ultra_gen62_live_ports_ok": 3,
        "failed_systemd_units": 0,
    },
    "stage20_noble_wave17_inference_leap_gen65": {
        "onix_darwin_commits": ["f43fbe4", "fcbff1f", "0589b61", "8eac448"],
        "onix_core_commit": "95ca4277",
        "onixos_generation": "/nix/store/n9ayj2n8fxa8gqzyn1xzpjn51rkzs6wf-onixos-system-britton-mac-pro",
        "onixos_generation_number": 65,
        "package_store_path": "/nix/store/rnxzd3vbnlgp5gwqfdf3ahqdwhqc7v9c-onix-noble-qwen3-serve",
        "tcb_rx_ratchet_passed": True,
        "tcb_rx_compile_fail_forgery_proofs": 3,
        "tcb_noble_npkg_amx_unsafe_count": 0,
        "tcb_prot_exec_sites": 1,
        "m2_ultra_ultrafusion_vulkan_barrier_5of5_deterministic": True,
        "track17a_gb10_qwen3_4b_770t_prefill_ms": 550.5,
        "track17a_gb10_qwen3_4b_prefill_tps": 1398.7,
        "track17a_gb10_qwen3_4b_prefill_speedup_vs_w16": 14.65,
        "track17a_gb10_qwen3_4b_needle_recalled": True,
        "track17a_m2u_qwen3_4b_879t_prefill_ms": 945.3,
        "track17a_m2u_qwen3_4b_prefill_tps": 929.9,
        "track17a_m2u_qwen3_4b_prefill_speedup_vs_gen62": 3.80,
        "track17a_m2u_qwen3_4b_needle_recalled": True,
        "track17a_m2u_qwen3_coder_30b_1003t_prefill_ms": 3170.8,
        "track17a_m2u_qwen3_coder_30b_prefill_tps": 316.3,
        "track17a_m2u_qwen3_coder_30b_needle_recalled": True,
        "track17a_m2u_deepseek_v2_lite_976t_prefill_ms": 2617.1,
        "track17a_m2u_deepseek_v2_lite_prefill_tps": 372.9,
        "track17a_m2u_deepseek_v2_lite_needle_recalled": True,
        "track17a_m2u_oversized_6526t_wall_s": 13.98,
        "track17a_m2u_oversized_6526t_decode_tps": 69.13,
        "track17b_m2u_qwen3_4b_live_http_b8_batch_size": 8,
        "track17b_m2u_qwen3_4b_live_http_b8_agg_decode_tps": 240.08,
        "track17b_m2u_qwen3_4b_live_http_b8_wall_ms": 2001,
        "track17b_m2u_qwen3_coder_30b_live_http_b8_batch_size": 8,
        "track17b_m2u_qwen3_coder_30b_live_http_b8_agg_decode_tps": 246.93,
        "track17b_m2u_qwen3_coder_30b_live_http_b8_wall_ms": 1388,
        "track17b_m2u_deepseek_v2_lite_live_http_b8_batch_size": 8,
        "track17b_m2u_deepseek_v2_lite_live_http_b8_agg_decode_tps": 377.28,
        "track17b_m2u_deepseek_v2_lite_live_http_b8_wall_ms": 1154,
        "track17b_m2u_mixed_json_and_sse_8of8_ok": True,
        "track17c_m2u_draft_06b_to_4b_exact_parity": True,
        "track17c_m2u_draft_06b_to_4b_mean_accepted": 2.50,
        "track17c_m2u_draft_06b_to_4b_tps": 59.87,
        "track17c_m2u_solo_4b_burst8_tps": 147.17,
        "track17c_opt_in_only_draft_model_dir_wired": True,
        "track17d_live_sampling_same_seed_identical": True,
        "track17d_live_sampling_diff_seed_distinct": True,
        "m2_ultra_gen65_live_ports_ok": 3,
        "failed_systemd_units": 0,
    },
    "stage21_noble_wave18_hyperopt_gen66": {
        "noble_lang_commits": ["d9ebc5324", "7031cab2"],
        "onix_darwin_commit": "c46b381",
        "onix_core_commit": "dca9ea5a",
        "onixos_generation": "/nix/store/712j67n7yxmqlmcx3pywrj05qh2qxlmx-onixos-system-britton-mac-pro",
        "onixos_generation_number": 66,
        "package_store_path": "/nix/store/shbnmxxsnz40df6bpldrn1qq5622xx2b-onix-noble-qwen3-serve",
        "noble_store_manifest_blake3": "3cc6a70cd8e8101e",
        "noble_store_castore_envelopes": 247,
        "noble_store_fn_nodes": 189,
        "universal_spirv_slices_spirv_val_pass": 63,
        "universal_metal_slices_admitted": 63,
        "universal_ptx_slices_ptxas_sm121a_pass": 63,
        "nssa_gpu_vc_lean435_pass": 59,
        "tcb_rx_ratchet_passed": True,
        "tcb_rx_compile_fail_forgery_proofs": 3,
        "tcb_noble_npkg_amx_unsafe_count": 0,
        "tcb_noble_lang_loc_delta": 0,
        "arch48_v3_zero_sram_24reg_0ulp_bit_exact": True,
        "m2u_qwen3_4b_fused_qkv_dispatches_saved_per_tok": 72,
        "m2u_qwen3_4b_live_solo_burst8_tps": 147.69,
        "m2u_qwen3_4b_live_http_b8_prefill_ms": 719.0,
        "m2u_qwen3_4b_live_http_b8_agg_decode_tps": 239.68,
        "m2u_qwen3_coder_30b_fused_qkv_dispatches_saved_per_tok": 96,
        "m2u_qwen3_coder_30b_solo_burst8_tps": 105.21,
        "m2u_qwen3_coder_30b_live_solo_suffix_spec_tps": 109.67,
        "m2u_qwen3_coder_30b_live_http_b8_agg_decode_tps": 275.20,
        "m2u_qwen3_coder_30b_b16_agg_decode_tps": 315.24,
        "m2u_qwen3_coder_30b_b16_exact_b1_parity": True,
        "m2u_deepseek_v2_lite_solo_burst8_tps": 159.08,
        "m2u_deepseek_v2_lite_live_solo_suffix_spec_tps": 164.89,
        "m2u_deepseek_v2_lite_b16_agg_decode_tps": 383.02,
        "m2u_deepseek_v2_lite_b16_exact_b1_parity": True,
        "gb10_qwen3_4b_baseline_tps": 80.67,
        "gb10_qwen3_4b_fused_qkv_tps": 83.90,
        "gb10_qwen3_4b_b8_agg_decode_tps": 263.07,
        "gb10_qwen3_4b_b16_agg_decode_tps": 441.73,
        "gb10_ptx_modules_loaded_live": 63,
        "m2_ultra_gen66_5of5_deterministic_all3_ports": True,
        "m2_ultra_gen66_live_ports_ok": 3,
        "failed_systemd_units": 0,
    },
    "stage22_noble_wave19_coopmat_b16_gen67": {
        "noble_lang_commit": "f778b8bc",
        "onix_darwin_commit": "9e3401d",
        "onix_core_commit": "5d16b442",
        "onixos_generation": "/nix/store/r14hn1wjnh0c615s89nwz4yyn61cf48q-onixos-system-britton-mac-pro",
        "onixos_generation_number": 67,
        "package_store_path": "/nix/store/602kr5x1dyk7c7h7w41ra2syzp59rjy2-onix-noble-qwen3-serve",
        "noble_store_manifest_blake3": "c210fdb0e1adcef9be5a9747c6297aab6f4ee7851498518f1f4c03522248db66",
        "noble_store_castore_envelopes": 250,
        "noble_store_fn_nodes": 192,
        "noble_store_fn_chains": 12,
        "noble_store_fn_fusions": 6,
        "universal_spirv_slices_spirv_val_pass": 64,
        "universal_metal_slices_admitted": 64,
        "universal_ptx_slices_ptxas_sm121a_pass": 64,
        "tcb_rx_ratchet_passed": True,
        "tcb_rx_compile_fail_forgery_proofs": 3,
        "tcb_noble_npkg_amx_unsafe_count": 0,
        "tcb_noble_lang_loc_delta": 0,
        "arch69_v3_tile_shape": "32N x 16B x 128K coalesced uvec4 + stride 132/36 + FP16 dequant",
        "arch69_v3_default_batch_range": "10..31",
        "m2u_qwen3_4b_b16_baseline_tps": 238.73,
        "m2u_qwen3_4b_b16_wave19_tps": 399.52,
        "m2u_qwen3_4b_b16_wave19_peak_tps": 400.64,
        "m2u_qwen3_4b_b16_prefill_ms": 1108.3,
        "m2u_qwen3_4b_b16_exact_b1_parity": True,
        "m2u_qwen3_4b_live_http_b16_wall_tps": 284.31,
        "m2u_qwen3_coder_30b_b16_baseline_tps": 314.38,
        "m2u_qwen3_coder_30b_b16_wave19_tps": 399.56,
        "m2u_qwen3_coder_30b_b16_prefill_ms": 1116.4,
        "m2u_qwen3_coder_30b_b16_exact_b1_parity": True,
        "m2u_qwen3_coder_30b_live_http_b16_wall_tps": 241.08,
        "m2u_deepseek_v2_lite_b16_baseline_tps": 383.24,
        "m2u_deepseek_v2_lite_b16_wave19_tps": 498.46,
        "m2u_deepseek_v2_lite_b16_prefill_ms": 775.5,
        "m2u_deepseek_v2_lite_b16_exact_b1_parity": True,
        "m2u_deepseek_v2_lite_live_http_b16_wall_tps": 336.41,
        "m2_ultra_gen67_5of5_deterministic_all3_ports": True,
        "m2_ultra_gen67_live_ports_ok": 3,
        "failed_systemd_units": 0,
    },
    "stage23_noble_wave20_prefill_gqa4h_gb10_gen68": {
        "noble_lang_commit": "ba1ad312",
        "onix_darwin_commit": "bcb7473",
        "onix_core_commit": "acdd1104",
        "onixos_generation": "/nix/store/lijhl9zxvywkshj7pc254blh10d5l94y-onixos-system-britton-mac-pro",
        "onixos_generation_number": 68,
        "package_store_path": "/nix/store/hf3r7gpdhwp1xv08ar6d06yp6jr2pka2-onix-noble-qwen3-serve",
        "noble_store_manifest_blake3": "b73234aeaaf67d894a5c477cd6e6a589c228338d50946f1f54b11bce27b7d257",
        "noble_store_castore_envelopes": 253,
        "noble_store_fn_nodes": 195,
        "noble_store_fn_chains": 12,
        "noble_store_fn_fusions": 6,
        "universal_spirv_slices_spirv_val_pass": 65,
        "universal_metal_slices_admitted": 65,
        "universal_ptx_slices_ptxas_sm121a_pass": 65,
        "tcb_rx_ratchet_passed": True,
        "tcb_rx_compile_fail_forgery_proofs": 3,
        "tcb_noble_npkg_amx_unsafe_count": 0,
        "tcb_noble_lang_loc_delta": 0,
        "arch53_v4_tile_shape": "64N x 64B x 64K 8-SG (256T) uvec2 W + stride=68 + FP16 dequant, unified (N/64, B/64) grid",
        "arch70_kernel": "noble_gqa_attn_4h_q4kv_batch_d128.nssa.gpu (4-head GQA Q4-KV, 4x fewer KV reads, TV <1e-5 vs arch 45)",
        "gb10_ptx_ld_global_nc_enabled": True,
        "m2u_qwen3_4b_prefill_1696t_baseline_ms": 2034.2,
        "m2u_qwen3_4b_prefill_1696t_wave20_ms": 1788.2,
        "m2u_qwen3_4b_prefill_1696t_wave20_tps": 948.4,
        "m2u_qwen3_4b_stream_4096t_baseline_tps": 885.2,
        "m2u_qwen3_4b_stream_4096t_wave20_tps": 961.2,
        "m2u_qwen3_4b_stream_4096t_recall_pct": 100.0,
        "m2u_qwen3_4b_b16_wave20_tps": 401.18,
        "m2u_qwen3_4b_b16_exact_b1_parity": True,
        "m2u_qwen3_4b_live_http_b16_wall_tps": 306.44,
        "m2u_qwen3_coder_30b_b16_wave20_tps": 398.95,
        "m2u_qwen3_coder_30b_b16_exact_b1_parity": True,
        "m2u_qwen3_coder_30b_live_http_b16_wall_tps": 281.15,
        "m2u_deepseek_v2_lite_b16_wave20_tps": 496.11,
        "m2u_deepseek_v2_lite_b16_exact_b1_parity": True,
        "m2u_deepseek_v2_lite_live_http_b16_wall_tps": 365.73,
        "gb10_ptx_modules_loaded_live": 65,
        "gb10_qwen3_4b_b1_baseline_tps": 83.90,
        "gb10_qwen3_4b_b1_wave20_tps": 85.16,
        "gb10_qwen3_4b_prefill_1696t_baseline_ms": 1422.1,
        "gb10_qwen3_4b_prefill_1696t_wave20_ms": 1306.5,
        "gb10_qwen3_4b_prefill_1696t_wave20_tps": 1298.1,
        "gb10_qwen3_4b_stream_4096t_wave20_tps": 1022.8,
        "gb10_qwen3_4b_stream_4096t_recall_pct": 100.0,
        "gb10_qwen3_4b_b16_wave20_tps": 441.16,
        "gb10_qwen3_4b_b16_exact_b1_parity": True,
        "m2_ultra_gen68_5of5_deterministic_all3_ports": True,
        "m2_ultra_gen68_live_ports_ok": 3,
        "failed_systemd_units": 0,
    },
    "stage24_noble_wave21_flash2_b64_meta_fused_gen69": {
        "noble_lang_commit": "e8a66e75",
        "onix_darwin_commit": "2dfd1c7",
        "onix_core_commit": "c98e2caa",
        "onixos_generation": "/nix/store/zmda2hhn3hjfq6blmnwl9qsayp12ay6x-onixos-system-britton-mac-pro",
        "onixos_generation_number": 69,
        "package_store_path": "/nix/store/wxygs9wl802rq6bzm4g3mv57arwl1kb1-onix-noble-qwen3-serve",
        "noble_store_manifest_blake3": "6db051cc8682663862f9f018016a41be10c231164ee14db443f52a7eea75bf40",
        "noble_store_castore_envelopes": 271,
        "noble_store_fn_nodes": 213,
        "noble_store_fn_chains": 12,
        "noble_store_fn_fusions": 6,
        "universal_spirv_slices_spirv_val_pass": 71,
        "universal_metal_slices_admitted": 71,
        "universal_ptx_slices_ptxas_sm121a_pass": 71,
        "tcb_rx_ratchet_passed": True,
        "tcb_rx_compile_fail_forgery_proofs": 3,
        "tcb_noble_npkg_amx_unsafe_count": 0,
        "tcb_noble_lang_loc_delta": 0,
        "wave21_kernels": "arch 71 Flash2 8Tx4H prefill + arch 72/73 1-dispatch batched BF16/Q8 MoE routers + arch 74/75/76 slot_meta batched RoPE/K-fused/V-Q4 + arch 23 wg_id.z batched argmax",
        "m2u_b32_coopmat_crossover": "arch 69 v3 32x16x128 for B=10..=48, arch 53 v4 64x64x64 for B>=49 (0% tile waste at B=16,32,64)",
        "b64_rope_kv_argmax_dispatches_before": 9280,
        "b64_rope_kv_argmax_dispatches_after": 109,
        "m2u_qwen3_4b_stream_4096t_wave21_tps": 983.0,
        "m2u_qwen3_4b_stream_4096t_recall_pct": 100.0,
        "m2u_qwen3_4b_b32_wave21_tps": 605.69,
        "m2u_qwen3_4b_b64_wave21_tps": 747.32,
        "m2u_qwen3_4b_b1_to_b64_exact_b1_parity": True,
        "m2u_qwen3_4b_live_http_b32_wall_tps": 317.58,
        "m2u_qwen3_coder_30b_b32_wave21_tps": 511.31,
        "m2u_qwen3_coder_30b_b64_wave21_tps": 574.92,
        "m2u_qwen3_coder_30b_b1_to_b64_exact_b1_parity": True,
        "m2u_qwen3_coder_30b_live_http_b32_wall_tps": 319.58,
        "m2u_deepseek_v2_lite_b32_wave21_tps": 608.80,
        "m2u_deepseek_v2_lite_b64_wave21_tps": 658.46,
        "m2u_deepseek_v2_lite_b1_to_b64_exact_b1_parity": True,
        "m2u_deepseek_v2_lite_live_http_b32_wall_tps": 401.25,
        "gb10_ptx_modules_loaded_live": 71,
        "gb10_qwen3_4b_b16_wave21_tps": 492.67,
        "gb10_qwen3_4b_b32_wave21_tps": 764.98,
        "gb10_qwen3_4b_b64_wave21_tps": 1031.24,
        "gb10_qwen3_4b_stream_4096t_wave21_tps": 1028.2,
        "gb10_qwen3_4b_b1_to_b64_exact_b1_parity": True,
        "m2_ultra_gen69_5of5_deterministic_all3_ports": True,
        "m2_ultra_gen69_live_ports_ok": 3,
        "failed_systemd_units": 0,
    },
    "stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72": {
        "noble_lang_commit": "8c4c737e",
        "onix_darwin_commit": "7268e3b",
        "onix_core_commit": "ea8d0eb2",
        "onixos_generation": "/nix/store/aqx1rv1a4yd4b9bg3dk0fv8gl7z91kn5-onixos-system-britton-mac-pro",
        "onixos_generation_number": 72,
        "package_store_path": "/nix/store/kgikwhdsk37hcwvx8slbpmiz64d5d8ms-onix-noble-qwen3-serve",
        "noble_store_manifest_blake3": "745829f0315b0a944123d85b0cc0fa1366280d4fac76a6ea62c38a8efbb44bc3",
        "noble_store_castore_envelopes": 295,
        "noble_store_fn_nodes": 237,
        "noble_store_fn_chains": 12,
        "noble_store_fn_fusions": 6,
        "universal_spirv_slices_spirv_val_pass": 79,
        "universal_metal_slices_admitted": 79,
        "universal_ptx_slices_ptxas_sm121a_pass": 79,
        "tcb_rx_ratchet_passed": True,
        "tcb_rx_compile_fail_forgery_proofs": 3,
        "tcb_noble_npkg_amx_unsafe_count": 0,
        "tcb_noble_lang_loc_delta": 0,
        "wave22_kernels": "arch 72 v2 4-token tiled BF16 LoRA/router GEMM + arch 77 ReLU^2 + arch 78 LayerNorm + arch 79 Mamba-2 Conv1d+SiLU + arch 80 v2 32-WG vec4 Mamba-2 SSD + L2 Grouped RMSNorm + arch 81 512E Sigmoid+Bias Router + arch 82 Batched LatentMoE ReLU^2 fc1 + arch 83 RWKV-7 6-way TokenShift + arch 84 v2 vec4 WKV7 Delta-Rule+GroupNorm+Gate",
        "nemotron_3_5_super_120b_model_id": "noble/nemotron-3.5-super-120b-a12b-4bit",
        "nemotron_3_5_super_120b_layers": 88,
        "nemotron_3_5_super_120b_kv_mb": 24.0,
        "nemotron_3_5_super_120b_b1_burst_tps": 25.82,
        "nemotron_3_5_super_120b_b4_tps": 63.85,
        "nemotron_3_5_super_120b_b8_tps": 69.24,
        "nemotron_3_5_super_120b_b16_tps": 111.46,
        "nemotron_3_5_super_120b_needle_562t_exact": True,
        "nemotron_3_5_super_120b_5of5_deterministic": True,
        "rwkv7_g1n_13_3b_model_id": "noble/rwkv7-g1n-13.3b-4bit",
        "rwkv7_g1n_13_3b_layers": 61,
        "rwkv7_g1n_13_3b_kv_mb": 0.0,
        "rwkv7_g1n_13_3b_b1_burst_tps": 39.29,
        "rwkv7_g1n_13_3b_b16_tps": 146.83,
        "rwkv7_g1n_13_3b_b32_tps": 208.21,
        "rwkv7_g1n_13_3b_b64_tps": 257.35,
        "rwkv7_g1n_13_3b_b1_to_b64_exact_b1_parity": True,
        "rwkv7_g1n_13_3b_needle_559t_exact": True,
        "rwkv7_g1n_13_3b_5of5_deterministic": True,
        "m2_ultra_gen72_live_ports_ok": 5,
        "failed_systemd_units": 0,
    },
    "stage26_noble_wave23_m2_ultra_superopt_gen73": {
        "noble_lang_commit": "10170253",
        "onix_darwin_commit": "f2327ad",
        "onix_core_commit": "e78fbcde",
        "rsi_lab_commit": "b87bde78",
        "onixos_generation": "/nix/store/pa7id99qmgscv5ngbxbpg48c4qk3wc04-onixos-system-britton-mac-pro",
        "onixos_generation_number": 75,
        "package_store_path": "/nix/store/lvf8s0gqxifmkxgj91v666m31fqphrpx-onix-noble-qwen3-serve",
        "noble_store_manifest_blake3": "ce35006672cc603772a73e0559621d58417fd1a1a5126c6e093aa504ff971ad1",
        "noble_store_castore_envelopes": 301,
        "noble_store_fn_nodes": 243,
        "noble_store_fn_chains": 12,
        "noble_store_fn_fusions": 6,
        "universal_spirv_slices_spirv_val_pass": 81,
        "universal_metal_slices_admitted": 81,
        "universal_ptx_slices_ptxas_sm121a_pass": 81,
        "tcb_rx_ratchet_passed": True,
        "tcb_rx_compile_fail_forgery_proofs": 3,
        "tcb_noble_npkg_amx_unsafe_count": 0,
        "tcb_apple_ane_unsafe_count": 0,
        "tcb_noble_lang_loc_delta": 0,
        "wave23_kernels": "arch 81 v2 128-lane parallel 512E Sigmoid+Bias Router + arch 31 v2 128-lane parallel Softmax Router + arch 84 v3 16KiB SRAM-cached 2-subgroup WKV7 Delta-Rule + arch 85 Fused Batched LayerNorm+TokenShift + arch 86 16-token zero-spill BF16 GEMM + arch 82 v2 & arch 63 v2 2-row/quarter-warp LatentMoE + arch 66 v2 batched 4-row 256-WG MoE down_reduce + fused ReLU^2 add_res=2 + arch 53 v5 & arch 69 v4 zero-hoist CoopMat + RWKV-7/Nemotron-H lockstep continuous HTTP batching + zero-unsafe RWKV-7 shared-prefix broadcast + sealed pure-core AneBinaryPoint (paoloanzn/ane-native#26)",
        "nemotron_3_5_super_120b_model_id": "noble/nemotron-3.5-super-120b-a12b-4bit",
        "nemotron_3_5_super_120b_b1_burst_tps": 42.55,
        "nemotron_3_5_super_120b_b1_cb_tps": 39.61,
        "nemotron_3_5_super_120b_b4_tps": 66.26,
        "nemotron_3_5_super_120b_b8_tps": 89.30,
        "nemotron_3_5_super_120b_b16_tps": 126.42,
        "nemotron_3_5_super_120b_live_http_b16_wall_tps": 78.89,
        "nemotron_3_5_super_120b_b1_to_b16_exact_b1_parity": True,
        "nemotron_3_5_super_120b_5of5_deterministic": True,
        "rwkv7_g1n_13_3b_model_id": "noble/rwkv7-g1n-13.3b-4bit",
        "rwkv7_g1n_13_3b_kv_mb": 0.0,
        "rwkv7_g1n_13_3b_b1_burst_tps": 45.84,
        "rwkv7_g1n_13_3b_b1_cb_tps": 44.73,
        "rwkv7_g1n_13_3b_b8_tps": 79.24,
        "rwkv7_g1n_13_3b_b16_tps": 145.56,
        "rwkv7_g1n_13_3b_b32_tps": 209.70,
        "rwkv7_g1n_13_3b_b64_tps": 267.45,
        "rwkv7_g1n_13_3b_live_http_b16_wall_tps": 108.19,
        "rwkv7_g1n_13_3b_b1_to_b64_exact_b1_parity": True,
        "rwkv7_g1n_13_3b_5of5_deterministic": True,
        "deepseek_v2_lite_b32_tps": 634.11,
        "deepseek_v2_lite_live_http_b16_wall_tps": 354.31,
        "deepseek_v2_lite_b1_to_b32_exact_b1_parity": True,
        "lattice_13node_5lab_5port_gate_passed": True,
        "lattice_rlvr_ledger_blake3": "17f4535033775a77af04ad241168881f180ddac28a7bbd785e9ce759d70a833b",
        "m2_ultra_gen73_live_ports_ok": 5,
        "failed_systemd_units": 0,
    },
    "stage27_noble_wave24_m2_ultra_superopt_gen77": {
        "noble_lang_commit": "86d3d1f10",
        "onix_darwin_commit": "0b778b1",
        "onix_core_commit": "a8bb72fb",
        "onixos_generation": "/nix/store/3g0lq54vl5djq0srwjjnf1r9y45h1n6d-onixos-system-britton-mac-pro",
        "onixos_generation_number": 77,
        "package_store_path": "/nix/store/3wi8awb9f7xcrnsyhk6jgbs4svmqfyba-onix-noble-qwen3-serve",
        "noble_store_manifest_blake3": "f2fc37a6f189f6390fd9897e95dfe28fc7f60619aea8d9d21afaab5a69b59ae1",
        "noble_store_castore_envelopes": 301,
        "noble_store_fn_nodes": 243,
        "noble_store_fn_chains": 12,
        "noble_store_fn_fusions": 6,
        "universal_spirv_slices_spirv_val_pass": 81,
        "universal_metal_slices_admitted": 81,
        "universal_ptx_slices_ptxas_sm121a_pass": 81,
        "tcb_rx_ratchet_passed": True,
        "tcb_rx_compile_fail_forgery_proofs": 3,
        "tcb_noble_npkg_amx_unsafe_count": 0,
        "tcb_apple_ane_unsafe_count": 0,
        "tcb_noble_lang_net_loc_delta": -18,
        "wave24_kernels": "arch 69 v7 8-SIMDgroup 1-acc (LocalSize 32x8x1, 16 dequants/thread, 2 vec4 X-loads, 15.125 KiB SRAM -> 16 SGs/core) routed across ALL B>=8 + universal zero-unsafe shared-prefix broadcast (broadcast_q4_kv_slot0 + broadcast_mla_latent_slot0 + broadcast_recurrent_slot0) across all 5 production model families",
        "qwen3_4b_b8_tps": 296.35,
        "qwen3_4b_b16_tps": 554.41,
        "qwen3_4b_b32_tps": 847.02,
        "qwen3_4b_b64_tps": 917.96,
        "qwen3_4b_b1_to_b64_exact_b1_parity": True,
        "qwen3_4b_live_http_b16_wall_tps": 398.75,
        "qwen3_coder_30b_live_http_b16_wall_tps": 329.17,
        "deepseek_v2_lite_b32_tps": 690.66,
        "deepseek_v2_lite_live_http_b16_wall_tps": 404.26,
        "deepseek_v2_lite_b1_to_b32_exact_b1_parity": True,
        "nemotron_3_5_super_120b_live_http_b16_wall_tps": 93.99,
        "rwkv7_g1n_13_3b_b8_tps": 103.59,
        "rwkv7_g1n_13_3b_b16_tps": 191.71,
        "rwkv7_g1n_13_3b_b32_tps": 266.53,
        "rwkv7_g1n_13_3b_b64_tps": 296.34,
        "rwkv7_g1n_13_3b_b64_q4_coopmat_ms": 172.836,
        "rwkv7_g1n_13_3b_live_http_b16_wall_tps": 139.61,
        "rwkv7_g1n_13_3b_b1_to_b64_exact_b1_parity": True,
        "all_5_ports_5of5_deterministic": True,
        "fleet_5port_combined_live_http_b16_wall_tps": 1365.78,
        "lattice_rlvr_ledger_blake3": "f3deba27ea7c5cd3daf3c42efbefd7ab691774926a39dee20d2264e5c4fbe04b",
        "lattice_13node_5lab_5port_gate_passed": True,
        "m2_ultra_gen77_live_ports_ok": 5,
    },
    "stage28_noble_wave25_m2_ultra_superopt_gen82": {
        "noble_lang_commit": "15d754560",
        "onix_darwin_commit": "3d03049",
        "onix_core_commit": "acb37373",
        "onixos_generation": "/nix/store/77jw4yz82jvkrdmkrp0km9ikg7ydpxqd-onixos-system-britton-mac-pro",
        "onixos_generation_number": 82,
        "package_store_path": "/nix/store/9nyawl4nax6fi1k4b4p93z82m4nvgbbc-onix-noble-qwen3-serve",
        "noble_store_manifest_blake3": "626411d3dbc92701829d5a28c00030e1827673be771d47d0134a92f20ac7b796",
        "noble_store_castore_envelopes": 301,
        "noble_store_fn_nodes": 243,
        "noble_store_fn_chains": 12,
        "noble_store_fn_fusions": 6,
        "universal_spirv_slices_spirv_val_pass": 81,
        "universal_metal_slices_admitted": 81,
        "universal_ptx_slices_ptxas_sm121a_pass": 81,
        "tcb_rx_ratchet_passed": True,
        "tcb_rx_compile_fail_forgery_proofs": 3,
        "tcb_noble_npkg_amx_unsafe_count": 0,
        "tcb_apple_ane_unsafe_count": 0,
        "wave25_kernels": "arch 53 v10 64N×32B×64K 8-SG 4-acc 14.75KiB (16 SGs/core, 1.00 MMA/load, coalesced uvec2 W + OpBitFieldUExtract ubfx, B-innermost L2 share) + arch 69 v7b OpBitFieldUExtract ubfx + grid-occupancy-aware dispatch_q4_batch (>=128 WGs at B>=24) + arch 86 SPV_KHR_cooperative_matrix BF16 GEMM (32N×16B×64K, 8.625KiB -> 24 SGs/core, linear/tanh/sigmoid epilogue, 2.41x faster RWKV7 BF16 LoRA) + arch 56 v2 5-way ILP MLA Flash8 (3 barriers, 2-SG merge) + unrolled 2-way ILP Q4 GEMV/SwiGLU templates",
        "qwen3_4b_b1_tps": 139.50,
        "qwen3_4b_b8_tps": 296.53,
        "qwen3_4b_b16_tps": 559.12,
        "qwen3_4b_b32_tps": 888.20,
        "qwen3_4b_b64_tps": 958.83,
        "qwen3_4b_b1_to_b64_exact_b1_parity": True,
        "qwen3_4b_live_http_b16_wall_tps": 410.01,
        "qwen3_coder_30b_b64_tps": 636.24,
        "qwen3_coder_30b_live_http_b16_wall_tps": 339.11,
        "deepseek_v2_lite_b1_tps": 148.63,
        "deepseek_v2_lite_b32_tps": 700.89,
        "deepseek_v2_lite_b64_tps": 738.80,
        "deepseek_v2_lite_live_http_b16_wall_tps": 430.90,
        "deepseek_v2_lite_b1_to_b64_exact_b1_parity": True,
        "nemotron_3_5_super_120b_live_http_b16_wall_tps": 98.07,
        "rwkv7_g1n_13_3b_b1_tps": 45.09,
        "rwkv7_g1n_13_3b_b8_tps": 109.62,
        "rwkv7_g1n_13_3b_b16_tps": 205.16,
        "rwkv7_g1n_13_3b_b32_tps": 282.42,
        "rwkv7_g1n_13_3b_b64_tps": 343.78,
        "rwkv7_g1n_13_3b_b64_q4_coopmat_ms": 155.443,
        "rwkv7_g1n_13_3b_b64_bf16_lora_ms": 12.198,
        "rwkv7_g1n_13_3b_live_http_b16_wall_tps": 151.36,
        "rwkv7_g1n_13_3b_b1_to_b64_exact_b1_parity": True,
        "all_5_ports_5of5_deterministic": True,
        "fleet_5port_combined_live_http_b16_wall_tps": 1429.45,
        "lattice_rlvr_ledger_blake3": "c55f7ff8f7409b6d97a385f8ca66a7723f3ac0805fa3ad36056c9102a7398761",
        "lattice_13node_5lab_5port_gate_passed": True,
        "m2_ultra_gen82_live_ports_ok": 5,
    },
    "stage29_noble_wave26_full_noble_store_v2_gen85": {
        "noble_lang_commit": "3f8bdbff0",
        "onix_darwin_commit": "381d97e",
        "onix_core_commit": "31be349a",
        "onixos_generation": "/nix/store/lgp537lzia3lb8ywmxg99lpa0896spsn-onixos-system-britton-mac-pro",
        "onixos_generation_number": 85,
        "package_store_path": "/nix/store/kgc0m7y4qy5ha5kx4kvn4v4s122pr3fi-onix-noble-qwen3-serve",
        "noble_store_manifest_blake3": "626411d3dbc92701829d5a28c00030e1827673be771d47d0134a92f20ac7b796",
        "noble_store_total_castore_envelopes": 342,
        "noble_store_code_castore_envelopes": 301,
        "noble_store_index_contracts_verified": 243,
        "noble_store_index_by_key_verified": 243,
        "noble_store_index_recipes_verified": 1,
        "noble_store_index_slots_verified": 1,
        "noble_store_index_outputs_verified": 1,
        "noble_store_model_slots_verified": 5,
        "noble_store_weights_shards_verified_total": 23,
        "noble_store_weights_bytes_verified_total": 105858515704,
        "noble_store_radix_kv_castore_verified": True,
        "noble_store_p2p_sync_cold_envelopes": 301,
        "noble_store_p2p_sync_warm_dedup_pct": 100.0,
        "tcb_rx_ratchet_passed": True,
        "tcb_rx_compile_fail_forgery_proofs": 3,
        "m2_ultra_gen85_live_ports_weights_verified": 5,
    },
    "stage30_noble_wave30_chunked_eagle3_mantle_gen88": {
        "noble_lang_commit": "2c2deea19",
        "onix_darwin_commit": "80cd4cc",
        "onix_core_commit": "fe60fb15",
        "onixos_generation": "/nix/store/87vdp5pl49rrkf37c0fwv3m89h1m20m8-onixos-system-britton-mac-pro",
        "package_store_path": "/nix/store/8ln945lc82mp5rblq8ipfm5ixwgijds5-onix-noble-qwen3-serve",
        "noble_store_manifest_blake3": "7a7ec8c1162972500c5f1dc7b0c0dc8c0daa62d5cc62f9baa447609c207bb7c5",
        "nssa_gpu_tv_tests_passed": 27,
        "universal_spirv_slices_spirv_val_pass": 81,
        "universal_metal_slices_admitted": 81,
        "universal_ptx_slices_ptxas_sm121a_pass": 81,
        "lean4_35_warning_as_error_pass": True,
        "coder30b_eagle3_6prompt_mean_tps": 164.44,
        "coder30b_eagle3_py_algo_tps": 210.21,
        "coder30b_eagle3_sse_chunks": 49,
        "coder30b_eagle3_sse_done": True,
        "nemotron_120b_chunked_c64_cold_pp_tps": 161.4,
        "nemotron_120b_cold_pp_speedup_vs_wave29_x": 3.75,
        "nemotron_120b_b1_tps": 41.50,
        "nemotron_120b_16tok_exact_parity": True,
        "rwkv7_13b_chunked_c64_cold_pp_tps": 310.6,
        "rwkv7_13b_cold_pp_speedup_vs_wave29_x": 6.75,
        "rwkv7_13b_b1_tps": 45.80,
        "rwkv7_13b_16tok_exact_parity": True,
        "noble_mantle_relocate_auto_stamped_mantleprov01": True,
        "all_5_ports_maps_nix_zero": True,
        "all_5_ports_env_nix_zero": True,
        "all_5_ports_maps_mantle": 165,
        "bpf_lsm_enforce_active": True,
        "m2_ultra_live_ports_ok": 5,
    },
    "stage31_noble_wave31_fleet_rising_tides_gen89": {
        "onix_darwin_commit": "d021be9",
        "onix_core_commit": "ce52e00c",
        "onixos_generation": "/nix/store/96fk22wc24j9l1fdbs2vlyw495rrizx5-onixos-system-britton-mac-pro",
        "package_store_path": "/nix/store/7xc01nqgdmdlpvw9x1fmnjv83viys9p9-onix-noble-qwen3-serve",
        "noble_store_manifest_blake3": "7a7ec8c1162972500c5f1dc7b0c0dc8c0daa62d5cc62f9baa447609c207bb7c5",
        "onix_darwin_unit_tests_passed": 14,
        "tcb_rx_ratchet_passed": True,
        "tcb_rx_compile_fail_forgery_proofs": 3,
        "verify_onixos_pure_suites_passed": 48,
        "verify_onixos_pure_services_tested": 87,
        "qwen3_4b_shared_sys_pp_speedup_x": 4.95,
        "qwen3_4b_exact_warm_pp_speedup_x": 47.7,
        "coder30b_eagle3_batched_kv_sync_bit_exact": True,
        "coder30b_shared_sys_wall_speedup_x": 5.31,
        "coder30b_exact_warm_wall_speedup_x": 9.42,
        "coder30b_eagle3_py_algo_decode_tps": 205.63,
        "coder30b_eagle3_sse_done": True,
        "deepseek_shared_sys_pp_speedup_x": 8.28,
        "deepseek_exact_warm_pp_speedup_x": 63.3,
        "nemotron120b_recurrent_shared_sys_pp_speedup_x": 5.70,
        "nemotron120b_recurrent_exact_warm_pp_speedup_x": 140.7,
        "rwkv7_13b_recurrent_shared_sys_pp_speedup_x": 5.43,
        "rwkv7_13b_recurrent_exact_warm_pp_speedup_x": 100.3,
        "rejected_scalar_fp32_moe_tp_t4_agx_vgprs": 74,
        "rejected_scalar_fp32_moe_tp_t4_reverted_zero_b4_regression": True,
        "noble_mantle_relocate_auto_stamped_mantleprov01": True,
        "all_5_ports_maps_nix_zero": True,
        "all_5_ports_env_nix_zero": True,
        "all_5_ports_maps_mantle": 165,
        "bpf_lsm_enforce_active": True,
        "m2_ultra_live_ports_ok": 5,
    },
}


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def check_storage_buffer_sharding(experts: int, rows: int, cols: int, bits: int, banks: int) -> dict:
    """Verify whether a packed quantized MoE tensor bank fits inside Honeykrisp's 2 GiB - 1 binding limit."""
    if banks <= 0 or experts % banks != 0:
        raise ValueError("banks must divide experts evenly")
    experts_per_bank = experts // banks
    bytes_per_bank = (experts_per_bank * rows * cols * bits) // 8
    return {
        "experts": experts,
        "banks": banks,
        "experts_per_bank": experts_per_bank,
        "bytes_per_bank": bytes_per_bank,
        "limit_bytes": HONEYKRISP_MAX_STORAGE_BUFFER_RANGE,
        "fits": bytes_per_bank <= HONEYKRISP_MAX_STORAGE_BUFFER_RANGE,
    }


def verify_trace_abi(release: str, abi_bytes: int) -> bool:
    if release == BASELINE_RELEASE:
        return abi_bytes == V55_TRACE_ABI_BYTES
    if release == TARGET_RELEASE:
        return abi_bytes == V58_TRACE_ABI_BYTES
    return False


def verify_knob_safety(release: str, sdpa_online_rope: bool, batch_work: int) -> tuple[bool, str]:
    if sdpa_online_rope and release == BASELINE_RELEASE:
        return False, "v0.7.55 + MLX_OMARCHY_SDPA_ONLINE_ROPE=1 segfaults in batched decode and diverges in greedy SHA"
    if batch_work < 0:
        return False, "MLX_OMARCHY_BATCH_WORK must be non-negative"
    return True, "ok"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True, help="Output directory for qualification receipts")
    args = parser.parse_args()

    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)

    # 1. Verify Honeykrisp < 2 GiB storage-buffer sharding math & negative controls
    unsharded_w13 = check_storage_buffer_sharding(384, 4608, 5120, 4, banks=1)
    unsharded_gate = check_storage_buffer_sharding(384, 2304, 5120, 4, banks=1)
    sharded_gate_3x128 = check_storage_buffer_sharding(384, 2304, 5120, 4, banks=3)
    sharded_down_3x128 = check_storage_buffer_sharding(384, 5120, 2304, 4, banks=3)

    # 2. Verify trace counter ABI contract & negative controls
    abi_v55_ok = verify_trace_abi(BASELINE_RELEASE, V55_TRACE_ABI_BYTES)
    abi_v58_ok = verify_trace_abi(TARGET_RELEASE, V58_TRACE_ABI_BYTES)
    abi_v58_rejects_v55 = not verify_trace_abi(TARGET_RELEASE, V55_TRACE_ABI_BYTES)

    # 3. Verify knob safety gate & negative control
    v58_safe_ok, _ = verify_knob_safety(TARGET_RELEASE, sdpa_online_rope=True, batch_work=100_000)
    v55_unsafe_rejected, v55_reason = verify_knob_safety(BASELINE_RELEASE, sdpa_online_rope=True, batch_work=100_000)
    v55_unsafe_rejected = not v55_unsafe_rejected

    # 4. Verify measured speedup invariants
    base = SWEEP_LEDGER["qwen3_4b_4bit_arms"][0]
    v58_def = SWEEP_LEDGER["qwen3_4b_4bit_arms"][1]
    champ = SWEEP_LEDGER["qwen3_4b_4bit_arms"][4]
    decode_gain_vs_v55 = champ["dec_s_tps"] / base["dec_s_tps"]
    prefill_s_gain_vs_v55 = champ["pf_s_tps"] / base["pf_s_tps"]
    prefill_l_gain_vs_v55 = champ["pf_l_tps"] / base["pf_l_tps"]
    long_dec_gain_vs_v55 = champ["dec_l_tps"] / base["dec_l_tps"]
    submit_reduction = v58_def["submits_per_tok"] / champ["submits_per_tok"]
    dispatch_reduction = v58_def["dispatches_per_tok"] - champ["dispatches_per_tok"]
    moe_m5_speedup = SWEEP_LEDGER["deepseek_v41_moe_40l_ms"]["M5"]["v55"] / SWEEP_LEDGER["deepseek_v41_moe_40l_ms"]["M5"]["v58_bw100k"]
    moe_m16_speedup = SWEEP_LEDGER["deepseek_v41_moe_40l_ms"]["M16"]["v55"] / SWEEP_LEDGER["deepseek_v41_moe_40l_ms"]["M16"]["v58_bw100k"]
    cm = SWEEP_LEDGER["stage1_coopmat_icd_439dc032d7"]
    bf16_gemm_speedup = cm["coopmat_bf16_gemm_4096_tflops"] / cm["stock_bf16_gemm_4096_tflops"]
    fp16_gemm_speedup = cm["coopmat_fp16_gemm_4096_tflops"] / cm["stock_fp16_gemm_4096_tflops"]
    coopmat_pf_l_speedup = cm["qwen3_long_1696t_pf_tps"] / base["pf_l_tps"]
    borealis_unsharded_gate_fits = unsharded_gate["bytes_per_bank"] <= BOREALIS_MAX_STORAGE_BUFFER_RANGE

    checks = {
        "sharding_unsharded_w13_rejected": not unsharded_w13["fits"],
        "sharding_unsharded_gate_rejected": not unsharded_gate["fits"],
        "sharding_borealis_4gib_unsharded_gate_fits": borealis_unsharded_gate_fits,
        "sharding_3x128_gate_fits": sharded_gate_3x128["fits"],
        "sharding_3x128_down_fits": sharded_down_3x128["fits"],
        "abi_v55_80b_ok": abi_v55_ok,
        "abi_v58_88b_ok": abi_v58_ok,
        "abi_v58_rejects_stale_80b": abi_v58_rejects_v55,
        "v58_champion_knobs_safe": v58_safe_ok,
        "v55_sdpa_online_rope_rejected": v55_unsafe_rejected,
        "qwen3_short_decode_gain_gt_25pct": decode_gain_vs_v55 > 1.25,
        "qwen3_short_prefill_gain_gt_2x": prefill_s_gain_vs_v55 > 2.0,
        "qwen3_long_prefill_gain_gt_15pct": prefill_l_gain_vs_v55 > 1.15,
        "qwen3_long_decode_gain_gt_20pct": long_dec_gain_vs_v55 > 1.20,
        "qwen3_exact_greedy_short_sha_parity": champ["sha_s"] == base["sha_s"],
        "qwen3_exact_prefix_reuse_parity": champ["prefix_reuse_exact"] is True,
        "vulkan_submits_reduced_7x": submit_reduction == 7.0,
        "vulkan_dispatches_reduced_72": dispatch_reduction == 72.0,
        "dsv41_moe_m5_speedup_gt_5x": moe_m5_speedup > 5.0,
        "dsv41_moe_m16_speedup_gt_5_5x": moe_m16_speedup > 5.5,
        "apple_nvme_engram_step_sub_1ms": SWEEP_LEDGER["apple_nvme_engram_odirect"]["engram_12x4kb_t6_p50_us"] < 1000.0,
        "stage1_coopmat_bf16_gemm_gt_7x": bf16_gemm_speedup > 7.0,
        "stage1_coopmat_fp16_gemm_gt_3x": fp16_gemm_speedup > 3.0,
        "stage1_coopmat_long_prefill_gt_1_8x": coopmat_pf_l_speedup > 1.8,
        "stage1_coopmat_prefix_exact_and_det": cm["qwen3_prefix_exact"] and cm["qwen3_deterministic"],
        "stage2_borealis_bf16_gemm_gt_7_3x": (SWEEP_LEDGER["stage2_borealis_live_d3ab9bb2a0"]["bf16_4096_tflops"] / cm["stock_bf16_gemm_4096_tflops"]) > 7.3,
        "stage2_borealis_fp16_gemm_gt_3_1x": (SWEEP_LEDGER["stage2_borealis_live_d3ab9bb2a0"]["fp16_4096_tflops"] / cm["stock_fp16_gemm_4096_tflops"]) > 3.1,
        "stage2_borealis_112gib_gpu_alloc_verified": SWEEP_LEDGER["stage2_borealis_live_d3ab9bb2a0"]["live_single_client_alloc_gib"] >= 112.0 and SWEEP_LEDGER["stage2_borealis_live_d3ab9bb2a0"]["live_single_client_readback_ok"],
        "stage2_borealis_3_5gib_single_ssbo_verified": SWEEP_LEDGER["stage2_borealis_live_d3ab9bb2a0"]["single_3_5gib_ssbo_ok"],
        "stage2_borealis_b32_batch_exceeds_175tps": SWEEP_LEDGER["stage2_borealis_live_d3ab9bb2a0"]["batch_generate_b32_tps"] > 175.0,
        "stage2_borealis_nvme_kv_cache_gt_20x": SWEEP_LEDGER["stage2_borealis_live_d3ab9bb2a0"]["nvme_kv_speedup_x"] >= 20.0,
        "stage2_v5_qwen3_4b_exceeds_100tps_direct": SWEEP_LEDGER["stage2_borealis_multimodel_v5"]["qwen3_4b_direct_warm_tps"] > 100.0,
        "stage2_v5_qwen36_35b_exceeds_75tps_http": SWEEP_LEDGER["stage2_borealis_multimodel_v5"]["qwen3_6_35b_a3b_http_b1_tps"] > 75.0,
        "stage2_v5_coder_30b_b8_exceeds_100tps": SWEEP_LEDGER["stage2_borealis_multimodel_v5"]["qwen3_coder_30b_a3b_http_b8_tps"] > 100.0,
        "stage2_v5_concurrent_3model_exceeds_100tps": SWEEP_LEDGER["stage2_borealis_multimodel_v5"]["concurrent_3model_aggregate_tps"] > 100.0,
        "stage2_v5_qwen3_moe_fold0_guard_recorded": SWEEP_LEDGER["stage2_borealis_multimodel_v5"]["qwen3_coder_30b_a3b_fold0_required"]
        and SWEEP_LEDGER["stage2_borealis_multimodel_v5"]["negative_controls"]["qwen3_moe_fold1_segfaults_at_libmlx_0xe332fc"],
        "stage3_gpu_submit_latency_slashed_gt_18pct": (
            1.0
            - SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["gpu_submit_retire_after_us"]
            / SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["gpu_submit_retire_before_us"]
        )
        > 0.18,
        "stage3_gpu_stream_exceeds_615gbs": SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["gpu_stream_add_512mib_gbs"] > 615.0,
        "stage3_amx_4cluster_rust_fp32_bit_exact": SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["amx_4cluster_rust_fp32_max_abs_err"] == 0.0
        and SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["amx_4cluster_rust_bf16_f32_max_abs_err"] == 0.0
        and SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["amx_4cluster_rust_int8_i32_max_abs_err"] == 0.0
        and SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["amx_4cluster_rust_int8_i16_max_abs_err"] == 0.0,
        "stage3_amx_4cluster_fp16_bf16_exceed_10tflops": SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["amx_4cluster_rust_prepack_fp16_tflops"] > 10.0
        and SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["amx_4cluster_rust_prepack_bf16_tflops"] > 10.0,
        "stage3_amx_4cluster_matint_int8_exceeds_11tops_i16_and_6tops_i32": SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["amx_4cluster_rust_prepack_int8_i16_tops"] > 11.0
        and SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["amx_4cluster_rust_prepack_int8_i32_tops"] > 6.0,
        "stage3_amx_4cluster_hw_int4_lut_beats_int8_at_half_bw_bit_exact": SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["amx_4cluster_rust_prepack_int4_lut_i16_tops"]
        > SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["amx_4cluster_rust_prepack_int8_i16_tops"]
        and SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["amx_4cluster_rust_prepack_int4_lut_i32_tops"]
        > SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["amx_4cluster_rust_prepack_int8_i32_tops"]
        and SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["amx_4cluster_rust_int4_lut_max_abs_err"] == 0.0,
        "stage3_amx_4cluster_xnor_1bit_exceeds_145tops_i16_and_85tops_i32": SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["amx_4cluster_rust_prepack_xnor_1bit_i16_tops"] > 145.0
        and SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["amx_4cluster_rust_prepack_xnor_1bit_i32_tops"] > 85.0
        and SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["amx_4cluster_rust_xnor_1bit_max_abs_err"] == 0.0,
        "stage3_hetero_gpu_plus_4xamx_fp16_exceeds_27tflops": SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["hetero_gpu_plus_4xamx_8192_fp16_tflops"] > 27.0
        and SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["hetero_gpu_plus_4xamx_8192_fp16_speedup_vs_gpu"] > 1.48,
        "stage3_hetero_gpu_plus_4xamx_bf16_exceeds_25_5tflops": SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["hetero_gpu_plus_4xamx_8192_bf16_tflops"] >= 25.5
        and SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["hetero_gpu_plus_4xamx_8192_bf16_speedup_vs_gpu"] > 1.55,
        "stage3_hetero_gpu_plus_4xamx_bf16_f32_exceeds_21_5tflops": SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["hetero_gpu_plus_4xamx_8192_bf16_f32_tflops"] > 21.5
        and SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["hetero_gpu_plus_4xamx_8192_bf16_f32_speedup_vs_gpu"] > 1.33,
        "stage3_hetero_gpu_plus_4xamx_fp32_exceeds_18tflops": SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["hetero_gpu_plus_4xamx_8192_fp32_tflops"] > 18.0,
        "stage3_cold_boot_slashed_gt_4x": (
            SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["boot_time_before_s"]
            / SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["boot_time_after_s"]
        )
        > 4.5,
        "stage3_vendorfw_usb4_avd_wifi6e_and_64mib_net_verified": len(
            SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["vendorfw_devices_online"]
        )
        == 5
        and SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["net_rmem_wmem_max_bytes"] == 67108864,
        "stage3_aic2_rps_xps_lan_wire_rate_gt_930mbps": SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["net_lan_tcp_after_rps_ecore_00f00f_mbps"] > 930.0
        and SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["net_lan_tcp_after_rps_ecore_00f00f_mbps"] > SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["net_lan_tcp_before_rps_mbps"]
        and SWEEP_LEDGER["stage3_full_silicon_hw_perf_v5"]["nvme_iostats_disabled_qd1_4kb_p50_us"] < 85.0,
        "stage4_v6_zero_join_rope_slashes_batch_submits_gt_30x": (
            SWEEP_LEDGER["stage4_hyperopt_inference_v6"]["batch_submits_per_step_stock_b32"]
            / SWEEP_LEDGER["stage4_hyperopt_inference_v6"]["batch_submits_per_step_v6"]
        )
        > 30.0,
        "stage4_v6_http_batch_b32_gt_2_1x_v5_and_b256_exceeds_1090tps": SWEEP_LEDGER["stage4_hyperopt_inference_v6"]["http_batch_b32_tps"]
        > SWEEP_LEDGER["stage2_borealis_live_d3ab9bb2a0"]["batch_generate_b32_tps"] * 2.1
        and SWEEP_LEDGER["stage4_hyperopt_inference_v6"]["http_batch_b128_tps"] > 830.0
        and SWEEP_LEDGER["stage4_hyperopt_inference_v6"]["http_batch_b256_tps"] > 1090.0,
        "stage4_v6_b1_sse_exceeds_105tps_and_sub_ms_first_frame": SWEEP_LEDGER["stage4_hyperopt_inference_v6"]["b1_sse_decode_tps"] > 105.0
        and SWEEP_LEDGER["stage4_hyperopt_inference_v6"]["b1_sse_first_frame_ms"] < 1.0
        and SWEEP_LEDGER["stage4_hyperopt_inference_v6"]["b1_fast_step_ttft_after_ms"]
        < SWEEP_LEDGER["stage4_hyperopt_inference_v6"]["b1_fast_step_ttft_before_ms"],
        "stage4_v6_negative_controls_recorded": all(
            SWEEP_LEDGER["stage4_hyperopt_inference_v6"]["negative_controls"].values()
        ),
        "stage5_noble_npkg_v3_native_m2_ultra_admitted_and_tamper_closed": (
            SWEEP_LEDGER["stage5_noble_pcc_npkg_v3_m2_ultra"]["tcb_hygiene_gates_passed"] == 17
            and SWEEP_LEDGER["stage5_noble_pcc_npkg_v3_m2_ultra"]["tcb_loc_growth"] == 0
            and SWEEP_LEDGER["stage5_noble_pcc_npkg_v3_m2_ultra"]["npkg_v3_native_m2_ultra_spec_verified"]
            and SWEEP_LEDGER["stage5_noble_pcc_npkg_v3_m2_ultra"]["npkg_v3_native_m2_ultra_admitted"]
            and SWEEP_LEDGER["stage5_noble_pcc_npkg_v3_m2_ultra"]["npkg_v3_tamper_rejected_fail_closed"]
            and SWEEP_LEDGER["stage5_noble_pcc_npkg_v3_m2_ultra"]["npkg_v3_native_m2_ultra_admit_ms"] < 100.0
        ),
        "stage5_noble_amx_v2_bit_exact_on_m2_ultra_silicon": (
            SWEEP_LEDGER["stage5_noble_pcc_npkg_v3_m2_ultra"]["amx_v2_int4_lut_max_abs_err"] == 0
            and SWEEP_LEDGER["stage5_noble_pcc_npkg_v3_m2_ultra"]["amx_v2_xnor_1bit_max_abs_err"] == 0
            and SWEEP_LEDGER["stage5_noble_pcc_npkg_v3_m2_ultra"]["amx_v2_int4_lut_4cluster_tops"] > 6.0
            and SWEEP_LEDGER["stage5_noble_pcc_npkg_v3_m2_ultra"]["amx_v2_xnor_1bit_4cluster_tops"] > 70.0
        ),
        "stage5_noble_borealis_coopmat_nfat_v3_bit_exact_gt_5tflops": (
            SWEEP_LEDGER["stage5_noble_pcc_npkg_v3_m2_ultra"]["borealis_coopmat_vulkan_pipeline_ok"]
            and SWEEP_LEDGER["stage5_noble_pcc_npkg_v3_m2_ultra"]["borealis_coopmat_int64_max_abs_err"] == 0.0
            and SWEEP_LEDGER["stage5_noble_pcc_npkg_v3_m2_ultra"]["borealis_coopmat_frac128_max_abs_err"] == 0.0
            and SWEEP_LEDGER["stage5_noble_pcc_npkg_v3_m2_ultra"]["borealis_coopmat_1024_tflops"] > 5.0
        ),
        "stage6_noble_coopmat_32x32_and_q4_bit_exact_and_spirv_val_pass": (
            SWEEP_LEDGER["stage6_noble_coopmat32_q4_darwin_mesh_live"]["tcb_hygiene_gates_passed"] == 18
            and SWEEP_LEDGER["stage6_noble_coopmat32_q4_darwin_mesh_live"]["tcb_loc_growth"] == 0
            and SWEEP_LEDGER["stage6_noble_coopmat32_q4_darwin_mesh_live"]["khronos_spirv_val_all_3_shaders_pass"]
            and SWEEP_LEDGER["stage6_noble_coopmat32_q4_darwin_mesh_live"]["borealis_coopmat_32x32_max_abs_err"] == 0.0
            and SWEEP_LEDGER["stage6_noble_coopmat32_q4_darwin_mesh_live"]["borealis_coopmat_32x32_1024_tflops"] > 12.5
            and SWEEP_LEDGER["stage6_noble_coopmat32_q4_darwin_mesh_live"]["borealis_coopmat_32x32_4096_tflops"] > 13.5
            and SWEEP_LEDGER["stage6_noble_coopmat32_q4_darwin_mesh_live"]["borealis_coopmat_q4_max_abs_err"] == 0.0
            and SWEEP_LEDGER["stage6_noble_coopmat32_q4_darwin_mesh_live"]["borealis_coopmat_q4_2048x2048x4096_tflops"] > 2.0
        ),
        "stage6_noble_gauntlet_blocks_all_4_attacks_and_beats_16p_neon_100x_xnor": (
            SWEEP_LEDGER["stage6_noble_coopmat32_q4_darwin_mesh_live"]["gauntlet_live_attacks_blocked"] == 4
            and SWEEP_LEDGER["stage6_noble_coopmat32_q4_darwin_mesh_live"]["gauntlet_amx_int4_lut_4cluster_tops"]
            > SWEEP_LEDGER["stage6_noble_coopmat32_q4_darwin_mesh_live"]["gauntlet_neon_16p_int4_lut_tops"] * 14.0
            and SWEEP_LEDGER["stage6_noble_coopmat32_q4_darwin_mesh_live"]["gauntlet_amx_xnor_1bit_4cluster_tops"]
            > SWEEP_LEDGER["stage6_noble_coopmat32_q4_darwin_mesh_live"]["gauntlet_neon_16p_xnor_1bit_tops"] * 100.0
            and SWEEP_LEDGER["stage6_noble_coopmat32_q4_darwin_mesh_live"]["onix_darwin_npkg_v3_wx_loader_verified"]
        ),
        "stage6_britton_mac_pro_mesh_llm_live_pooled_inference_verified": (
            SWEEP_LEDGER["stage6_noble_coopmat32_q4_darwin_mesh_live"]["mesh_llm_private_inference_active"]
            and SWEEP_LEDGER["stage6_noble_coopmat32_q4_darwin_mesh_live"]["mesh_llm_failed_systemd_units"] == 0
            and SWEEP_LEDGER["stage6_noble_coopmat32_q4_darwin_mesh_live"]["mesh_llm_e2e_warm_tok_s"] > 50.0
        ),
        "stage7_pure_noble_24shader_npkg_v3_admitted_and_tcb_zero_growth": (
            SWEEP_LEDGER["stage7_noble_pure_qwen3_npkg_v3_superopt_live"]["tcb_hygiene_gates_passed"] == 19
            and SWEEP_LEDGER["stage7_noble_pure_qwen3_npkg_v3_superopt_live"]["tcb_loc_growth"] == 0
            and SWEEP_LEDGER["stage7_noble_pure_qwen3_npkg_v3_superopt_live"]["khronos_spirv_val_all_24_shaders_pass"]
            and SWEEP_LEDGER["stage7_noble_pure_qwen3_npkg_v3_superopt_live"]["boot_tamper_rejected_fail_closed"]
            and SWEEP_LEDGER["stage7_noble_pure_qwen3_npkg_v3_superopt_live"]["boot_amx_wx_rx_err"] == 0
            and SWEEP_LEDGER["stage7_noble_pure_qwen3_npkg_v3_superopt_live"]["superopt_failed_systemd_units"] == 0
        ),
        "stage7_pure_noble_superopt_beats_mlx_v6_by_gt_35pct_and_5x_flash8_gqa": (
            SWEEP_LEDGER["stage7_noble_pure_qwen3_npkg_v3_superopt_live"]["superopt_b1_decode_35t_tps"]
            > SWEEP_LEDGER["stage4_hyperopt_inference_v6"]["b1_sse_decode_tps"] * 1.35
            and SWEEP_LEDGER["stage7_noble_pure_qwen3_npkg_v3_superopt_live"]["superopt_mesh_live_35t_tps"] > 140.0
            and SWEEP_LEDGER["stage7_noble_pure_qwen3_npkg_v3_superopt_live"]["superopt_mesh_live_138t_tps"] > 135.0
            and (
                SWEEP_LEDGER["stage7_noble_pure_qwen3_npkg_v3_superopt_live"]["v1_gqa_attn_seq180_ms"]
                / SWEEP_LEDGER["stage7_noble_pure_qwen3_npkg_v3_superopt_live"]["superopt_gqa_flash8_seq180_ms"]
            )
            > 5.5
            and (
                SWEEP_LEDGER["stage7_noble_pure_qwen3_npkg_v3_superopt_live"]["v1_prefill_35t_ms"]
                / SWEEP_LEDGER["stage7_noble_pure_qwen3_npkg_v3_superopt_live"]["superopt_prefill_35t_ms"]
            )
            > 1.8
        ),
        "stage8_noble_tensor_compiler_29_nfat_and_53_matrix_spirv_val_pass": (
            SWEEP_LEDGER["stage8_noble_tensor_compiler_generic_dual_model_live"]["tcb_hygiene_gates_passed"] == 19
            and SWEEP_LEDGER["stage8_noble_tensor_compiler_generic_dual_model_live"]["tcb_loc_growth"] == 0
            and SWEEP_LEDGER["stage8_noble_tensor_compiler_generic_dual_model_live"]["lean435_section12_parametric_theorems"] == 4
            and SWEEP_LEDGER["stage8_noble_tensor_compiler_generic_dual_model_live"]["khronos_spirv_val_nfat_29_shaders_pass"]
            and SWEEP_LEDGER["stage8_noble_tensor_compiler_generic_dual_model_live"]["khronos_spirv_val_compiler_matrix_kernels"] >= 53
            and SWEEP_LEDGER["stage8_noble_tensor_compiler_generic_dual_model_live"]["boot_tamper_rejected_fail_closed"]
            and SWEEP_LEDGER["stage8_noble_tensor_compiler_generic_dual_model_live"]["boot_amx_wx_rx_err"] == 0
            and SWEEP_LEDGER["stage8_noble_tensor_compiler_generic_dual_model_live"]["failed_systemd_units"] == 0
        ),
        "stage8_generic_same_binary_runs_qwen3_4b_146tps_and_qwen3_8b_91tps": (
            SWEEP_LEDGER["stage8_noble_tensor_compiler_generic_dual_model_live"]["qwen3_4b_mesh_live_flashdecoding_tps"] > 145.0
            and SWEEP_LEDGER["stage8_noble_tensor_compiler_generic_dual_model_live"]["qwen3_4b_mesh_live_digit_nonce_tps"] > 145.0
            and SWEEP_LEDGER["stage8_noble_tensor_compiler_generic_dual_model_live"]["qwen3_8b_zero_recompile_b1_decode_tps"] > 90.0
            and SWEEP_LEDGER["stage8_noble_tensor_compiler_generic_dual_model_live"]["qwen3_8b_fused_mlp_8lane_gbs"] > 500.0
            and SWEEP_LEDGER["stage8_noble_tensor_compiler_generic_dual_model_live"]["qwen3_8b_untied_lm_head_active"]
            and SWEEP_LEDGER["stage8_noble_tensor_compiler_generic_dual_model_live"]["qwen3_8b_compiler_rmsnorm_arch_id"] == 34
        ),
        "stage9_noble_35shader_all5_tcb_and_formal_verified": (
            SWEEP_LEDGER["stage9_noble_all5_35shader_moe_spec_q4kv_live"]["tcb_hygiene_gates_passed"] == 20
            and SWEEP_LEDGER["stage9_noble_all5_35shader_moe_spec_q4kv_live"]["tcb_loc_growth"] == 0
            and SWEEP_LEDGER["stage9_noble_all5_35shader_moe_spec_q4kv_live"]["lean435_section13_theorems"] == 4
            and SWEEP_LEDGER["stage9_noble_all5_35shader_moe_spec_q4kv_live"]["khronos_spirv_val_nfat_35_shaders_pass"]
            and SWEEP_LEDGER["stage9_noble_all5_35shader_moe_spec_q4kv_live"]["khronos_spirv_val_compiler_matrix_kernels"] >= 57
            and SWEEP_LEDGER["stage9_noble_all5_35shader_moe_spec_q4kv_live"]["phase4_verify_and_exec_valid_http"] == 200
            and SWEEP_LEDGER["stage9_noble_all5_35shader_moe_spec_q4kv_live"]["phase4_verify_and_exec_tampered_http"] == 403
            and SWEEP_LEDGER["stage9_noble_all5_35shader_moe_spec_q4kv_live"]["phase4_verify_and_exec_amx_err"] == 0
            and SWEEP_LEDGER["stage9_noble_all5_35shader_moe_spec_q4kv_live"]["failed_systemd_units"] == 0
        ),
        "stage9_noble_moe_30b_beats_mlx_gt_60pct_and_sub4bit_q4kv_rlvr_verified": (
            SWEEP_LEDGER["stage9_noble_all5_35shader_moe_spec_q4kv_live"]["phase1_qwen3_coder_30b_moe_mesh_q4kv_tps"]
            > SWEEP_LEDGER["stage2_borealis_multimodel_v5"]["qwen3_coder_30b_a3b_http_b1_tps"] * 1.60
            and SWEEP_LEDGER["stage9_noble_all5_35shader_moe_spec_q4kv_live"]["phase2_spec_decode_greedy_parity_exact"]
            and SWEEP_LEDGER["stage9_noble_all5_35shader_moe_spec_q4kv_live"]["phase3_q2_4096_max_abs_err"] == 0.0
            and SWEEP_LEDGER["stage9_noble_all5_35shader_moe_spec_q4kv_live"]["phase3_ternary158_4096_max_abs_err"] == 0.0
            and SWEEP_LEDGER["stage9_noble_all5_35shader_moe_spec_q4kv_live"]["phase3_qwen3_4b_mesh_q4kv_tps"] > 140.0
            and SWEEP_LEDGER["stage9_noble_all5_35shader_moe_spec_q4kv_live"]["phase5_rlvr_autotune_fp32kv_tps"] > 147.0
        ),
        "stage10_noble_43shader_waves123_tcb_formal_and_rsi_rlvr_verified": (
            SWEEP_LEDGER["stage10_noble_waves123_43shader_100x_gen53_live"]["tcb_hygiene_gates_passed"] == 20
            and SWEEP_LEDGER["stage10_noble_waves123_43shader_100x_gen53_live"]["tcb_loc_growth"] == 0
            and SWEEP_LEDGER["stage10_noble_waves123_43shader_100x_gen53_live"]["lean435_section14_theorems"] == 5
            and SWEEP_LEDGER["stage10_noble_waves123_43shader_100x_gen53_live"]["khronos_spirv_val_nfat_43_shaders_pass"]
            and SWEEP_LEDGER["stage10_noble_waves123_43shader_100x_gen53_live"]["wave3_verify_exec_valid_http"] == 200
            and SWEEP_LEDGER["stage10_noble_waves123_43shader_100x_gen53_live"]["wave3_verify_exec_tampered_http"] == 403
            and SWEEP_LEDGER["stage10_noble_waves123_43shader_100x_gen53_live"]["failed_systemd_units"] == 0
        ),
        "stage10_noble_waves123_moe_104tps_batch_248tps_radix_13x_spec_172tps_q2_9gb": (
            SWEEP_LEDGER["stage10_noble_waves123_43shader_100x_gen53_live"]["wave1a_fused_moe_30b_q4kv_4096_tps"] > 100.0
            and SWEEP_LEDGER["stage10_noble_waves123_43shader_100x_gen53_live"]["wave1a_fused_moe_30b_fp32kv_tps"]
            > SWEEP_LEDGER["stage2_borealis_multimodel_v5"]["qwen3_coder_30b_a3b_http_b1_tps"] * 2.0
            and SWEEP_LEDGER["stage10_noble_waves123_43shader_100x_gen53_live"]["wave1b_cont_batch_qwen3_4b_b4_tps"] > 240.0
            and SWEEP_LEDGER["stage10_noble_waves123_43shader_100x_gen53_live"]["wave1b_cont_batch_coder_30b_b16_tps"] > 140.0
            and SWEEP_LEDGER["stage10_noble_waves123_43shader_100x_gen53_live"]["wave1b_all_batches_exact_b1_parity"]
            and (
                SWEEP_LEDGER["stage10_noble_waves123_43shader_100x_gen53_live"]["wave1c_radix_q4kv_mesh_cold_pf_ms"]
                / SWEEP_LEDGER["stage10_noble_waves123_43shader_100x_gen53_live"]["wave1c_radix_q4kv_mesh_warm_pf_ms"]
            )
            > 12.0
            and SWEEP_LEDGER["stage10_noble_waves123_43shader_100x_gen53_live"]["wave1c_radix_q4kv_parity_exact"]
            and SWEEP_LEDGER["stage10_noble_waves123_43shader_100x_gen53_live"]["wave2_suffix_spec_qwen3_4b_tps"] > 170.0
            and SWEEP_LEDGER["stage10_noble_waves123_43shader_100x_gen53_live"]["wave2_suffix_spec_parity_b1_exact"]
            and SWEEP_LEDGER["stage10_noble_waves123_43shader_100x_gen53_live"]["wave3_q2_moe_30b_weights_gb"] < 9.5
            and SWEEP_LEDGER["stage10_noble_waves123_43shader_100x_gen53_live"]["wave3_q2_moe_30b_tps"] > 100.0
        ),
        "stage11_noble_48shader_deepseek_mla_coopmat_v2_gen54_and_spark_wave12_verified": (
            SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["tcb_hygiene_gates_passed"] == 20
            and SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["tcb_loc_growth"] == 0
            and SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["lean435_section15_theorems"] == 4
            and SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["khronos_spirv_val_nfat_48_shaders_pass"]
            and SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["deepseek_v2_lite_q4kv_rlvr_tps"] > 130.0
            and SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["deepseek_v2_lite_suffix_spec_tps"] > 155.0
            and SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["deepseek_v2_lite_suffix_spec_parity_exact"]
            and SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["deepseek_v2_lite_q2_moe_weights_gb"] < 5.0
            and SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["coopmat_v2_coalesced_16x16x32_qwen3_4b_b16_tps"]
            > SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["coopmat_v1_qwen3_4b_b16_tps"] * 1.80
            and SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["coopmat_v2_coalesced_16x16x32_qwen3_4b_exact_b1_parity"]
            and SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["rsi_rlvr_gen54_verify_exec_valid_http"] == 200
            and SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["rsi_rlvr_gen54_verify_exec_tampered_http"] == 403
            and SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["live_mesh_llm_noble_models"] == 3
            and SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["failed_systemd_units"] == 0
            and SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["spark_wave12_exl3_m1_all_ms_wave12"]
            < SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["spark_wave12_exl3_m1_all_ms_wave11"]
            and SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["spark_wave12_exl3_w13_max_abs_diff"] == 0.0
            and (
                SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["spark_wave12_dspark_lm_head_m8_ms_wave11"]
                / SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["spark_wave12_dspark_lm_head_m8_ms_wave12"]
            )
            > 1.20
            and (
                SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["spark_wave12_dspark_lm_head_m16_ms_wave11"]
                / SWEEP_LEDGER["stage11_noble_deepseek_mla_coopmat_v2_gen54_and_spark_wave12"]["spark_wave12_dspark_lm_head_m16_ms_wave12"]
            )
            > 1.55
        ),
        "stage12_noble_wave9_nssa_gpu_18of53_3backend_mla_absorb_gen55_and_gb10_mma_verified": (
            SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["tcb_hygiene_gates_passed"] == 20
            and SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["tcb_loc_growth"] == 0
            and SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["lean435_section17_theorems"] == 2
            and SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["nssa_gpu_production_shaders"] == 18
            and SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["nfat_v3_total_shaders"] == 53
            and SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["nssa_gpu_backends"] == 3
            and SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["khronos_spirv_val_nfat_53_shaders_pass"]
            and (
                SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["deepseek_unabsorbed_fp32_kv_mb_2048"]
                / SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["deepseek_absorbed_latent_fp32_kv_mb_2048"]
            )
            > 8.88
            and SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["deepseek_absorbed_vs_fp32_exact_token_parity"]
            and SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["deepseek_absorbed_b1_to_b16_exact_b1_parity"]
            and SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["deepseek_absorbed_b1_to_b16_all_slots_identical"]
            and SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["deepseek_absorbed_b8_agg_tps"] > 200.0
            and SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["deepseek_suffix_spec_mean_acc_d7"]
            > SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["deepseek_suffix_spec_mean_acc_d3"]
            and SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["qwen3_4b_b8_exact_b1_parity"]
            and SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["qwen3_coder_30b_b1_to_b16_exact_b1_parity"]
            and SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["gb10_ptxas_sm121a_kernels_passed"] == 19
            and SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["gb10_mma_m16n8k16_64x64x128_max_abs_err"] < 1e-5
            and SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["gb10_mla_absorption_54_57_max_abs_err"] < 1e-5
            and SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["live_mesh_llm_noble_models"] == 3
            and SWEEP_LEDGER["stage12_noble_wave9_nssa_gpu_3backend_mla_absorption_gen55_and_gb10"]["failed_systemd_units"] == 0
        ),
        "stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56_verified": (
            SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["tcb_hygiene_gates_passed"] == 20
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["tcb_loc_growth"] == 0
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["lean435_section18_theorems"] == 3
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["nssa_gpu_production_shaders"] == 28
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["nfat_v3_spirv_total_shaders"] == 53
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["metal_nfat_v3_total_shaders"] == 29
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["lms_pinned_metal_nfat_match"]
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["khronos_spirv_val_nfat_53_shaders_pass"]
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["gxx16_strict_cpp17_werror_msl31_shaders_passed"] == 29
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["gb10_ptxas_sm121a_kernels_passed"] == 29
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["gb10_live_arch11_max_abs_err"] < 1e-5
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["gb10_live_arch40_max_abs_err"] < 1e-4
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["gb10_live_arch43_max_abs_err"] < 1e-5
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["m2_ultra_verify_metal_bundle_amx_wx_executed"]
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["m2_ultra_verify_metal_bundle_amx_err"] == 0
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["m2_ultra_verify_metal_bundle_tamper_rejected"]
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["m2_ultra_qwen3_4b_parity_b1_and_radix"]
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["m2_ultra_deepseek_v2_lite_parity_b1_and_radix"]
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["m2_ultra_qwen3_coder_30b_parity_b1_and_radix"]
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["live_forgery_1byte_http_status"] == 403
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["live_mesh_llm_noble_models"] == 3
            and SWEEP_LEDGER["stage13_noble_metal_100pct_npkg_v3_28of53_nssa_gpu_gen56"]["failed_systemd_units"] == 0
        ),
        "stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57_verified": (
            SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["tcb_hygiene_gates_passed"] == 20
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["tcb_loc_growth"] == 0
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["lean435_section19_theorems"] == 3
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["nssa_gpu_compute_shaders"] == 49
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["hw_matrix_tile_shaders"] == 4
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["universal_3target_total_shaders"] == 159
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["noble_store_mode"] == "native-noble-store"
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["noble_store_castore_envelopes_verified"] == 46
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["noble_store_chunked_base_checkpoint_chunks"] == 36
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["spirv_nfat_v3_slices"] == 53
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["metal_nfat_v3_slices"] == 53
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["ptx_nfat_v3_slices"] == 53
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["lms_pinned_all_3_targets_and_vc_cert_match"]
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["khronos_spirv_val_nfat_53_shaders_pass"]
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["gxx16_strict_cpp17_werror_msl31_shaders_passed"] == 53
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["gb10_ptxas_sm121a_kernels_passed"] == 53
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["gb10_live_ptx_modules_loaded"] == 53
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["gb10_live_swiglu_arch2013_max_abs_err"] < 1e-6
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["gb10_live_q2_gemv_arch2035_max_abs_err"] < 1e-5
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["gb10_live_batch16_q4_arch2048_max_abs_err"] < 1e-4
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["gb10_live_ptx_tamper_rejected"]
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["m2_ultra_verify_metal_bundle_hostile_store_verified"]
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["m2_ultra_verify_metal_bundle_amx_wx_executed"]
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["m2_ultra_verify_metal_bundle_amx_err"] == 0
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["m2_ultra_verify_metal_bundle_tamper_rejected"]
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["m2_ultra_live_http_qwen3_4b_tps"] > 175.0
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["m2_ultra_live_http_qwen3_coder_30b_tps"] > 120.0
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["m2_ultra_live_http_deepseek_v2_lite_tps"] > 125.0
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["m2_ultra_qwen3_4b_fib_parity_b1_and_radix"]
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["m2_ultra_deepseek_v2_lite_fib_parity_b1_and_radix"]
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["m2_ultra_qwen3_coder_30b_add_parity_b1_and_radix"]
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["m2_ultra_disagg_mla_latent_kv_compression_ratio"] > 35.0
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["m2_ultra_disagg_mla_latent_kv_valid_http"] == 200
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["m2_ultra_disagg_mla_latent_kv_tampered_http"] == 403
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["live_forgery_1byte_http_status"] == 403
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["live_verify_and_exec_valid_http_status"] == 200
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["live_mesh_llm_noble_models"] == 3
            and SWEEP_LEDGER["stage14_noble_wave11_53of53_3target_vcgen_noble_store_gb10_gen57"]["failed_systemd_units"] == 0
        ),
        "stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58_verified": (
            SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["same_binary_and_noble_store_dual_silicon"]
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["gb10_zero_dep_cuda_driver"]
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["gb10_all_arenas_pure_device_mem_cuMemAlloc_v2"]
            and (
                SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["gb10_qwen3_4b_device_mem_sm121_schedule_tps"]
                / SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["gb10_qwen3_4b_initial_managed_tps"]
            )
            > 1.35
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["gb10_qwen3_4b_suffix_spec_add_tps"] > 80.0
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["gb10_qwen3_4b_parity_b1_and_radix"]
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["gb10_qwen3_4b_token_identical_to_m2_ultra"]
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["gb10_deepseek_v2_lite_mla_absorb_q4_tps"] > 95.0
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["gb10_deepseek_v2_lite_mla_absorb_q4_parity_b1_and_radix"]
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["gb10_deepseek_v2_lite_mla_absorb_q4_b16_agg_tps"] > 130.0
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["gb10_deepseek_v2_lite_mla_absorb_q4_all_slots_identical"]
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["gb10_deepseek_v2_lite_mla_absorb_q2_moe_tps"] > 100.0
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["gb10_deepseek_v2_lite_mla_absorb_q2_moe_parity_b1_and_radix"]
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["gb10_sub4bit_q2_max_abs_err"] == 0.0
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["gb10_sub4bit_ternary158_max_abs_err"] == 0.0
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["cross_silicon_m2_ultra_to_gb10_disagg_mla_latent_kv_compression_x"] > 35.0
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["cross_silicon_m2_ultra_to_gb10_disagg_mla_latent_kv_valid_http"] == 200
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["cross_silicon_m2_ultra_to_gb10_disagg_mla_latent_kv_tampered_http"] == 403
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["local_size_contract_bugs_fixed_on_silicon"] == 4
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["m2_ultra_gen58_qwen3_4b_live_http_tps"] > 175.0
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["m2_ultra_gen58_qwen3_coder_30b_live_http_tps"] > 120.0
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["m2_ultra_gen58_deepseek_v2_lite_live_http_tps"] > 125.0
            and SWEEP_LEDGER["stage15_noble_wave12_dual_silicon_gb10_ptx88_e2e_and_gen58"]["failed_systemd_units"] == 0
        ),
        "stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59_verified": (
            SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["tcb_hygiene_gates_passed"] == 20
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["tcb_loc_growth"] == 0
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["lean435_vc_cert_passed"]
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["gb10_ptxas_sm121a_kernels_passed"] == 53
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["gb10_live_ptx_modules_loaded"] == 53
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["gb10_live_coopmat_q4_arch2053_max_abs_err"] < 1e-4
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["gb10_qwen3_4b_cuda_graph_tps"] > 80.0
            and (
                SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["gb10_qwen3_4b_b16_tensor_core_arch2053_tps"]
                / SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["gb10_qwen3_4b_b16_scalar_tps"]
            )
            > 2.35
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["gb10_deepseek_v2_lite_cuda_graph_tps"] > 100.0
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["gb10_deepseek_v2_lite_q2_moe_cuda_graph_tps"] > 108.0
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["gb10_deepseek_v2_lite_b16_tensor_core_arch2053_tps"] > 160.0
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["m2_ultra_qwen3_4b_burst8_tps"]
            > SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["m2_ultra_qwen3_4b_burst1_tps"]
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["m2_ultra_deepseek_v2_lite_burst8_tps"]
            > SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["m2_ultra_deepseek_v2_lite_burst1_tps"]
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["m2_ultra_qwen3_coder_30b_burst8_tps"]
            > SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["m2_ultra_qwen3_coder_30b_burst1_tps"]
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["m2_ultra_qwen3_4b_burst8_parity_exact"]
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["m2_ultra_deepseek_v2_lite_burst8_parity_exact"]
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["m2_ultra_qwen3_coder_30b_burst8_parity_exact"]
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["disagg_gb10_to_m2_ultra_live_layers"] == 27
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["disagg_gb10_to_m2_ultra_q8_compression_x"] > 35.0
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["disagg_gb10_to_m2_ultra_q8_decode_tps"] > 150.0
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["disagg_gb10_to_m2_ultra_q8_exact_match_vs_local_m2u"]
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["disagg_gb10_to_m2_ultra_fp32_exact_match_vs_local_m2u"]
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["disagg_gb10_to_m2_ultra_tamper_1byte_http"] == 403
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["m2_ultra_gen59_live_ports_ok"] == 3
            and SWEEP_LEDGER["stage16_noble_wave13_blackwell_tc_cuda_graphs_burst_disagg_gen59"]["failed_systemd_units"] == 0
        ),
        "stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60_verified": (
            SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["tcb_hygiene_gates_passed"] == 20
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["tcb_loc_growth"] == 0
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["lean435_vc_cert_passed"]
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["noble_store_manifest_schema"] == "noble-universal-gpu-store-manifest/v2"
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["noble_store_castore_envelopes_verified"] == 217
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["noble_store_standalone_fn_nodes"] == 159
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["noble_store_composed_fn_chains"] == 12
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["noble_store_single_kernel_hotswap_dedup_reused"] == 158
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["noble_store_fn_1byte_tamper_rejected"]
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["noble_store_chain_1byte_tamper_rejected"]
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["live_compose_valid_http"] == 200
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["live_compose_1char_tamper_http"] == 403
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["live_compose_unadmitted_fn_http"] == 403
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["gb10_qwen3_4b_b16_4warp_tps"] > 265.0
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["gb10_qwen3_4b_1m_target_tokens"] == 1048576
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["gb10_qwen3_4b_1m_kv_compression_x"] > 10000.0
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["gb10_qwen3_4b_1m_seg_tok_s"] > 1000.0
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["gb10_qwen3_4b_1m_nan_count"] == 0
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["gb10_qwen3_4b_1m_base_pass_pct"] == 0.0
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["gb10_qwen3_4b_1m_noble_pass_pct"] == 100.0
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["gb10_qwen3_06b_64k_seg_tok_s"] > 4200.0
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["m2_ultra_qwen3_4b_512k_target_tokens"] == 524288
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["m2_ultra_qwen3_4b_512k_kv_compression_x"] > 5000.0
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["m2_ultra_qwen3_4b_512k_nan_count"] == 0
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["m2_ultra_qwen3_4b_512k_base_pass_pct"] == 0.0
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["m2_ultra_qwen3_4b_512k_noble_pass_pct"] == 100.0
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["m2_ultra_gen60_live_ports_ok"] == 3
            and SWEEP_LEDGER["stage17_noble_wave14_composable_store_v2_and_o1_1m_stream_gen60"]["failed_systemd_units"] == 0
        ),
        "stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61_verified": (
            SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["tcb_hygiene_gates_passed"] == 20
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["tcb_loc_growth"] == 0
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["lean435_vc_cert_passed"]
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["khronos_spirv_val_shaders_passed"] == 55
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["gb10_ptxas_sm121a_shaders_passed"] == 55
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["noble_store_castore_envelopes_verified"] == 223
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["noble_store_standalone_fn_nodes"] == 165
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["noble_store_fn_fusions_verified"] == 6
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["live_hotswap_bad_contract_http"] == 403
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["live_hotswap_bad_spirv_http"] == 403
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["live_hotswap_valid_http"] == 200
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["live_hotswap_zero_downtime"]
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["live_hotswap_reused_castore_nodes"] == 164
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["live_hotswap_post_chat_exact_42"]
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["p2p_store_delta_sync_m2u_to_gb10_dedup_pct"] > 99.0
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["p2p_store_delta_sync_m2u_to_gb10_fetched"] == 1
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["disagg_openai_chat_gb10_to_m2u_zero_reprefill"]
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["disagg_openai_chat_gb10_to_m2u_exact_parity"]
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["disagg_openai_chat_gb10_to_m2u_decode_tps"] > 150.0
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["gb10_qwen3_4b_b16_arch2053_v2_tps"] > 440.0
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["gb10_qwen3_4b_4m_target_tokens"] == 4194304
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["gb10_qwen3_4b_4m_kv_compression_x"] > 43000.0
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["gb10_qwen3_4b_4m_seg_tok_s"] > 1550.0
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["gb10_qwen3_4b_4m_nan_count"] == 0
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["gb10_qwen3_4b_4m_base_pass_pct"] == 0.0
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["gb10_qwen3_4b_4m_static_prefix_pass_pct"] == 0.0
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["gb10_qwen3_4b_4m_noble_dynamic_pass_pct"] == 100.0
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["gb10_qwen3_4b_4m_dynamic_needles_recalled"] == 5
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["m2_ultra_qwen3_4b_1m_target_tokens"] == 1048576
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["m2_ultra_qwen3_4b_1m_seg_tok_s"] > 1000.0
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["m2_ultra_qwen3_4b_1m_nan_count"] == 0
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["m2_ultra_qwen3_4b_1m_base_pass_pct"] == 0.0
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["m2_ultra_qwen3_4b_1m_static_prefix_pass_pct"] == 0.0
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["m2_ultra_qwen3_4b_1m_noble_dynamic_pass_pct"] == 100.0
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["m2_ultra_gen61_live_ports_ok"] == 3
            and SWEEP_LEDGER["stage18_noble_wave15_fusion_silicon_4m_dynamic_disagg_gen61"]["failed_systemd_units"] == 0
        ),
        "stage19_noble_wave16_universal_live_inference_gen62_verified": (
            SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["tcb_hygiene_gates_passed"] == 21
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["tcb_loc_growth"] == 0
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["lean435_vc_cert_passed"]
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["khronos_spirv_val_shaders_passed"] == 58
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["gb10_ptxas_sm121a_shaders_passed"] == 58
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["gb10_live_ptx_modules_loaded"] == 58
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["noble_store_castore_envelopes_verified"] == 232
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["noble_store_standalone_fn_nodes"] == 174
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["track16a_live_oversized_chat_prompt_tokens"] > 6000
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["track16a_live_oversized_chat_laps_scored"] >= 3
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["track16a_live_oversized_chat_overwritten_ring_recall"]
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["track16b_m2u_deepseek_v2_lite_b16_wave16_tps"] > 400.0
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["track16b_m2u_deepseek_v2_lite_b16_exact_b1_parity"]
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["track16b_m2u_qwen3_coder_30b_b16_wave16_tps"] > 320.0
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["track16b_m2u_qwen3_coder_30b_b16_exact_b1_parity"]
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["track16b_gb10_deepseek_v2_lite_b16_tps"] > 290.0
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["track16b_gb10_deepseek_v2_lite_b16_exact_b1_parity"]
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["track16c_gqa_q4_disagg_gb10_to_m2u_zero_reprefill"]
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["track16c_gqa_q4_disagg_gb10_to_m2u_exact_parity"]
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["track16c_gqa_q4_disagg_1byte_tamper_http"] == 403
            and not SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["track16c_auto_threshold_short_26t_local_routed"]
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["track16c_auto_threshold_long_505t_remote_routed"]
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["track16c_auto_threshold_long_exact_parity"]
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["track16d_live_qwen3_4b_suffix_spec_tps"] > 170.0
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["track16d_live_qwen3_30b_moe_code_tps"] > 115.0
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["track16d_live_deepseek_v2_lite_novel_burst8_tps"] > 145.0
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["m2_ultra_gen62_live_ports_ok"] == 3
            and SWEEP_LEDGER["stage19_noble_wave16_universal_live_inference_gen62"]["failed_systemd_units"] == 0
        ),
        "stage20_noble_wave17_inference_leap_gen65_verified": (
            SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["tcb_rx_ratchet_passed"]
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["tcb_rx_compile_fail_forgery_proofs"] == 3
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["tcb_noble_npkg_amx_unsafe_count"] == 0
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["tcb_prot_exec_sites"] == 1
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["m2_ultra_ultrafusion_vulkan_barrier_5of5_deterministic"]
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17a_gb10_qwen3_4b_prefill_tps"] > 1350.0
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17a_gb10_qwen3_4b_prefill_speedup_vs_w16"] > 14.0
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17a_gb10_qwen3_4b_needle_recalled"]
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17a_m2u_qwen3_4b_prefill_tps"] > 900.0
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17a_m2u_qwen3_4b_needle_recalled"]
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17a_m2u_qwen3_coder_30b_prefill_tps"] > 300.0
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17a_m2u_qwen3_coder_30b_needle_recalled"]
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17a_m2u_deepseek_v2_lite_prefill_tps"] > 350.0
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17a_m2u_deepseek_v2_lite_needle_recalled"]
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17a_m2u_oversized_6526t_decode_tps"] > 65.0
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17b_m2u_qwen3_4b_live_http_b8_batch_size"] == 8
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17b_m2u_qwen3_4b_live_http_b8_agg_decode_tps"] > 235.0
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17b_m2u_qwen3_coder_30b_live_http_b8_batch_size"] == 8
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17b_m2u_qwen3_coder_30b_live_http_b8_agg_decode_tps"] > 240.0
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17b_m2u_deepseek_v2_lite_live_http_b8_batch_size"] == 8
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17b_m2u_deepseek_v2_lite_live_http_b8_agg_decode_tps"] > 370.0
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17b_m2u_mixed_json_and_sse_8of8_ok"]
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17c_m2u_draft_06b_to_4b_exact_parity"]
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17c_opt_in_only_draft_model_dir_wired"]
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17d_live_sampling_same_seed_identical"]
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["track17d_live_sampling_diff_seed_distinct"]
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["m2_ultra_gen65_live_ports_ok"] == 3
            and SWEEP_LEDGER["stage20_noble_wave17_inference_leap_gen65"]["failed_systemd_units"] == 0
        ),
        "stage21_noble_wave18_hyperopt_gen66_verified": (
            SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["noble_store_castore_envelopes"] == 247
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["noble_store_fn_nodes"] == 189
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["universal_spirv_slices_spirv_val_pass"] == 63
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["universal_metal_slices_admitted"] == 63
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["universal_ptx_slices_ptxas_sm121a_pass"] == 63
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["nssa_gpu_vc_lean435_pass"] == 59
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["tcb_rx_ratchet_passed"]
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["tcb_rx_compile_fail_forgery_proofs"] == 3
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["tcb_noble_npkg_amx_unsafe_count"] == 0
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["tcb_noble_lang_loc_delta"] == 0
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["arch48_v3_zero_sram_24reg_0ulp_bit_exact"]
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["m2u_qwen3_4b_live_solo_burst8_tps"] > 145.0
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["m2u_qwen3_4b_live_http_b8_prefill_ms"] < 750.0
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["m2u_qwen3_coder_30b_solo_burst8_tps"] > 104.0
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["m2u_qwen3_coder_30b_live_http_b8_agg_decode_tps"] > 270.0
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["m2u_qwen3_coder_30b_b16_agg_decode_tps"] > 310.0
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["m2u_qwen3_coder_30b_b16_exact_b1_parity"]
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["m2u_deepseek_v2_lite_solo_burst8_tps"] > 158.0
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["m2u_deepseek_v2_lite_live_solo_suffix_spec_tps"] > 160.0
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["m2u_deepseek_v2_lite_b16_agg_decode_tps"] > 380.0
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["m2u_deepseek_v2_lite_b16_exact_b1_parity"]
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["gb10_qwen3_4b_fused_qkv_tps"] > 83.0
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["gb10_qwen3_4b_b16_agg_decode_tps"] > 440.0
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["gb10_ptx_modules_loaded_live"] == 63
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["m2_ultra_gen66_5of5_deterministic_all3_ports"]
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["m2_ultra_gen66_live_ports_ok"] == 3
            and SWEEP_LEDGER["stage21_noble_wave18_hyperopt_gen66"]["failed_systemd_units"] == 0
        ),
        "stage22_noble_wave19_coopmat_b16_gen67_verified": (
            SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["noble_store_castore_envelopes"] == 250
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["noble_store_fn_nodes"] == 192
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["universal_spirv_slices_spirv_val_pass"] == 64
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["universal_metal_slices_admitted"] == 64
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["universal_ptx_slices_ptxas_sm121a_pass"] == 64
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["tcb_rx_ratchet_passed"]
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["tcb_rx_compile_fail_forgery_proofs"] == 3
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["tcb_noble_npkg_amx_unsafe_count"] == 0
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["tcb_noble_lang_loc_delta"] == 0
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["m2u_qwen3_4b_b16_wave19_tps"] > 395.0
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["m2u_qwen3_4b_b16_exact_b1_parity"]
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["m2u_qwen3_4b_live_http_b16_wall_tps"] > 280.0
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["m2u_qwen3_coder_30b_b16_wave19_tps"] > 395.0
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["m2u_qwen3_coder_30b_b16_exact_b1_parity"]
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["m2u_qwen3_coder_30b_live_http_b16_wall_tps"] > 240.0
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["m2u_deepseek_v2_lite_b16_wave19_tps"] > 495.0
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["m2u_deepseek_v2_lite_b16_exact_b1_parity"]
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["m2u_deepseek_v2_lite_live_http_b16_wall_tps"] > 330.0
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["m2_ultra_gen67_5of5_deterministic_all3_ports"]
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["m2_ultra_gen67_live_ports_ok"] == 3
            and SWEEP_LEDGER["stage22_noble_wave19_coopmat_b16_gen67"]["failed_systemd_units"] == 0
        ),
        "stage23_noble_wave20_prefill_gqa4h_gb10_gen68_verified": (
            SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["noble_store_castore_envelopes"] == 253
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["noble_store_fn_nodes"] == 195
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["universal_spirv_slices_spirv_val_pass"] == 65
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["universal_metal_slices_admitted"] == 65
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["universal_ptx_slices_ptxas_sm121a_pass"] == 65
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["tcb_rx_ratchet_passed"]
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["tcb_rx_compile_fail_forgery_proofs"] == 3
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["tcb_noble_npkg_amx_unsafe_count"] == 0
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["tcb_noble_lang_loc_delta"] == 0
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["m2u_qwen3_4b_prefill_1696t_wave20_tps"] > 940.0
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["m2u_qwen3_4b_stream_4096t_wave20_tps"] > 955.0
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["m2u_qwen3_4b_stream_4096t_recall_pct"] == 100.0
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["m2u_qwen3_4b_b16_wave20_tps"] > 400.0
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["m2u_qwen3_4b_b16_exact_b1_parity"]
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["m2u_qwen3_4b_live_http_b16_wall_tps"] > 300.0
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["m2u_qwen3_coder_30b_b16_wave20_tps"] > 395.0
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["m2u_qwen3_coder_30b_b16_exact_b1_parity"]
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["m2u_qwen3_coder_30b_live_http_b16_wall_tps"] > 275.0
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["m2u_deepseek_v2_lite_b16_wave20_tps"] > 495.0
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["m2u_deepseek_v2_lite_b16_exact_b1_parity"]
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["m2u_deepseek_v2_lite_live_http_b16_wall_tps"] > 360.0
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["gb10_ptx_modules_loaded_live"] == 65
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["gb10_qwen3_4b_b1_wave20_tps"] > 85.0
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["gb10_qwen3_4b_prefill_1696t_wave20_tps"] > 1290.0
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["gb10_qwen3_4b_stream_4096t_wave20_tps"] > 1020.0
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["gb10_qwen3_4b_b16_wave20_tps"] > 440.0
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["gb10_qwen3_4b_b16_exact_b1_parity"]
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["m2_ultra_gen68_5of5_deterministic_all3_ports"]
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["m2_ultra_gen68_live_ports_ok"] == 3
            and SWEEP_LEDGER["stage23_noble_wave20_prefill_gqa4h_gb10_gen68"]["failed_systemd_units"] == 0
        ),
        "stage24_noble_wave21_flash2_b64_meta_fused_gen69_verified": (
            SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["noble_store_castore_envelopes"] == 271
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["noble_store_fn_nodes"] == 213
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["universal_spirv_slices_spirv_val_pass"] == 71
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["universal_metal_slices_admitted"] == 71
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["universal_ptx_slices_ptxas_sm121a_pass"] == 71
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["tcb_rx_ratchet_passed"]
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["tcb_rx_compile_fail_forgery_proofs"] == 3
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["tcb_noble_npkg_amx_unsafe_count"] == 0
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["tcb_noble_lang_loc_delta"] == 0
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["b64_rope_kv_argmax_dispatches_after"] == 109
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["m2u_qwen3_4b_stream_4096t_wave21_tps"] > 980.0
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["m2u_qwen3_4b_stream_4096t_recall_pct"] == 100.0
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["m2u_qwen3_4b_b32_wave21_tps"] > 600.0
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["m2u_qwen3_4b_b64_wave21_tps"] > 740.0
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["m2u_qwen3_4b_b1_to_b64_exact_b1_parity"]
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["m2u_qwen3_4b_live_http_b32_wall_tps"] > 315.0
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["m2u_qwen3_coder_30b_b32_wave21_tps"] > 500.0
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["m2u_qwen3_coder_30b_b64_wave21_tps"] > 570.0
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["m2u_qwen3_coder_30b_b1_to_b64_exact_b1_parity"]
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["m2u_qwen3_coder_30b_live_http_b32_wall_tps"] > 315.0
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["m2u_deepseek_v2_lite_b32_wave21_tps"] > 600.0
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["m2u_deepseek_v2_lite_b64_wave21_tps"] > 650.0
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["m2u_deepseek_v2_lite_b1_to_b64_exact_b1_parity"]
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["m2u_deepseek_v2_lite_live_http_b32_wall_tps"] > 400.0
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["gb10_ptx_modules_loaded_live"] == 71
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["gb10_qwen3_4b_b32_wave21_tps"] > 760.0
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["gb10_qwen3_4b_b64_wave21_tps"] > 1030.0
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["gb10_qwen3_4b_stream_4096t_wave21_tps"] > 1025.0
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["gb10_qwen3_4b_b1_to_b64_exact_b1_parity"]
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["m2_ultra_gen69_5of5_deterministic_all3_ports"]
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["m2_ultra_gen69_live_ports_ok"] == 3
            and SWEEP_LEDGER["stage24_noble_wave21_flash2_b64_meta_fused_gen69"]["failed_systemd_units"] == 0
        ),
        "stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72_verified": (
            SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["noble_store_castore_envelopes"] == 295
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["noble_store_fn_nodes"] == 237
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["universal_spirv_slices_spirv_val_pass"] == 79
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["universal_metal_slices_admitted"] == 79
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["universal_ptx_slices_ptxas_sm121a_pass"] == 79
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["tcb_rx_ratchet_passed"]
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["tcb_rx_compile_fail_forgery_proofs"] == 3
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["tcb_noble_npkg_amx_unsafe_count"] == 0
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["tcb_noble_lang_loc_delta"] == 0
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["nemotron_3_5_super_120b_b1_burst_tps"] > 25.0
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["nemotron_3_5_super_120b_b16_tps"] > 110.0
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["nemotron_3_5_super_120b_needle_562t_exact"]
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["nemotron_3_5_super_120b_5of5_deterministic"]
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["rwkv7_g1n_13_3b_kv_mb"] == 0.0
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["rwkv7_g1n_13_3b_b1_burst_tps"] > 38.0
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["rwkv7_g1n_13_3b_b64_tps"] > 250.0
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["rwkv7_g1n_13_3b_b1_to_b64_exact_b1_parity"]
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["rwkv7_g1n_13_3b_needle_559t_exact"]
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["rwkv7_g1n_13_3b_5of5_deterministic"]
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["m2_ultra_gen72_live_ports_ok"] == 5
            and SWEEP_LEDGER["stage25_noble_wave22_nemotron120b_rwkv7_13b_gen72"]["failed_systemd_units"] == 0
        ),
        "stage26_noble_wave23_m2_ultra_superopt_gen73_verified": (
            SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["noble_store_castore_envelopes"] == 301
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["noble_store_fn_nodes"] == 243
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["universal_spirv_slices_spirv_val_pass"] == 81
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["universal_metal_slices_admitted"] == 81
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["universal_ptx_slices_ptxas_sm121a_pass"] == 81
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["tcb_rx_ratchet_passed"]
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["tcb_rx_compile_fail_forgery_proofs"] == 3
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["tcb_noble_npkg_amx_unsafe_count"] == 0
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["tcb_apple_ane_unsafe_count"] == 0
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["tcb_noble_lang_loc_delta"] == 0
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["nemotron_3_5_super_120b_b1_burst_tps"] > 42.0
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["nemotron_3_5_super_120b_b1_cb_tps"] > 39.0
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["nemotron_3_5_super_120b_b8_tps"] > 88.0
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["nemotron_3_5_super_120b_b16_tps"] > 125.0
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["nemotron_3_5_super_120b_b1_to_b16_exact_b1_parity"]
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["nemotron_3_5_super_120b_5of5_deterministic"]
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["rwkv7_g1n_13_3b_kv_mb"] == 0.0
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["rwkv7_g1n_13_3b_b1_burst_tps"] > 45.0
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["rwkv7_g1n_13_3b_b1_cb_tps"] > 44.0
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["rwkv7_g1n_13_3b_b8_tps"] > 78.0
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["rwkv7_g1n_13_3b_b64_tps"] > 265.0
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["rwkv7_g1n_13_3b_b1_to_b64_exact_b1_parity"]
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["rwkv7_g1n_13_3b_5of5_deterministic"]
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["deepseek_v2_lite_b32_tps"] > 630.0
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["deepseek_v2_lite_b1_to_b32_exact_b1_parity"]
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["rwkv7_g1n_13_3b_live_http_b16_wall_tps"] > 105.0
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["nemotron_3_5_super_120b_live_http_b16_wall_tps"] > 75.0
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["lattice_13node_5lab_5port_gate_passed"]
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["m2_ultra_gen73_live_ports_ok"] == 5
            and SWEEP_LEDGER["stage26_noble_wave23_m2_ultra_superopt_gen73"]["failed_systemd_units"] == 0
        ),
        "stage27_noble_wave24_m2_ultra_superopt_gen77_verified": (
            SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["noble_store_castore_envelopes"] == 301
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["noble_store_fn_nodes"] == 243
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["universal_spirv_slices_spirv_val_pass"] == 81
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["universal_metal_slices_admitted"] == 81
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["universal_ptx_slices_ptxas_sm121a_pass"] == 81
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["tcb_rx_ratchet_passed"]
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["tcb_rx_compile_fail_forgery_proofs"] == 3
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["tcb_noble_npkg_amx_unsafe_count"] == 0
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["tcb_apple_ane_unsafe_count"] == 0
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["tcb_noble_lang_net_loc_delta"] <= 0
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["qwen3_4b_b8_tps"] > 290.0
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["qwen3_4b_b16_tps"] > 550.0
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["qwen3_4b_b32_tps"] > 840.0
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["qwen3_4b_b64_tps"] > 910.0
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["qwen3_4b_b1_to_b64_exact_b1_parity"]
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["qwen3_4b_live_http_b16_wall_tps"] > 390.0
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["qwen3_coder_30b_live_http_b16_wall_tps"] > 320.0
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["deepseek_v2_lite_b32_tps"] > 685.0
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["deepseek_v2_lite_live_http_b16_wall_tps"] > 400.0
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["deepseek_v2_lite_b1_to_b32_exact_b1_parity"]
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["nemotron_3_5_super_120b_live_http_b16_wall_tps"] > 90.0
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["rwkv7_g1n_13_3b_b8_tps"] > 100.0
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["rwkv7_g1n_13_3b_b16_tps"] > 190.0
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["rwkv7_g1n_13_3b_b32_tps"] > 265.0
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["rwkv7_g1n_13_3b_b64_tps"] > 290.0
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["rwkv7_g1n_13_3b_b64_q4_coopmat_ms"] < 175.0
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["rwkv7_g1n_13_3b_live_http_b16_wall_tps"] > 135.0
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["rwkv7_g1n_13_3b_b1_to_b64_exact_b1_parity"]
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["all_5_ports_5of5_deterministic"]
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["fleet_5port_combined_live_http_b16_wall_tps"] > 1350.0
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["lattice_13node_5lab_5port_gate_passed"]
            and SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["m2_ultra_gen77_live_ports_ok"] == 5
        ),
        "stage28_noble_wave25_m2_ultra_superopt_gen82_verified": (
            SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["noble_store_castore_envelopes"] == 301
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["noble_store_fn_nodes"] == 243
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["universal_spirv_slices_spirv_val_pass"] == 81
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["universal_metal_slices_admitted"] == 81
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["universal_ptx_slices_ptxas_sm121a_pass"] == 81
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["tcb_rx_ratchet_passed"]
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["tcb_rx_compile_fail_forgery_proofs"] == 3
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["tcb_noble_npkg_amx_unsafe_count"] == 0
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["tcb_apple_ane_unsafe_count"] == 0
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["qwen3_4b_b32_tps"]
            > SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["qwen3_4b_b32_tps"]
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["qwen3_4b_b64_tps"]
            > SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["qwen3_4b_b64_tps"]
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["qwen3_4b_b1_to_b64_exact_b1_parity"]
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["qwen3_4b_live_http_b16_wall_tps"]
            > SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["qwen3_4b_live_http_b16_wall_tps"]
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["qwen3_coder_30b_live_http_b16_wall_tps"]
            > SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["qwen3_coder_30b_live_http_b16_wall_tps"]
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["deepseek_v2_lite_b32_tps"]
            > SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["deepseek_v2_lite_b32_tps"]
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["deepseek_v2_lite_live_http_b16_wall_tps"]
            > SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["deepseek_v2_lite_live_http_b16_wall_tps"]
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["deepseek_v2_lite_b1_to_b64_exact_b1_parity"]
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["nemotron_3_5_super_120b_live_http_b16_wall_tps"]
            > SWEEP_LEDGER["stage27_noble_wave24_m2_ultra_superopt_gen77"]["nemotron_3_5_super_120b_live_http_b16_wall_tps"]
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["rwkv7_g1n_13_3b_b64_tps"] > 340.0
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["rwkv7_g1n_13_3b_b64_q4_coopmat_ms"] < 156.0
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["rwkv7_g1n_13_3b_b64_bf16_lora_ms"] < 13.0
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["rwkv7_g1n_13_3b_live_http_b16_wall_tps"] > 150.0
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["rwkv7_g1n_13_3b_b1_to_b64_exact_b1_parity"]
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["all_5_ports_5of5_deterministic"]
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["fleet_5port_combined_live_http_b16_wall_tps"] > 1425.0
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["lattice_13node_5lab_5port_gate_passed"]
            and SWEEP_LEDGER["stage28_noble_wave25_m2_ultra_superopt_gen82"]["m2_ultra_gen82_live_ports_ok"] == 5
        ),
        "stage29_noble_wave26_full_noble_store_v2_gen85_verified": (
            SWEEP_LEDGER["stage29_noble_wave26_full_noble_store_v2_gen85"]["noble_store_total_castore_envelopes"] == 342
            and SWEEP_LEDGER["stage29_noble_wave26_full_noble_store_v2_gen85"]["noble_store_code_castore_envelopes"] == 301
            and SWEEP_LEDGER["stage29_noble_wave26_full_noble_store_v2_gen85"]["noble_store_index_contracts_verified"] == 243
            and SWEEP_LEDGER["stage29_noble_wave26_full_noble_store_v2_gen85"]["noble_store_index_by_key_verified"] == 243
            and SWEEP_LEDGER["stage29_noble_wave26_full_noble_store_v2_gen85"]["noble_store_index_recipes_verified"] == 1
            and SWEEP_LEDGER["stage29_noble_wave26_full_noble_store_v2_gen85"]["noble_store_index_slots_verified"] == 1
            and SWEEP_LEDGER["stage29_noble_wave26_full_noble_store_v2_gen85"]["noble_store_index_outputs_verified"] == 1
            and SWEEP_LEDGER["stage29_noble_wave26_full_noble_store_v2_gen85"]["noble_store_model_slots_verified"] == 5
            and SWEEP_LEDGER["stage29_noble_wave26_full_noble_store_v2_gen85"]["noble_store_weights_shards_verified_total"] == 23
            and SWEEP_LEDGER["stage29_noble_wave26_full_noble_store_v2_gen85"]["noble_store_weights_bytes_verified_total"] > 105_000_000_000
            and SWEEP_LEDGER["stage29_noble_wave26_full_noble_store_v2_gen85"]["noble_store_radix_kv_castore_verified"]
            and SWEEP_LEDGER["stage29_noble_wave26_full_noble_store_v2_gen85"]["noble_store_p2p_sync_cold_envelopes"] == 301
            and SWEEP_LEDGER["stage29_noble_wave26_full_noble_store_v2_gen85"]["noble_store_p2p_sync_warm_dedup_pct"] == 100.0
            and SWEEP_LEDGER["stage29_noble_wave26_full_noble_store_v2_gen85"]["tcb_rx_ratchet_passed"]
            and SWEEP_LEDGER["stage29_noble_wave26_full_noble_store_v2_gen85"]["tcb_rx_compile_fail_forgery_proofs"] == 3
            and SWEEP_LEDGER["stage29_noble_wave26_full_noble_store_v2_gen85"]["m2_ultra_gen85_live_ports_weights_verified"] == 5
        ),
        "stage30_noble_wave30_chunked_eagle3_mantle_gen88_verified": (
            SWEEP_LEDGER["stage30_noble_wave30_chunked_eagle3_mantle_gen88"]["nssa_gpu_tv_tests_passed"] >= 27
            and SWEEP_LEDGER["stage30_noble_wave30_chunked_eagle3_mantle_gen88"]["universal_spirv_slices_spirv_val_pass"] == 81
            and SWEEP_LEDGER["stage30_noble_wave30_chunked_eagle3_mantle_gen88"]["universal_metal_slices_admitted"] == 81
            and SWEEP_LEDGER["stage30_noble_wave30_chunked_eagle3_mantle_gen88"]["universal_ptx_slices_ptxas_sm121a_pass"] == 81
            and SWEEP_LEDGER["stage30_noble_wave30_chunked_eagle3_mantle_gen88"]["lean4_35_warning_as_error_pass"]
            and SWEEP_LEDGER["stage30_noble_wave30_chunked_eagle3_mantle_gen88"]["coder30b_eagle3_6prompt_mean_tps"] > 160.0
            and SWEEP_LEDGER["stage30_noble_wave30_chunked_eagle3_mantle_gen88"]["coder30b_eagle3_py_algo_tps"] > 205.0
            and SWEEP_LEDGER["stage30_noble_wave30_chunked_eagle3_mantle_gen88"]["coder30b_eagle3_sse_done"]
            and SWEEP_LEDGER["stage30_noble_wave30_chunked_eagle3_mantle_gen88"]["nemotron_120b_chunked_c64_cold_pp_tps"] > 155.0
            and SWEEP_LEDGER["stage30_noble_wave30_chunked_eagle3_mantle_gen88"]["nemotron_120b_16tok_exact_parity"]
            and SWEEP_LEDGER["stage30_noble_wave30_chunked_eagle3_mantle_gen88"]["rwkv7_13b_chunked_c64_cold_pp_tps"] > 300.0
            and SWEEP_LEDGER["stage30_noble_wave30_chunked_eagle3_mantle_gen88"]["rwkv7_13b_16tok_exact_parity"]
            and SWEEP_LEDGER["stage30_noble_wave30_chunked_eagle3_mantle_gen88"]["noble_mantle_relocate_auto_stamped_mantleprov01"]
            and SWEEP_LEDGER["stage30_noble_wave30_chunked_eagle3_mantle_gen88"]["all_5_ports_maps_nix_zero"]
            and SWEEP_LEDGER["stage30_noble_wave30_chunked_eagle3_mantle_gen88"]["all_5_ports_env_nix_zero"]
            and SWEEP_LEDGER["stage30_noble_wave30_chunked_eagle3_mantle_gen88"]["bpf_lsm_enforce_active"]
            and SWEEP_LEDGER["stage30_noble_wave30_chunked_eagle3_mantle_gen88"]["m2_ultra_live_ports_ok"] == 5
        ),
        "stage31_noble_wave31_fleet_rising_tides_gen89_verified": (
            SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["onix_darwin_unit_tests_passed"] >= 14
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["tcb_rx_ratchet_passed"]
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["tcb_rx_compile_fail_forgery_proofs"] == 3
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["verify_onixos_pure_suites_passed"] >= 48
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["qwen3_4b_shared_sys_pp_speedup_x"] > 4.5
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["qwen3_4b_exact_warm_pp_speedup_x"] > 40.0
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["coder30b_eagle3_batched_kv_sync_bit_exact"]
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["coder30b_shared_sys_wall_speedup_x"] > 5.0
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["coder30b_exact_warm_wall_speedup_x"] > 9.0
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["coder30b_eagle3_sse_done"]
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["deepseek_shared_sys_pp_speedup_x"] > 7.5
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["deepseek_exact_warm_pp_speedup_x"] > 55.0
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["nemotron120b_recurrent_shared_sys_pp_speedup_x"] > 5.0
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["nemotron120b_recurrent_exact_warm_pp_speedup_x"] > 120.0
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["rwkv7_13b_recurrent_shared_sys_pp_speedup_x"] > 5.0
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["rwkv7_13b_recurrent_exact_warm_pp_speedup_x"] > 90.0
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["rejected_scalar_fp32_moe_tp_t4_reverted_zero_b4_regression"]
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["noble_mantle_relocate_auto_stamped_mantleprov01"]
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["all_5_ports_maps_nix_zero"]
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["all_5_ports_env_nix_zero"]
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["bpf_lsm_enforce_active"]
            and SWEEP_LEDGER["stage31_noble_wave31_fleet_rising_tides_gen89"]["m2_ultra_live_ports_ok"] == 5
        ),
    }
    passed = all(checks.values())

    summary = {
        "schema": 1,
        "profile": PROFILE,
        "passed": passed,
        "target_release": TARGET_RELEASE,
        "target_wheel_version": TARGET_WHEEL_VERSION,
        "target_wheel_sha256": TARGET_WHEEL_SHA256,
        "checks": checks,
        "derived_metrics": {
            "qwen3_decode_speedup_vs_v55": round(decode_gain_vs_v55, 4),
            "qwen3_short_prefill_speedup_vs_v55": round(prefill_s_gain_vs_v55, 4),
            "qwen3_long_prefill_speedup_vs_v55": round(prefill_l_gain_vs_v55, 4),
            "qwen3_long_decode_speedup_vs_v55": round(long_dec_gain_vs_v55, 4),
            "vulkan_submit_reduction_x": submit_reduction,
            "vulkan_dispatches_saved_per_tok": dispatch_reduction,
            "dsv41_moe_m5_speedup_vs_v55": round(moe_m5_speedup, 4),
            "dsv41_moe_m16_speedup_vs_v55": round(moe_m16_speedup, 4),
        },
        "storage_buffer_sharding": {
            "unsharded_w13": unsharded_w13,
            "unsharded_gate": unsharded_gate,
            "sharded_gate_3x128": sharded_gate_3x128,
            "sharded_down_3x128": sharded_down_3x128,
        },
        "negative_control_v55_reason": v55_reason,
        "ledger": SWEEP_LEDGER,
    }

    summary_path = out / "summary.json"
    summary_path.write_text(json.dumps(summary, indent=2, allow_nan=False) + "\n", encoding="utf-8")
    complete_path = out / "COMPLETE"
    complete_path.write_text(
        json.dumps({"passed": passed, "summary_sha256": sha256_file(summary_path)}, indent=2) + "\n",
        encoding="utf-8",
    )
    print(f"{PROFILE}: {'PASS' if passed else 'FAIL'} ({sum(checks.values())}/{len(checks)} checks)")
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
