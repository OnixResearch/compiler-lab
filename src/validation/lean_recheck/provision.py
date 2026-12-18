#!/usr/bin/env python3
"""Build exact producer profiles and a separate fixed official replay kernel."""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import posixpath
import shutil
import subprocess
import tarfile
import urllib.request
import zipfile

EXPORTS = {
    "leanprover/lean4:v4.29.0": ("caccfbebbc99077962b3321125b2375bb3fa22db", "98dc76e3c0a9b856c9b98726b713fb04fab16740"),
    "leanprover/lean4:v4.30.0-rc1": ("fb517af7d71065b28c256348afdf764308acc369", "714601baf118066cbf3f282361339c6d06665b2a"),
    "leanprover/lean4:v4.33.0": ("15f6055e299ad5b89345e533cc2192f4cc00f659", "d8b18978322de05a8f3dba51ef03cf5461676c17"),
    "leanprover/lean4:v4.33.1": ("15f6055e299ad5b89345e533cc2192f4cc00f659", "819816b2e0a3bf405af45ae5c7af2491d8f5bee6"),
    "leanprover/lean4:v4.34.0": ("076e8e57707e813375e8f9da8bf989799ace9680", "293d5d0c0c3f3dded4688b3ccd6a33939ac5102b"),
    "leanprover/lean4:v4.35.0": ("5a9a355dc6c5fd82b69058d433e2ae2e8dfbf8fe", "eb6cafb7290e8bd5f2937522d8d804f58f02bafc"),
}
NANODA = "8de7e0c4ed3052745a7f8725164efd9e76d84c56"
REPLAY = "leanprover/lean4:v4.33.1"


def run(*args, cwd=None, env=None):
    subprocess.run([str(value) for value in args], cwd=cwd, env=env, check=True)


def acquire(url, path, revision):
    if not (path / ".git").exists():
        run("git", "clone", "--no-checkout", url, path)
    run("git", "-C", path, "checkout", "--detach", revision)
    actual = subprocess.check_output(["git", "-C", str(path), "rev-parse", "HEAD"], text=True).strip()
    changed = subprocess.check_output(["git", "-C", str(path), "diff", "--name-only", "HEAD"], text=True)
    if actual != revision or changed.strip():
        raise SystemExit("The pinned source tree differs from its exact revision.")


def digest(data):
    return hashlib.sha256(data).hexdigest()


def file_digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def identity(path, revision):
    path = path.resolve(strict=True)
    return {"path": str(path), "sha256": file_digest(path), "source_revision": revision}


def runtime(root, revision):
    files = sorted(path for path in (root / "lib").rglob("*")
                   if path.is_file() and (".so" in path.name or path.suffix == ".dylib"))
    if not files:
        raise SystemExit("The Lean runtime libraries are absent.")
    return [identity(path, revision) for path in files]


def environment(root):
    env = dict(os.environ, PATH=str(root / "bin") + os.pathsep + os.environ.get("PATH", ""))
    env.pop("LEAN_PATH", None)
    env.pop("LEAN_TOOLCHAIN", None)
    env["LEAN_SYSROOT"] = str(root)
    return env


def authenticate_lean(root, toolchain):
    root = root.resolve(strict=True)
    version = subprocess.check_output([str(root / "bin/lean"), "--version"], text=True).strip()
    expected = toolchain.split(":v", 1)[1]
    commit = EXPORTS[toolchain][1]
    if f"version {expected}," not in version or not any(
        7 <= len(token.rstrip(",)")) <= 40 and commit.startswith(token.rstrip(",)"))
        for token in version.split()
    ):
        raise SystemExit(f"Wrong Lean version or source commit: {version}")
    return root


def authenticate_distribution(lean_root, root, support, archive_path):
    suffix = {
        ("Darwin", "arm64"): "darwin_aarch64",
        ("Darwin", "x86_64"): "darwin",
        ("Linux", "x86_64"): "linux",
        ("Linux", "aarch64"): "linux_aarch64",
    }.get((platform.system(), platform.machine()))
    if suffix is None:
        raise SystemExit("No authenticated fixed distribution supports this host.")
    name = f"lean-4.33.1-{suffix}.zip"
    release = json.loads((support / "releases.json").read_text())[name]
    archive_path = archive_path or root / name
    if not archive_path.exists():
        urllib.request.urlretrieve(release["url"], archive_path)
    if file_digest(archive_path) != release["sha256"]:
        raise SystemExit("The fixed official Lean release archive changed.")
    with zipfile.ZipFile(archive_path) as archive:
        prefix = name[:-4] + "/"

        def member_bytes(member):
            info = archive.getinfo(member)
            data = archive.read(member)
            if (info.external_attr >> 16) & 0o170000 == 0o120000:
                target = posixpath.normpath(posixpath.join(posixpath.dirname(member), data.decode()))
                if not target.startswith(prefix):
                    raise SystemExit("A release library link escapes the toolchain.")
                return member_bytes(target)
            return data

        files = [lean_root / "bin" / name for name in ["lean", "leanchecker", "lake"]]
        files.extend(path for path in (lean_root / "lib").rglob("*")
                     if path.is_file() and (".so" in path.name or path.suffix == ".dylib"))
        for path in files:
            relative = path.relative_to(lean_root).as_posix()
            if file_digest(path) != digest(member_bytes(prefix + relative)):
                raise SystemExit(f"The installed fixed tool differs from the official release: {relative}")
    return release


