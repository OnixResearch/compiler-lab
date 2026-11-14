"""Support timed Fursoy fixture checks and retained input bundles."""

import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import time


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def save(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")


def execute(arguments, cwd, timeout):
    started = time.monotonic()
    record = {"arguments": [str(item) for item in arguments], "cwd": str(cwd)}
    try:
        process = subprocess.Popen(
            record["arguments"], cwd=cwd, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, text=True, start_new_session=True,
        )
        try:
            stdout, stderr = process.communicate(timeout=timeout)
            status = "success" if process.returncode == 0 else "error"
        except subprocess.TimeoutExpired:
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            stdout, stderr = process.communicate()
            status = "timeout"
        record.update(status=status, exit_code=process.returncode, stdout=stdout, stderr=stderr)
    except OSError as error:
        record.update(status="harness_error", exit_code=None, stdout="", stderr=str(error))
    record["elapsed_ms"] = round((time.monotonic() - started) * 1000)
    return record


def identify_tools(out, timeout):
    tools = {"python": {
        "path": sys.executable, "version": sys.version,
        "sha256": digest(Path(sys.executable).resolve()), "status": "success",
    }}
    missing = []
    for name in ("verilator", "c++", "make"):
        executable = shutil.which(name)
        if executable is None:
            missing.append(name)
            continue
        path = Path(executable).resolve()
        observation = execute([executable, "--version"], out, timeout)
        tools[name] = {"path": executable, "resolved_path": str(path), "sha256": digest(path), **observation}
    return tools, missing


def retain_inputs(source_root, out, checker_files):
    manifest = json.loads((source_root / "manifest.json").read_text())
    inputs = out / "inputs"
    inventory = []
    for item in manifest["files"]:
        source = source_root / item["path"]
        if digest(source) != item["sha256"]:
            raise ValueError(f"The pinned source digest differs: {item['path']}")
    paths = [
        (source_root / relative, relative)
        for relative in [item["path"] for item in manifest["files"]] + list(checker_files)
    ]
    paths.append((Path(__file__).resolve(), "fursoy_runtime.py"))
    for source, relative in paths:
        destination = inputs / relative
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, destination)
        inventory.append({"path": relative, "sha256": digest(destination)})
    return inputs, manifest, inventory
