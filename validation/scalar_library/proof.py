"""Check nonidentical expansions with the existing LLVM pair lane."""

from dataclasses import dataclass
import hashlib
import os
from pathlib import Path
import re
import subprocess

from validation.egglog_candidates.run import BINOPS, boundary_pairs, eval_term
from validation.scalar_library.model import canonical, read_json, require, sha, to_egg

PROFILE = "llvm-pair-v1"
KIND = "compiler-lab-llvm-pair-request"
TRIPLE = "arm64-apple-macosx14.0.0"
LAYOUT = "e-m:o-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-n32:64-S128-Fn32"
DIRECTIONS = ("source-to-target", "target-to-source")
TIMEOUT = 300


@dataclass(frozen=True)
class Tool:
    path: Path
    sha256: str

    @classmethod
    def from_pin(cls, pin):
        path, digest = pin
        require(re.fullmatch(r"[0-9a-f]{64}", digest), "Invalid executable SHA-256 pin")
        tool = cls(Path(path).resolve(strict=True), digest)
        tool.verify()
        return tool

    def verify(self):
        require(self.path.is_file() and os.access(self.path, os.X_OK), "Tool is not an executable file")
        with self.path.open("rb") as stream:
            require(hashlib.file_digest(stream, "sha256").hexdigest() == self.sha256,
                    "Executable digest differs from its pin")

    def identity(self):
        return {"path": str(self.path), "sha256": self.sha256}


def emit(term):
    # The egglog emitter uses bare LLVM shifts. Here, dynamic and excessive
    # shift counts need explicit lowering to match the total egglog semantics.
    lines = [f'target datalayout = "{LAYOUT}"', f'target triple = "{TRIPLE}"', "",
             "define i64 @probe(i64 %a, i64 %b) {"]

    def instruction(code):
        name = f"%t{len(lines) - 3}"
        lines.append(f"  {name} = {code}")
        return name

    def visit(node):
        tag = node[0]
        if tag == "input":
            return ("%a", "%b")[node[1]]
        if tag == "const":
            return str(node[1])
        lhs, rhs = node[1:]
        op = BINOPS[tag]
        if op not in ("shl", "lshr"):
            return instruction(f"{op} i64 {visit(lhs)}, {visit(rhs)}")
        if rhs[0] == "const":
            return "0" if rhs[1] >= 64 else instruction(f"{op} i64 {visit(lhs)}, {rhs[1]}")
        value, count = visit(lhs), visit(rhs)
        # Each LLVM shift count is a valid constant, even on overshift inputs.
        for bit in range(6):
            step = 1 << bit
            mask = instruction(f"and i64 {count}, {step}")
            active = instruction(f"icmp ne i64 {mask}, 0")
            shifted = instruction(f"{op} i64 {value}, {step}")
            value = instruction(f"select i1 {active}, i64 {shifted}, i64 {value}")
        valid = instruction(f"icmp ult i64 {count}, 64")
        return instruction(f"select i1 {valid}, i64 {value}, i64 0")

    result = visit(term)
    lines += [f"  ret i64 {result}", "}"]
    return ("\n".join(lines) + "\n").encode()


def request():
    metadata = {"entry": "probe", "triple": TRIPLE, "data_layout": LAYOUT}
    return {
        "schema": 1, "kind": KIND,
        "source_module": dict(metadata, path="source.ll"),
        "target_module": dict(metadata, path="target.ll"),
        "relation": "equivalence", "direction": "both",
        "triples": {"source": TRIPLE, "target": TRIPLE},
        "data_layouts": {"source": LAYOUT, "target": LAYOUT},
        "arguments": ["i64", "i64"], "result": "i64", "calling_convention": "ccc",
        "attributes": [], "input_domain": "all-u64-pairs", "poison_policy": "exclude",
        "permitted_externals": [], "control": None,
    }


def identity(req, source, target):
    # Match the canonical request and pair bindings in llvm_pair.rs.
    source_sha, target_sha = sha(source), sha(target)
    fields = ("relation", "direction", "arguments", "result", "calling_convention",
              "attributes", "input_domain", "poison_policy", "permitted_externals")
    bound = {key: req[key] for key in fields}
    bound.update(schema=1, profile=PROFILE)
    for side, digest in (("source", source_sha), ("target", target_sha)):
        module = req[side + "_module"]
        bound[side] = dict(sha256=digest, **{k: module[k] for k in
                                           ("entry", "triple", "data_layout")})
    return {"binding_sha256": sha(canonical(bound)),
            "request_sha256": sha(canonical({k: v for k, v in req.items() if k != "schema"})),
            "modules_sha256": sha(f"{source_sha}:{target_sha}".encode())}


