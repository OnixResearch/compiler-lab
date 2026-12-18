#!/usr/bin/env python3
"""Run rejection controls against a retained exact-module theorem."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess


def read_uleb(data, offset):
    value = 0
    shift = 0
    while True:
        byte = data[offset]
        offset += 1
        value |= (byte & 127) << shift
        if byte < 128:
            return value, offset
        shift += 7


def uleb(value):
    result = bytearray()
    while value >= 128:
        result.append((value & 127) | 128)
        value >>= 7
    result.append(value)
    return bytes(result)


def simd_module(source):
    match = re.search(r"(Definition module_bytes : list Byte.byte := )(.*?)(\.\n)", source)
    module = bytes(int(byte, 16) for byte in re.findall(r"x([0-9a-f]{2})", match[2]))
    offset = 8
    while offset < len(module):
        start = offset
        section = module[offset]
        size, payload = read_uleb(module, offset + 1)
        offset = payload + size
        if section != 10:
            continue
        count, body_size_offset = read_uleb(module, payload)
        if count != 1:
            raise ValueError("The SIMD control needs one function.")
        body_size, body_offset = read_uleb(module, body_size_offset)
        body = module[body_offset:body_offset + body_size]
        before, opcode, after = body.rpartition(b"\x85")
        if not opcode:
            raise ValueError("The final integer XOR opcode is absent.")
        body = before + b"\xfd\x0c" + bytes(16) + after
        payload_bytes = uleb(1) + uleb(len(body)) + body
        module = module[:start] + b"\x0a" + uleb(len(payload_bytes)) + payload_bytes + module[offset:]
        terms = " :: ".join(f"x{byte:02x}" for byte in module) + " :: nil"
        return source[:match.start(2)] + terms + source[match.end(2):]
    raise ValueError("The code section is absent.")


def mutations(source):
    before, specification = source.split("Definition independent_spec", 1)
    specification, after = specification.split("Definition execute", 1)
    yield "changed_byte", source.replace("x00", "x01", 1)
    signature, body = specification.split(":=", 1)
    body = body.strip().removesuffix(".")
    changed = signature + ":= Wasm_int.Int64.xor (" + body + ") (Wasm_int.Int64.repr 1%Z).\n"
    yield "changed_specification", before + "Definition independent_spec" + changed + "Definition execute" + after
    yield "wrong_result", source.replace(
        "execute x y = Some [v64 (independent_spec x y)].",
        "execute x y = Some [v64 (Wasm_int.Int64.xor (independent_spec x y) (Wasm_int.Int64.repr 1%Z))].", 1,
    )
    yield "changed_claim", source.replace(
        "(hs', s', f', v_to_e_list [v64 (independent_spec x y)]).",
        "(hs', s', f', v_to_e_list [v64 (independent_spec x y)]) /\\ False.", 1,
    )
    admitted = re.sub(
        r"Theorem exact_computation(.*?)Proof\.(.*?)Qed\.",
        r"Axiom exact_computation\1", source, count=1, flags=re.DOTALL,
    )
    yield "unexpected_axiom", admitted
    guard = r'''
Theorem feature_guard :
  match parsed with
  | Some m => forallb (fun code => forallb (supported_instruction 512) (modfunc_body code)) (mod_funcs m) = true
  | None => False
  end.
Proof. vm_compute. reflexivity. Qed.
'''
    decoded = r'''
Goal exists m, parsed = Some m.
Proof. eexists. vm_compute. reflexivity. Qed.
Goal True.
Proof. idtac "CONTROL_MODULE_DECODED". exact I. Qed.
'''
    prefix, opcode, suffix = source.rpartition("x85")
    for name, unsupported in [
        ("unsupported_instruction", prefix + "x00" + suffix if opcode else source),
        ("unsupported_simd", simd_module(source)),
    ]:
        if "Theorem feature_guard" not in unsupported:
            unsupported = unsupported.replace("Definition independent_spec", guard + "\nDefinition independent_spec", 1)
        unsupported = unsupported.replace("Theorem feature_guard", decoded + "\nTheorem feature_guard", 1)
        yield name, unsupported
    yield "incomplete_proof", source.replace("Qed.\nEnd ExactModule.", "Abort.\nEnd ExactModule.", 1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--evidence", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--tools", required=True, type=Path)
    parser.add_argument("--timeout-ms", type=int, default=30000)
    parser.add_argument("--only", choices=[
        "changed_byte", "changed_specification", "wrong_result", "changed_claim",
        "unexpected_axiom", "unsupported_instruction", "unsupported_simd", "incomplete_proof",
    ])
    args = parser.parse_args()
    source = (args.evidence / "Exact.v").read_text()
    pins = json.loads((Path(__file__).parent / "pins.json").read_text())
    expected = set(pins["allowed_upstream_axioms"] + pins["opaque_semantics_parameters"])
    args.out.mkdir(parents=True, exist_ok=False)
    results = []
    environment = {key: value for key, value in os.environ.items() if key not in {
        "COQPATH", "ROCQPATH", "COQLIB", "ROCQLIB", "OCAMLPATH", "CAML_LD_LIBRARY_PATH",
    }}
    for name, mutant in mutations(source):
        if args.only is not None and name != args.only:
            continue
        directory = args.out / name
        directory.mkdir()
        (directory / "Exact.v").write_text(mutant)
        entry = {"name": name, "changed": mutant != source, "rejected": False}
        try:
            result = subprocess.run(
                [str((args.tools / "bin/coqc").resolve()), "-q", "Exact.v"], cwd=directory,
                text=True, capture_output=True, timeout=args.timeout_ms / 1000, check=False, env=environment,
            )
            (directory / "kernel.log").write_text(result.stdout + result.stderr)
            assumptions = set(re.findall(r"^([A-Za-z][A-Za-z0-9_.]*)\s*:", result.stdout, re.MULTILINE))
            assumptions.discard("Axioms")
            entry.update(exit_code=result.returncode, assumptions=sorted(assumptions))
            entry["rejected"] = entry["changed"] and (
                result.returncode > 0 and "Error:" in result.stdout + result.stderr
                if name != "unexpected_axiom" else
                result.returncode == 0 and assumptions == expected | {"exact_computation"}
            )
            if name in {"unsupported_instruction", "unsupported_simd"}:
                entry["module_decoded"] = "CONTROL_MODULE_DECODED" in result.stdout
                entry["rejected"] = entry["rejected"] and entry["module_decoded"]
        except subprocess.TimeoutExpired:
            entry["detail"] = "The control times out. This does not establish rejection."
        except OSError as error:
            entry["detail"] = str(error)
        results.append(entry)
    report = {
        "schema": 1,
        "source_sha256": hashlib.sha256(source.encode()).hexdigest(),
        "scope": "The controls reject invalid exact-module theorems and unsupported instructions.",
        "passed": all(entry["rejected"] for entry in results),
        "controls": results,
    }
    (args.out / "controls.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report, indent=2))
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
