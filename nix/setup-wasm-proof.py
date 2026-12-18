#!/usr/bin/env python3
"""Build the local WasmCert closure and retain its prerequisite evidence."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
PINS = ROOT / "src/validation/wasm_proof/pins.json"
PROBE = ROOT / "src/validation/wasm_proof/DecoderProbe.v"


def run(command, directory, output):
    environment = {key: value for key, value in os.environ.items() if key not in {
        "COQPATH", "ROCQPATH", "COQLIB", "ROCQLIB", "OCAMLPATH", "CAML_LD_LIBRARY_PATH",
    }}
    result = subprocess.run(
        command, cwd=directory, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        text=True, check=False, env=environment,
    )
    output.write_text(result.stdout + result.stderr)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--offline", action="store_true")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    directory = args.out.resolve()
    pins = json.loads(PINS.read_text())
    report = {
        "schema": 1,
        "outcome": "unavailable",
        "pins": pins,
        "claim_admitted": False,
        "scope": "The probe checks the upstream decoder. It does not prove a case.",
        "commands": [],
    }

    def command(name, arguments, cwd=directory):
        report["commands"].append({"name": name, "argv": arguments})
        result = run(arguments, cwd, directory / (name + ".log"))
        report["commands"][-1]["exit_code"] = result.returncode
        if result.returncode:
            raise RuntimeError("The " + name + " prerequisite fails. See " + name + ".log.")
        return result.stdout

    try:
        nix = shutil.which("nix")
        build = shutil.which("nix-build")
        if nix is None or build is None:
            raise RuntimeError("The Nix tools are absent.")
        flags = ["--option", "builders", "", "--option", "max-jobs", "1", "--cores", "2",
                 "--option", "pure-eval", "false", "--option", "nix-path", "",
                 "--option", "tarball-ttl", "2147483647"]
        if args.offline:
            store = shutil.which("nix-store")
            if store is None:
                raise RuntimeError("The Nix store tool is absent.")
            source = command("source-path", [
                store, "--print-fixed-path", "--recursive", "sha256",
                pins["nixpkgs"]["nar_hash"], "source",
            ]).strip()
            if not Path(source).is_dir():
                raise RuntimeError("The pinned Nix source is absent from the local store.")
            command("source-verify", [nix, "store", "verify", "--no-trust", source])
            flags += [
                "--option", "substitute", "false", "--option", "restrict-eval", "true",
                "-I", str(ROOT), "-I", source,
                "--arg", "nixpkgsSource", "builtins.storePath " + json.dumps(source),
            ]
        closure = command("build", [
            build, str(ROOT / "nix/wasm-proof.nix"), "--out-link",
            str(directory / "tools"), *flags,
        ]).strip().splitlines()[-1]
        report["closure"] = closure
        report["closure_identity"] = json.loads(command("closure", [
            nix, "path-info", "--recursive", "--json", closure,
        ]))
        command("verify", [nix, "store", "verify", "--recursive", "--no-trust", closure])
        report["pins_sha256"] = hashlib.sha256(PINS.read_bytes()).hexdigest()
        shutil.copyfile(PINS, directory / "pins.json")
        shutil.copyfile(PROBE, directory / "DecoderProbe.v")
        tools = Path(closure) / "bin"
        version = command("version", [str(tools / "coqc"), "--version"])
        if pins["kernel"]["version"] not in version:
            raise RuntimeError("The kernel version differs from the pin.")
        decoder = command("decoder", [str(tools / "coqc"), "-q", "DecoderProbe.v"])
        assumptions = re.findall(r"^([A-Za-z][A-Za-z0-9_.]*)\s*:", decoder, re.MULTILINE)
        assumptions = [name for name in assumptions if name != "Axioms"]
        if set(assumptions) != set(pins["allowed_upstream_axioms"]):
            raise RuntimeError("The decoder probe assumptions differ from the upstream pin.")
        report["decoder_assumptions"] = assumptions
        command("kernel", [str(tools / "coqchk"), "-silent", "DecoderProbe"])
        report["outcome"] = "prerequisites_ready"
        report["detail"] = "The decoder probe passes. No universal case theorem exists in this evidence."
    except (OSError, RuntimeError, ValueError) as error:
        report["detail"] = str(error)
    (directory / "setup.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report, indent=2))
    return 0 if report["outcome"] == "prerequisites_ready" else 1


if __name__ == "__main__":
    sys.exit(main())