def receipt_state(out, req, source, target, tool_path, exit_code):
    """Accept only a fresh, bound report for the exact pair and checker."""
    try:
        report = read_json((out / "report.json").read_bytes())
        binding = read_json((out / "binding.json").read_bytes())
        saved_request = read_json((out / "request.json").read_bytes())
        expected = identity(req, source, target)
        if not (canonical(saved_request) == canonical(req) and
                (out / "source/module.ll").read_bytes() == source and
                (out / "target/module.ll").read_bytes() == target and
                type(binding["schema"]) is int and binding["schema"] == 1 and
                binding["profile"] == PROFILE and
                all(binding.get(k) == v for k, v in expected.items()) and
                type(report["schema"]) is int and report["schema"] == 1 and
                report["profile"] == PROFILE and report["kind"] == KIND and
                report["binding_sha256"] == expected["binding_sha256"] and
                "replay_of" not in report):
            return "identity-mismatch"
        if report["reasons"] != []:
            return "inconclusive"
        checker = report.get("checker")
        if not checker:
            return "inconclusive"
        if checker["tool"] != str(tool_path):
            return "identity-mismatch"
        checks = checker["directions"]
        if tuple(row["direction"] for row in checks) != DIRECTIONS:
            return "identity-mismatch"
        verdicts = tuple(row["verdict"] for row in checks)
        if exit_code == 0 and report["outcome"] == "pass" and checker["outcome"] == "sound" \
                and verdicts == ("correct", "correct"):
            return "proved"
        if report["outcome"] == "fail" and checker["outcome"] == "refuted" \
                and "counterexample_unreproduced" in verdicts:
            return "refuted"
        return "inconclusive"
    except FileNotFoundError:
        return "inconclusive"
    except (OSError, ValueError, TypeError, KeyError):
        return "identity-mismatch"


def check(source, target, directory, tools=()):
    left, right, req = emit(source), emit(target), request()
    directory.mkdir()
    (directory / "source.ll").write_bytes(left)
    (directory / "target.ll").write_bytes(right)
    (directory / "request.json").write_bytes(canonical(req))
    evidence = {**identity(req, left, right), "source_sha256": sha(left), "target_sha256": sha(right),
                "timeout_seconds": TIMEOUT, "state": "inconclusive"}
    if tools:
        lab, alive = tools
        evidence["tools"] = {"compiler_lab": lab.identity(), "alive_tv": alive.identity()}
        out = directory / "checked"
        try:
            lab.verify()
            alive.verify()
            result = subprocess.run([str(lab.path), "validate", "llvm-pair", "--request",
                                     str(directory / "request.json"), "--alive-tv", str(alive.path),
                                     "--timeout-ms", str(TIMEOUT * 1000), "--max-storage-mib", "256",
                                     "--out", str(out)], capture_output=True, timeout=TIMEOUT,
                                    stdin=subprocess.DEVNULL, check=False)
            (directory / "stdout").write_bytes(result.stdout)
            (directory / "stderr").write_bytes(result.stderr)
            lab.verify()
            alive.verify()
            evidence["exit"] = result.returncode
            evidence["state"] = receipt_state(out, req, left, right, alive.path, result.returncode)
            if (out / "report.json").is_file():
                evidence["report_sha256"] = sha((out / "report.json").read_bytes())
        except (OSError, ValueError, subprocess.TimeoutExpired) as error:
            evidence["detail"] = str(error)
    else:
        evidence["detail"] = "No pinned compiler-lab and alive-tv pair checker was supplied"

    # A concrete mismatch refutes a pair. Agreement on these inputs proves nothing.
    original, expanded = to_egg(source), to_egg(target)
    for a, b in boundary_pairs():
        lhs, rhs = eval_term(original, a, b), eval_term(expanded, a, b)
        if lhs != rhs:
            evidence["counterexample"] = {"arguments": [a, b], "source": lhs, "target": rhs}
            evidence["checker_state"] = evidence["state"]
            evidence["state"] = "refuted"
            break
    return evidence
