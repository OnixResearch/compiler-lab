#!/usr/bin/env python3
"""Qualify the v0.7.41 BF16 RMSNorm switch with untimed, physical Vulkan runs."""

import argparse
import hashlib
import json
import math
import os
import platform
import re
import struct
import subprocess
import sys
from pathlib import Path

PROFILE = "mlx-rmsnorm-v0.7.41-g14d-bf16-v1"
TAG = "v0.7.41"
REVISION = "8380f0020708d1b14c1a7e5ff912fd2a8134be08"
MLX_VERSION = "0.32.4.dev202611111431+8380f002"
KNOB = "MLX_OMARCHY_NORM_APPLE_2560"
TRACE = "MLX_OMARCHY_TRACE_DISPATCH"
DEVICE_INDEX = "MLX_OMARCHY_DEVICE_INDEX"
WIDTH = 2560
ROWS = (1, 8, 32, 64, 65)
STRENGTHS = {"normal": 0, "epsilon": -10}
EPSILON = 2.0**-17
ABS_FLOOR = 1e-9
BF16_ULPS = 0.515625  # Half an output ULP plus room for the FP32 reduction.
TIMEOUT = 120
WEIGHTS = "inputs/weights.bf16le"
RT = "overlay/mlx/backend/omarchy/"
SOURCE = {
    "eligibility": RT + "primitives.cpp:101-106,158-189",
    "launch": RT + "primitives.cpp:14554-14566,14620-14674",
    "enum": RT + "compute.h:79,329,817-821",
    "trace": RT + "encoder.cpp:590-618,1365-1373",
}
# Zero-based ComputeKernel ordinals in this tagged build. The trace prints IDs, not names.
KERNELS = {233: "FastRmsNormBF16", 504: "FastRmsNormAppleBF16"}
DISPATCH = re.compile(r"\[rtmod\] DISPATCH kernel=(\d+) count=(\d+) gx=(\d+) gy=(\d+) gz=(\d+)")
SUBMIT = re.compile(r"\[rtmod\] SUBMIT tid=\d+ cv=([1-9]\d*) waits=\d+ sigs=\d+ cmds=([1-9]\d*)")
BIND = re.compile(r"\[rtmod\]   bind\[\d+\] off=\d+ range=\d+ alloc=\d+")


class QualificationError(ValueError):
    pass


def require(condition, message):
    if not condition:
        raise QualificationError(message)


def failure(error):
    # Do not retain third-party exception messages or tracebacks with host paths.
    return str(error) if isinstance(error, QualificationError) else type(error).__name__


def save(path, value):
    path.write_text(json.dumps(value, indent=2, allow_nan=False) + "\n", encoding="utf-8")


