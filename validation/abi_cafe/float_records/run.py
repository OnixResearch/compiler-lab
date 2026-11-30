#!/usr/bin/env python3
"""Check four- and five-field binary32 records across the Darwin C ABI."""

import argparse
import copy
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile

LANE = Path(__file__).resolve().parent
ROOT = LANE.parents[2]
if __package__ in (None, ""):
    sys.path.insert(0, str(ROOT))
from validation.abi_cafe.float_records.native import TARGET, build_swap, check_layouts
from validation.abi_cafe.float_records.observations import compare_trace
from validation.abi_cafe.results import check_report
from validation.abi_cafe.run import abi_command, digest, write_receipt


def file_record(path, base):
    return {"path": os.path.relpath(path, base), "sha256": digest(path)}


def capture(work, env, timeout, logs):
    log_dir = work / "logs"
    log_dir.mkdir()

    def command(label, argv):
        if label in logs:
            raise ValueError(f"Repeated command label: {label}")
        args = [os.fspath(arg) for arg in argv]
        try:
            p = subprocess.run(args, cwd=work, env=env, capture_output=True, timeout=timeout, check=False)
            code, stdout, stderr = p.returncode, p.stdout, p.stderr
        except subprocess.TimeoutExpired as error:
            code, stdout, stderr = None, error.stdout or b"", (error.stderr or b"") + b"\nTime limit exceeded"
        except OSError as error:
            code, stdout, stderr = None, b"", str(error).encode()
        record = logs[label] = {"argv": args, "exit": code}
        for stream, data in (("stdout", stdout), ("stderr", stderr)):
            path = log_dir / f"{label}.{stream}"
            path.write_bytes(data)
            record[stream] = file_record(path, work)
        return {"exit": code, "stdout": stdout.decode(errors="replace"), "stderr": stderr.decode(errors="replace")}

    return command


def executable(name):
    path = shutil.which(str(name))
    if path is None:
        raise FileNotFoundError(f"Missing executable: {name}")
    # Preserve driver symlink names, particularly cc and the rustup proxy.
    return Path(path).absolute()


def checked_text(command, name, args):
    result = command(name, args)
    if result["exit"] != 0 or not result["stdout"].strip():
        raise ValueError(f"Cannot establish {name}: {result['stderr'].strip()}")
    return result["stdout"].strip()


def observe_binary(path, label, manifest, command):
    result = command(label, [path])
    if result["exit"] != 0:
        return {"status": "execution-failure", "exit": result["exit"], "command": label}
    return {"command": label, **compare_trace(result["stdout"], manifest)}


def swap_control(test, work, cc, rustc, manifest, command):
    build, path = build_swap(test, work, cc, rustc, manifest, command)
    if build["status"] != "built" or path is None:
        return {"status": build["status"], "build": build}
    trace = observe_binary(path, "swap-run", manifest, command)
    a, b = manifest["calls"]["carry5"]["return"][:2]
    expected = [{"function": "carry5", "role": "return", "side": "caller", "field": field,
                 "expected": old, "observed": new} for field, old, new in (("a", a, b), ("b", b, a))]
    detected = trace["status"] == "value-error" and a != b and trace["mismatches"] == expected
    return {"status": "detected" if detected else "not-detected", "build": build, "trace": trace}


def contained(work, relative):
    path = (work / relative).resolve(strict=True)
    path.relative_to(work)
    if not path.is_file():
        raise ValueError(f"Not a generated file: {relative}")
    return path


