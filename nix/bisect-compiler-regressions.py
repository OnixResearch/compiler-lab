#!/usr/bin/env python3
"""Bisect a trusted, local C/C++ integer-output test. See --help for the manifest."""

import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import platform
import re
import selectors
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import time


MANIFEST_HELP = """Manifest (JSON, schema 1):
  schema: 1
  family: compiler family label
  phase: "runtime-stdout"
  target: exact driver -dumpmachine result
  target_flags: driver arguments for both -dumpmachine and compilation
  compile_flags: compiler arguments (no source or output operands)
  run_args: test arguments
  source: {path, sha256}, one standalone .c, .cc, .cpp or .cxx file
  stdin: null or {path, sha256}
  reference: {path, sha256}, an independently selected, known-good driver
  expected_stdout: exact ASCII integer output, with whitespace as in the test
  bad_stdout: exact ASCII integer output with a different integer vector
  order: "release" or "commit"
  entries: ordered list from proposed good to proposed bad
    release: [{id, executable: {path, sha256}}, ...]
    commit: [{id}, ...] (full local object IDs, each a parent of the next)
  build: required only for commit order
    {repository, driver: {path, sha256}, inputs: [tracked paths], flags: [...],
     units: [C/C++ translation units selected from inputs]}
    A pinned local C/C++ driver builds the selected units in one invocation.
    No checkout, repository build script, or automatic installation runs.
  limits: {repetitions, trials, seconds, build_seconds, compile_seconds,
           run_seconds, output_bytes}
    Trials include the reference. Each repetition uses a new directory.
    The build limit covers source extraction and bootstrap compilation together.
    Compile and run limits apply per process. The wall limit covers the search.
    The output limit applies to combined stdout and stderr per process.
    Git build inputs have separate 16 MiB per file and 64 MiB total limits.
  path: optional local tool search path (default /usr/bin:/bin)

Paths are absolute or relative to the manifest. Review every program, tool,
and argument before use. This command is not a sandbox. Use local, immutable
managed toolchains. Driver hashes do not pin their external dependencies.

To reuse a local packet, select its reviewed standalone source and input bytes.
Copy their digests and the exact target, flags, arguments, reference, and phase.
Supply an independent integer result and the exact selected bad output. Pin
both endpoint drivers and supply their order. Do not invoke packet scripts or
reuse packet binaries. Reject the packet if any part of the contract differs.

The search first narrows the bracket, then uses remaining trials to look for
contradictions elsewhere. A transition assumes monotonicity for untested
entries. A release result does not locate a commit. Exit status: 0 transition,
1 other search result, 2 invalid input or local ancestry.
"""


class Invalid(ValueError):
    """Invalid manifest or local ancestry."""


def require(condition, message):
    if not condition:
        raise Invalid(message)


def fields(obj, required, optional=()):
    require(isinstance(obj, dict), "expected a JSON object")
    missing = set(required) - obj.keys()
    unknown = obj.keys() - set(required) - set(optional)
    require(not missing and not unknown,
            f"missing fields: {sorted(missing)}; unknown fields: {sorted(unknown)}")


def text(value):
    require(isinstance(value, str) and value and "\0" not in value,
            "expected nonempty text without NUL")
    return value


def arguments(value):
    require(isinstance(value, list) and all(isinstance(arg, str) and "\0" not in arg
                                            for arg in value), "expected an argument list")
    return value


def digest(data):
    return hashlib.sha256(data).hexdigest()


def file_digest(path):
    require(path.is_file(), f"not a regular file: {path}")
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def frozen_path(base, spec):
    fields(spec, ("path", "sha256"))
    require(re.fullmatch(r"[0-9a-f]{64}", text(spec["sha256"])), "invalid SHA-256")
    return {"path": str((base / text(spec["path"])).absolute()), "sha256": spec["sha256"]}


def frozen_bytes(spec):
    path = Path(spec["path"])
    require(path.is_file(), f"not a regular file: {path}")
    with path.open("rb") as stream:
        data = stream.read(16 * 1024 * 1024 + 1)
    require(len(data) <= 16 * 1024 * 1024, f"input exceeds 16 MiB: {path}")
    require(digest(data) == spec["sha256"], f"digest mismatch: {path}")
    return data