def sha256(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def binding(out, name):
    return {"path": name, "sha256": sha256(out / name)}


def arm_flags(flag, traced):
    return {KNOB: flag, TRACE: "1" if traced else None, DEVICE_INDEX: "0",
            "MLX_OMARCHY_CAPS_SIM": None, "MLX_OMARCHY_ALLOW_NON_APPLE": None,
            "MLX_OMARCHY_NORM_APPLE": None}


def read_words(path, count):
    return struct.unpack(f"<{count}H", path.read_bytes())


def write_words(path, words):
    path.write_bytes(struct.pack(f"<{len(words)}H", *words))


def bf16_value(word):
    return struct.unpack("<f", struct.pack("<I", word << 16))[0]


def bf16_exact(value):
    word = struct.unpack("<I", struct.pack("<f", value))[0] >> 16
    require(bf16_value(word) == value, "Non-BF16-exact fixture value")
    return word


def fixture_word(row, col, strength):
    # Integer mantissas and power-of-two scales give exactly representable BF16.
    # Per-row variation, signed tail energy, isolated zeros and tiny entries.
    code = (73 * col + 193 * row + 7 * (col ^ (17 * row))) % 251
    sign = -1 if code & 1 else 1
    exponent = strength + row % 3 - 1
    if col >= WIDTH - 32:
        value = math.ldexp(sign * (64 + code % 64), exponent - 3)
    elif (col + row) % 103 == 0:
        value = 0.0
    else:
        value = math.ldexp(sign * (1 + code % 127), exponent - (19 if code % 13 == 0 else 7))
    return bf16_exact(value)


def make_inputs(out):
    (out / "inputs").mkdir()
    weights = [bf16_exact(math.ldexp((-1 if col % 7 < 2 else 1) * (32 + (col * 29) % 97), -6))
               for col in range(WIDTH)]
    write_words(out / WEIGHTS, weights)
    w = [bf16_value(word) for word in weights]
    cases = []
    for rows in ROWS:
        for label, strength in STRENGTHS.items():
            name = f"r{rows}-{label}"
            x_path = f"inputs/{name}.bf16le"
            ref_path = f"inputs/{name}.oracle.f64le"
            words, ref = [], []
            for row in range(rows):
                row_words = [fixture_word(row, col, strength) for col in range(WIDTH)]
                words.extend(row_words)
                x = [bf16_value(word) for word in row_words]
                denominator = math.sqrt(math.fsum(value * value for value in x) / WIDTH + EPSILON)
                ref.extend((value / denominator) * weight for value, weight in zip(x, w))
            write_words(out / x_path, words)
            (out / ref_path).write_bytes(struct.pack(f"<{len(ref)}d", *ref))
            cases.append({"name": name, "shape": [rows, WIDTH], "input": binding(out, x_path),
                          "oracle": binding(out, ref_path),
                          "expected_kernel_id": {"0": 233, "1": 504 if rows <= 64 else 233}})
    return cases


def compare(words, reference):
    require(len(words) == len(reference), "BF16 output has the wrong element count")
    nonfinite = outside = 0
    max_error = max_ratio = 0.0
    first_bad = None
    for index, (word, expected) in enumerate(zip(words, reference)):
        actual = bf16_value(word)
        if not math.isfinite(actual):
            nonfinite += 1
            bad = True
        else:
            ulp = math.ldexp(1.0, max(-133, math.frexp(abs(expected))[1] - 8)) if expected else 0.0
            tolerance = ABS_FLOOR + BF16_ULPS * ulp
            error = abs(actual - expected)
            max_error = max(max_error, error)
            max_ratio = max(max_ratio, error / tolerance)
            bad = error > tolerance
            outside += bad
        if bad and first_bad is None:
            first_bad = {"index": index, "row": index // WIDTH, "column": index % WIDTH,
                         "actual_bf16_word": f"0x{word:04x}", "expected_f64": expected}
    return {"passed": not (nonfinite or outside), "elements": len(reference),
            "nonfinite": nonfinite, "outside_tolerance": outside, "first_bad": first_bad,
            "max_finite_abs_error": max_error, "max_finite_error_over_tolerance": max_ratio}


def runtime_hashes(mx):
    # Hash the mapped libmlx, rather than guessing a sibling path from the wheel layout.
    libraries = set()
    for line in Path("/proc/self/maps").read_text(encoding="utf-8").splitlines():
        fields = line.split(maxsplit=5)
        if len(fields) == 6 and Path(fields[5]).name == "libmlx.so":
            libraries.add(fields[5])
    require(len(libraries) == 1, "Cannot identify one mapped libmlx.so")
    return {"mlx_core_sha256": sha256(Path(mx.__file__)),
            "libmlx_sha256": sha256(Path(libraries.pop())),
            "python_sha256": sha256(Path(sys.executable)),
            "python_version": platform.python_version(), "mlx_version": mx.__version__}


def cohort(mx, device):
    info = mx.device_info(device)
    keys = ("device_name", "architecture", "vendor_id", "device_id", "driver", "driver_info",
            "driver_version", "driver_sha", "api_version", "icd_source", "total_memory",
            "simulated", "simulation_profile", "simulated_driver_variant")
    result = {key: info.get(key) for key in keys}
    result["mlx_device"] = repr(device)
    icd = info.get("icd_path")
    result["icd_manifest_sha256"] = sha256(Path(icd)) if icd and Path(icd).is_file() else None
    return result


def gpu_worker(out, run, flag, traced):
    # The parent sets these before starting this interpreter; none is changed after import.
    expected = arm_flags(flag, traced)
    result = {"observed_flags_before_import": {key: os.environ.get(key) for key in expected},
              "case_failures": {}}
    stage = "environment"
    try:
        require(result["observed_flags_before_import"] == expected, "Worker flags differ from request")
        require(platform.system() == "Linux" and platform.machine() == "aarch64",
                "This experiment requires physical AArch64 Linux")
        stage = "import"
        import mlx.core as mx

        stage = "runtime"
        result["runtime"] = runtime_hashes(mx)
        require(mx.__version__ == MLX_VERSION, f"Expected mlx-omarchy {TAG} ({MLX_VERSION})")
        stage = "device"
        device = mx.Device(mx.gpu, 0)
        result["device"] = dev = cohort(mx, device)
        require(re.fullmatch(r"Apple M2 Ultra \(G14D(?: [A-Z]\d+)?\)", dev["device_name"] or "")
                and (dev["driver"] or "").casefold() == "honeykrisp" and dev["architecture"] == "honeykrisp"
                and not any(dev[key] for key in ("simulated", "simulation_profile", "simulated_driver_variant")),
                "Required physical Apple M2 Ultra G14D with Honeykrisp was not observed")
        stream = mx.new_stream(device)
        stage = "inputs"
        request = json.loads((out / "inputs.json").read_text(encoding="utf-8"))
        w = mx.array(read_words(out / WEIGHTS, WIDTH), dtype=mx.uint16).view(mx.bfloat16)
        mx.eval(w)
        for case in request["cases"]:
            name = case["name"]
            try:
                rows, width = case["shape"]
                x = mx.array(read_words(out / case["input"]["path"], rows * width),
                             dtype=mx.uint16).view(mx.bfloat16)
                x = mx.reshape(x, (rows, width), stream=stream)
                mx.eval(x)
                mx.synchronize(stream)
                if traced:
                    os.write(2, f"RMSNORM BEGIN {name}\n".encode())
                try:
                    y = mx.fast.rms_norm(x, w, eps=EPSILON, stream=stream)
                    require(y.dtype == mx.bfloat16 and tuple(y.shape) == (rows, width),
                            "Unexpected RMSNorm result dtype or shape")
                    mx.eval(y)
                    mx.synchronize(stream)
                finally:
                    if traced:
                        os.write(2, f"RMSNORM END {name}\n".encode())
                # Reinterpret the materialized BF16 bytes, not a higher-precision recomputation.
                write_words(run / f"{name}.bf16le", [word for row in y.view(mx.uint16).tolist() for word in row])
            except (OSError, RuntimeError, TypeError, ValueError, struct.error) as error:
                result["case_failures"][name] = failure(error)
    except (ImportError, OSError, RuntimeError, TypeError, ValueError, struct.error) as error:
        result["failure"] = {"stage": stage, "detail": failure(error)}
    result["observed_flags_after_run"] = {key: os.environ.get(key) for key in expected}
    save(run / "worker.json", result)
    return int("failure" in result or bool(result["case_failures"]))


def trace_case(lines, name, rows, expected_id):
    begin, end = f"RMSNORM BEGIN {name}", f"RMSNORM END {name}"
    if lines.count(begin) != 1 or lines.count(end) != 1 or lines.index(begin) >= lines.index(end):
        return {"passed": False, "status": "missing or malformed trace scope", "observed": []}
    block = lines[lines.index(begin) + 1:lines.index(end)]
    dispatches = [line for line in block if line.startswith("[rtmod] DISPATCH")]
    observed = []
    for line in dispatches:
        if match := DISPATCH.fullmatch(line):
            kernel, count, gx, gy, gz = map(int, match.groups())
            observed.append({"kernel_id": kernel, "kernel": KERNELS.get(kernel),
                             "count": count, "groups": [gx, gy, gz]})
    if not observed:
        status = "route identification missing (no tagged encoder dispatch)"
    elif (len(dispatches) != 1 or observed != [{"kernel_id": expected_id, "kernel": KERNELS[expected_id],
                                                 "count": rows * WIDTH, "groups": [rows, 1, 1]}]):
        status = "unexpected dispatch (wrong route, geometry, or additional kernel)"
    elif not any(SUBMIT.fullmatch(line) for line in block[block.index(dispatches[0]) + 1:]):
        status = "no traced command submission after dispatch"
    else:
        status = "observed expected dispatch"
    return {"passed": status == "observed expected dispatch", "status": status, "observed": observed}


def judge_output(path, oracle, elements):
    reference = struct.unpack(f"<{elements}d", oracle.read_bytes())
    words = read_words(path, elements)
    return compare(words, reference), words, reference


def run_arm(out, cases, common_env, flag, traced):
    name = ("off" if flag == "0" else "on") + ("-trace" if traced else "")
    run = out / name
    run.mkdir()
    env = common_env.copy()
    flags = arm_flags(flag, traced)
    for key, value in flags.items():
        if value is None:
            env.pop(key, None)
        else:
            env[key] = value
    report = {"name": name, "instrumented": traced, "input_flags": flags,
              "worker_failures": [], "correctness_failures": [], "dispatch_failures": [], "cases": []}
    # Re-exec the launcher's interpreter without resolving a possible venv symlink.
    code = ('import runpy, sys; from pathlib import Path; '
            'sys.exit(runpy.run_path(sys.argv[1])["gpu_worker"]('
            'Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4], sys.argv[5] == "1"))')
    command = [sys.executable, "-I", "-u", "-c", code, str(out / "qualify.py"), str(out), str(run),
               flag, "1" if traced else "0"]
    stderr = b""
    try:
        child = subprocess.run(command, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                               timeout=TIMEOUT, check=False)
        stderr = child.stderr
        report["exit_code"] = child.returncode
        if child.returncode:
            report["worker_failures"].append(f"worker exited {child.returncode}")
    except subprocess.TimeoutExpired as error:
        stderr = error.stderr or b""
        report["worker_failures"].append("worker timed out")
    except OSError as error:
        report["worker_failures"].append(failure(error))
    lines = stderr.decode(errors="replace").splitlines()
    if traced:
        # Retain the exact trace lines this contract uses; exclude arbitrary host diagnostics.
        kept = [line for line in lines if DISPATCH.fullmatch(line) or SUBMIT.fullmatch(line) or BIND.fullmatch(line)
                or re.fullmatch(r"RMSNORM (?:BEGIN|END) r\d+-(?:normal|epsilon)", line)]
        (run / "dispatch.log").write_text("\n".join(kept) + "\n", encoding="utf-8")
    elif any(line.startswith("[rtmod] DISPATCH") for line in lines):
        report["dispatch_failures"].append("dispatch tracing unexpectedly active in untraced arm")
    try:
        worker = json.loads((run / "worker.json").read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        worker = {}
        report["worker_failures"].append(f"missing or invalid worker metadata ({failure(error)})")
    report["observed_worker"] = worker
    for key in ("observed_flags_before_import", "observed_flags_after_run"):
        if worker.get(key) != flags:
            report["worker_failures"].append(f"{key} differs from requested flags or is missing")
    if "failure" in worker:
        report["worker_failures"].append(worker["failure"])
    for case in cases:
        name = case["name"]
        rows, width = case["shape"]
        expected_id = case["expected_kernel_id"][flag]
        entry = {"name": name, "expected_kernel_id": expected_id, "expected_kernel": KERNELS[expected_id]}
        report["cases"].append(entry)
        if traced:
            entry["dispatch"] = trace_case(lines, name, rows, expected_id)
            if not entry["dispatch"]["passed"]:
                report["dispatch_failures"].append({"case": name, "detail": entry["dispatch"]["status"]})
        path = run / f"{name}.bf16le"
        try:
            entry["result"] = binding(out, str(path.relative_to(out)))
            record, words, reference = judge_output(path, out / case["oracle"]["path"], rows * width)
        except (OSError, ValueError, struct.error) as error:
            detail = worker.get("case_failures", {}).get(name, failure(error))
            entry["correctness"] = {"passed": False, "detail": detail}
            report["correctness_failures"].append({"case": name, "detail": detail})
            continue
        entry["correctness"] = record
        if not record["passed"]:
            report["correctness_failures"].append({"case": name, "detail": "BF16 output failed the FP64 oracle"})
        if case is cases[0] and not traced:
            # Mutate only the sign bit of a nonzero last-column BF16 output and run the same checker.
            control = compare(words[:-1] + (words[-1] ^ 0x8000,), reference)
            rejected = (record["passed"] and control["outside_tolerance"] == 1 and control["nonfinite"] == 0
                        and control["first_bad"]["index"] == len(words) - 1)
            entry["negative_control"] = {"mutation": "flip BF16 sign bit in final column",
                                         "passed": rejected, "comparison": control}
            if not rejected:
                report["correctness_failures"].append({"case": name, "detail": "negative control failed"})
    return report


def qualify(out):
    summary = {"schema": 1, "profile": PROFILE, "passed": False, "runs": [], "failures": [],
               "performance": "not measured; tracing is separate and untimed",
               "scope": "Finite local FP64/BF16 kernel comparison; no proof or serving-gain claim."}
    try:
        script = out / "qualify.py"
        script.write_bytes(Path(__file__).read_bytes())
        cases = make_inputs(out)
        request = {"schema": 1, "profile": PROFILE, "release": TAG, "release_revision": REVISION,
                   "required_mlx_version": MLX_VERSION, "source": SOURCE, "script": binding(out, script.name),
                   "weights": binding(out, WEIGHTS), "cases": cases, "epsilon": EPSILON,
                   "oracle": "Binary64 x * w / sqrt(fsum(x_i * x_i) / width + epsilon), per row",
                   "tolerance": {"absolute_floor": ABS_FLOOR, "bf16_ulp_multiplier": BF16_ULPS,
                                 "ulp": "BF16 spacing at the magnitude of FP64 reference; 0 for exact zero"},
                   "worker_timeout_seconds": TIMEOUT}
        save(out / "inputs.json", request)
        summary["inputs"] = binding(out, "inputs.json")
        summary["script"] = request["script"]
        common_env = os.environ.copy()
        for traced in (False, True):
            for flag in ("0", "1"):
                summary["runs"].append(run_arm(out, cases, common_env, flag, traced))
        workers = [run["observed_worker"] for run in summary["runs"]]
        for key in ("device", "runtime"):
            baseline = workers[0].get(key)
            same = bool(baseline) and all(worker.get(key) == baseline for worker in workers)
            summary[f"unchanged_{key}_cohort"] = same
            if not same:
                summary["failures"].append(f"{key} cohort is missing or changed across runs")
        summary["passed"] = not summary["failures"] and not any(
            run[key] for run in summary["runs"]
            for key in ("worker_failures", "correctness_failures", "dispatch_failures"))
    except (OSError, ValueError, struct.error) as error:
        summary["failures"].append(failure(error))
    save(out / "summary.json", summary)
    # COMPLETE means the report was finalized, not that the qualification passed.
    save(out / "COMPLETE", {"passed": summary["passed"], "summary": binding(out, "summary.json")})
    print("RMSNorm qualification:", "pass" if summary["passed"] else "fail", "(see summary.json)")
    return int(not summary["passed"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True, help="new local evidence directory")
    args = parser.parse_args()
    if not sys.flags.isolated:
        parser.error("Use mlx-omarchy -I qualify.py --out NEW_DIR")
    out = args.out.resolve()
    try:
        out.mkdir(mode=0o700)
    except OSError as error:
        parser.error(f"Cannot create the new output directory ({type(error).__name__})")
    return qualify(out)


if __name__ == "__main__":
    sys.exit(main())
