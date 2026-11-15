#!/usr/bin/env python3
"""Build original Compiler Lab ELF fixtures without input execution."""

import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys


TARGET = "aarch64-unknown-linux-gnu"
SOURCES = ("workload.c", "provider_a.c", "provider_b.c", "relocation.c", "build.py")
VERSION_SCRIPT = "CLAB_1.0 {\n    global: clab_provider;\n    local: *;\n};\n"
QUERIES = ("dependencies", "layout", "symbols", "relocations", "candidate-providers")


def digest(path):
    result = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            result.update(block)
    return result.hexdigest()


def text_or_none(data):
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        return None


def save_json(path, value):
    path.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def executable(path):
    resolved = path.resolve(strict=True)
    if not resolved.is_file() or not os.access(resolved, os.X_OK):
        raise ValueError(f"tool is not an executable file: {path}")
    # LLD selects its ELF driver from the supplied executable name.
    return path.absolute()


def build(args):
    out = args.out.absolute()
    # mkdir rejects an existing directory, file, or symbolic link.
    out.mkdir(parents=True, exist_ok=False)
    observations = {
        "schema": 1,
        "profile": "elf-facts-fixture-build-v1",
        "origin": "original Compiler Lab conformance fixture",
        "target": TARGET,
        "input_execution": "not-requested",
        "sources": [],
        "tools": {},
        "commands": [],
        "artifacts": [],
        "status": "incomplete",
    }
    record_path = out / "build-observations.json"
    environment = {
        "LC_ALL": "C",
        "LANG": "C",
        "TZ": "UTC",
        "SOURCE_DATE_EPOCH": "0",
        "TMPDIR": str(out / "tmp"),
    }

    def retain():
        save_json(record_path, observations)

    def command(argv):
        row = {
            "argv": [str(argument) for argument in argv],
            "cwd": str(out),
            "exit_code": None,
            "stdout_base64": "",
            "stderr_base64": "",
        }
        observations["commands"].append(row)
        retain()
        try:
            result = subprocess.run(
                row["argv"], cwd=out, env=environment,
                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                stderr=subprocess.PIPE, timeout=120, check=False,
            )
        except subprocess.TimeoutExpired as error:
            row["error"] = "timeout after 120 seconds"
            row["stdout_base64"] = base64.b64encode(error.stdout or b"").decode("ascii")
            row["stderr_base64"] = base64.b64encode(error.stderr or b"").decode("ascii")
            retain()
            raise RuntimeError(row["error"]) from error
        except OSError as error:
            row["error"] = str(error)
            retain()
            raise
        row.update({
            "exit_code": result.returncode,
            "stdout_base64": base64.b64encode(result.stdout).decode("ascii"),
            "stderr_base64": base64.b64encode(result.stderr).decode("ascii"),
            "stdout_utf8": text_or_none(result.stdout),
            "stderr_utf8": text_or_none(result.stderr),
        })
        retain()
        if result.returncode != 0:
            raise RuntimeError(f"tool command failed with status {result.returncode}: {argv[0]}")
        return len(observations["commands"]) - 1

    try:
        clang = executable(args.clang)
        lld = executable(args.lld)
        environment["PATH"] = os.pathsep.join(dict.fromkeys((str(clang.parent), str(lld.parent))))
        observations["environment"] = environment
        (out / "tmp").mkdir()
        retained_sources = out / "sources"
        retained_sources.mkdir()
        source_root = Path(__file__).resolve().parent
        for name in SOURCES:
            destination = retained_sources / name
            shutil.copyfile(source_root / name, destination)
            observations["sources"].append({
                "path": f"sources/{name}",
                "sha256": digest(destination),
            })
        version_script = retained_sources / "provider.map"
        version_script.write_text(VERSION_SCRIPT, encoding="utf-8")
        observations["sources"].append({
            "path": "sources/provider.map", "sha256": digest(version_script),
        })
        for name, requested, tool in (("clang", args.clang, clang), ("lld", args.lld, lld)):
            observations["tools"][name] = {
                "requested_path": str(requested),
                "resolved_path": str(tool.resolve(strict=True)),
                "sha256": digest(tool),
            }
            driver = [tool, "-flavor", "gnu"] if name == "lld" else [tool]
            observations["tools"][name]["version_command"] = command(driver + ["--version"])

        common = [
            clang, f"--target={TARGET}", "-nostdlib", "-ffreestanding",
            "-fno-builtin", "-fno-stack-protector", "-fno-unwind-tables",
            "-fno-asynchronous-unwind-tables", "-fno-ident", "-fPIC",
            "-O1", "-g0", "-std=c11", "-Wall", "-Wextra", "-Werror",
        ]
        for source, output in (
            ("provider_a.c", "provider-a.o"),
            ("provider_b.c", "provider-b.o"),
            ("workload.c", "workload.o"),
            ("relocation.c", "relocation.o"),
        ):
            command(common + ["-c", retained_sources / source, "-o", out / output])
        link = [
            lld, "-flavor", "gnu", "-m", "aarch64elf", "-nostdlib",
            "--build-id=sha1", "-z", "noexecstack",
        ]
        for suffix in ("a", "b"):
            soname = f"libprovider-{suffix}.so"
            command(link + [
                "-shared", "-z", "defs", "--soname", soname,
                "--version-script", version_script, out / f"provider-{suffix}.o",
                "-o", out / soname,
            ])
        command(link + [
            "-e", "_start", "--dynamic-linker", "/lib/ld-linux-aarch64.so.1",
            "--enable-new-dtags", "-rpath", "$ORIGIN", "-z", "defs",
            out / "workload.o", "--no-as-needed",
            out / "libprovider-a.so", out / "libprovider-b.so",
            "-o", out / "workload.elf",
        ])
        inputs = [
            {"locator": "workload", "path": "workload.elf", "blake3": None},
            {"locator": "provider-a", "path": "libprovider-a.so", "blake3": None},
            {"locator": "provider-b", "path": "libprovider-b.so", "blake3": None},
            {"locator": "relocatable", "path": "relocation.o", "blake3": None},
        ]
        for item in inputs:
            path = out / item["path"]
            if not path.is_file() or path.stat().st_size == 0:
                raise RuntimeError(f"tool command did not create a nonempty artifact: {path}")
            observations["artifacts"].append({
                "path": item["path"], "sha256": digest(path), "bytes": path.stat().st_size,
            })
        observations["status"] = "complete"
        retain()
        inventory_path = out / "inventory.json"
        save_json(inventory_path, {
            "schema": 1,
            "profile": "elf-facts-v1",
            "scope": "explicit-input-inventory",
            "inputs": inputs,
            "queries": list(QUERIES),
            "runtime_bindings": "not-requested",
        })
        return inventory_path
    except Exception as error:
        observations["status"] = "failed"
        observations["error"] = str(error)
        retain()
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--clang", required=True, type=Path)
    parser.add_argument("--lld", required=True, type=Path)
    args = parser.parse_args()
    try:
        inventory = build(args)
    except Exception as error:
        print(f"ELF fixture build failed: {error}", file=sys.stderr)
        return 1
    print(inventory)
    return 0


if __name__ == "__main__":
    sys.exit(main())
