#!/usr/bin/env python3
"""A tiny stratified reference model for build configuration provenance."""

import argparse
import hashlib
import json
import platform
import shutil
import subprocess
import sys
import time
from pathlib import Path

GENERATOR = r"""#include <stdio.h>
int main(void) {
    fputs("#include <stdio.h>\nint main(void){ puts(\"buildlog:42\"); return 0; }\n", stdout);
    return 0;
}
"""
WRONG_TARGET = """#include <stdio.h>
int main(void) { puts("buildlog:wrong"); return 0; }
"""


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def digest_json(value):
    return hashlib.sha256(
        json.dumps(value, sort_keys=True, separators=(",", ":")).encode()
    ).hexdigest()


def command(name):
    return shutil.which(name)


def run(command, cwd):
    started = time.perf_counter()
    result = subprocess.run(command, cwd=cwd, capture_output=True, text=True)
    elapsed = round((time.perf_counter() - started) * 1000, 3)
    return {
        "command": " ".join(command),
        "exit_code": result.returncode,
        "stdout": result.stdout,
        "stderr": result.stderr,
        "elapsed_ms": elapsed,
    }


def tool_version(executable, args):
    if executable is None:
        return None
    result = subprocess.run([executable, *args], capture_output=True, text=True)
    return (result.stdout + result.stderr).strip().splitlines()[0] if result.returncode == 0 else None


def derive(facts, request):
    """Evaluate the model in strata and refuse ambiguity or stale facts."""
    target = request["target"]
    supports = [tool for tool in facts["tools"] if target in tool["targets"]]
    if not supports:
        return {"kind": "unsupported", "reason": f"No tool supports {target}."}
    crossing = []
    for tool in supports:
        if request["host"] != target and not tool["can_cross"]:
            continue
        crossing.append(tool)
    if not crossing:
        return {
            "kind": "invalid",
            "reason": "Only a non-cross tool supports the target.",
        }
    if len(crossing) > 1:
        names = sorted(tool["name"] for tool in crossing)
        return {"kind": "ambiguous", "reason": f"Two tools are eligible: {names}."}
    tool = crossing[0]
    selected = {}
    for package, wanted in request["packages"].items():
        versions = facts["packages"].get(package, [])
        if len(versions) != 1:
            return {
                "kind": "conflict",
                "reason": f"Package {package} has versions {versions}.",
            }
        if versions[0] != wanted:
            return {
                "kind": "missing",
                "reason": f"Package {package} version {wanted} is not available.",
            }
        selected[package] = versions[0]
    probe = facts["probes"].get(tool["name"])
    if probe != tool["version"]:
        return {
            "kind": "stale",
            "reason": f"The {tool['name']} probe is {probe}, not {tool['version']}.",
        }
    flags = list(facts["preferences"][request["preference"]])
    key = digest_json(
        {
            "host": request["host"],
            "target": target,
            "tool": tool["name"],
            "tool_version": tool["version"],
            "flags": flags,
            "packages": selected,
            "preference": request["preference"],
        }
    )
    return {
        "kind": "derivation",
        "tool": tool["name"],
        "flags": flags,
        "packages": selected,
        "cache_key": key,
        "reason": "One eligible tool and one version for every package.",
    }


