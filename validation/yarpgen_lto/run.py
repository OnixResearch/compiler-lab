#!/usr/bin/env python3
"""Compare retained YARPGen sources with and without ThinLTO."""

import argparse
import hashlib
import json
import os
import platform
import re
import shlex
import subprocess
from pathlib import Path

CORPUS = Path(__file__).resolve().parent.parent / "yarpgen"
RECEIPT_SHA = "b6fb8b3069b2ed8894c389dd4697935e1079f6df277e05fe75b348a89aadc500"
SOURCES = ("driver.cpp", "func.cpp", "init.h")
OBJECTS = ("driver.o", "func.o")
MODES = {"ordinary": "-fno-lto", "thin": "-flto=thin"}
FLAGS = ("-O2", "-std=c++17", "-w")
BITCODE = (b"BC\xc0\xde", b"\xde\xc0\x17\x0b")
TARGETS = {("Darwin", "arm64"): "arm64-apple-macosx14.4",
           ("Linux", "x86_64"): "x86_64-unknown-linux-gnu"}
# Use no ambient compiler flags, SDK selectors, or library search paths.
ENV = {"PATH": os.defpath, "LC_ALL": "C", "TMPDIR": "/tmp"}


def sha(data):
    return hashlib.sha256(data).hexdigest()


def identity(path):
    data = path.read_bytes()
    return {"path": str(path), "sha256": sha(data), "bytes": len(data)}


def process(command, cwd, timeout):
    result = {"argv": [str(arg) for arg in command], "cwd": str(cwd),
              "exit": None, "stdout": "", "stderr": ""}
    try:
        child = subprocess.run(result["argv"], cwd=cwd, env=ENV,
                               capture_output=True, timeout=timeout,
                               text=True, encoding="utf-8", errors="replace")
        result.update(exit=child.returncode, stdout=child.stdout, stderr=child.stderr)
    except subprocess.TimeoutExpired:
        result["error"] = "timeout"
    except OSError as error:
        result["error"] = str(error)
    return result


def load_corpus(root):
    receipt = (root / "receipt.json").read_bytes()
    if sha(receipt) != RECEIPT_SHA:
        raise ValueError("retained receipt digest mismatch")
    cases = []
    for seed in json.loads(receipt)["seeds"]:
        name = f"seed-{seed['seed']:04d}"
        files = seed["generation"]["files"]
        data = {file: (root / name / file).read_bytes() for file in SOURCES}
        for file, contents in data.items():
            if sha(contents) != files[file]["sha256"] or len(contents) != files[file]["bytes"]:
                raise ValueError(f"retained source mismatch: {name}/{file}")
        cases.append(({"name": name, "expected": seed["hash"], "files": files}, data))
    return cases


def object_record(path):
    data = path.read_bytes()
    return {"path": str(path), "sha256": sha(data), "bytes": len(data),
            "magic": data[:4].hex()}


def check_objects(paths, recorded, mode, target):
    try:
        actual = [object_record(path) for path in paths]
    except OSError as error:
        return str(error)
    if actual != recorded:
        return "ordered object identity mismatch"
    magic = BITCODE if mode == "thin" else (
        b"\xcf\xfa\xed\xfe" if "apple" in target else b"\x7fELF",
    )
    if len(actual) != 2 or any(bytes.fromhex(obj["magic"]) not in magic for obj in actual):
        return "unexpected object format"
    return None


def checksum(value, expected):
    return "agreement" if value == expected else "discrepancy"


def check_output(result, expected):
    if result["exit"] != 0:
        return "execution-failure", None
    match = re.fullmatch(r"([0-9]{1,20})\n?", result["stdout"])
    if not match or result["stderr"] or int(match[1]) >= 2**64:
        return "malformed-output", None
    value = int(match[1])
    return checksum(value, expected), value


def build(directory, case, data, profile, mode, timeout):
    directory.mkdir(parents=True)
    for name, contents in data.items():
        (directory / name).write_bytes(contents)
    compiler = profile["compiler"]["path"]
    linker = profile["linker"]["path"]
    common = [compiler, *profile["flags"], MODES[mode]]
    cell = {"mode": mode, "compile": [], "objects": [], "outcome": "compile-failure"}
    paths = [directory / obj for obj in OBJECTS]
    for source, obj in zip(SOURCES[:2], paths):
        result = process([*common, "-c", source, "-o", obj.name], directory, timeout)
        cell["compile"].append(result)
        if result["exit"] != 0 or not obj.is_file():
            return cell
        cell["objects"].append(object_record(obj))

    command = [*common, *profile["link_flags"], *OBJECTS, "-o", "program"]
    cell["link_plan"] = plan = process([*command, "-###"], directory, timeout)
    cell["outcome"] = "link-failure"
    if plan["exit"] != 0:
        return cell
    jobs = [shlex.split(line) for line in plan["stderr"].splitlines()
            if line.lstrip().startswith('"')]
    if len(jobs) != 1 or jobs[0][0] != linker or [arg for arg in jobs[0]
                                                if arg in OBJECTS] != list(OBJECTS):
        cell["error"] = "compiler did not select the exact linker and ordered objects"
        return cell

    # Use the same guard for the negative control and for the real link.
    refusal = check_objects(paths[::-1], cell["objects"], mode, profile["target"])
    cell["swapped_objects_control"] = {"error": refusal,
                                       "pass": refusal == "ordered object identity mismatch"}
    refusal = check_objects(paths, cell["objects"], mode, profile["target"])
    if refusal:
        cell.update(outcome="object-refusal", error=refusal)
        return cell
    # Invoke the checked job, not a second driver invocation that could select another linker.
    cell["link"] = result = process(jobs[0], directory, timeout)
    binary = directory / "program"
    if result["exit"] != 0 or not binary.is_file():
        return cell
    cell["binary"] = identity(binary)
    cell["run"] = result = process([binary], directory, timeout)
    cell["outcome"], cell["observed"] = check_output(result, case["expected"])
    if cell["outcome"] == "agreement":
        fault = {**result, "stdout": f"{cell['observed'] ^ 1}\n"}
        outcome, value = check_output(fault, case["expected"])
        cell["wrong_checksum_control"] = {"label": "injected runner output, not a compiler result",
                                          "observed": value, "outcome": outcome,
                                          "pass": outcome == "discrepancy"}
    return cell


