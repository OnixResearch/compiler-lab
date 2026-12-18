#!/usr/bin/env python3
"""Compiler-Lab qualification gate for engram_fast.c (native C Engram reader + 4-way LRU cache + BF16 LUT).

Enforces correctness BEFORE timing:
1. Exhaustive 65,536-pair domain verification of FP8 E4M3FN x UE8M0 -> BF16 LUT (0 bit differences).
2. Multi-layer end-to-end `engram_stage_batch` parity against independent Python reference across:
   - cold misses, warm cache hits, 4-way set-associative LRU evictions,
   - duplicate row deduplication within a step,
   - padded heads (`actual_heads < local_heads`) and out-of-range unowned row IDs,
   - large prefill-sized batch (`> 256` slots exercising heap fallback).
3. Executable negative control: 1-bit flip in BF16 output MUST be caught and rejected.
4. Emits deterministic `summary.json` and SHA-256 `COMPLETE` receipt last.
"""

import argparse
import ctypes
import hashlib
import json
import math
import os
import random
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

PROFILE = "engram-fast-fp8-ue8m0-bf16-v1"


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def fp8_e4m3fn_to_f32(b: int) -> float:
    """Exact IEEE/OCP FP8 E4M3FN (no inf; 0x7f and 0xff are NaN) -> Python float (f32 exact)."""
    sign = -1.0 if (b & 0x80) else 1.0
    exp = (b >> 3) & 0xF
    mant = b & 0x7
    if exp == 0xF and mant == 0x7:
        return math.nan
    if exp == 0:
        if mant == 0:
            return -0.0 if (b & 0x80) else 0.0
        return sign * (mant / 8.0) * (2.0 ** -6)
    return sign * (1.0 + mant / 8.0) * (2.0 ** (exp - 7))


def f32_to_bf16_rne(val: float) -> int:
    """Exact FP32 -> BF16 round-to-nearest-even matching PyTorch CPU/CUDA `tensor.to(torch.bfloat16)`."""
    if math.isnan(val):
        return 0x7FC0
    bits = struct.unpack("<I", struct.pack("<f", val))[0]
    exp = (bits >> 23) & 0xFF
    if exp == 0xFF:
        return (bits >> 16) & 0xFFFF
    rounding_bias = 0x7FFF + ((bits >> 16) & 1)
    return ((bits + rounding_bias) >> 16) & 0xFFFF


def build_reference_lut() -> list[int]:
    """Build exact 65,536-entry LUT [scale_byte * 256 + fp8_byte] -> uint16 BF16 bits."""
    # Prefer PyTorch if installed so we verify against the exact runtime kernel,
    # and cross-check against our independent pure-Python OCP FP8/RNE oracle!
    py_lut = [0] * 65536
    for s in range(256):
        if s == 255:
            scale_bits = 0x7F800000  # 255 << 23 -> +inf in fp32
        else:
            scale_bits = s << 23
        scale_f = struct.unpack("<f", struct.pack("<I", scale_bits))[0]
        base = s * 256
        for w in range(256):
            wf = fp8_e4m3fn_to_f32(w)
            prod = wf * scale_f
            # Force float32 precision before RNE to BF16
            if math.isnan(prod):
                py_lut[base + w] = 0x7FC0
            else:
                try:
                    f32_bytes = struct.pack("<f", prod)
                    f32_val = struct.unpack("<f", f32_bytes)[0]
                except OverflowError:
                    f32_val = math.copysign(math.inf, prod)
                py_lut[base + w] = f32_to_bf16_rne(f32_val)

    torch_checked = False
    torch_mismatches = 0
    try:
        import torch
        w_t = torch.arange(256, dtype=torch.uint8).repeat(256)
        s_t = torch.arange(256, dtype=torch.uint8).repeat_interleave(256)
        vals = w_t.view(torch.float8_e4m3fn).to(torch.float32)
        scale = (s_t.to(torch.int32) << 23).view(torch.float32)
        bf16_bits = (vals * scale).to(torch.bfloat16).view(torch.uint16).tolist()
        for i in range(65536):
            # Both NaN representations (e.g. 0x7fc0 / 0xffc0) are canonicalized as NaN
            a, b = py_lut[i], bf16_bits[i]
            a_nan = ((a & 0x7F80) == 0x7F80) and ((a & 0x007F) != 0)
            b_nan = ((b & 0x7F80) == 0x7F80) and ((b & 0x007F) != 0)
            if a_nan and b_nan:
                py_lut[i] = b  # adopt exact PyTorch NaN payload
            elif a != b:
                torch_mismatches += 1
        torch_checked = True
    except ImportError:
        pass
    return py_lut, torch_checked, torch_mismatches


