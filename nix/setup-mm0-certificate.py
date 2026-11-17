#!/usr/bin/env python3
"""Build the pinned MM0 checker closure and retain its identity evidence."""

import argparse
import hashlib
import json
import platform
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
PINS = ROOT / "src/validation/mm0_certificate/pins.json"
EXPRESSION = ROOT / "nix/mm0-certificate.nix"


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def host_system():
    """Name the host the way the Rust lane does: ARCH-OS."""
    arch = {"arm64": "aarch64"}.get(platform.machine(), platform.machine())
    system = {"darwin": "macos"}.get(sys.platform, sys.platform)
    return f"{arch}-{system}"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument(
        "--producer",
        action="store_true",
        help="Also build the untrusted mm0-rs producer for fixtures and cost measurements",
    )
    parser.add_argument("--offline", action="store_true")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    directory = args.out.resolve()
    pins = json.loads(PINS.read_text())
    system = host_system()
    report = {
        "schema": 1,
        "outcome": "unavailable",
        "system": system,
        "pins_sha256": sha256(PINS),
        "expression_sha256": sha256(EXPRESSION),
        "claim_admitted": False,
        "scope": "Setup builds and identifies the pinned checker. It admits no certificate.",
        "commands": [],
    }

    def command(name, arguments):
        report["commands"].append({"name": name, "argv": arguments})
        result = subprocess.run(
            arguments, cwd=directory, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            text=True, check=False,
        )
        (directory / (name + ".log")).write_text(result.stdout + result.stderr)
        report["commands"][-1]["exit_code"] = result.returncode
        if result.returncode:
            raise RuntimeError("The " + name + " step fails. See " + name + ".log.")
        return result.stdout

    try:
        nix = shutil.which("nix")
        build = shutil.which("nix-build")
        if nix is None or build is None:
            raise RuntimeError("The Nix tools are absent.")
        flags = ["--option", "builders", "", "--option", "pure-eval", "false",
                 "--option", "nix-path", "", "--option", "tarball-ttl", "2147483647"]
        if args.offline:
            store = shutil.which("nix-store")
            if store is None:
                raise RuntimeError("The Nix store tool is absent.")
            source = command("nixpkgs-path", [
                store, "--print-fixed-path", "--recursive", "sha256",
                pins["nixpkgs"]["nar_hash"], "source",
            ]).strip()
            if not Path(source).is_dir():
                raise RuntimeError("The pinned Nix source is absent from the local store.")
            command("nixpkgs-verify", [nix, "store", "verify", "--no-trust", source])
            flags += [
                "--option", "substitute", "false", "-I", str(ROOT), "-I", source,
                "--arg", "nixpkgsSource", "builtins.storePath " + json.dumps(source),
            ]
        tools = command("build", [
            build, str(EXPRESSION), "--out-link", str(directory / "tools"), *flags,
        ]).strip().splitlines()[-1]
        report["closure"] = tools
        report["closure_identity"] = json.loads(command("closure", [
            nix, "path-info", "--recursive", "--json", tools,
        ]))
        command("verify", [nix, "store", "verify", "--recursive", "--no-trust", tools])
        if json.loads((Path(tools) / "share/compiler-lab/pins.json").read_text()) != pins:
            raise RuntimeError("The closure pins differ from the repository pins.")
        for name, digest in pins["mm0"]["base_theory"].items():
            if sha256(Path(tools) / "share/mm0/examples" / name) != digest:
                raise RuntimeError("The base theory " + name + " differs from its pin.")
        binaries = {}
        for key in ["checker", "negative_checker", "measurement"]:
            path = Path(tools) / pins[key]["program"]
            binaries[key] = {"path": str(path), "sha256": sha256(path),
                             "pinned_sha256": pins[key]["binary_sha256"].get(system)}
        report["binaries"] = binaries
        if args.producer:
            producer = command("producer", [
                build, str(EXPRESSION), "-A", "producer", "--out-link",
                str(directory / "producer"), *flags,
            ]).strip().splitlines()[-1]
            path = Path(producer) / pins["producer"]["program"]
            report["producer"] = {"path": str(path), "sha256": sha256(path),
                                  "trusted_for_admission": False}
        unqualified = [key for key, value in binaries.items() if value["pinned_sha256"] is None]
        changed = [key for key, value in binaries.items()
                   if value["pinned_sha256"] not in (None, value["sha256"])]
        if changed:
            raise RuntimeError("The built binaries differ from their pins: " + ", ".join(changed) + ".")
        if unqualified:
            report["outcome"] = "unsupported"
            report["detail"] = ("The pins qualify no binary digest for " + system
                                + ". Admission reports unsupported on this host.")
        else:
            report["outcome"] = "prerequisites_ready"
            report["detail"] = ("The closure holds the qualified parser-enabled checker. "
                                "Use its tools path with --tools-root.")
    except (OSError, RuntimeError, ValueError) as error:
        report["detail"] = str(error)
    (directory / "setup.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps({key: report.get(key) for key in ["outcome", "detail", "closure", "system"]},
                     indent=2))
    return 0 if report["outcome"] == "prerequisites_ready" else 1


if __name__ == "__main__":
    sys.exit(main())
