#!/usr/bin/env python3
"""Validate Cargo 1.100 shared build directories across worktrees."""

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

SCHEMA = "compiler-lab.cargo-shared-receipt/v1"
PROFILE_SCHEMA = "compiler-lab.cargo-shared-profile/v1"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def which(tool, toolchain):
    result = subprocess.run(
        ["rustup", "which", "--toolchain", toolchain, tool],
        capture_output=True,
        text=True,
        check=False,
    )
    if result.returncode != 0:
        sys.exit(f"missing {tool} for {toolchain}: {result.stderr.strip()}")
    return Path(result.stdout.strip())


def first_line(command):
    result = subprocess.run(command, capture_output=True, text=True, check=False)
    output = result.stdout.strip() or result.stderr.strip()
    return output.splitlines()[0] if output else "unknown"


def build_env(cargo_home, build_dir, target_dir, rustc, rustdoc, input_value):
    env = os.environ.copy()
    env.update(
        {
            "CARGO_HOME": str(cargo_home),
            "CARGO_BUILD_BUILD_DIR": str(build_dir),
            "CARGO_TARGET_DIR": str(target_dir),
            "RUSTC": str(rustc),
            "RUSTDOC": str(rustdoc),
            "LAB_BUILD_INPUT": str(input_value),
            "CARGO_NET_OFFLINE": "true",
            "CARGO_TERM_COLOR": "never",
            "CARGO_INCREMENTAL": "0",
        }
    )
    return env


def run_product(executable, timeout):
    result = subprocess.run(
        [str(executable)], capture_output=True, text=True, timeout=timeout, check=False
    )
    observed = int(result.stdout.strip()) if result.stdout.strip().isdigit() else None
    return result.returncode, result.stdout.strip(), observed


