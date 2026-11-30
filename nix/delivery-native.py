#!/usr/bin/env python3
"""Build and check the native delivery archive without Nix or Cargo at runtime."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]
TARGETS = {
    "x86_64-unknown-linux-gnu": ("Linux", "x86_64", "Ubuntu 22.04 / glibc 2.35"),
    "aarch64-apple-darwin": ("Darwin", "arm64", "macOS 15"),
}
FILES = {
    "bin/compiler-lab", "delivery.json", "INSTALL.txt", "LICENSE-MIT", "LICENSE-APACHE",
    "core/case.json", "core/config.json",
}
CASE = {
    "schema": 1, "seed": 42, "inputs": [[6, 0]],
    "steps": [{"kind": "switch", "cases": [[6, "mul", 7]], "default": ["add", 0]}],
}
CONFIG = {
    "schema": 1, "lane": "clif", "daemons": [], "compiler_matrix": False,
    "toolchain": "1.99.0", "timeout_ms": 10000,
}


def need(condition, message):
    if not condition:
        raise ValueError(message)


def sha256(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        for buf in iter(lambda: f.read(1 << 20), b""):
            h.update(buf)
    return h.hexdigest()


def write_json(path, data):
    path.write_text(json.dumps(data, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def run(*command, cwd, env):
    result = subprocess.run(command, cwd=cwd, env=env, capture_output=True, text=True, timeout=90)
    need(result.returncode == 0, f"{command}: exit {result.returncode}\n{result.stdout}{result.stderr}")
    return result.stdout.strip()


def clean_env(workspace):
    return {"PATH": "/usr/bin:/bin", "HOME": str(workspace), "TMPDIR": str(workspace), "LC_ALL": "C"}


def host_check(target, work):
    system, machine, floor = TARGETS[target]
    need((platform.system(), platform.machine()) == (system, machine), f"wrong host for {target}")
    env = clean_env(work)
    if system == "Linux":
        fields = dict(line.split("=", 1) for line in Path("/etc/os-release").read_text().splitlines() if "=" in line)
        need(fields["ID"].strip('"') == "ubuntu" and fields["VERSION_ID"].strip('"') == "22.04", floor)
        need(run("getconf", "GNU_LIBC_VERSION", cwd=work, env=env) == "glibc 2.35", floor)
    else:
        version = run("sw_vers", "-productVersion", cwd=work, env=env)
        need(version.split(".")[0] == "15", floor)
    return platform.platform()


def libraries(binary, target, work):
    env = clean_env(work)
    if target == "x86_64-unknown-linux-gnu":
        header = run("readelf", "-hW", binary, cwd=work, env=env)
        need("Advanced Micro Devices X86-64" in header, "wrong ELF architecture")
        versions = run("readelf", "-VW", binary, cwd=work, env=env)
        glibc = re.findall(r"Name: GLIBC_(\d+(?:\.\d+)+)\b", versions)
        need(glibc and "GLIBC_PRIVATE" not in versions and all(
            tuple(map(int, version.split("."))) <= (2, 35) for version in glibc
        ), "ELF does not meet the glibc 2.35 floor")
        loader = run("ldd", binary, cwd=work, env=env)
        need("not found" not in loader, f"missing loader dependency:\n{loader}")
        paths = [match.group(1) for match in re.finditer(r"(?:^\s*|=>\s+)(/\S+)", loader, re.M)]
        need(paths and all(path.startswith(("/lib/", "/lib64/", "/usr/lib/")) for path in paths),
             f"non-system loader dependency:\n{loader}")
        return {"ldd": loader, "glibc_symbols": sorted(set(glibc))}
    need(run("lipo", "-archs", binary, cwd=work, env=env) == "arm64", "wrong Mach-O architecture")
    commands = run("otool", "-l", binary, cwd=work, env=env)
    versions = re.findall(r"\bminos\s+(\d+(?:\.\d+)+)\b", commands)
    need(versions and all(tuple(map(int, v.split("."))) <= (15, 0) for v in versions),
         "Mach-O does not meet the macOS 15 floor")
    loader = run("otool", "-L", binary, cwd=work, env=env)
    paths = [line.strip().split(" (", 1)[0] for line in loader.splitlines()[1:]]
    need(paths and all(path.startswith(("/usr/lib/", "/System/Library/")) for path in paths),
         f"non-system loader dependency:\n{loader}")
    return {"otool": loader, "minos": versions}


def archive_name(target, version, revision):
    return f"compiler-lab-{version}-{target}-{revision}.tar.gz"


def pack(args):
    archive = archive_name(args.target, args.version, args.revision)
    args.output.mkdir()
    with tempfile.TemporaryDirectory() as directory:
        work = Path(directory)
        host = host_check(args.target, work)
        binary = work / "bin/compiler-lab"
        binary.parent.mkdir()
        shutil.copyfile(args.binary, binary)
        binary.chmod(0o755)
        for name in ("LICENSE-MIT", "LICENSE-APACHE"):
            shutil.copyfile(ROOT / name, work / name)
        (work / "core").mkdir()
        write_json(work / "core/case.json", CASE)
        write_json(work / "core/config.json", CONFIG)
        system, machine, floor = TARGETS[args.target]
        (work / "INSTALL.txt").write_text(
            f"compiler-lab {args.version}\nTarget: {args.target}\nMinimum runtime: {floor}\n"
            f"Revision: {args.revision}\nProfile: release\n\n"
            "Check the archive against SHA256SUMS before extraction.\n"
            "Extract the archive in an empty directory.\n"
            "Run ./bin/compiler-lab --version.\n"
            "Run ./bin/compiler-lab replay core --out replay.\n"
            "The core fixture uses CLIF and does not need external compilers.\n"
            "Optional lanes need their own host tools. Use capabilities for the tool list.\n",
            encoding="utf-8",
        )
        write_json(work / "delivery.json", {
            "schema": 1, "revision": args.revision, "target": args.target, "run": args.run,
            "version": args.version, "profile": "release", "minimum_runtime": floor,
            "os": system, "architecture": machine, "build_host": host,
            "binary_sha256": sha256(binary), "cargo_lock_sha256": sha256(ROOT / "Cargo.lock"),
            "rustc": args.rustc.read_text(), "libraries": libraries(binary, args.target, work),
            "required_external_compilers": [],
        })
        with tarfile.open(args.output / archive, "x:gz") as tar:
            for name in sorted(FILES):
                tar.add(work / name, arcname=name, recursive=False)
    digest = sha256(args.output / archive)
    (args.output / "SHA256SUMS").write_text(f"{digest}  {archive}\n", encoding="ascii")
    shutil.copyfile(__file__, args.output / "delivery-native.py")
    print(digest)


def verified_archive(directory, target, version, revision, expected_digest=None):
    name = archive_name(target, version, revision)
    archive = directory / name
    need(archive.is_file(), f"missing archive: {name}")
    receipt = directory / "SHA256SUMS"
    need(receipt.is_file(), "missing archive checksum")
    expected = re.fullmatch(r"([0-9a-f]{64})  " + re.escape(name) + "\n", receipt.read_text(encoding="ascii"))
    need(expected, "wrong archive identity in SHA256SUMS")
    digest = sha256(archive)
    need(digest == expected[1], "wrong archive SHA-256")
    need(expected_digest is None or digest == expected_digest, "wrong native build digest")
    return archive, digest


def extract(archive, output):
    output.mkdir()
    seen = set()
    with tarfile.open(archive, "r:gz") as tar:
        for entry in tar:
            need(entry.name in FILES and entry.name not in seen and entry.isfile(),
                 f"unexpected archive member: {entry.name}")
            dest = output / entry.name
            dest.parent.mkdir(exist_ok=True)
            with tar.extractfile(entry) as source, dest.open("xb") as f:
                shutil.copyfileobj(source, f)
            dest.chmod(0o755 if entry.name == "bin/compiler-lab" else 0o644)
    need(seen == FILES, f"missing archive members: {sorted(FILES - seen)}")


def check_identity(metadata, args):
    system, machine, floor = TARGETS[args.target]
    values = {"schema": 1, "target": args.target, "version": args.version,
              "revision": args.revision, "run": args.run, "profile": "release",
              "os": system, "architecture": machine, "minimum_runtime": floor,
              "required_external_compilers": []}
    for field, expected in values.items():
        need(metadata.get(field) == expected, f"wrong native identity: {field}")


def replay_fixture(binary, bundle, work):
    replay = work / "replay"
    run(binary, "replay", bundle, "--out", replay, cwd=work, env=clean_env(work))
    report = json.loads((replay / "report.json").read_text())
    rows = report["observations"]
    need(report["schema"] == 1 and report["seed"] == 42 and report["expected"] == [42]
         and len(rows) == 4 and {row["backend"] for row in rows}
         == {"clif-interpreter", "clif-none", "clif-speed", "clif-speed_and_size"}
         and all(row["values"] == [42] and row["outcome"] == "pass" for row in rows),
         "wrong core replay output")
    return replay


def check(args, image_context=False):
    archive, digest = verified_archive(args.input, args.target, args.version, args.revision, args.expected_digest)
    with tempfile.TemporaryDirectory() as directory:
        work = Path(directory)
        package = work / "package"
        extract(archive, package)
        metadata = json.loads((package / "delivery.json").read_text())
        check_identity(metadata, args)
        binary = package / "bin/compiler-lab"
        need(sha256(binary) == metadata["binary_sha256"], "wrong executable SHA-256")
        if image_context:
            for name in ("LICENSE-MIT", "LICENSE-APACHE"):
                shutil.copyfile(package / name, args.output / name)
            shutil.copy2(binary, args.output / "compiler-lab")
            write_json(args.output / "native-delivery.json", {**metadata, "archive_sha256": digest})
            return
        host = host_check(args.target, work)
        observed_libraries = libraries(binary, args.target, work)
        env = clean_env(work)
        version = run(binary, "--version", cwd=work, env=env)
        need(version == f"compiler-lab {args.version}", f"wrong CLI version: {version}")
        replay = replay_fixture(binary, package / "core", work)
        shutil.copytree(replay, args.output / "replay")
        write_json(args.output / "native-receipt.json", {
            "archive": archive.name, "archive_sha256": digest, "build": metadata,
            "clean_host": host, "libraries": observed_libraries, "version": version,
        })


def expect_refusal(operation, detail):
    try:
        operation()
    except ValueError as error:
        need(detail in str(error), f"wrong refusal: {error}")
        print(f"Accepted refusal: {error}")
    else:
        raise ValueError(f"missing refusal: {detail}")


def controls(args):
    archive, digest = verified_archive(args.input, args.target, args.version, args.revision, args.expected_digest)
    with tempfile.TemporaryDirectory() as directory:
        work = Path(directory)
        verify = lambda: verified_archive(work, args.target, args.version, args.revision)
        expect_refusal(verify, "missing archive")
        # Refer to the unchanged archive and supply wrong checksum evidence.
        (work / archive.name).symlink_to(archive.resolve())
        expect_refusal(verify, "missing archive checksum")
        wrong = ("0" if digest[0] != "0" else "1") + digest[1:]
        (work / "SHA256SUMS").write_text(f"{wrong}  {archive.name}\n", encoding="ascii")
        expect_refusal(verify, "wrong archive SHA-256")
    expect_refusal(
        lambda: verified_archive(args.input, args.target, args.version, args.revision, wrong),
        "wrong native build digest",
    )
    need(sha256(archive) == digest, "control changed the input archive")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=("pack", "check", "controls", "stage-image"))
    parser.add_argument("--target", required=True, choices=TARGETS)
    parser.add_argument("--version", required=True)
    parser.add_argument("--revision", required=True)
    parser.add_argument("--run", required=True)
    parser.add_argument("--expected-digest")
    parser.add_argument("--input", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--rustc", type=Path)
    parser.add_argument("--binary", type=Path)
    args = parser.parse_args()
    for attr in {"pack": ("output", "rustc", "binary"), "check": ("input", "output"),
                 "stage-image": ("input", "output"), "controls": ("input",)}[args.operation]:
        if getattr(args, attr) is None:
            parser.error(f"{args.operation} needs --{attr}")
        setattr(args, attr, getattr(args, attr).resolve())
    if not re.fullmatch(r"[0-9][0-9A-Za-z.+-]*", args.version) or not re.fullmatch(r"[0-9a-f]{40}", args.revision):
        parser.error("invalid version or revision")
    try:
        if args.operation == "pack":
            pack(args)
        elif args.operation == "controls":
            controls(args)
        else:
            check(args, image_context=args.operation == "stage-image")
    except (KeyError, ValueError, OSError, subprocess.SubprocessError, tarfile.TarError) as error:
        parser.exit(1, f"Native delivery: {error}\n")


if __name__ == "__main__":
    main()