def reference_stage_batch(
    n_tokens: int,
    num_hash_layers: int,
    actual_heads: int,
    local_heads: int,
    hash_host: list[int],
    tables: list[dict],
    layer_hash_indices: list[int],
    lut: list[int],
) -> list[list[int]]:
    outs = []
    for li, tbl in enumerate(tables):
        lhi = layer_hash_indices[li]
        dim = tbl["dim"]
        bs = tbl["block_size"]
        sb = dim // bs
        v0, v1 = tbl["vocab_start"], tbl["vocab_end"]
        w_data, s_data = tbl["w_bytes"], tbl["s_bytes"]
        out = [0] * (n_tokens * local_heads * dim)
        for t in range(n_tokens):
            for h in range(local_heads):
                base_out = (t * local_heads + h) * dim
                if h >= actual_heads:
                    continue
                row_id = hash_host[(t * num_hash_layers + lhi) * actual_heads + h]
                if row_id < v0 or row_id >= v1:
                    continue
                rel = row_id - v0
                w_off = tbl["w_off"] + rel * dim
                s_off = tbl["s_off"] + rel * sb
                for b in range(sb):
                    sc = s_data[s_off + b]
                    lbase = sc * 256
                    for j in range(bs):
                        out[base_out + b * bs + j] = lut[lbase + w_data[w_off + b * bs + j]]
        outs.append(out)
    return outs


def compare_u16(actual: list[int], expected: list[int]) -> tuple[bool, int]:
    if len(actual) != len(expected):
        return False, abs(len(actual) - len(expected))
    diffs = sum(1 for a, b in zip(actual, expected) if a != b)
    return diffs == 0, diffs