def build_and_run(
    cargo,
    rustc,
    rustdoc,
    cargo_home,
    root,
    build_dir,
    target_dir,
    source_value,
    feature,
    input_value,
    expected,
    label,
    out_dir,
    timeout,
    target,
    root_base,
):
    source = root / "answer" / "src" / "lib.rs"
    source.write_text(f"pub fn answer() -> u32 {{\n    {source_value}\n}}\n")
    out_dir.mkdir(parents=True, exist_ok=True)
    json_path = out_dir / f"{label}.json"
    command = [
        str(cargo),
        "build",
        "--offline",
        "--locked",
        "--profile",
        "release",
        "--target",
        target,
        "--manifest-path",
        str(root / "consumer" / "Cargo.toml"),
        "--message-format=json",
    ]
    if feature:
        command += ["--features", "extra"]
    env = build_env(cargo_home, build_dir, target_dir, rustc, rustdoc, input_value)
    try:
        result = subprocess.run(
            command,
            cwd=root,
            env=env,
            capture_output=True,
            text=True,
            timeout=timeout,
            check=False,
        )
    except subprocess.TimeoutExpired:
        sys.exit(f"timeout in {label}")
    json_path.write_text(result.stdout)
    if result.returncode != 0:
        sys.exit(f"build {label} failed: {result.stderr.strip()[-600:]}")
    executable = None
    for line in result.stdout.splitlines():
        if not line.startswith("{"):
            continue
        message = json.loads(line)
        if message.get("reason") != "compiler-artifact":
            continue
        target_info = message.get("target") or {}
        if target_info.get("name") == "shared-consumer" and message.get("executable"):
            executable = Path(message["executable"])
    if executable is None:
        sys.exit(f"build {label} has no executable")
    try:
        exit_code, stdout, observed = run_product(executable, timeout)
    except subprocess.TimeoutExpired:
        sys.exit(f"timeout in product {label}")
    open_product = root / "consumer" / "src" / "main.rs"
    entry = {
        "label": label,
        "root": str(root.relative_to(root_base)),
        "source": source_value,
        "source_sha256": digest(source),
        "consumer_sha256": digest(open_product),
        "feature": feature,
        "input": input_value,
        "expected": expected,
        "command": command,
        "exit": result.returncode,
        "cargo_json": str(json_path.relative_to(root_base)),
        "cargo_json_sha256": digest(json_path),
        "executable": str(executable.relative_to(root_base)),
        "executable_sha256": digest(executable),
        "program_exit": exit_code,
        "program_stdout": stdout,
        "observed": observed,
        "match": observed == expected,
    }
    return entry


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", default="validation/cargo_shared/receipt.json")
    parser.add_argument("--manifest", default="validation/cargo_shared/manifest.json")
    parser.add_argument("--cargo", default="")
    parser.add_argument("--rustc", default="")
    parser.add_argument("--rustdoc", default="")
    parser.add_argument("--timeout", type=float, default=120)
    args = parser.parse_args()

    root_base = Path(__file__).resolve().parent.parent.parent
    lane = Path(__file__).resolve().parent
    manifest_path = Path(args.manifest)
    if not manifest_path.is_absolute():
        manifest_path = root_base / manifest_path
    out = Path(args.out)
    if not out.is_absolute():
        out = root_base / out
    manifest = json.loads(manifest_path.read_text())
    if manifest.get("schema") != PROFILE_SCHEMA:
        sys.exit("unexpected manifest schema")

    toolchain = manifest["toolchain"]
    cargo = Path(args.cargo) if args.cargo else which("cargo", toolchain)
    rustc = Path(args.rustc) if args.rustc else which("rustc", toolchain)
    rustdoc = Path(args.rustdoc) if args.rustdoc else which("rustdoc", toolchain)
    cargo_version = first_line([str(cargo), "--version"])
    rustc_info = subprocess.run(
        [str(rustc), "-vV"], capture_output=True, text=True, check=False
    ).stdout
    rustc_version = rustc_info.splitlines()[0] if rustc_info else "unknown"
    target = ""
    for line in rustc_info.splitlines():
        if line.startswith("host:"):
            target = line.split(":", 1)[1].strip()
    if f"cargo {toolchain}" not in cargo_version:
        sys.exit(f"cargo version mismatch: {cargo_version}")
    if toolchain not in rustc_version:
        sys.exit(f"rustc version mismatch: {rustc_version}")
    if target != manifest["target"]:
        sys.exit(f"unsupported target: {target} != {manifest['target']}")

    work = root_base / "runs" / "cargo-shared" / target
    shutil.rmtree(work, ignore_errors=True)
    work.mkdir(parents=True)
    cargo_home = work / "cargo-home"
    cargo_home.mkdir()
    template = work / "template"
    shutil.copytree(lane / "fixtures", template)
    lock_env = build_env(
        cargo_home,
        work / "template-lock" / "build",
        work / "template-lock" / "target",
        rustc,
        rustdoc,
        0,
    )
    lock = subprocess.run(
        [
            str(cargo),
            "generate-lockfile",
            "--offline",
            "--manifest-path",
            str(template / "Cargo.toml"),
        ],
        cwd=template,
        env=lock_env,
        capture_output=True,
        text=True,
        timeout=args.timeout,
        check=False,
    )
    if lock.returncode != 0:
        sys.exit(f"lockfile generation failed: {lock.stderr.strip()[-600:]}")
    lock_path = template / "Cargo.lock"
    if not lock_path.is_file():
        sys.exit("lockfile generation produced no lockfile")

    shared_build = work / "shared" / "build"
    roots = {}
    for name in ("A", "B"):
        roots[name] = work / "roots" / name
        shutil.copytree(template, roots[name])

    steps_dir = work / "steps"
    steps = []
    for step in manifest["steps"]:
        steps.append(
            build_and_run(
                cargo,
                rustc,
                rustdoc,
                cargo_home,
                roots[step["root"]],
                shared_build,
                roots[step["root"]] / "target",
                step["source"],
                step["feature"],
                step["input"],
                step["expected"],
                step["label"],
                steps_dir,
                args.timeout,
                target,
                root_base,
            )
        )

    fresh = []
    for item in manifest["fresh"]:
        base = work / "fresh" / item["label"]
        root = base / "root"
        shutil.copytree(template, root)
        fresh.append(
            build_and_run(
                cargo,
                rustc,
                rustdoc,
                cargo_home,
                root,
                base / "build",
                base / "target",
                item["source"],
                item["feature"],
                item["input"],
                item["expected"],
                item["label"],
                steps_dir,
                args.timeout,
                target,
                root_base,
            )
        )

    stale_spec = manifest["stale"]
    stale_step = next(
        (entry for entry in steps if entry["label"] == stale_spec["executable_from"]),
        None,
    )
    if stale_step is None:
        sys.exit("stale control names an absent step")
    stale_executable = root_base / stale_step["executable"]
    try:
        stale_exit, stale_stdout, stale_observed = run_product(
            stale_executable, args.timeout
        )
    except subprocess.TimeoutExpired:
        sys.exit("timeout in stale control")
    stale = {
        "executable_from": stale_spec["executable_from"],
        "executable": stale_step["executable"],
        "expected": stale_spec["expected"],
        "observed": stale_observed,
        "program_exit": stale_exit,
        "program_stdout": stale_stdout,
        "rejected": stale_observed != stale_spec["expected"],
    }

    shared_build_target = work / "shared-target" / "build"
    shared_target_dir = work / "shared-target" / "target"
    shared_target = []
    for step in manifest["shared_target"]:
        shared_target.append(
            build_and_run(
                cargo,
                rustc,
                rustdoc,
                cargo_home,
                roots[step["root"]],
                shared_build_target,
                shared_target_dir,
                step["source"],
                step["feature"],
                step["input"],
                step["expected"],
                step["label"],
                steps_dir,
                args.timeout,
                target,
                root_base,
            )
        )

    fixtures = {}
    for path in sorted((lane / "fixtures").rglob("*")):
        if path.is_file():
            fixtures[str(path.relative_to(lane / "fixtures"))] = digest(path)

    summary = {
        "steps": len(steps),
        "steps_matching": sum(1 for entry in steps if entry["match"]),
        "fresh": len(fresh),
        "fresh_matching": sum(1 for entry in fresh if entry["match"]),
        "shared_target": len(shared_target),
        "shared_target_matching": sum(1 for entry in shared_target if entry["match"]),
        "stale_rejected": stale["rejected"],
    }
    summary["status"] = (
        "pass"
        if (
            summary["steps_matching"] == summary["steps"]
            and summary["fresh_matching"] == summary["fresh"]
            and summary["shared_target_matching"] == summary["shared_target"]
            and summary["stale_rejected"]
        )
        else "fail"
    )

    receipt = {
        "schema": SCHEMA,
        "toolchain": {
            "cargo": str(cargo),
            "cargo_version": cargo_version,
            "rustc": str(rustc),
            "rustc_version": rustc_version,
            "rustdoc": str(rustdoc),
            "target": target,
        },
        "fixture": {
            "path": str((lane / "fixtures").relative_to(root_base)),
            "files": fixtures,
            "manifest": str(manifest_path.relative_to(root_base)),
            "manifest_sha256": digest(manifest_path),
            "lock_sha256": digest(lock_path),
        },
        "directories": {
            "work": str(work.relative_to(root_base)),
            "shared_build": str(shared_build.relative_to(root_base)),
            "cargo_home": str(cargo_home.relative_to(root_base)),
            "roots": {
                name: str(path.relative_to(root_base)) for name, path in roots.items()
            },
            "fresh": str((work / "fresh").relative_to(root_base)),
            "shared_target": str((work / "shared-target").relative_to(root_base)),
        },
        "summary": summary,
        "steps": steps,
        "fresh": fresh,
        "stale_control": stale,
        "shared_target": shared_target,
        "limits": manifest["limits"],
    }
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(
        f"Cargo shared: {summary['steps_matching']}/{summary['steps']} steps, "
        f"{summary['fresh_matching']}/{summary['fresh']} fresh, "
        f"stale rejected={summary['stale_rejected']}, status={summary['status']}"
    )
    print(f"wrote {out}")
    if summary["status"] != "pass":
        sys.exit(1)


if __name__ == "__main__":
    main()
