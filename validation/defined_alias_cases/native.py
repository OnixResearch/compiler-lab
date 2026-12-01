"""Build and observe the native candidates with separate kernel objects."""

import hashlib
import re
import shutil
import subprocess
from pathlib import Path

from .emit import harness_source, kernel_source

C_FLAGS = ("-std=c11", "-O2", "-fno-lto")
RUST_FLAGS = ("--edition=2021", "-C", "opt-level=2", "-C", "lto=off", "-C", "codegen-units=1")


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def invoke(argv, *, root=None, timeout=60, stdin=None):
    def text(data):
        return (data or b"").decode("utf-8", errors="backslashreplace")

    try:
        result = subprocess.run(argv, cwd=root, input=stdin, capture_output=True, timeout=timeout)
    except subprocess.TimeoutExpired as exc:
        return dict(exit_code=None, error="timeout", stdout=text(exc.stdout), stderr=text(exc.stderr))
    except OSError as exc:
        return dict(exit_code=None, error=str(exc), stdout="", stderr="")
    return dict(exit_code=result.returncode, stdout=text(result.stdout), stderr=text(result.stderr))


def tool_identity(name, language, *, root):
    path = shutil.which(name)
    if path is None:
        return dict(status="compiler-unavailable", requested=name, reason="executable not found")
    # Do not resolve the Rustup proxy before invocation. Its name selects the tool.
    path = str(Path(path).absolute())
    queries = (("version", ["--version"]), ("target", ["-dumpmachine"])) if language == "c" else (
        ("version", ["-vV"]), ("sysroot", ["--print", "sysroot"]),
    )
    record = dict(status="available", path=path)
    for label, args in queries:
        result = invoke([path, *args], root=root, timeout=20)
        if result["exit_code"] != 0 or not result["stdout"].strip():
            return dict(status="compiler-unavailable", requested=name, query=args, result=result)
        record[label] = result["stdout"].strip()
    try:
        record["sha256"] = digest(Path(path))
        if language == "rust":
            # Record the actual compiler as well as the executable on PATH.
            record["compiler_sha256"] = digest(Path(record["sysroot"]) / "bin" / "rustc")
            match = re.search(r"^host: (\S+)$", record["version"], re.MULTILINE)
            if not match:
                raise ValueError("rustc did not report its host target")
            record["target"] = match[1]
    except (OSError, ValueError) as exc:
        return dict(status="compiler-unavailable", requested=name, reason=str(exc))
    return record


def artifact_paths(case_id, language, variant):
    base = f"{case_id}/{language}-{variant}"
    ext = "c" if language == "c" else "rs"
    return dict(kernel=f"{base}/kernel.{ext}", harness=f"{base}/harness.{ext}",
                object=f"{base}/kernel.o", binary=f"{base}/candidate")


def build_commands(paths, language, compiler):
    if language == "c":
        return [
            [compiler, *C_FLAGS, "-c", paths["kernel"], "-o", paths["object"]],
            [compiler, *C_FLAGS, paths["harness"], paths["object"], "-o", paths["binary"]],
        ]
    return [
        [compiler, *RUST_FLAGS, "--crate-name", "alias_kernel", "--crate-type", "lib", "--emit=obj",
         "-C", "panic=abort", paths["kernel"], "-o", paths["object"]],
        [compiler, *RUST_FLAGS, "--crate-name", "alias_harness", paths["harness"],
         "-C", f"link-arg={paths['object']}", "-o", paths["binary"]],
    ]


def build(root, case_id, case, language, variant, tool):
    paths = artifact_paths(case_id, language, variant)
    (root / paths["kernel"]).parent.mkdir(parents=True)
    (root / paths["kernel"]).write_text(kernel_source(case, language, stale=variant == "stale"), encoding="ascii")
    (root / paths["harness"]).write_text(harness_source(case, language, guard=variant == "guard"), encoding="ascii")
    record = dict(commands=[], results=[])
    if tool["status"] != "available":
        record["status"] = "compiler-unavailable"
    else:
        record["commands"] = build_commands(paths, language, tool["path"])
        for argv in record["commands"]:
            result = invoke(argv, root=root)
            record["results"].append(result)
            if result["exit_code"] != 0:
                break
        record["status"] = ("ready" if all(result["exit_code"] == 0 for result in record["results"])
                            and all((root / path).is_file() for path in paths.values()) else "build-failed")
    record["artifacts"] = {key: dict(path=path, sha256=digest(root / path)) for key, path in paths.items()
                           if (root / path).is_file()}
    return record


class IncompleteObservation(ValueError):
    pass


def score(stdout, expected):
    """Reject incomplete streams before scoring any return or allocation byte."""
    lines = stdout.split("\n")
    if lines[-1] != "" or len(lines) != len(expected) + 1:
        raise IncompleteObservation("expected one complete line per input row")
    rows = []
    for row, line in zip(expected, lines):
        match = re.fullmatch(rf"{row['index']} ([0-9a-f]{{16}}) ([0-9a-f]{{{len(row['bytes'])}}})", line)
        if not match:
            raise IncompleteObservation(f"invalid or out-of-order observation for row {row['index']}")
        scalar, image = match.groups()
        differences = [dict(offset=index, expected=f"{want:02x}", actual=f"{got:02x}")
                       for index, (want, got) in enumerate(zip(bytes.fromhex(row["bytes"]), bytes.fromhex(image)))
                       if want != got]
        rows.append(dict(index=row["index"], scalar=scalar, bytes=image, scalar_match=scalar == row["scalar"],
                         bytes_match=not differences, byte_differences=differences,
                         first_byte_difference=differences[0] if differences else None))
    return dict(status="match" if all(row["scalar_match"] and row["bytes_match"] for row in rows) else "mismatch",
                rows=rows)


def observe(root, case, expected, build_record):
    if build_record["status"] != "ready":
        return dict(status=build_record["status"])
    binary = root / build_record["artifacts"]["binary"]["path"]
    stdin = "".join(f"{value:016x}\n" for value in case["inputs"]).encode("ascii")
    result = invoke([str(binary)], root=root, timeout=15, stdin=stdin)
    if result["exit_code"] != 0:
        return dict(status="run-failed", process=result)
    try:
        observation = score(result["stdout"], expected)
    except IncompleteObservation as exc:
        return dict(status="incomplete", reason=str(exc), process=result)
    if result["stderr"]:
        observation["stderr"] = result["stderr"]
    return observation