def install_controls(root, support):
    lock = json.loads((support / "controls.json").read_text())
    archive = urllib.request.urlopen(lock["archive_url"]).read()
    if digest(archive) != lock["archive_sha256"]:
        raise SystemExit("The published Arena archive changed.")
    destination = root / "controls"
    destination.mkdir(exist_ok=True)
    with tarfile.open(fileobj=io.BytesIO(archive), mode="r:gz") as bundle:
        for control in lock["controls"]:
            exported = bundle.extractfile(control["archive_member"]).read()
            exported += control.get("append_ndjson", "").encode()
            source = urllib.request.urlopen(control["source_url"]).read()
            if digest(exported) != control["export_sha256"] or digest(source) != control["source_sha256"]:
                raise SystemExit(f"The published control changed: {control['id']}")
            (destination / (control["id"] + ".ndjson")).write_bytes(exported)
            (destination / (control["id"] + ".lean")).write_bytes(source)
    return destination


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lean430", type=Path, help="SemantEq producer toolchain directory")
    parser.add_argument("--lean433", type=Path, help="Optional legacy Lean 4.33.0 producer directory")
    parser.add_argument("--lean4331", type=Path, required=True, help="Fixed Lean 4.33.1 replay and producer directory")
    parser.add_argument("--replay-archive", type=Path, help="Cached official Lean 4.33.1 ZIP archive")
    parser.add_argument("--lean429", type=Path, help="Sail Lean 4.29.0 producer directory")
    parser.add_argument("--lean434", type=Path, help="Optional Lean 4.34.0 producer directory")
    parser.add_argument("--lean435", type=Path, help="Optional Lean 4.35.0 producer directory")
    parser.add_argument("--root", type=Path, default=Path(".tools/lean-recheck"))
    args = parser.parse_args()
    root = args.root.resolve()
    root.mkdir(parents=True, exist_ok=True)
    support = Path(__file__).resolve().parent
    controls = install_controls(root, support)
    replay_root = authenticate_lean(args.lean4331, REPLAY)
    distribution = authenticate_distribution(replay_root, root, support, args.replay_archive)
    replay_revision, replay_commit = EXPORTS[REPLAY]
    replay_checkout = root / "fixed-official-export-source"
    acquire("https://github.com/leanprover/lean4export.git", replay_checkout, replay_revision)
    replay_source = root / "fixed-official-export-build"
    shutil.copytree(replay_checkout, replay_source, dirs_exist_ok=True,
                    ignore=shutil.ignore_patterns(".git", ".lake"))
    adapter = (support / "OfficialExport.lean").read_bytes()
    # The exporter source pin uses 4.33.0. Only the build toolchain changes to 4.33.1.
    build_file = replay_source / "lakefile.toml"
    original_build = (replay_checkout / "lakefile.toml").read_bytes()
    build_file.write_bytes(original_build + b'\n[[lean_exe]]\nname = "official_export"\nroot = "OfficialExport"\n')
    (replay_source / "OfficialExport.lean").write_bytes(adapter)
    (replay_source / "lean-toolchain").write_text(REPLAY + "\n")
    run(replay_root / "bin/lake", "build", "official_export", cwd=replay_source, env=environment(replay_root))
    official = identity(replay_source / ".lake/build/bin/official_export", replay_commit)
    nanoda = root / "nanoda"
    acquire("https://github.com/ammkrn/nanoda_lib.git", nanoda, NANODA)
    run("cargo", "build", "--release", "--locked", "--manifest-path", nanoda / "Cargo.toml", cwd=nanoda)
    target = Path(os.environ.get("CARGO_TARGET_DIR", nanoda / "target"))
    if not target.is_absolute():
        target = nanoda / target
    binary = root / "bin/nanoda_bin"
    binary.parent.mkdir(exist_ok=True)
    shutil.copy2(target / "release/nanoda_bin", binary)
    independent = identity(binary, NANODA)
    profiles = {}
    roots = [args.lean429, args.lean430, args.lean433, args.lean4331, args.lean434, args.lean435]
    for (toolchain, (revision, commit)), lean_root in zip(EXPORTS.items(), roots):
        if lean_root is None:
            continue
        lean_root = authenticate_lean(lean_root, toolchain)
        expected = toolchain.split(":v", 1)[1]
        source = root / ("export-" + expected)
        acquire("https://github.com/leanprover/lean4export.git", source, revision)
        if toolchain == REPLAY:
            build = root / "export-4.33.1-build"
            shutil.copytree(source, build, dirs_exist_ok=True,
                            ignore=shutil.ignore_patterns(".git", ".lake"))
            source = build
            (source / "lean-toolchain").write_text(REPLAY + "\n")
        run(lean_root / "bin/lake", "build", cwd=source, env=environment(lean_root))
        profiles[toolchain] = {
            "lean": identity(lean_root / "bin/lean", commit),
            "leanchecker": identity(lean_root / "bin/leanchecker", commit),
            "exporter": identity(source / ".lake/build/bin/lean4export", revision),
            "nanoda": independent,
            "official_export": official,
            "replay_lean": identity(replay_root / "bin/lean", replay_commit),
            "replay_toolchain": REPLAY,
            "replay_distribution": distribution,
            "producer_runtime": runtime(lean_root, commit),
            "replay_runtime": runtime(replay_root, replay_commit),
            "official_adapter_sha256": digest(adapter),
            "official_exporter_revision": replay_revision,
            "controls_directory": str(controls),
            "format": "3.1.0",
        }
    destination = root / "profiles.json"
    destination.write_text(json.dumps({"schema": 2, "profiles": profiles}, indent=2) + "\n")
    print(destination)


if __name__ == "__main__":
    main()
