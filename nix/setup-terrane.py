#!/usr/bin/env python3
"""Prepare the optional pinned Terrane lane without a project build.

Run: python3 nix/setup-terrane.py
The command needs Python 3.8+, curl, and Nix on PATH.
Only this explicit setup command downloads source, tools, and Cargo dependencies.

The Rust commit comes from the official dated distribution manifest:
https://static.rust-lang.org/dist/2026-10-14/channel-rust-nightly.toml
The source archive retains all upstream files and MPL-2.0 notices.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile


ROOT = Path(__file__).resolve().parent.parent
PINS = ROOT / "src/validation/terrane/pins.json"
STATE = ROOT / ".tools/terrane"
MAX_ARCHIVE = 64 * 1024 * 1024
MAX_MEMBERS = 32768
MAX_FILE = 32 * 1024 * 1024
MAX_SOURCE = 512 * 1024 * 1024


def command(args, environment, cwd, capture=False):
    return subprocess.run(
        [str(arg) for arg in args],
        cwd=cwd,
        env=environment,
        check=True,
        text=True,
        stdout=subprocess.PIPE if capture else None,
        stderr=subprocess.PIPE if capture else None,
    )


def sha256_stream(source):
    digest = hashlib.sha256()
    for block in iter(lambda: source.read(1024 * 1024), b""):
        digest.update(block)
    return digest.hexdigest()


def sha256(path):
    with path.open("rb") as source:
        return sha256_stream(source)


def host_target():
    machines = {"arm64": "aarch64", "aarch64": "aarch64", "x86_64": "x86_64"}
    systems = {"Darwin": "apple-darwin", "Linux": "unknown-linux-gnu"}
    try:
        target = machines[platform.machine()] + "-" + systems[platform.system()]
    except KeyError:
        raise RuntimeError("The pinned Terrane tools do not support this host")
    if target == "aarch64-unknown-linux-gnu":
        raise RuntimeError("The upstream pinned Verus package has no aarch64 Linux archive")
    return target


def source_members(bundle, root_name):
    members = {}
    total = 0
    for member in bundle:
        if len(members) >= MAX_MEMBERS:
            raise RuntimeError("The source archive exceeds the file count limit")
        path = PurePosixPath(member.name)
        if (path.is_absolute() or ".." in path.parts or not path.parts
                or path.parts[0] != root_name or "\\" in member.name):
            raise RuntimeError("The source archive contains an invalid path")
        if not (member.isfile() or member.isdir()):
            raise RuntimeError("The source archive contains a link or special file")
        relative = path.relative_to(root_name)
        if relative in members or (relative == PurePosixPath(".") and not member.isdir()):
            raise RuntimeError("The source archive contains a duplicate or invalid root")
        if member.size < 0 or member.size > MAX_FILE:
            raise RuntimeError("The source archive exceeds the file size limit")
        total += member.size
        if total > MAX_SOURCE:
            raise RuntimeError("The source archive exceeds the total size limit")
        members[relative] = member
    for path in members:
        for parent in path.parents:
            if parent in members and not members[parent].isdir():
                raise RuntimeError("A source archive parent is not a directory")
    return members


def verify_source(bundle, members, source):
    if source.is_symlink() or not source.is_dir():
        raise RuntimeError("The source root is not a regular directory")
    expected_files = {path for path, member in members.items() if member.isfile()}
    expected_dirs = {PurePosixPath(".")}
    for path, member in members.items():
        expected_dirs.update(path.parents)
        if member.isdir():
            expected_dirs.add(path)
    actual_files = set()
    actual_dirs = {PurePosixPath(".")}
    for directory, dirs, files in os.walk(source, followlinks=False):
        for name in dirs + files:
            path = Path(directory) / name
            relative = PurePosixPath(path.relative_to(source).as_posix())
            if path.is_symlink():
                raise RuntimeError("The source tree contains a link: " + str(relative))
            if path.is_dir():
                actual_dirs.add(relative)
            elif path.is_file():
                actual_files.add(relative)
            else:
                raise RuntimeError("The source tree contains a special file: " + str(relative))
    if actual_files != expected_files or actual_dirs != expected_dirs:
        raise RuntimeError("The source file set differs from the pinned archive")
    for relative in sorted(expected_files):
        path = source / str(relative)
        member = members[relative]
        if path.stat().st_size != member.size:
            raise RuntimeError("The source file size differs: " + str(relative))
        with bundle.extractfile(member) as original:
            if sha256(path) != sha256_stream(original):
                raise RuntimeError("The source file hash differs: " + str(relative))
        if path.stat().st_mode & 0o111 != member.mode & 0o111:
            raise RuntimeError("The source executable mode differs: " + str(relative))


def prepare_source(archive, source, root_name):
    if archive.is_symlink() or not archive.is_file() or archive.stat().st_size > MAX_ARCHIVE:
        raise RuntimeError("The source archive is not a bounded regular file")
    with tarfile.open(archive, mode="r:gz") as bundle:
        members = source_members(bundle, root_name)
        if source.exists() or source.is_symlink():
            verify_source(bundle, members, source)
            return
        with tempfile.TemporaryDirectory(prefix="source-", dir=STATE) as temporary:
            extracted = Path(temporary) / root_name
            extracted.mkdir()
            for relative, member in members.items():
                path = extracted / str(relative)
                if member.isdir():
                    path.mkdir(parents=True, exist_ok=True)
                else:
                    path.parent.mkdir(parents=True, exist_ok=True)
                    with bundle.extractfile(member) as original, path.open("xb") as output:
                        shutil.copyfileobj(original, output, 1024 * 1024)
                    path.chmod(member.mode & 0o777)
            verify_source(bundle, members, extracted)
            extracted.rename(source)


def check_tool_root(path):
    root = Path(path).resolve(strict=True)
    if not root.is_dir() or root.parent != Path("/nix/store"):
        raise RuntimeError("Tool roots must use installed Nix store packages")
    return root


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--nix", help="Path to an installed Nix executable")
    parser.add_argument("--rust-root", help="Use an installed pinned Terrane runtime package root")
    parser.add_argument("--verus-root", help="Use an installed pinned Verus package root")
    options = parser.parse_args()
    pins = json.loads(PINS.read_text())
    if pins["schema"] != 1:
        raise RuntimeError("Unsupported Terrane pin schema")
    target = host_target()
    for directory in [ROOT / ".tools", STATE, STATE / "downloads", STATE / "cargo"]:
        if directory.is_symlink():
            raise RuntimeError("A setup state directory is a symbolic link: " + str(directory))
        directory.mkdir(exist_ok=True)
    environment = os.environ.copy()
    for variable in list(environment):
        if variable.startswith(("CARGO_", "RUSTUP_")) or variable in [
            "RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "RUSTFLAGS", "RUSTDOCFLAGS",
        ]:
            environment.pop(variable, None)
    environment.update({
        "CARGO_HOME": str(STATE / "cargo"),
        "CARGO_TARGET_DIR": str(STATE / "fetch-target"),
        "CARGO_INCREMENTAL": "0",
        "CARGO_ENCODED_RUSTFLAGS": "",
        "RUSTUP_AUTO_INSTALL": "0",
    })
    archive = STATE / "downloads" / (pins["source_revision"] + ".tar.gz")
    if not archive.exists() and not archive.is_symlink():
        partial = archive.with_suffix(".tar.gz.partial")
        if partial.is_symlink():
            raise RuntimeError("The partial source download is a symbolic link")
        command([
            "curl", "--fail", "--location", "--retry", "3", "--proto", "=https",
            "--proto-redir", "=https", "--max-time", "300", "--max-filesize", str(MAX_ARCHIVE),
            "--output", partial, pins["source_url"],
        ], environment, STATE)
        if partial.stat().st_size > MAX_ARCHIVE or sha256(partial) != pins["source_sha256"]:
            raise RuntimeError("Source SHA-256 mismatch. The partial download remains as evidence")
        partial.replace(archive)
    if archive.is_symlink() or archive.stat().st_size > MAX_ARCHIVE or sha256(archive) != pins["source_sha256"]:
        raise RuntimeError("Source SHA-256 mismatch. Refuse the cached archive")
    root_name = "terrane-" + pins["source_revision"]
    source = STATE / root_name
    prepare_source(archive, source, root_name)
    roots = {"rust": options.rust_root, "verus": options.verus_root}
    missing = [name for name, path in roots.items() if path is None]
    if missing:
        nix = shutil.which(options.nix or "nix")
        if not nix:
            raise RuntimeError("Install Nix or select installed tool roots")
        nix = str(Path(nix).resolve(strict=True))
        for name in missing:
            link = STATE / ("nix-" + name)
            if link.exists() and not link.is_symlink():
                raise RuntimeError("The Nix root path is not a symbolic link: " + str(link))
            result = command([
                nix, "build", "--out-link", link, "--print-out-paths",
                "path:" + str(ROOT) + "#terrane-" + name,
            ], environment, STATE, True)
            paths = result.stdout.splitlines()
            if len(paths) != 1:
                raise RuntimeError("Nix did not return one package root for " + name)
            roots[name] = paths[0]
    rust = check_tool_root(roots["rust"])
    verus = check_tool_root(roots["verus"])
    for program in ["cargo", "rustc", "cc"]:
        path = rust / "bin" / program
        if not path.is_file() or not os.access(path, os.X_OK):
            raise RuntimeError("The pinned runtime package lacks an executable: " + str(path))
    environment["PATH"] = str(rust / "bin") + os.pathsep + environment.get("PATH", "")
    environment["RUSTC"] = str(rust / "bin/rustc")
    rust_version = command([rust / "bin/rustc", "--version", "--verbose"], environment, STATE, True).stdout
    if ("commit-hash: " + pins["runtime_rustc_commit"] + "\n" not in rust_version
            or "host: " + target + "\n" not in rust_version):
        raise RuntimeError("Pinned runtime Rust compiler identity mismatch")
    verus_metadata = json.loads((verus / "libexec/verus/version.json").read_text())["verus"]
    if (verus_metadata["version"] != pins["verus_version"]
            or verus_metadata["commit"] != pins["verus_commit"]):
        raise RuntimeError("Pinned Verus package identity mismatch")
    verus_version = command([verus / "bin/terrane-verus", "--version"], environment, STATE, True).stdout
    if pins["verus_version"] not in verus_version:
        raise RuntimeError("Pinned Verus executable version mismatch")
    with tempfile.TemporaryDirectory(prefix="fetch-", dir=STATE) as temporary:
        try:
            command([
                rust / "bin/cargo", "fetch", "--locked", "--target", target,
                "--manifest-path", source / "Cargo.toml",
            ], environment, temporary)
        finally:
            prepare_source(archive, source, root_name)
    identity = {
        "schema": 1,
        "source_root": str(source),
        "source_archive": str(archive),
        "cargo_home": str(STATE / "cargo"),
        "rust_root": str(rust),
        "verus_root": str(verus),
    }
    record = STATE / "identity.json"
    temporary_record = record.with_suffix(".json.partial")
    if record.is_symlink() or temporary_record.is_symlink():
        raise RuntimeError("An identity record path is a symbolic link")
    temporary_record.write_text(json.dumps(identity, indent=2) + "\n")
    temporary_record.replace(record)
    print(rust_version, end="")
    print(verus_version, end="")
    print("Source root: " + str(source))
    print("Identity record: " + str(record))


if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, OSError, ValueError, KeyError, tarfile.TarError, subprocess.CalledProcessError) as error:
        print("Terrane setup failed: " + str(error), file=sys.stderr)
        if isinstance(error, subprocess.CalledProcessError) and error.stderr:
            print(error.stderr, file=sys.stderr)
        sys.exit(1)
