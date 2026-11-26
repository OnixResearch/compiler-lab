#!/usr/bin/env python3
"""Minimize one pinned Lean diagnostic and replay the reduced source."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import threading
import time
from pathlib import Path


def directory_size(path: Path) -> int:
    total = 0
    for root, _, files in os.walk(path):
        for name in files:
            file = Path(root) / name
            if file.is_file():
                total += file.stat().st_size
    return total


def imports_of(text: str) -> list[str]:
    return [
        line.strip()
        for line in text.splitlines()
        if line.strip().startswith("import ")
    ]


def project_sources(project: Path) -> dict[str, str]:
    sources = {}
    for path in sorted(project.rglob("*.lean")):
        if ".lake" in path.parts:
            continue
        sources[str(path.relative_to(project))] = sha256(path)
    return sources


def expected_message(text: str, marker: str) -> str:
    index = text.find(marker)
    if index < 0:
        return ""
    before = text[:index]
    end = before.rfind("-/")
    start = before.rfind("/--", 0, max(end, 0))
    if start < 0 or end < 0:
        return ""
    return before[start + 3 : end].strip()


PASSES = [
    "module-removal",
    "delete",
    "text-subst",
    "extends",
    "import-minimization",
    "import-inlining",
]


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def run_streaming(
    command: list[str],
    cwd: Path,
    env: dict[str, str],
    timeout: int,
    reduced: Path,
) -> dict:
    timed_out = [False]
    process = subprocess.Popen(
        command,
        cwd=cwd,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        bufsize=1,
    )

    def stop() -> None:
        timed_out[0] = True
        process.kill()

    timer = threading.Timer(timeout, stop)
    timer.start()
    checks = []
    stderr_lines = []
    try:
        for line in process.stderr:
            stderr_lines.append(line)
            if ("→ Removed" in line or "→ Success" in line) and reduced.is_file():
                guard = run(
                    ["lake", "env", "lean", str(reduced)], cwd, env, timeout
                )
                checks.append(
                    {
                        "line": line.strip(),
                        "output_sha256": sha256(reduced),
                        "guard": guard,
                        "guard_exit": guard["exit"],
                    }
                )
    finally:
        timer.cancel()
        process.wait()
    stdout = process.stdout.read() if process.stdout else ""
    return {
        "command": command,
        "exit": None if timed_out[0] else process.returncode,
        "timeout": timed_out[0],
        "stdout": stdout[-4000:],
        "stderr": "".join(stderr_lines)[-4000:],
        "stdout_full": stdout,
        "stderr_full": "".join(stderr_lines),
        "candidate_checks": checks,
    }


def run(
    command: list[str],
    cwd: Path,
    env: dict[str, str],
    timeout: int,
    full: bool = False,
) -> dict:
    try:
        result = subprocess.run(
            command,
            cwd=cwd,
            env=env,
            capture_output=True,
            text=True,
            timeout=timeout,
        )
        output = {
            "command": command,
            "exit": result.returncode,
            "stdout": result.stdout[-4000:],
            "stderr": result.stderr[-4000:],
        }
        if full:
            output["stdout_full"] = result.stdout
            output["stderr_full"] = result.stderr
        return output
    except subprocess.TimeoutExpired as error:
        output = {
            "command": command,
            "exit": None,
            "timeout": True,
            "stdout": (error.stdout or "")[-4000:],
            "stderr": (error.stderr or "")[-4000:],
        }
        if full:
            output["stdout_full"] = error.stdout or ""
            output["stderr_full"] = error.stderr or ""
        return output


def main() -> int:
    root = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument(
        "--project",
        type=Path,
        default=root / "validation/lean_minimize/fixture",
    )
    parser.add_argument("--source", default="Fixture.lean")
    parser.add_argument(
        "--minimizer",
        type=Path,
        default=root / ".tools/lean-minimizer/.lake/build/bin/minimize",
    )
    parser.add_argument(
        "--lean-toolchain",
        type=Path,
        default=root / ".tools/lean4331/lean-4.33.1-darwin_aarch64",
    )
    parser.add_argument("--marker", default="#guard_msgs")
    parser.add_argument("--allow-sorry", action="store_true")
    parser.add_argument("--check-each-pass", action="store_true")
    parser.add_argument("--check-each-candidate", action="store_true")
    parser.add_argument("--timeout-ms", type=int, default=300_000)
    parser.add_argument("--max-storage-mib", type=int, default=0)
    args = parser.parse_args()
    if args.check_each_pass and args.check_each_candidate:
        parser.error("Use either --check-each-pass or --check-each-candidate")

    project = args.project.resolve()
    source = Path(args.source)
    if not source.is_absolute():
        source = project / source
    minimizer = args.minimizer.resolve()
    toolchain = args.lean_toolchain.resolve()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)

    if not source.is_file():
        print(f"The source does not exist: {source}", file=sys.stderr)
        return 1
    if not minimizer.is_file():
        print(f"The minimizer does not exist: {minimizer}", file=sys.stderr)
        return 1
    if not (toolchain / "bin/lean").is_file():
        print(f"The Lean toolchain does not exist: {toolchain}", file=sys.stderr)
        return 1
    if not (project / "lakefile.toml").is_file():
        print(f"The Lake project does not exist: {project}", file=sys.stderr)
        return 1

    original = out / "original.lean"
    reduced = out / "reduced.lean"
    shutil.copyfile(source, original)
    if reduced.exists():
        reduced.unlink()
    config = out / "config"
    config.mkdir(parents=True, exist_ok=True)
    config_files = {}
    for name in ["lakefile.toml", "lean-toolchain", "lake-manifest.json"]:
        path = project / name
        if path.is_file():
            shutil.copyfile(path, config / name)
            config_files[name] = {
                "path": f"config/{name}",
                "sha256": sha256(path),
            }

    env = os.environ.copy()
    env["PATH"] = os.pathsep.join(
        [str(toolchain / "bin"), str(minimizer.parent), env.get("PATH", "")]
    )
    timeout = max(1, args.timeout_ms // 1000)

    toolchain_pin = (project / "lean-toolchain").read_text().strip()
    toolchain_expected = toolchain_pin.rsplit(":", 1)[-1].strip().removeprefix("v")
    toolchain_probe = run(
        [str(toolchain / "bin/lean"), "--version"], project, env, timeout
    )
    toolchain_version = toolchain_probe["stdout"].strip()
    toolchain_matches = (
        toolchain_probe["exit"] == 0
        and f"version {toolchain_expected}" in toolchain_version
    )

    original_guard = run(
        ["lake", "env", "lean", str(original)], project, env, timeout
    )
    minimize_logs = []
    pass_checks = []
    if args.check_each_pass:
        current = original
        for index, pass_name in enumerate(PASSES):
            target = out / f"pass-{index:02d}-{pass_name}.lean"
            command = [
                str(minimizer),
                "--marker",
                args.marker,
                f"--only-{pass_name}",
            ]
            if not args.allow_sorry:
                command.append("--no-sorry")
            command += ["-o", str(target), str(current)]
            result = run(command, project, env, timeout, full=True)
            minimize_logs.append(result)
            guard = (
                run(["lake", "env", "lean", str(target)], project, env, timeout)
                if target.is_file()
                else None
            )
            pass_checks.append(
                {
                    "pass": pass_name,
                    "input": str(current),
                    "output": str(target),
                    "output_sha256": sha256(target) if target.is_file() else None,
                    "minimize_exit": result["exit"],
                    "guard": guard,
                    "guard_exit": guard["exit"] if guard else None,
                }
            )
            if result["exit"] != 0 or guard is None or guard["exit"] != 0:
                break
            current = target
        if current != original and current.is_file():
            shutil.copyfile(current, reduced)
        minimize = {
            "exit": 0 if pass_checks and pass_checks[-1]["minimize_exit"] == 0 else 1,
            "stdout": "",
            "stderr": "",
            "passes": pass_checks,
        }
    else:
        minimize_command = [str(minimizer), "--marker", args.marker]
        if not args.allow_sorry:
            minimize_command.append("--no-sorry")
        minimize_command += ["-o", str(reduced), str(original)]
        minimize = (
            run_streaming(minimize_command, project, env, timeout, reduced)
            if args.check_each_candidate
            else run(minimize_command, project, env, timeout, full=True)
        )
    minimize_stdout = "\n".join(
        result.get("stdout_full", "") for result in minimize_logs
    ) if minimize_logs else minimize.pop("stdout_full", "")
    minimize_stderr = "\n".join(
        result.get("stderr_full", "") for result in minimize_logs
    ) if minimize_logs else minimize.pop("stderr_full", "")
    (out / "minimize.stdout").write_text(minimize_stdout)
    (out / "minimize.stderr").write_text(minimize_stderr)
    candidate_checks = minimize.get("candidate_checks", [])
    reduced_exists = reduced.is_file()
    reduced_text = reduced.read_text() if reduced_exists else ""
    marker_present = reduced_exists and args.marker in reduced_text
    sorry_introduced = reduced_text.count("sorry") > original.read_text().count("sorry")
    proof_scope = "diagnostic_only" if args.allow_sorry else "proof_preserving"
    reduced_guard = (
        run(["lake", "env", "lean", str(reduced)], project, env, timeout)
        if reduced_exists
        else None
    )
    original_bytes = original.stat().st_size
    reduced_bytes = reduced.stat().st_size if reduced_exists else 0
    storage_bytes = directory_size(out)
    storage_budget = args.max_storage_mib * 1024 * 1024
    storage_exceeded = storage_budget > 0 and storage_bytes > storage_budget
    passed = (
        not storage_exceeded
        and toolchain_matches
        and args.marker in original.read_text()
        and original_guard["exit"] == 0
        and minimize["exit"] == 0
        and reduced_exists
        and marker_present
        and reduced_guard is not None
        and reduced_guard["exit"] == 0
        and reduced_bytes < original_bytes
        and (args.allow_sorry or not sorry_introduced)
        and (
            not args.check_each_pass
            or (
                pass_checks
                and all(check["guard_exit"] == 0 for check in pass_checks)
            )
        )
        and (
            not args.check_each_candidate
            or (
                candidate_checks
                and all(
                    check["guard_exit"] == 0 for check in candidate_checks
                )
            )
        )
    )
    report = {
        "schema": 1,
        "outcome": "pass" if passed else "fail",
        "marker": args.marker,
        "project": str(project),
        "source": str(source),
        "original": str(original),
        "reduced": str(reduced),
        "expected_message": expected_message(original.read_text(), args.marker),
        "config": config_files,
        "project_sources": project_sources(project),
        "original_imports": imports_of(original.read_text()),
        "reduced_imports": imports_of(reduced_text),
        "original_sha256": sha256(original),
        "reduced_sha256": sha256(reduced) if reduced_exists else None,
        "original_bytes": original_bytes,
        "reduced_bytes": reduced_bytes,
        "allow_sorry": args.allow_sorry,
        "check_each_pass": args.check_each_pass,
        "pass_checks": pass_checks,
        "check_each_candidate": args.check_each_candidate,
        "candidate_checks": candidate_checks,
        "proof_scope": proof_scope,
        "sorry_introduced": sorry_introduced,
        "minimizer": str(minimizer),
        "minimizer_sha256": sha256(minimizer),
        "lean_toolchain": str(toolchain),
        "lean_sha256": sha256(toolchain / "bin/lean"),
        "lake_sha256": sha256(toolchain / "bin/lake"),
        "toolchain_pin": toolchain_pin,
        "toolchain_expected": toolchain_expected,
        "toolchain_version": toolchain_version,
        "toolchain_matches": toolchain_matches,
        "toolchain_probe": toolchain_probe,
        "original_guard": original_guard,
        "minimize": minimize,
        "minimize_stdout": "minimize.stdout",
        "minimize_stderr": "minimize.stderr",
        "reduced_guard": reduced_guard,
        "marker_present": marker_present,
        "storage_bytes": storage_bytes,
        "storage_budget_bytes": storage_budget,
        "storage_exceeded": storage_exceeded,
        "detail": (
            "The reduced Lean source keeps the marker and replays the guard"
            if passed
            else "The reduced Lean source did not replay the guard"
        ),
    }
    (out / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(f"Outcome: {report['outcome']}")
    print(f"Report: {out / 'report.json'}")
    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
