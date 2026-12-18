#!/usr/bin/env python3
"""Compile explicit scalar implementations and retain domain evidence."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import signal
import stat
import subprocess
import sys
import time

SCHEMA = 1
FAULTS = ["shift", "mix", "slice", "pack", "saturate"]
KIND = "compiler-lab-determinism"
WORD_LIMIT = 1 << 64
OUTPUT_LIMIT = 1024 * 1024
SOURCE_NAMES = ("manifest.json", "corpus.json", "reference.py", "consume.py", "contracts.rs", "contracts.c", "contracts.go")
LANGUAGES = ("rust", "c", "go")


class EvidenceError(ValueError):
    """Domain evidence does not satisfy its acceptance rules."""


def require(condition, message):
    if not condition:
        raise EvidenceError(message)


def load(path):
    try:
        value = json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        raise EvidenceError(f"Cannot read {path}: {error}") from error
    require(isinstance(value, dict), "The evidence root must be an object")
    return value


def save(path, value):
    path = Path(path)
    temporary = path.with_suffix(path.suffix + ".partial")
    temporary.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")
    temporary.replace(path)


def word(value):
    return type(value) is int and 0 <= value < WORD_LIMIT


def digest(path):
    result = hashlib.sha256()
    with Path(path).open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            result.update(block)
    return result.hexdigest()


def size(root):
    total = 0
    for directory, directories, files in os.walk(root, followlinks=False):
        for name in directories + files:
            path = Path(directory) / name
            try:
                metadata = path.lstat()
            except FileNotFoundError:
                continue
            require(not stat.S_ISLNK(metadata.st_mode), "Evidence cannot contain symbolic links")
            if stat.S_ISREG(metadata.st_mode):
                total += metadata.st_size
    return total


def parse_values(stdout, count):
    require(isinstance(stdout, str) and stdout.endswith("\n"), "Output lacks its final newline")
    lines = stdout[:-1].split("\n")
    require(len(lines) == count, "Output row count differs from the ordered inputs")
    require(all(re.fullmatch(r"[0-9]{1,20}", line) for line in lines), "Output contains a malformed word")
    values = [int(line) for line in lines]
    require(all(word(value) for value in values), "Output word exceeds 64 bits")
    return values


def passed(process):
    return (isinstance(process, dict) and process.get("status") == "success"
            and process.get("exit_code") == 0)


def differences(inputs, expected, actual):
    return [{"index": index, "contract": row["contract"], "input": row["arguments"],
             "expected": wanted, "actual": found}
            for index, (row, wanted, found) in enumerate(zip(inputs, expected, actual))
            if wanted != found]


def classify(reference, probes, compilation, execution, count):
    if not passed(reference):
        return "reference_error", None
    for process in probes:
        if not passed(process):
            return process.get("status", "harness_error"), None
    if compilation is None:
        return "incomplete", None
    if not passed(compilation):
        outcome = "compiler_failure" if compilation.get("status") == "failure" else compilation.get("status")
        return outcome or "harness_error", None
    if execution is None:
        return "incomplete", None
    if not passed(execution):
        outcome = "execution_failure" if execution.get("status") == "failure" else execution.get("status")
        return outcome or "harness_error", None
    try:
        expected = parse_values(reference["stdout"], count)
        actual = parse_values(execution["stdout"], count)
    except (EvidenceError, KeyError):
        return "invalid_output", None
    return ("pass" if actual == expected else "mismatch"), actual


class Session:
    """Retain bounded native process evidence for this domain only."""

    def __init__(self, root, config):
        self.root = Path(root)
        self.config = config
        self.environment = {
            "PATH": os.environ.get("PATH", os.defpath),
            "HOME": os.environ.get("HOME", str(self.root)),
            "LANG": "C", "LC_ALL": "C", "TMPDIR": str(self.root / "tmp"),
            "GOCACHE": str(self.root / "go-cache"), "GOPATH": str(self.root / "go-path"),
            "CGO_ENABLED": "0", "GOTOOLCHAIN": "local", "GOENV": "off", "GOWORK": "off",
        }
        for name in ("RUSTUP_HOME", "CARGO_HOME", "RUSTUP_TOOLCHAIN", "DEVELOPER_DIR", "SDKROOT"):
            if name in os.environ:
                self.environment[name] = os.environ[name]
        for name in ("commands", "tmp", "go-cache", "go-path"):
            (self.root / name).mkdir()

    def resource_status(self):
        if size(self.root) > self.config["max_bytes"]:
            return "storage_limit"
        if shutil.disk_usage(self.root).free < self.config["min_free_bytes"]:
            return "storage_limit"
        return None

    def execute(self, name, command):
        started = time.monotonic()
        stdout_path = self.root / "commands" / f"{name}.stdout"
        stderr_path = self.root / "commands" / f"{name}.stderr"
        record = {"name": name, "command": [str(part) for part in command],
                  "cwd": str(self.root), "environment": self.environment,
                  "status": "harness_error", "exit_code": None,
                  "stdout_path": str(stdout_path.relative_to(self.root)),
                  "stderr_path": str(stderr_path.relative_to(self.root))}
        process = None
        status = None
        try:
            status = self.resource_status()
            with stdout_path.open("xb") as stdout, stderr_path.open("xb") as stderr:
                if status is None:
                    process = subprocess.Popen(record["command"], cwd=self.root, env=self.environment,
                                               stdin=subprocess.DEVNULL, stdout=stdout, stderr=stderr,
                                               start_new_session=True)
                    while process.poll() is None:
                        if time.monotonic() - started > self.config["timeout_ms"] / 1000:
                            status = "timeout"
                        elif stdout_path.stat().st_size > OUTPUT_LIMIT or stderr_path.stat().st_size > OUTPUT_LIMIT:
                            status = "output_limit"
                        else:
                            status = self.resource_status()
                        if status is not None:
                            break
                        time.sleep(0.025)
        except FileNotFoundError as error:
            status = "unavailable"
            record["error"] = str(error)
        except OSError as error:
            status = "storage_limit" if error.errno in (28, 122) else "harness_error"
            record["error"] = str(error)
        finally:
            if process is not None:
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                record["exit_code"] = process.wait()
        if status is None:
            status = "success" if record["exit_code"] == 0 else "failure"
        for key, path in (("stdout", stdout_path), ("stderr", stderr_path)):
            if path.exists():
                with path.open("rb") as stream:
                    raw = stream.read(OUTPUT_LIMIT + 1)
                if len(raw) > OUTPUT_LIMIT:
                    status = "output_limit"
                record[key] = raw[:OUTPUT_LIMIT].decode("utf-8", errors="replace")
            else:
                record[key] = ""
        try:
            status = self.resource_status() or status
        except OSError as error:
            status = "storage_limit"
            record["error"] = str(error)
        record["status"] = status
        record["elapsed_ms"] = int((time.monotonic() - started) * 1000)
        save(self.root / "commands" / f"{name}.json", record)
        return record


def inputs_from_corpus(corpus):
    require(type(corpus.get("schema")) is int and corpus["schema"] == SCHEMA, "Unsupported corpus schema")
    groups = corpus.get("contracts")
    require(isinstance(groups, list) and [group.get("name") for group in groups]
            == ["signed-scale", "mix64", "slice-range", "packed-fields", "saturating-counter"],
            "The corpus contract order differs")
    result = []
    for group in groups:
        for argument in ("x", "y"):
            require(isinstance(group.get(argument), list) and group[argument]
                    and all(word(item) for item in group[argument]), "The corpus contains an invalid word")
        for x in group["x"]:
            for y in group["y"]:
                result.append({"contract": group["name"], "arguments": [x, y]})
    require(len(result) <= 4096, "The domain corpus exceeds its limit")
    return result


def host_assumptions():
    system = platform.system().lower()
    arch = {"arm64": "aarch64", "aarch64": "aarch64", "x86_64": "x86_64", "amd64": "x86_64"}.get(platform.machine().lower())
    require(os.name == "posix" and system in ("linux", "darwin") and arch is not None,
            "The domain extension requires Linux or macOS on a 64-bit ARM or x86 host")
    return {"system": system, "arch": arch, "integer_width": 64,
            "c_rules": "Exact uint64_t, eight-bit bytes, unsigned wrap, explicit sign fill, masked shifts",
            "attribution": "Selected-input disagreement is not a compiler defect or a proof"}


def tool_path(requested):
    found = shutil.which(requested)
    return str(Path(found).absolute()) if found else str(Path(requested).absolute())


def target_matches(language, probes, host):
    if not all(passed(probe) for probe in probes):
        return False
    output = probes[-1]["stdout"]
    if language == "go":
        try:
            target = json.loads(output)
        except ValueError:
            return False
        return (isinstance(target, dict) and target.get("GOOS") == host["system"]
                and target.get("GOARCH") == {"aarch64": "arm64", "x86_64": "amd64"}[host["arch"]])
    if language == "rust":
        matches = re.findall(r"^host: (\S+)$", output, re.MULTILINE)
        if len(matches) != 1:
            return False
        output = matches[0]
    output = output.strip().lower()
    arches = ("aarch64", "arm64") if host["arch"] == "aarch64" else ("x86_64", "amd64")
    return any(output.startswith(arch + "-") for arch in arches) and host["system"] in output


def evidence_files(root):
    paths = [root / name for name in SOURCE_NAMES + ("inputs.json", "inputs.txt", "expected.json", "config.json")]
    paths += sorted((root / "commands").glob("*"))
    paths += [root / f"{language}.bin" for language in LANGUAGES]
    return [{"path": str(path.relative_to(root)), "sha256": digest(path), "bytes": path.stat().st_size}
            for path in paths if path.is_file()]


def run(root, config, sources=None):
    root = Path(root).absolute()
    root.mkdir(parents=True, exist_ok=False)
    sources = Path(sources) if sources is not None else Path(__file__).parent
    for name in SOURCE_NAMES:
        shutil.copyfile(sources / name, root / name)
    host = host_assumptions()
    manifest = load(root / "manifest.json")
    require(type(manifest.get("schema")) is int and manifest["schema"] == SCHEMA
            and manifest.get("kind") == "compiler-lab-determinism-manifest", "Unsupported domain manifest")
    inputs = inputs_from_corpus(load(root / "corpus.json"))
    save(root / "inputs.json", {"schema": SCHEMA, "inputs": inputs})
    (root / "inputs.txt").write_text("".join(f"{row['contract']} {row['arguments'][0]} {row['arguments'][1]}\n"
                                               for row in inputs), encoding="ascii")
    config = dict(config)
    config["compilers"] = {language: tool_path(config["compilers"][language]) for language in LANGUAGES}
    save(root / "config.json", {"schema": SCHEMA, **config})
    session = Session(root, config)
    report = {"schema": SCHEMA, "kind": KIND, "host": host, "configuration": config,
              "requested_implementations": list(LANGUAGES), "completed_implementations": 0,
              "inputs": inputs, "expected": None, "reference": None, "implementations": [],
              "outcome": "incomplete", "resource_failure": None, "files": []}

    def checkpoint():
        report["files"] = evidence_files(root)
        save(root / "report.json", report)
        resource = session.resource_status()
        if resource is not None:
            report["resource_failure"] = resource
            if report["outcome"] == "pass":
                report["outcome"] = "non_success"
            save(root / "report.json", report)

    checkpoint()
    reference_tool = session.execute("reference-version", [sys.executable, "--version"])
    reference = session.execute("reference", [sys.executable, root / "reference.py", root / "inputs.txt"])
    report["reference"] = {"tool": reference_tool, "execution": reference, "outcome": "reference_error",
                           "identity": {"requested": sys.executable, "sha256": digest(sys.executable)}}
    if not passed(reference_tool) or not passed(reference):
        report["outcome"] = "reference_error"
        checkpoint()
        return report
    try:
        expected = parse_values(reference["stdout"], len(inputs))
    except EvidenceError as error:
        report["reference"]["error"] = str(error)
        report["outcome"] = "reference_error"
        checkpoint()
        return report
    report["expected"] = expected
    report["reference"]["outcome"] = "pass"
    save(root / "expected.json", {"schema": SCHEMA, "expected": expected})
    checkpoint()
    for language in LANGUAGES:
        compiler = config["compilers"][language]
        identity = {"requested": compiler, "sha256": digest(compiler) if Path(compiler).is_file() else None}
        probes = [session.execute(f"{language}-version", [compiler, "-vV"] if language == "rust"
                                  else [compiler, "version"] if language == "go" else [compiler, "--version"])]
        if language == "c":
            probes.append(session.execute("c-target", [compiler, "-dumpmachine"]))
        elif language == "go":
            probes.append(session.execute("go-target", [compiler, "env", "-json", "GOOS", "GOARCH"]))
        assumptions = target_matches(language, probes, host)
        artifact = root / f"{language}.bin"
        compilation = execution = None
        command = {
            "rust": [compiler, "--edition=2021", "-C", "opt-level=3",
                     *[part for mode in FAULTS for part in ("--check-cfg", f"cfg(fault_{mode})")],
                     *(["--cfg", f"fault_{config['fault']}"] if config["fault"] else []),
                     root / "contracts.rs", "-o", artifact],
            "c": [compiler, "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", root / "contracts.c", "-o", artifact],
            "go": [compiler, "build", "-trimpath", "-o", artifact, root / "contracts.go"],
        }[language]
        if assumptions:
            compilation = session.execute(f"{language}-compile", command)
            if passed(compilation):
                execution = session.execute(f"{language}-execute", [artifact, root / "inputs.txt"])
        outcome, actual = classify(reference, probes, compilation, execution, len(inputs))
        if all(passed(probe) for probe in probes) and not assumptions:
            outcome = "unsupported_target"
        row = {"language": language, "source": {"rust": "contracts.rs", "c": "contracts.c", "go": "contracts.go"}[language],
               "tool": identity, "probes": probes, "assumptions_checked": assumptions,
               "compile_process": compilation, "process": execution, "outcome": outcome, "values": actual,
               "differences": differences(inputs, expected, actual) if actual is not None else [],
               "fault_control": language == "rust" and bool(config["fault"])}
        report["implementations"].append(row)
        report["completed_implementations"] += 1
        checkpoint()
    report["outcome"] = ("pass" if all(row["outcome"] == "pass" for row in report["implementations"])
                         and report["resource_failure"] is None else "non_success")
    checkpoint()
    return report


def inspect(root):
    root = Path(root)
    report = load(root / "report.json")
    require(type(report.get("schema")) is int and report["schema"] == SCHEMA and report.get("kind") == KIND,
            "Unsupported domain evidence family or schema")
    files = report.get("files")
    require(isinstance(files, list) and files, "Companion evidence identities are absent")
    names = set()
    for item in files:
        relative = Path(item["path"])
        require(not relative.is_absolute() and ".." not in relative.parts, "Artifact path escapes the evidence root")
        path = root / relative
        require(not path.is_symlink() and path.is_file() and digest(path) == item["sha256"]
                and path.stat().st_size == item["bytes"], f"Companion evidence differs: {relative}")
        require(str(relative) not in names, "Artifact identity is duplicated")
        names.add(str(relative))
    require(set(SOURCE_NAMES + ("config.json", "inputs.json", "inputs.txt")).issubset(names),
            "Source or input evidence is absent")
    inputs = inputs_from_corpus(load(root / "corpus.json"))
    require(report.get("inputs") == inputs and load(root / "inputs.json").get("inputs") == inputs,
            "Ordered input identities differ")
    input_text = "".join(f"{row['contract']} {row['arguments'][0]} {row['arguments'][1]}\n" for row in inputs)
    require((root / "inputs.txt").read_text(encoding="ascii") == input_text, "Executable input order differs")
    for name in ("manifest.json", "corpus.json", "config.json", "inputs.json"):
        value = load(root / name)
        require(type(value.get("schema")) is int and value["schema"] == SCHEMA, f"Unsupported schema: {name}")
    require(load(root / "config.json") == {"schema": SCHEMA, **report["configuration"]},
            "Replay configuration differs")

    def check_process(process):
        require(isinstance(process, dict) and isinstance(process.get("name"), str),
                "Process identity is absent")
        relative = f"commands/{process['name']}.json"
        require(relative in names and load(root / relative) == process, "Command evidence differs")
        require(isinstance(process.get("command"), list) and process["command"]
                and isinstance(process.get("environment"), dict), "Command configuration is absent")
        for key in ("stdout", "stderr"):
            relative = process.get(f"{key}_path")
            require(relative in names, "Process output evidence is absent")
            with (root / relative).open("rb") as stream:
                raw = stream.read(OUTPUT_LIMIT)
            require(raw.decode("utf-8", errors="replace") == process.get(key), "Process output differs")

    reference = report.get("reference")
    if not isinstance(reference, dict) or reference.get("outcome") != "pass":
        require(report.get("outcome") != "pass", "A failed reference cannot establish agreement")
        return "reference_error" if reference is not None else "incomplete"
    require(passed(reference.get("tool")) and passed(reference.get("execution")), "Reference process evidence is incomplete")
    check_process(reference["tool"])
    check_process(reference["execution"])
    expected = parse_values(reference["execution"]["stdout"], len(inputs))
    expected_document = load(root / "expected.json")
    require(type(expected_document.get("schema")) is int and expected_document["schema"] == SCHEMA,
            "Unsupported expected-value schema")
    require(report.get("expected") == expected and "expected.json" in names
            and load(root / "expected.json").get("expected") == expected, "Reference values differ")
    require(report.get("requested_implementations") == list(LANGUAGES), "Requested implementation identities differ")
    rows = report.get("implementations")
    require(isinstance(rows, list) and report.get("completed_implementations") == len(rows)
            and len(rows) <= len(LANGUAGES), "Implementation progress differs")
    verdicts = []
    for index, row in enumerate(rows):
        language = LANGUAGES[index]
        require(row.get("language") == language, "Implementation order differs")
        probes = row.get("probes")
        require(isinstance(probes, list) and probes, "Tool identity evidence is absent")
        outcome, actual = classify(reference["execution"], probes, row.get("compile_process"), row.get("process"), len(inputs))
        assumptions = target_matches(language, probes, report["host"])
        if all(passed(probe) for probe in probes) and not assumptions:
            outcome = "unsupported_target"
        require(row.get("assumptions_checked") == assumptions and row.get("outcome") == outcome
                and row.get("values") == actual, "Implementation verdict differs from its evidence")
        require(row.get("differences") == (differences(inputs, expected, actual) if actual is not None else []),
                "Exact disagreement evidence differs")
        if outcome in ("pass", "mismatch"):
            require(f"{language}.bin" in names, "Compiled artifact evidence is absent")
        for process in probes + [row.get("compile_process"), row.get("process")]:
            if process is not None:
                check_process(process)
        verdicts.append(outcome)
    outcome = ("incomplete" if len(rows) != len(LANGUAGES)
               else "pass" if all(value == "pass" for value in verdicts) and not report.get("resource_failure")
               else "non_success")
    require(report.get("outcome") == outcome, "Domain progress or outcome differs")
    return outcome


def repeat(bundle, out):
    inspect(bundle)
    report = load(Path(bundle) / "report.json")
    require(report.get("reference") is not None, "The saved reference configuration is absent")
    return run(out, report["configuration"], sources=bundle)


def generated(lab, out):
    """Keep generated-case evidence separate from the scalar domain verdict."""
    consumer = Path(__file__).resolve().parents[2] / "examples" / "consume.py"
    command = [str(Path(lab).absolute()), "run", "--lane", "clif", "--cases", "2", "--size", "3", "--out", str(Path(out).absolute())]
    result = subprocess.run(command, check=False, capture_output=True, text=True, timeout=300)
    evidence = Path(out)
    require(evidence.is_dir(), "The generated campaign directory is absent")
    save(evidence / "domain-consumer-command.json", {"command": command, "exit_code": result.returncode,
                                                   "stdout": result.stdout, "stderr": result.stderr})
    inspection = subprocess.run([sys.executable, str(consumer), "inspect", "campaign", str(evidence / "campaign.json")],
                                check=False, capture_output=True, text=True, timeout=30)
    save(evidence / "domain-consumer-inspection.json", {"exit_code": inspection.returncode,
                                                      "stdout": inspection.stdout, "stderr": inspection.stderr})
    require(result.returncode == 0 and inspection.returncode == 0, "The separate generated campaign did not pass")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    runner = commands.add_parser("run")
    runner.add_argument("--out", type=Path, required=True)
    runner.add_argument("--rustc", default="rustc")
    runner.add_argument("--cc", default="cc")
    runner.add_argument("--go", default="go")
    runner.add_argument("--fault", choices=FAULTS)
    runner.add_argument("--fault-shift", action="store_true")
    runner.add_argument("--timeout-ms", type=int, default=120000)
    runner.add_argument("--max-bytes", type=int, default=1024 * 1024 * 1024)
    runner.add_argument("--min-free-bytes", type=int, default=128 * 1024 * 1024)
    reader = commands.add_parser("inspect")
    reader.add_argument("bundle", type=Path)
    replay = commands.add_parser("repeat")
    replay.add_argument("bundle", type=Path)
    replay.add_argument("--out", type=Path, required=True)
    control = commands.add_parser("generated")
    control.add_argument("--lab", type=Path, required=True)
    control.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    try:
        if args.action == "run":
            require(1 <= args.timeout_ms <= 3600000 and args.max_bytes > 0 and args.min_free_bytes >= 0,
                    "Resource limits are invalid")
            fault = "shift" if args.fault_shift else args.fault
            report = run(args.out, {"compilers": {"rust": args.rustc, "c": args.cc, "go": args.go},
                                    "fault": fault, "timeout_ms": args.timeout_ms,
                                    "max_bytes": args.max_bytes, "min_free_bytes": args.min_free_bytes})
            outcome = report["outcome"]
        elif args.action == "repeat":
            outcome = repeat(args.bundle, args.out)["outcome"]
        elif args.action == "generated":
            generated(args.lab, args.out)
            outcome = "pass"
        else:
            outcome = inspect(args.bundle)
        family = "compiler-lab-generated-control" if args.action == "generated" else KIND
        print(json.dumps({"family": family, "outcome": outcome}))
        return 0 if outcome == "pass" else 1
    except (EvidenceError, OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        parser.exit(2, f"Domain evidence error: {error}\n")


if __name__ == "__main__":
    raise SystemExit(main())