def tool(path, role):
    # Preserve argv[0], which selects the C++ driver or the LLD flavor.
    path = path.absolute()
    if not path.is_file() or not os.access(path, os.X_OK):
        raise ValueError(f"required {role} executable not available: {path}")
    return identity(path)


def make_profile(args, cwd):
    target = TARGETS.get((platform.system(), platform.machine()))
    if not target:
        raise ValueError("supported native targets: arm64 macOS and x86_64 Linux")
    flags = [*FLAGS, f"--target={target}"]
    sdk = None
    if "apple" in target:
        if args.sdk is None:
            raise ValueError("arm64 macOS requires an explicit macOS SDK directory")
        root = args.sdk.resolve(strict=True)
        sdk = identity(root / "SDKSettings.json")
        flags.extend(["-isysroot", str(root), "-stdlib=libc++"])
    elif args.sdk is not None:
        raise ValueError("--sdk is only supported on macOS")
    compiler = tool(args.clangxx, "compiler")
    linker = tool(args.linker, "linker")
    version = process([compiler["path"], "--version"], cwd, args.timeout)
    if version["exit"] != 0 or not re.search(r"\bclang version 21\.1\.8\b", version["stdout"]):
        raise ValueError("Clang 21.1.8 is required")
    compiler["version"] = version["stdout"]
    version = process([linker["path"], "--version"], cwd, args.timeout)
    if version["exit"] != 0 or not re.search(r"\bLLD 21\.1\.8\b", version["stdout"]):
        raise ValueError("LLD 21.1.8 is required (ld.lld on Linux, ld64.lld on macOS)")
    linker["version"] = version["stdout"]
    return {"compiler": compiler, "linker": linker, "target": target, "sdk": sdk,
            "flags": flags, "link_flags": ["-fuse-ld=lld", f"--ld-path={linker['path']}"],
            "objects": list(OBJECTS), "modes": MODES, "environment": ENV}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--clangxx", type=Path, required=True)
    parser.add_argument("--linker", type=Path, required=True)
    parser.add_argument("--sdk", type=Path)
    parser.add_argument("--corpus", type=Path, default=CORPUS)
    parser.add_argument("--out", type=Path, required=True, help="new output directory")
    parser.add_argument("--replay", type=Path, help="prior comparison report.json")
    parser.add_argument("--timeout", type=int, default=120, help="seconds per process")
    args = parser.parse_args()
    if args.timeout <= 0:
        parser.error("--timeout must be positive")
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    report = {"schema": 1, "receipt_sha256": RECEIPT_SHA, "cases": [], "outcome": "refused"}
    try:
        cases = load_corpus(args.corpus)
        report["inputs"] = [case for case, _ in cases]
        report["profile"] = make_profile(args, out)
        if args.replay:
            prior = json.loads(args.replay.read_text())
            if not isinstance(prior, dict):
                raise ValueError("replay report must be a JSON object")
            for key in ("schema", "receipt_sha256", "inputs", "profile"):
                if prior.get(key) != report[key]:
                    raise ValueError(f"replay mismatch: {key}")
        for case, data in cases:
            cells = []
            report["cases"].append({"name": case["name"], "modes": cells})
            for mode in MODES:
                cells.append(build(out / case["name"] / mode, case, data,
                                   report["profile"], mode, args.timeout))
        cells = [cell for case in report["cases"] for cell in case["modes"]]
        passed = sum(cell["outcome"] == "agreement" and
                     cell["wrong_checksum_control"]["pass"] and
                     cell["swapped_objects_control"]["pass"] for cell in cells)
        report["outcome"] = "agreement" if passed == len(cells) else "failed"
        print(f"cases={len(cases)} passed_modes={passed}/{len(cells)}")
    except (OSError, ValueError) as error:
        report["error"] = str(error)
        print(f"refused: {error}")
    (out / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    return 0 if report["outcome"] == "agreement" else 1


if __name__ == "__main__":
    raise SystemExit(main())
