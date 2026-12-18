#!/usr/bin/env python3
"""Regenerate the held-out Noble export and its digest-pinned lab evidence."""

import json
from pathlib import Path
import subprocess
import sys

import run as quality

ROOT = Path(__file__).resolve().parent
EXPORT = ROOT / "export"
REPO = ROOT.parents[1]
TRAINING = ["nested-xor"]
HOLDOUT = ["add-context", "multiply-context", "no-pattern", "fixed-tie"]
STRATEGIES = ["greedy", "inferred"]
ALIVE = "/nix/store/ymz83s9yrjzw4q58w50wc19v96vf9dka-compiler-lab-alive2-llvm21-913e1556032ee70a9ebf147b5a0c7e10086b7490/bin/alive-tv"
LLVM = Path("/nix/store/3kng3lq3x887gb3f3ml6c95yqndp1igh-llvm-21.1.8/bin")
CLANG = "/nix/store/qndx79izh6lanm535xj9pbayy6j8fz5n-clang-wrapper-21.1.8/bin/clang"
TOOLS = {
    "alive-tv": ALIVE,
    "opt": str(LLVM / "opt"),
    "llc": str(LLVM / "llc"),
    "clang": CLANG,
    "compiler-lab": str(REPO / "target/debug/compiler-lab"),
}
RULES = {
    "greedy": "fold-add-constants\n",
    "inferred": "fold-add-constants\ncancel-shared-xor\n",
}


def sha(data):
    return quality.sha(data)


def ref(path):
    return {"path": str(path.relative_to(ROOT)), "sha256": sha(path.read_bytes())}


def write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data if isinstance(data, bytes) else json.dumps(data, indent=2).encode())
    return ref(path)


def execute(argv):
    result = subprocess.run(argv, capture_output=True, text=True, check=False)
    if result.returncode != 0:
        raise SystemExit(f"Command failed: {' '.join(argv)}\n{result.stdout}\n{result.stderr}")
    return result.stdout + result.stderr


def verify(first, second):
    text = execute([ALIVE, "--disable-undef-input", "--disable-poison-input",
                    "--smt-to=1000", str(first), str(second)])
    if "1 correct transformations" not in text or "0 incorrect transformations" not in text:
        raise SystemExit(f"Alive2 did not verify {first} against {second}\n{text}")
    return text


def tool_files():
    tools = {}
    for name, target in TOOLS.items():
        if not Path(target).exists():
            raise SystemExit(f"Missing tool: {target}")
        launcher = EXPORT / "tools" / name
        write(launcher, f"#!/bin/sh\nexec {target} \"$@\"\n".encode())
        launcher.chmod(0o755)
        tools[name] = ref(launcher)
    write(EXPORT / "tools.json", {name: {"target": TOOLS[name],
                                        "sha256": sha(Path(TOOLS[name]).read_bytes())}
                                  for name in TOOLS})
    return tools


def workload():
    pilot = json.loads((REPO / "src/validation/optimization_pilot/noble-i64.json").read_bytes())
    data = {"boundary_words": pilot["workload"]["boundary_words"],
            "interior_pairs": pilot["workload"]["interior_pairs"]}
    return write(EXPORT / "workload.json", data)


def build_record():
    cargo = "/nix/store/jk5appy8xmr8jkqk633mhcl6zzb9n0hi-rust-minimal-1.99.0/bin/cargo"
    rustc = "/nix/store/jk5appy8xmr8jkqk633mhcl6zzb9n0hi-rust-minimal-1.99.0/bin/rustc"
    data = {
        "rustc": execute([rustc, "--version"]).strip(),
        "cargo": execute([cargo, "--version"]).strip(),
        "rustc_bootstrap": "RUSTC_BOOTSTRAP=1",
        "target": quality.TARGET,
        "opt_passes": "default<O2>",
        "llc_flags": ["-O2", "-mtriple=x86_64-unknown-linux-gnu", "-filetype=obj"],
        "producer_test": "cargo test -p noble-ngraph --lib write_held_out_export --offline -- --ignored",
    }
    return write(EXPORT / "build.json", data)


def producer_source(patch):
    data = {
        "repository": "https://github.com/OnixResearch/noble-lang",
        "commit": "9b6a8d76c54d26d1670d9837e62edda144d29835",
        "quality_commit": "49042340b26f8dfcf75dab7772f0109a9137650c",
        "patch": {"path": str(patch.relative_to(ROOT)), "sha256": sha(patch.read_bytes())},
        "changed_files": {
            "crates/noble-ngraph/src/ir.rs": "I64Xor and i64.xor",
            "crates/noble-ngraph/src/format/graph.rs": "i64.xor parse and print",
            "crates/noble-ngraph/src/llvm.rs": "xor lowering and module parse",
            "crates/noble-ngraph/src/cert/algebra.rs": "cancel-shared-xor token 16",
            "proofs/foundation/NobleFoundation/GraphRewriteXor.lean": "cancel_shared_xor",
        },
        "checks": {
            "library": "RUSTC_BOOTSTRAP=1 cargo check -p noble-ngraph --lib --offline passed",
            "rule_test": "cargo test -p noble-ngraph --lib cancel_shared_xor passed",
            "lean": "lean 4.29.0 checked GraphRewriteXor.lean with no errors",
            "export": "cargo test -p noble-ngraph --lib write_held_out_export --ignored passed",
        },
        "not_claimed": [
            "The Lean check used 4.29.0, not the project pin 4.35.0.",
            "The Lean theorem uses a dedicated XOR model.",
            "No native x86-64 Linux timing ran on this arm64 host.",
        ],
    }
    return write(EXPORT / "producer-source.json", data)