def integer_vector(value):
    require(re.fullmatch(r"[ \t\r\n]*[+-]?[0-9]{1,128}"
                         r"(?:[ \t\r\n]+[+-]?[0-9]{1,128})*[ \t\r\n]*", text(value)),
            "stdout contract must be an ASCII integer vector")
    return tuple(int(word) for word in value.split())


def tracked_path(value):
    path = PurePosixPath(text(value))
    require(not path.is_absolute() and str(path) == value and all(
        part not in (".", "..", ".git") and not part.startswith("-") and
        all(ord(c) >= 32 and ord(c) != 127 for c in part) for part in path.parts
    ) and path.parts, f"invalid build input path: {value!r}")
    return value


C_SUFFIXES = {".c", ".cc", ".cpp", ".cxx"}


def load_manifest(path):
    data = json.loads(path.read_bytes())
    fields(data, ("schema", "family", "phase", "target", "target_flags", "compile_flags",
                  "run_args", "source", "stdin", "reference", "expected_stdout", "bad_stdout",
                  "order", "entries", "limits"), ("build", "path"))
    require(type(data["schema"]) is int and data["schema"] == 1, "expected manifest schema 1")
    require(data["phase"] == "runtime-stdout", "only runtime-stdout is supported")
    text(data["family"])
    text(data["target"])
    for key in ("target_flags", "compile_flags", "run_args"):
        arguments(data[key])
    require(integer_vector(data["expected_stdout"]) != integer_vector(data["bad_stdout"]),
            "the selected bad vector must differ from the expected vector")
    base = path.absolute().parent
    for key in ("source", "reference"):
        data[key] = frozen_path(base, data[key])
    require(Path(data["source"]["path"]).suffix in C_SUFFIXES, "expected standalone C/C++ source")
    if data["stdin"] is not None:
        data["stdin"] = frozen_path(base, data["stdin"])
    data["path"] = text(data.get("path", "/usr/bin:/bin"))
    require(all(Path(part).is_absolute() for part in data["path"].split(os.pathsep)),
            "all tool search directories must be absolute")
    order = data["order"]
    require(order in ("release", "commit"), "expected release or commit order")
    require(isinstance(data["entries"], list) and len(data["entries"]) >= 2,
            "at least two ordered entries are necessary")
    seen = set()
    for entry in data["entries"]:
        fields(entry, ("id", "executable") if order == "release" else ("id",))
        name = text(entry["id"])
        require(name not in seen, f"duplicate entry: {name}")
        seen.add(name)
        if order == "release":
            entry["executable"] = frozen_path(base, entry["executable"])
        else:
            require(re.fullmatch(r"(?:[0-9a-f]{40}|[0-9a-f]{64})", name), "expected a full commit ID")
    require(("build" in data) == (order == "commit"), "commit order requires a build recipe")
    if order == "commit":
        build = data["build"]
        fields(build, ("repository", "driver", "inputs", "flags", "units"))
        build["repository"] = str((base / text(build["repository"])).resolve())
        build["driver"] = frozen_path(base, build["driver"])
        arguments(build["flags"])
        for key in ("inputs", "units"):
            paths = [tracked_path(value) for value in arguments(build[key])]
            require(paths and len(set(paths)) == len(paths), f"expected distinct build {key}")
        require(set(build["units"]) <= set(build["inputs"]) and
                all(PurePosixPath(unit).suffix in C_SUFFIXES for unit in build["units"]),
                "build units must be C/C++ files in the declared inputs")
    limits = data["limits"]
    fields(limits, ("repetitions", "trials", "seconds", "build_seconds", "compile_seconds",
                    "run_seconds", "output_bytes"))
    for key, minimum, maximum in (("repetitions", 2, 100), ("trials", 1, 10000),
                                  ("output_bytes", 1, 16 * 1024 * 1024)):
        require(type(limits[key]) is int and minimum <= limits[key] <= maximum,
                f"{key} must be an integer from {minimum} to {maximum}")
    for key in ("seconds", "build_seconds", "compile_seconds", "run_seconds"):
        value = limits[key]
        require(type(value) in (int, float) and 0 < value <= 86400, f"invalid {key} limit")
    return data