def refusal(name, facts, request, expected):
    result = derive(facts, request)
    return {
        "name": name,
        "expect": expected,
        "observed": result["kind"],
        "match": result["kind"] == expected,
        "reason": result["reason"],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--wasmtime", type=Path)
    args = parser.parse_args()
    out = args.out.resolve()
    if out.exists():
        raise SystemExit(f"The output path already exists at {out}")
    out.mkdir(parents=True)
    clang = command("clang")
    zig = command("zig")
    wasmtime = str(args.wasmtime) if args.wasmtime else command("wasmtime")
    versions = {
        "clang": tool_version(clang, ["--version"]),
        "zig": tool_version(zig, ["version"]),
        "wasmtime": tool_version(wasmtime, ["--version"]),
    }
    if not clang or not zig or not wasmtime or None in versions.values():
        receipt = {
            "schema": 1,
            "outcome": "unsupported",
            "reason": "A host compiler, Zig, or Wasmtime is not available.",
            "tools": versions,
        }
        (out / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
        return 1
    host = platform.machine() + "-macos"
    facts = {
        "tools": [
            {
                "name": "clang",
                "targets": [host],
                "can_cross": False,
                "version": versions["clang"],
            },
            {
                "name": "zig",
                "targets": ["wasm32-wasi"],
                "can_cross": True,
                "version": versions["zig"],
            },
        ],
        "packages": {
            "generator": ["1"],
            "runtime": [versions["wasmtime"].split()[-1]],
        },
        "probes": {"clang": versions["clang"], "zig": versions["zig"]},
        "preferences": {"speed": ["-O2"], "size": ["-Os"]},
    }
    request = {
        "host": host,
        "target": "wasm32-wasi",
        "preference": "speed",
        "packages": {
            "generator": "1",
            "runtime": versions["wasmtime"].split()[-1],
        },
    }
    positive = derive(facts, request)
    if positive["kind"] != "derivation":
        receipt = {"schema": 1, "outcome": "unsupported", "derivation": positive}
        (out / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
        return 1

    (out / "generator.c").write_text(GENERATOR)
    generator_build = run([clang, "-O2", "-o", "generator", "generator.c"], out)
    generator_run = run([str(out / "generator")], out)
    target = generator_run["stdout"]
    (out / "target.c").write_text(target)
    target_build = run(
        [zig, "cc", "-target", "wasm32-wasi", *positive["flags"], "-o", "target.wasm", "target.c"],
        out,
    )
    wasm_run = run([wasmtime, "target.wasm"], out)
    host_build = run([clang, "-O2", "-o", "target-host", "target.c"], out)
    host_run = run([str(out / "target-host")], out)
    expected_stdout = "buildlog:42\n"
    build = {
        "generator_build": generator_build,
        "generator_run": generator_run,
        "target_build": target_build,
        "wasm_run": wasm_run,
        "host_build": host_build,
        "host_run": host_run,
        "target_source_sha256": hashlib.sha256(target.encode()).hexdigest(),
        "target_wasm_sha256": digest(out / "target.wasm") if (out / "target.wasm").is_file() else None,
        "expected_stdout": expected_stdout,
        "wasm_match": wasm_run["stdout"] == expected_stdout,
        "host_match": host_run["stdout"] == expected_stdout,
    }

    negatives = []
    if (
        generator_build["exit_code"] != 0
        or generator_run["exit_code"] != 0
        or target_build["exit_code"] != 0
        or wasm_run["exit_code"] != 0
        or host_build["exit_code"] != 0
        or host_run["exit_code"] != 0
    ):
        receipt = {
            "schema": 1,
            "issue": 258,
            "outcome": "fail",
            "positive": {"derivation": positive, "build": build},
            "reason": "A host or target command did not exit zero.",
        }
        (out / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
        print("outcome: fail")
        return 1
    crossing_facts = json.loads(json.dumps(facts))
    crossing_facts["tools"].append(
        {"name": "zig-alt", "targets": ["wasm32-wasi"], "can_cross": True, "version": versions["zig"]}
    )
    negatives.append(refusal("two-eligible-tools", crossing_facts, request, "ambiguous"))
    conflict_facts = json.loads(json.dumps(facts))
    conflict_facts["packages"]["runtime"] = ["46.0.1", "47.0.0"]
    negatives.append(refusal("two-package-versions", conflict_facts, request, "conflict"))
    stale_facts = json.loads(json.dumps(facts))
    stale_facts["probes"]["zig"] = "0.14.0"
    negatives.append(refusal("stale-tool-probe", stale_facts, request, "stale"))
    inversion_facts = json.loads(json.dumps(facts))
    inversion_facts["tools"] = [
        {"name": "clang", "targets": ["wasm32-wasi"], "can_cross": False, "version": versions["clang"]}
    ]
    negatives.append(refusal("host-target-inversion", inversion_facts, request, "invalid"))
    size_request = dict(request, preference="size")
    size = derive(facts, size_request)
    cache = {
        "fresh_key": positive["cache_key"],
        "repeat": "hit" if derive(facts, request)["cache_key"] == positive["cache_key"] else "miss",
        "stale_probe": "hit" if derive(stale_facts, request).get("cache_key") == positive["cache_key"] else "miss",
        "changed_preference": {
            "key": size.get("cache_key"),
            "flags": size.get("flags"),
            "distinct": size.get("cache_key") != positive["cache_key"],
        },
    }
    (out / "wrong.c").write_text(WRONG_TARGET)
    wrong_build = run(
        [zig, "cc", "-target", "wasm32-wasi", *positive["flags"], "-o", "wrong.wasm", "wrong.c"],
        out,
    )
    wrong_run = run([wasmtime, "wrong.wasm"], out)
    wrong = {
        "build_exit_code": wrong_build["exit_code"],
        "stdout": wrong_run["stdout"],
        "source_sha256": hashlib.sha256(WRONG_TARGET.encode()).hexdigest(),
        "source_matches_derivation": hashlib.sha256(WRONG_TARGET.encode()).hexdigest()
        == build["target_source_sha256"],
        "match": wrong_run["stdout"] == expected_stdout,
    }
    missing_dir = out / "missing-source"
    missing_dir.mkdir()
    missing_build = run(
        [zig, "cc", "-target", "wasm32-wasi", *positive["flags"], "-o", "target.wasm", "target.c"],
        missing_dir,
    )
    missing = {
        "exit_code": missing_build["exit_code"],
        "stderr": missing_build["stderr"],
        "detected": missing_build["exit_code"] != 0,
    }
    receipt = {
        "schema": 1,
        "issue": 258,
        "upstream": {
            "paper": "https://arxiv.org/abs/2611.17672",
            "source": "not published at the run",
            "status": "blocked",
            "model": "buildlog tiny reference",
        },
        "host": {"platform": platform.platform(), "machine": platform.machine()},
        "tools": versions,
        "facts": facts,
        "request": request,
        "positive": {
            "derivation": positive,
            "build": build,
            "outcome": "pass" if build["wasm_match"] and build["host_match"] else "fail",
        },
        "negatives": negatives,
        "cache": cache,
        "substitution": wrong,
        "missing_source": missing,
        "outcome": "pass"
        if all(item["match"] for item in negatives)
        and build["wasm_match"]
        and build["host_match"]
        and cache["repeat"] == "hit"
        and cache["stale_probe"] == "miss"
        and cache["changed_preference"]["distinct"]
        and not wrong["match"]
        and not wrong["source_matches_derivation"]
        and missing["detected"]
        else "fail",
        "limitations": [
            "The upstream buildlog artifact is not published.",
            "The model covers one host generator and one target build.",
            "The model omits CMake and Meson parity because the fixture has no such configuration.",
            "The target is wasm32-wasi, not a native cross target.",
            "The wall times are descriptive, not performance claims.",
            "The default lanes stay unchanged.",
        ],
    }
    (out / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    print(f"positive: {receipt['positive']['outcome']} wasm={build['wasm_match']} host={build['host_match']}")
    for item in negatives:
        print(f"{item['name']}: {item['observed']} match={item['match']}")
    print(f"cache: {cache}")
    print(f"outcome: {receipt['outcome']}")
    return 0 if receipt["outcome"] == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())