def campaign(args, report, work, command, env):
    # r[impl abi_float.records]
    manifest_path = LANE / "profile.json"
    manifest = json.loads(manifest_path.read_bytes())
    kdl = LANE / manifest["interface"]
    report["profile"] = {"manifest": file_record(manifest_path, ROOT), "interface": file_record(kdl, ROOT)}
    if (manifest["schema"] != "compiler-lab.abi-cafe-float-profile/v1" or manifest["target"] != TARGET
            or digest(kdl) != manifest["interface_sha256"]):
        return "unverified", "The profile, target, or interface differs from its pin"
    host = report["host"] = {"os": platform.system(), "arch": platform.machine(), "expected": TARGET}
    if host["os"] != "Darwin" or host["arch"].lower() not in ("arm64", "aarch64") or sys.byteorder != "little":
        return "unsupported", f"This profile needs a native {TARGET} host"

    driver = executable("rustc")
    version = checked_text(command, "rustc-version", [driver, "-vV"])
    host["rustc"] = next((line[6:] for line in version.splitlines() if line.startswith("host: ")), None)
    if not host["rustc"]:
        return "unverified", "rustc did not report a host triple"
    if host["rustc"] != TARGET:
        return "unsupported", f"rustc host {host['rustc']} does not match {TARGET}"
    cc = executable(args.cc)
    host["cc"] = checked_text(command, "cc-target", [cc, "-dumpmachine"])
    if not re.fullmatch(r"(?:arm64|aarch64)-apple-darwin(?:[0-9]+(?:\.[0-9]+)*)?", host["cc"]):
        return "unsupported", f"C target {host['cc']} does not match {TARGET}"
    sysroot = checked_text(command, "rustc-sysroot", [driver, "--print", "sysroot"])
    rustc = executable(Path(sysroot) / "bin" / "rustc")
    if checked_text(command, "rustc-identity", [rustc, "-vV"]) != version:
        return "unverified", "The sysroot compiler identity does not match the selected rustc"
    env["PATH"] = str(rustc.parent) + os.pathsep + env["PATH"]  # ABI Cafe invokes rustc by name.
    for var in ("CC", "HOST_CC", f"CC_{TARGET}", "CC_" + TARGET.replace("-", "_")):
        env[var] = str(cc)
    tool = executable(args.abi_cafe)
    install_log = tool.parent.parent / ".crates2.json"
    release = f"abi-cafe {manifest['tool']['version']} (registry+https://github.com/rust-lang/crates.io-index)"
    install = json.loads(install_log.read_bytes())["installs"].get(release, {})
    if tool.name not in install.get("bins", []) or install.get("target") != TARGET:
        return "unverified", "The ABI Cafe install does not identify the pinned release and target"
    report["tools"] = {
        "rustc": {"path": str(rustc), "sha256": digest(rustc), "version": version},
        "cc": {"path": str(cc), "sha256": digest(cc), "version": checked_text(command, "cc-version", [cc, "--version"])},
        "abi_cafe": {**file_record(tool, ROOT), "release": release, "install_sha256": digest(install_log)},
    }

    run = command("abi-cafe", abi_command(tool, kdl, manifest))
    upstream = json.loads(run["stdout"])
    complete = report["function_results"] = check_report(upstream, manifest)
    if run["exit"] != 0 or complete["status"] != "pass":
        return "fail", f"ABI Cafe exit {run['exit']}. Function results: {complete['status']}"
    sources, binaries, tests = {}, {}, {}
    artifacts = report["artifacts"] = {}
    for test in upstream["tests"]:
        key, results = test["key"], test["results"]
        pair = f"{key['caller']}_calls_{key['callee']}"
        tests[pair] = test
        binaries[pair] = contained(work, results["link"]["Ok"]["test_bin"])
        inputs = {}
        for role in ("caller", "callee"):
            source = contained(work, results["source"]["Ok"][role + "_src"])
            archive = contained(work, binaries[pair].parent / ("lib" + results["build"]["Ok"][role + "_lib"] + ".a"))
            sources[key[role], role] = source
            inputs[role] = {"source": file_record(source, work), "archive": file_record(archive, work)}
        artifacts[pair] = {**inputs, "executable": file_record(binaries[pair], work)}

    layouts = report["layouts"] = check_layouts(manifest, sources, work, cc, rustc, command)
    if layouts["status"] != "pass":
        return "fail", "The generated definitions did not pass the layout assertions"
    # r[impl abi_float.field_checks]
    traces = report["field_checks"] = {
        pair: observe_binary(binaries[pair], pair, manifest, command) for pair in manifest["pairs"]
    }
    if any(t["status"] != "pass" for t in traces.values()):
        return "fail", "Incomplete callbacks or a field differs from the manifest word"

    pair = "rustc_calls_cc"
    changed = copy.deepcopy(upstream)
    victim = next(t for t in changed["tests"] if t["key"]["caller"] == "rustc")
    check = victim["results"]["check"]
    pos = next(i for i, name in enumerate(check["subtest_names"]) if name.endswith("::carry5"))
    del check["subtest_checks"][pos]
    controls = report["controls"] = {}
    missing = controls["missing_carry5"] = check_report(changed, manifest)
    if missing["status"] != "incomplete" or missing.get("pair") != pair:
        return "fail", "The missing carry5 result did not produce incomplete evidence"
    swap = controls["swapped_return_fields"] = swap_control(tests[pair], work, cc, rustc, manifest, command)
    if swap["status"] != "detected":
        return "fail", "The alternate callee did not reproduce the two caller return differences"

    # Make the same C build fail. No callback stream can come from this build.
    reject = work / "reject-swap.h"
    reject.write_text('#error ABI_FLOAT_COMPILE_CONTROL\n')
    def invalid_build(label, argv):
        if label == "swap-compile":
            argv = [*argv, "-include", str(reject)]
        return command("rejected-" + label, argv)

    failed = controls["compile_failure"] = swap_control(tests[pair], work, cc, rustc, manifest, invalid_build)
    if failed["status"] != "build-failure" or "trace" in failed:
        return "fail", "A compiler failure did not stop the value control"
    return "pass", "Both records matched in both directions. The wrong-field control detected the swap."


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--abi-cafe", type=Path, default=ROOT / ".tools/abi-cafe/bin/abi-cafe")
    parser.add_argument("--cc", default="cc", help="Select the host C driver for ABI Cafe and the layout probes")
    parser.add_argument("--timeout", type=float, default=60, help="Time limit per command in seconds")
    base = ROOT / "runs" / "abi-cafe-float"
    parser.add_argument("--out", type=Path, default=base / "receipt.json")
    args = parser.parse_args()
    if not 0 < args.timeout <= 3600:
        parser.error("--timeout must be positive and at most 3600 seconds")
    base.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(dir=base, prefix="run-"))
    report = {"schema": "compiler-lab.abi-cafe-float-receipt/v1", "work": str(work.relative_to(ROOT)), "commands": {}}
    env = os.environ.copy()
    command = capture(work, env, args.timeout, report["commands"])
    try:
        status, detail = campaign(args, report, work, command, env)
    except FileNotFoundError as error:
        status, detail = "unavailable", str(error)
    except (KeyError, OSError, TypeError, ValueError) as error:
        status, detail = "unverified", str(error)
    report.update(status=status, detail=detail)
    write_receipt(args.out, report)
    print(f"Floating C ABI: {status}. {detail}\nReceipt: {args.out}")
    return 0 if status == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())