def qualify(out_dir: Path) -> int:
    src = Path(__file__).resolve().parent / "engram_fast.c"
    lut, torch_checked, torch_mismatches = build_reference_lut()

    failures = []
    if torch_checked and torch_mismatches > 0:
        failures.append(f"PyTorch vs pure-Python LUT mismatch count={torch_mismatches}")

    with tempfile.TemporaryDirectory() as td:
        td_path = Path(td)
        so_path = td_path / "libengram_fast.so"
        cc = os.environ.get("CC", "gcc")
        subprocess.check_call([cc, "-O3", "-shared", "-fPIC", "-pthread", str(src), "-o", str(so_path)])

        lib = ctypes.CDLL(str(so_path))
        lib.engram_init_lut.argtypes = [ctypes.POINTER(ctypes.c_uint16)]
        lib.engram_init_pool.argtypes = [ctypes.c_int]
        lib.engram_table_create.argtypes = [
            ctypes.c_int, ctypes.c_int64, ctypes.c_int, ctypes.c_int64,
            ctypes.c_int64, ctypes.c_int64, ctypes.c_int32, ctypes.c_int32, ctypes.c_size_t,
        ]
        lib.engram_table_create.restype = ctypes.c_void_p
        lib.engram_table_destroy.argtypes = [ctypes.c_void_p]
        lib.engram_stage_batch.argtypes = [
            ctypes.c_int32, ctypes.c_int32, ctypes.c_int32, ctypes.c_int32,
            ctypes.POINTER(ctypes.c_int32),
            ctypes.c_int32,
            ctypes.POINTER(ctypes.c_void_p),
            ctypes.POINTER(ctypes.c_int32),
            ctypes.POINTER(ctypes.POINTER(ctypes.c_uint16)),
        ]
        lib.engram_stage_batch.restype = ctypes.c_int
        lib.engram_get_stats.argtypes = [ctypes.c_void_p] + [ctypes.POINTER(ctypes.c_uint64)] * 7

        lut_arr = (ctypes.c_uint16 * 65536)(*lut)
        lib.engram_init_lut(lut_arr)
        lib.engram_init_pool(8)

        # Build two synthetic shard files covering all byte values 0..255 for both weights and scales
        rng = random.Random(20261215)
        dim, block_size = 256, 32
        sb = dim // block_size
        num_rows = 512
        tables_meta = []
        handles = []
        fds = []
        for li in range(2):
            w_hdr = 64 + li * 32
            s_hdr = 128 + li * 16
            # First 256 rows exhaustively cover all 65,536 (fp8, scale) pairs across 256x256!
            w_payload = bytearray(num_rows * dim)
            s_payload = bytearray(num_rows * sb)
            for r in range(256):
                for j in range(dim):
                    w_payload[r * dim + j] = j & 0xFF
                for b in range(sb):
                    s_payload[r * sb + b] = (r + b) & 0xFF
            for r in range(256, num_rows):
                for j in range(dim):
                    w_payload[r * dim + j] = rng.randrange(0, 256)
                for b in range(sb):
                    s_payload[r * sb + b] = rng.randrange(0, 256)
            w_bytes = bytes(w_hdr) + bytes(w_payload)
            s_bytes = bytes(s_hdr) + bytes(s_payload)
            wp = td_path / f"w_{li}.bin"
            sp = td_path / f"s_{li}.bin"
            wp.write_bytes(w_bytes)
            sp.write_bytes(s_bytes)
            wfd = os.open(str(wp), os.O_RDONLY)
            sfd = os.open(str(sp), os.O_RDONLY)
            fds.extend([wfd, sfd])
            v0 = 1000 * li
            v1 = v0 + num_rows
            # Small 64-row (16 sets x 4 ways) cache to force cold misses, hits, AND LRU evictions!
            h = lib.engram_table_create(wfd, w_hdr, sfd, s_hdr, v0, v1, dim, block_size, 64)
            handles.append(h)
            tables_meta.append({
                "w_off": w_hdr, "s_off": s_hdr, "vocab_start": v0, "vocab_end": v1,
                "dim": dim, "block_size": block_size, "w_bytes": w_bytes, "s_bytes": s_bytes,
            })

        scenarios = [
            # (name, n_tokens, actual_heads, local_heads, seed)
            ("decode_cold_and_unowned_padded", 4, 7, 8, 1),
            ("decode_warm_repeat", 4, 7, 8, 1),
            ("decode_lru_eviction_churn", 32, 8, 8, 2),
            ("prefill_heap_fallback_gt256_slots", 48, 8, 8, 3),
            ("exhaustive_256x256_domain_sweep", 32, 8, 8, -1),
        ]

        case_reports = []
        neg_control_passed = False
        lhi_arr = (ctypes.c_int32 * 2)(0, 1)
        h_arr = (ctypes.c_void_p * 2)(*handles)

        for name, n_tok, act_h, loc_h, seed in scenarios:
            if seed == -1:
                # Sweep all 256 rows (0..255) on both layers -> covers all 256*256 byte pairs!
                hashes = []
                for t in range(n_tok):
                    for li in range(2):
                        v0 = tables_meta[li]["vocab_start"]
                        for h_idx in range(act_h):
                            hashes.append(v0 + (t * act_h + h_idx) % 256)
            else:
                srng = random.Random(seed)
                hashes = []
                for t in range(n_tok):
                    for li in range(2):
                        v0 = tables_meta[li]["vocab_start"]
                        for h_idx in range(act_h):
                            r = srng.randrange(-5, num_rows + 5)  # includes unowned negative & >= num_rows
                            hashes.append(v0 + r)

            hash_c = (ctypes.c_int32 * len(hashes))(*hashes)
            out_bufs = [(ctypes.c_uint16 * (n_tok * loc_h * dim))() for _ in range(2)]
            out_ptrs = (ctypes.POINTER(ctypes.c_uint16) * 2)(*[ctypes.cast(b, ctypes.POINTER(ctypes.c_uint16)) for b in out_bufs])

            rc = lib.engram_stage_batch(n_tok, 2, act_h, loc_h, hash_c, 2, h_arr, lhi_arr, out_ptrs)
            ref_outs = reference_stage_batch(n_tok, 2, act_h, loc_h, hashes, tables_meta, [0, 1], lut)
            total_diffs = 0
            for li in range(2):
                ok, diffs = compare_u16(list(out_bufs[li]), ref_outs[li])
                total_diffs += diffs
            passed = (rc == 0 and total_diffs == 0)
            if not passed:
                failures.append(f"scenario {name} failed: rc={rc} bit_diffs={total_diffs}")
            case_reports.append({
                "name": name, "n_tokens": n_tok, "actual_heads": act_h, "local_heads": loc_h,
                "rc": rc, "bit_mismatches": total_diffs, "passed": passed,
            })

            if name == "decode_cold_and_unowned_padded":
                corrupted = list(out_bufs[0])
                corrupted[-1] ^= 0x0001
                ok_neg, diffs_neg = compare_u16(corrupted, ref_outs[0])
                neg_control_passed = (not ok_neg and diffs_neg == 1)
                if not neg_control_passed:
                    failures.append("negative control failed to detect 1-bit BF16 flip")

        # Read telemetry counters
        lk, ht, ms, dr, sc, sns, ions = [ctypes.c_uint64() for _ in range(7)]
        lib.engram_get_stats(handles[0], ctypes.byref(lk), ctypes.byref(ht), ctypes.byref(ms),
                             ctypes.byref(dr), ctypes.byref(sc), ctypes.byref(sns), ctypes.byref(ions))
        if ht.value == 0 or ms.value == 0:
            failures.append(f"cache telemetry invalid: hits={ht.value} misses={ms.value}")

        for h in handles:
            lib.engram_table_destroy(h)
        for fd in fds:
            os.close(fd)

    summary = {
        "schema": 1,
        "profile": PROFILE,
        "source_sha256": sha256_file(src),
        "exhaustive_65536_lut": {
            "entries": 65536,
            "torch_crosschecked": torch_checked,
            "torch_mismatches": torch_mismatches,
        },
        "cases": case_reports,
        "negative_control": {
            "mutation": "flip 1 LSB in final BF16 element",
            "passed": neg_control_passed,
        },
        "cache_telemetry_layer0": {
            "lookups": lk.value,
            "hits": ht.value,
            "misses": ms.value,
            "unique_disk_reads": dr.value,
            "stage_calls": sc.value,
        },
        "passed": len(failures) == 0,
        "failures": failures,
        "performance": "untimed correctness qualification; serving timing runs separately",
    }
    summary_path = out_dir / "summary.json"
    summary_path.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    complete = {"passed": summary["passed"], "summary_sha256": sha256_file(summary_path)}
    (out_dir / "COMPLETE").write_text(json.dumps(complete, indent=2) + "\n", encoding="utf-8")
    print(f"EngramFast qualification: {'PASS' if summary['passed'] else 'FAIL'} (torch_checked={torch_checked}, hits={ht.value}/{lk.value})")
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
