#!/usr/bin/env python3
"""Compile one pinned Elixir HLS function and record the author's co-simulation."""

import argparse
import datetime as dt
import json
import os
import platform
import re
import shutil
import subprocess
import sys
from pathlib import Path

REVISION = "5a184f04300c054e6e35c3cd5c3db9f70ab49c1d"
VERSION = "0.1.0"
RELEASE = "firtool-1.160.0"
BUNDLE = "circt-full-static-macos-arm64.tar.gz"
BUNDLE_SHA256 = "5ec3f4765b38032a5f7abfab693819d5d14768f0ce2dfcde0b91e6cdc354e68a"
REVIEWED_REVISION = "58eb3652668e1ce830b3fad4afa400dfcfd2c7f6"
KERNEL = "kernel_demo_stream_kernel"
VECTORS = 2011
FIXTURE = """defmodule KernelDemo do
  use EHLS

  defhls stream_kernel(x :: u32) :: u32 do
    a = signed(x &&& 0xFFFF, 16)
    b = signed(x >>> 16, 16)
    if a > b, do: a * 3 + b, else: a + b * 2
  end
end
"""
RESULT = re.compile(
    r"RESULT (\w+): vectors=(\d+) errors=(\d+) latency=(\d+)\.\.(\d+)"
)
LIMITATIONS = [
    "The author's co-simulation compares the circuit with the same Elixir function.",
    "It is a pipeline consistency check, not an independent reference RTL.",
    "The author board, radio, and performance claims are not test targets.",
    "The arm is default off and adds no HLS lane to the nightly campaign.",
]


def capture(command, cwd, env):
    return subprocess.run(command, cwd=cwd, env=env, capture_output=True, text=True)


def version_line(path, flag="--version"):
    result = subprocess.run([str(path), flag], capture_output=True, text=True)
    text = " ".join((result.stdout + result.stderr).split())
    return text or None


def git_head(path):
    result = capture(["git", "rev-parse", "HEAD"], path, os.environ.copy())
    return result.stdout.strip() if result.returncode == 0 else None


def elixir_series(text):
    match = re.search(r"Elixir (\d+)\.(\d+)\.(\d+)", text)
    return tuple(int(part) for part in match.groups()) if match else None


def write_receipt(path, receipt):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(receipt, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--elixir-hls", required=True, type=Path)
    parser.add_argument("--circt-bin", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--elixir", type=Path, help="Elixir 1.18 or later")
    parser.add_argument("--iverilog", type=Path, help="Icarus Verilog")
    args = parser.parse_args()

    checkout = args.elixir_hls.resolve()
    if not checkout.is_dir():
        raise SystemExit(f"The Elixir HLS checkout is absent: {checkout}")
    head = git_head(checkout)
    if head != REVISION:
        raise SystemExit(f"Unexpected Elixir HLS revision: {head}")

    elixir = args.elixir or shutil.which("elixir")
    mix = Path(elixir).resolve().parent / "mix" if elixir else None
    iverilog = args.iverilog or shutil.which("iverilog")
    hlstool = args.circt_bin / "hlstool"
    mlir_opt = args.circt_bin / "mlir-opt"
    required = {
        "elixir": elixir,
        "mix": str(mix) if mix and mix.is_file() else None,
        "iverilog": iverilog,
        "hlstool": str(hlstool) if hlstool.is_file() else None,
        "mlir-opt": str(mlir_opt) if mlir_opt.is_file() else None,
    }
    receipt = {
        "schema": 1,
        "issue": 277,
        "compiler_lab_revision": git_head(Path.cwd()),
        "reviewed_revision": REVIEWED_REVISION,
        "pins": {
            "elixir_hls": {
                "repository": "https://github.com/elixir-hls/elixir-hls",
                "revision": REVISION,
                "version": VERSION,
                "license": "Apache-2.0",
            },
            "circt": {
                "release": RELEASE,
                "bundle": BUNDLE,
                "sha256": BUNDLE_SHA256,
            },
        },
        "host": {"platform": platform.platform(), "machine": platform.machine()},
        "commands": [],
        "fixture": {"kernel": "KernelDemo.stream_kernel", "source": FIXTURE},
        "generated_at": dt.datetime.now(dt.timezone.utc)
        .replace(microsecond=0)
        .isoformat(),
        "cases": {},
        "all_match": False,
        "status": "unsupported",
        "limitations": LIMITATIONS,
    }
    missing = [name for name, value in required.items() if not value]
    if missing:
        receipt["missing"] = missing
        write_receipt(args.out, receipt)
        print(f"unsupported: missing {', '.join(missing)}")
        return 0

    elixir_bin = Path(elixir).resolve().parent
    env = os.environ.copy()
    env["PATH"] = f"{elixir_bin}{os.pathsep}{env.get('PATH', '')}"
    env["MIX_ENV"] = "prod"
    env["CIRCT_BIN"] = str(args.circt_bin.resolve())
    version = capture([str(elixir), "--version"], checkout, env).stdout
    series = elixir_series(version)
    if series is None or series < (1, 18, 0):
        raise SystemExit(f"Unexpected Elixir version: {' '.join(version.split())}")
    receipt["pins"]["elixir"] = {
        "series": ".".join(str(part) for part in series),
        "runtime": " ".join(version.split()),
    }
    receipt["circt_version"] = {
        "hlstool": version_line(hlstool),
        "mlir_opt": version_line(mlir_opt),
    }
    receipt["iverilog"] = {"version": version_line(iverilog, "-V")}

    fixture = checkout / "build/fixture/kernel_demo.ex"
    fixture.parent.mkdir(parents=True, exist_ok=True)
    fixture.write_text(FIXTURE)
    command = [
        str(mix),
        "ehls.compile",
        "--out",
        "build/fixture-out",
        "build/fixture/kernel_demo.ex",
    ]
    result = capture(command, checkout, env)
    text = result.stdout + result.stderr
    match = RESULT.search(text)
    observed = {
        "exit_code": result.returncode,
        "kernel": match.group(1) if match else None,
        "vectors": int(match.group(2)) if match else None,
        "errors": int(match.group(3)) if match else None,
        "latency": f"{match.group(4)}..{match.group(5)}" if match else None,
    }
    expect = {
        "exit_code": 0,
        "kernel": KERNEL,
        "vectors": VECTORS,
        "errors": 0,
        "latency": "2..2",
    }
    receipt["commands"].append(
        {
            "command": "MIX_ENV=prod CIRCT_BIN=... mix ehls.compile "
            "--out build/fixture-out build/fixture/kernel_demo.ex",
            "exit_code": result.returncode,
        }
    )
    receipt["cases"]["stream_kernel"] = {
        "expect": expect,
        "observed": observed,
        "match": expect == observed,
    }
    receipt["artifacts"] = {}
    for suffix in ("sv", "vec"):
        path = checkout / f"build/fixture-out/hw/{KERNEL}.{suffix}"
        if path.is_file():
            receipt["artifacts"][suffix] = {
                "path": f"build/fixture-out/hw/{KERNEL}.{suffix}",
                "bytes": path.stat().st_size,
            }
    receipt["all_match"] = all(
        case["match"] for case in receipt["cases"].values()
    )
    receipt["status"] = "match" if receipt["all_match"] else "mismatch"
    write_receipt(args.out, receipt)
    print(f"stream_kernel: {receipt['status']} {observed}")
    return 0 if receipt["all_match"] else 1


if __name__ == "__main__":
    sys.exit(main())