def optimize(name, strategy):
    source = EXPORT / f"{name}.{strategy}.candidate.ll"
    optimized = EXPORT / f"{name}.{strategy}.optimized.ll"
    obj = EXPORT / f"{name}.{strategy}.o"
    text = EXPORT / f"{name}.{strategy}.text"
    execute([TOOLS["opt"], "-passes=default<O2>", "-S", str(source), "-o", str(optimized)])
    execute([TOOLS["llc"], "-O2", "-mtriple=x86_64-unknown-linux-gnu", "-filetype=obj",
             str(optimized), "-o", str(obj)])
    relocations = execute([str(LLVM / "llvm-readelf"), "-r", str(obj)])
    symbols = execute([str(LLVM / "llvm-readelf"), "-s", str(obj)])
    if "no relocations" not in relocations or "noble_i64" not in symbols:
        raise SystemExit(f"Object admission failed: {name} {strategy}")
    execute([str(LLVM / "llvm-objcopy"), "-O", "binary", "--only-section=.text",
             str(obj), str(text)])
    code = text.read_bytes()
    machine = {"hex": code.hex(), "bytes": len(code), "sha256": sha(code),
               "object_sha256": sha(obj.read_bytes()), "format": "elf-x86_64-relocatable",
               "symbol": "noble_i64", "relocations": 0}
    return optimized, obj, machine


def receipt(path, claim):
    return write(path, claim)


def main():
    if not EXPORT.is_dir():
        raise SystemExit("Run the producer export harness first")
    patch = EXPORT / "noble-xor.patch"
    tools = tool_files()
    work = workload()
    build = build_record()
    source = [producer_source(patch), ref(patch)]
    rules = {name: write(EXPORT / f"{name}.rules", RULES[name].encode()) for name in STRATEGIES}
    strategies = {name: {"revision": name, "budget": quality.BUDGET, "rules": rules[name]}
                  for name in STRATEGIES}
    graphs = {}
    for name in TRAINING + HOLDOUT:
        graphs[name] = {"family": "nested-chain" if name in TRAINING else name,
                        "graph": ref(EXPORT / f"{name}.original.graph")}
    contract = {
        "kind": quality.KIND, "training": {name: graphs[name] for name in TRAINING},
        "holdout": {name: graphs[name] for name in HOLDOUT}, "budget": quality.BUDGET,
        "target": quality.TARGET, "measurement": quality.MEASUREMENT,
        "strategies": strategies, "tools": tools, "source": source,
        "workload": work, "build": build,
    }
    contract_ref = write(EXPORT / "contract.json", contract)
    evidence = {"contract": contract_ref["sha256"], "graphs": {}}
    for name in HOLDOUT:
        original_graph = EXPORT / f"{name}.original.graph"
        original_module = EXPORT / f"{name}.original.ll"
        rows = {}
        for strategy in STRATEGIES:
            candidate_graph = EXPORT / f"{name}.{strategy}.graph"
            certificate = EXPORT / f"{name}.{strategy}.certificate.json"
            optimized, obj, machine = optimize(name, strategy)
            verify(original_module, EXPORT / f"{name}.{strategy}.candidate.ll")
            verify(EXPORT / f"{name}.{strategy}.candidate.ll", original_module)
            verify(EXPORT / f"{name}.{strategy}.candidate.ll", optimized)
            terms = {"input": sha(original_graph.read_bytes()), "budget": quality.BUDGET,
                     "strategy": strategies[strategy], "target": quality.TARGET,
                     "tools": tools, "build": build, "workload": work,
                     "measurement": quality.MEASUREMENT}
            artifacts = {"graph": ref(candidate_graph), "module": ref(original_module),
                         "certificate": ref(certificate), "optimized": ref(optimized),
                         "object": ref(obj)}
            endpoints = quality.relations(sha(original_graph.read_bytes()),
                                          sha(original_module.read_bytes()),
                                          {key: value["sha256"] for key, value in artifacts.items()})
            checks = {}
            for relation, (status, pair) in endpoints.items():
                claim = {"relation": relation, "status": status, "endpoints": pair,
                         "terms": terms}
                if relation == "native-artifact":
                    claim.update(machine_code=machine, timing=None)
                path = EXPORT / "receipts" / f"{name}.{strategy}.{relation}.json"
                checks[relation] = {"status": status, "endpoints": pair,
                                    "receipt": receipt(path, claim)}
            rows[strategy] = {
                "terms": terms, "artifacts": artifacts, "checks": checks,
                "machine_code": machine, "timing": None,
                "search": {"status": "candidate", "elapsed_ms": 0,
                           "producer": "write_held_out_export"},
            }
        evidence["graphs"][name] = {"original_module": ref(original_module),
                                    "strategies": rows}
    evidence_ref = write(EXPORT / "evidence.json", evidence)
    report = quality.replay(ROOT, contract_ref, evidence_ref)
    write(EXPORT / "report.json", report)
    print(json.dumps(report, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