def stream_text(data):
    # Preserve non-UTF-8 bytes with a reversible JSON representation.
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        return {"hex": data.hex()}


class Search:
    def __init__(self, contract):
        self.contract = contract
        self.limits = contract["limits"]
        self.deadline = time.monotonic() + self.limits["seconds"]
        self.program = frozen_bytes(contract["source"])
        self.stdin = frozen_bytes(contract["stdin"]) if contract["stdin"] else b""
        self.env = {"PATH": contract["path"], "LANG": "C", "LC_ALL": "C", "TZ": "UTC",
                    "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull,
                    "GIT_NO_REPLACE_OBJECTS": "1", "GIT_NO_LAZY_FETCH": "1",
                    "GIT_ALLOW_PROTOCOL": "", "GIT_OPTIONAL_LOCKS": "0"}
        self.entries = [{"id": entry["id"], "status": "skipped", "reason": "not selected"}
                        for entry in contract["entries"]]
        self.report = {"schema": 1, "contract": contract, "environment": self.env,
                       "host": {"os": platform.system(), "machine": platform.machine()},
                       "entries": self.entries, "trials_used": 0, "bounds": None,
                       "unclassified_between_bounds": [], "monotonicity": "not checked"}

    def process(self, argv, work, limit_key, steps, phase, stdin=None, cap=None, phase_deadline=None):
        evidence = {"phase": phase, "argv": [str(arg) for arg in argv], "cwd": str(work)}
        steps.append(evidence)
        now = time.monotonic()
        deadline = min(self.deadline, now + self.limits[limit_key],
                       phase_deadline if phase_deadline is not None else self.deadline)
        expired = "limit" if deadline == self.deadline else "timeout"
        if deadline <= now:
            evidence["status"] = expired
            return expired, b""
        env = {**self.env, "HOME": str(work / "home"), "TMPDIR": str(work / "tmp")}
        output = [bytearray(), bytearray()]
        remaining = self.limits["output_bytes"] if cap is None else cap
        status = "ok"
        try:
            child = subprocess.Popen(evidence["argv"], cwd=work, env=env,
                                     stdin=stdin if stdin is not None else subprocess.DEVNULL,
                                     stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                     start_new_session=True)
        except OSError as error:
            evidence.update(status="unavailable", error=str(error))
            return "unavailable", b""
        with child.stdout, child.stderr, selectors.DefaultSelector() as selector:
            try:
                selector.register(child.stdout, selectors.EVENT_READ, 0)
                selector.register(child.stderr, selectors.EVENT_READ, 1)
                while selector.get_map():
                    left = deadline - time.monotonic()
                    if left <= 0:
                        raise subprocess.TimeoutExpired(argv, 0)
                    for key, _ in selector.select(left):
                        block = os.read(key.fd, min(65536, remaining + 1))
                        if not block:
                            selector.unregister(key.fileobj)
                            continue
                        output[key.data].extend(block[:remaining])
                        remaining -= len(block)
                        if remaining < 0:
                            status = "output_limit"
                            break
                    if status != "ok":
                        break
                if status == "ok":
                    child.wait(timeout=max(0, deadline - time.monotonic()))
                    if child.returncode:
                        status = "nonzero"
            except subprocess.TimeoutExpired:
                status = expired
            finally:
                try:
                    os.killpg(child.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                child.wait()
        evidence.update(status=status, returncode=child.returncode,
                        stdout=stream_text(bytes(output[0])), stderr=stream_text(bytes(output[1])))
        if cap is not None and status == "ok":
            # The selected tree pins the Git blob bytes. Keep their digest in the report.
            evidence.pop("stdout")
            evidence["stdout_sha256"] = digest(output[0])
        return status, bytes(output[0])

    @staticmethod
    def prepare(work):
        (work / "home").mkdir()
        (work / "tmp").mkdir()

    def git(self, args, work, steps, cap=None, phase_deadline=None):
        return self.process([self.git_tool, "--no-replace-objects", "-C",
                             self.contract["build"]["repository"], *args], work,
                            "build_seconds", steps, "git", cap=cap, phase_deadline=phase_deadline)

    def ancestry(self):
        evidence = []
        self.report["ancestry"] = {"steps": evidence, "commits": []}
        git = shutil.which("git", path=self.env["PATH"])
        require(git, "local Git is unavailable")
        self.git_tool = Path(git).resolve()
        self.report["ancestry"]["tool"] = {"path": str(self.git_tool), "sha256": file_digest(self.git_tool)}
        with tempfile.TemporaryDirectory(prefix="compiler-bisect-git-") as directory:
            work = Path(directory)
            self.prepare(work)
            status, _ = self.git(["--version"], work, evidence)
            require(status == "ok", f"cannot identify local Git: {status}")
            previous = None
            for entry in self.entries:
                commit = entry["id"]
                status, kind = self.git(["cat-file", "-t", commit], work, evidence)
                require(status == "ok" and kind == b"commit\n", f"not a local commit: {commit} ({status})")
                status, raw = self.git(["cat-file", "commit", commit], work, evidence)
                require(status == "ok", f"cannot read local commit: {commit} ({status})")
                parents = [line[7:].decode("ascii") for line in raw.split(b"\n\n", 1)[0].split(b"\n")
                           if line.startswith(b"parent ")]
                self.report["ancestry"]["commits"].append({"id": commit, "parents": parents})
                require(previous is None or previous in parents,
                        f"{previous} is not a direct parent of {commit}")
                previous = commit

    @staticmethod
    def tool_identity(spec, trial, key):
        path = Path(spec["path"])
        try:
            observed = {"path": str(path), "resolved_path": str(path.resolve()),
                        "sha256": file_digest(path)}
        except (OSError, Invalid) as error:
            trial[key] = {"path": str(path), "error": str(error)}
            return "unavailable", None
        trial[key] = observed
        if observed["sha256"] != spec["sha256"]:
            return "identity_mismatch", None
        if not os.access(path, os.X_OK):
            return "unavailable", None
        return "ok", path

    @staticmethod
    def artifact(path):
        try:
            mode = path.lstat().st_mode
            if stat.S_ISREG(mode) and os.access(path, os.X_OK):
                return file_digest(path)
        except (OSError, Invalid):
            pass
        return None

    def build(self, commit, work, trial):
        deadline = time.monotonic() + self.limits["build_seconds"]
        recipe = self.contract["build"]
        steps = trial["steps"]
        status, driver = self.tool_identity(recipe["driver"], trial, "bootstrap")
        if status != "ok":
            return status, None
        status, version = self.process([driver, "--version"], work, "build_seconds", steps,
                                       "bootstrap_version", phase_deadline=deadline)
        if status != "ok" or not version.strip():
            return ("incompatible" if status in ("ok", "nonzero") else status), None
        status, tree = self.git(["--literal-pathspecs", "ls-tree", "-rz", "--full-tree", commit,
                                 "--", *recipe["inputs"]], work, steps, phase_deadline=deadline)
        if status != "ok":
            return status, None
        files = {}
        for record in tree.split(b"\0")[:-1]:
            metadata, name = record.split(b"\t", 1)
            mode, kind, blob = metadata.split()
            if kind == b"blob" and mode in (b"100644", b"100755"):
                files[name.decode("utf-8")] = blob.decode("ascii")
        sources = work / "build-src"
        sources.mkdir()
        trial["build_inputs"] = []
        remaining = 64 * 1024 * 1024
        for name in recipe["inputs"]:
            if name not in files:
                trial["missing_build_input"] = name
                return "incompatible", None
            status, raw = self.git(["cat-file", "blob", files[name]], work, steps,
                                   cap=min(16 * 1024 * 1024, remaining), phase_deadline=deadline)
            if status != "ok":
                return status, None
            remaining -= len(raw)
            dest = sources / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(raw)
            trial["build_inputs"].append({"path": name, "blob": files[name], "sha256": digest(raw)})
        binary = work / "compiler"
        status, _ = self.process([driver, *recipe["flags"],
                                  *[str(Path("build-src") / unit) for unit in recipe["units"]],
                                  "-o", "compiler"], work, "build_seconds", steps, "build",
                                 phase_deadline=deadline)
        if status != "ok":
            return ("incompatible" if status == "nonzero" else status), None
        sha = self.artifact(binary)
        if sha is None:
            return "missing_artifact", None
        if time.monotonic() >= deadline:
            return "timeout" if time.monotonic() < self.deadline else "limit", None
        return "ok", {"path": str(binary), "sha256": sha}

    def execute(self, entry, work, trial):
        spec = entry.get("executable")
        if spec is None:
            status, spec = self.build(entry["id"], work, trial)
            if status != "ok":
                return status
        status, driver = self.tool_identity(spec, trial, "compiler")
        if status != "ok":
            return status
        result = self.test(driver, work, trial)
        status, _ = self.tool_identity(spec, trial, "compiler_after")
        if status != "ok" or trial["compiler_after"]["resolved_path"] != trial["compiler"]["resolved_path"]:
            return "identity_mismatch"
        return result

    def test(self, driver, work, trial):
        contract = self.contract
        steps = trial["steps"]
        status, version = self.process([driver, "--version"], work, "compile_seconds", steps, "version")
        if status != "ok" or not version.strip():
            return "incompatible" if status in ("ok", "nonzero") else status
        trial["version"] = stream_text(version)
        flags = [*contract["target_flags"], *contract["compile_flags"]]
        status, target = self.process([driver, *flags, "-dumpmachine"], work,
                                      "compile_seconds", steps, "target")
        if status != "ok":
            return "incompatible" if status == "nonzero" else status
        if target.rstrip(b"\r\n") != contract["target"].encode():
            trial["reason"] = "compiler target differs from the frozen target"
            trial["expected_target"] = contract["target"]
            return "incompatible"
        source = Path(contract["source"]["path"]).name
        (work / source).write_bytes(self.program)
        status, _ = self.process([driver, *flags, "./" + source, "-o", "test"],
                                 work, "compile_seconds", steps, "compile")
        if status != "ok":
            return "incompatible" if status == "nonzero" else status
        binary = work / "test"
        trial["test_sha256"] = self.artifact(binary)
        if trial["test_sha256"] is None:
            return "missing_artifact"
        # Create stdin after compilation and refuse an unexpected pre-existing path.
        with (work / "stdin").open("x+b") as stream:
            stream.write(self.stdin)
            stream.seek(0)
            status, stdout = self.process([binary, *contract["run_args"]], work, "run_seconds",
                                          steps, "run", stdin=stream)
        if status == "nonzero":
            return "runtime_failure"
        if status != "ok":
            return status
        if stdout == contract["expected_stdout"].encode("ascii"):
            return "good"
        if stdout == contract["bad_stdout"].encode("ascii"):
            return "bad"
        return "predicate_mismatch"

    def measure(self, entry, evidence):
        count = self.limits["repetitions"]
        if self.report["trials_used"] + count > self.limits["trials"] or time.monotonic() >= self.deadline:
            evidence.update(status="skipped", reason="trial or wall-time limit")
            return
        evidence["trials"] = trials = []
        for _ in range(count):
            if time.monotonic() >= self.deadline:
                break
            self.report["trials_used"] += 1
            trial = {"steps": []}
            trials.append(trial)
            with tempfile.TemporaryDirectory(prefix="compiler-bisect-") as directory:
                work = Path(directory)
                self.prepare(work)
                try:
                    trial["status"] = self.execute(entry, work, trial)
                    if time.monotonic() >= self.deadline:
                        trial["status"] = "limit"
                except (OSError, Invalid) as error:
                    trial.update(status="unavailable", error=str(error))
        statuses = {trial["status"] for trial in trials}
        versions = {json.dumps(trial.get("version")) for trial in trials}
        paths = {trial.get("compiler", {}).get("resolved_path") for trial in trials}
        installed_path_changed = "executable" in entry and len(paths - {None}) > 1
        # Compare actual wrong stdout as well as classes when no run matches the contract.
        wrong_outputs = {json.dumps(trial["steps"][-1]["stdout"]) for trial in trials
                         if trial["status"] == "predicate_mismatch"}
        if len(trials) < count or "limit" in statuses:
            status = "limit"
        elif "identity_mismatch" in statuses or installed_path_changed:
            status = "identity_mismatch"
        elif len(statuses) > 1 or len(versions) > 1 or len(wrong_outputs) > 1:
            status = "unstable"
        else:
            status = statuses.pop()
        reasons = {"unstable": "fresh repetitions disagree", "limit": "wall-time limit"}
        evidence.update(status=status, reason=reasons.get(status, trials[0].get("reason", status)
                                                         if trials else status))

    def run(self):
        if self.contract["order"] == "commit":
            try:
                self.ancestry()
            except (Invalid, OSError) as error:
                self.report.update(status="invalid_ancestry", reason=str(error))
                return 2
        reference = {"id": "reference"}
        self.report["reference"] = reference
        self.measure({"executable": self.contract["reference"]}, reference)
        if reference["status"] != "good":
            self.report.update(status="invalid_reference", reason="reference did not verify as good")
            return 1
        self.check_entry(0)
        self.check_entry(len(self.entries) - 1)
        if self.entries[0]["status"] != "good" or self.entries[-1]["status"] != "bad":
            self.report.update(status="invalid_bracket", reason="endpoints did not verify as good then bad")
            return 1

        pending = set(range(1, len(self.entries) - 1))
        while True:
            good = max(i for i, entry in enumerate(self.entries) if entry["status"] == "good")
            bad = next(i for i, entry in enumerate(self.entries) if entry["status"] == "bad")
            if bad < good:
                self.report.update(status="nonmonotonic", monotonicity="contradicted",
                                   contradiction={"earlier_bad": self.entries[bad]["id"],
                                                  "later_good": self.entries[good]["id"]})
                for index in pending:
                    self.entries[index]["reason"] = "search stopped after contradictory evidence"
                return 1
            if not pending:
                break
            if self.report["trials_used"] + self.limits["repetitions"] > self.limits["trials"] or (
                time.monotonic() >= self.deadline
            ):
                self.report["stop_reason"] = "trial or wall-time limit"
                for index in pending:
                    self.entries[index]["reason"] = self.report["stop_reason"]
                break
            midpoint = (good + bad) // 2
            index = min(pending, key=lambda i: (not good < i < bad, abs(i - midpoint), i))
            pending.remove(index)
            self.check_entry(index)

        self.report.update(bounds={"last_good": self.entries[good]["id"], "first_bad": self.entries[bad]["id"]},
                           unclassified_between_bounds=[{"id": entry["id"], "status": entry["status"],
                                                         "reason": entry["reason"]}
                                                        for entry in self.entries[good + 1:bad]],
                           monotonicity=("verified on supplied order" if all(
                               entry["status"] in ("good", "bad") for entry in self.entries
                           ) else "assumed for unclassified entries"))
        self.report["status"] = "transition" if good + 1 == bad else "interval"
        return 0 if good + 1 == bad else 1

    def check_entry(self, index):
        self.measure(self.contract["entries"][index], self.entries[index])


def main():
    parser = argparse.ArgumentParser(description=__doc__, epilog=MANIFEST_HELP,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--trust-local-test", action="store_true",
                        help="confirm that the test, tools and flags are trusted local inputs")
    args = parser.parse_args()
    if not args.trust_local_test:
        parser.error("--trust-local-test is required")
    try:
        search = Search(load_manifest(args.manifest))
    except (OSError, ValueError) as error:
        parser.error(str(error))
    result = search.run()
    print(json.dumps(search.report, indent=2))
    return result


if __name__ == "__main__":
    sys.exit(main())
