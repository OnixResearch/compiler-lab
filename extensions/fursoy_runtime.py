"""Support timed Fursoy fixture checks and retained input bundles."""

import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import time

PROFILE_IDENTIFIER = re.compile(r"[A-Za-z][A-Za-z0-9_-]{0,47}\Z")


class ProfileProblem(ValueError):
    def __init__(self, outcome, detail, stage="admission"):
        super().__init__(detail)
        self.outcome = outcome
        self.stage = stage


def profile_require(condition, detail, outcome="invalid", stage="admission"):
    if not condition:
        raise ProfileProblem(outcome, detail, stage)


def profile_fields(value, expected, label, stage="admission"):
    profile_require(
        type(value) is dict and set(value) == set(expected),
        f"The {label} fields differ from the frozen profile.",
        stage=stage,
    )


def profile_integer(value, label, minimum=0, maximum=(1 << 64) - 1):
    profile_require(
        type(value) is int and minimum <= value <= maximum,
        f"The {label} integer exceeds its declared range.",
    )
    return value


def profile_identifier(value, label):
    profile_require(
        type(value) is str and PROFILE_IDENTIFIER.fullmatch(value) is not None,
        f"The {label} needs a bounded ASCII identity.",
    )
    return value


def validate_profile_limits(defaults, caps, limits=None):
    profile_require(limits is None or type(limits) is dict, "The limits must be an object.")
    profile_require(
        limits is None or set(limits) <= set(defaults),
        "The limits contain an unknown budget.",
    )
    result = {**defaults, **(limits or {})}
    minimums = {"retained_bytes": 65536, "max_files": 2}
    for name, value in result.items():
        profile_integer(value, name, minimums.get(name, 1), caps[name])
    return result


MAX_JSON = 1048576
WORKER_WRAPPER = """import json,os,resource,sys
try:
    resource.setrlimit(resource.RLIMIT_FSIZE,(int(sys.argv[1]),int(sys.argv[1])))
    os.execv(sys.argv[3],sys.argv[3:])
except (OSError,ValueError) as error:
    with open(sys.argv[2],"w") as stream:
        json.dump({"launcher_error":str(error)},stream)
    sys.exit(125)
"""


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def save(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")


def load_json_bounded(path, require_fn, maximum=MAX_JSON):
    require_fn(path.is_file(), f"The retained JSON input is absent: {path}")
    require_fn(path.stat().st_size <= maximum, f"The JSON byte budget is exhausted: {path}", "exhausted")
    return json.loads(
        path.read_text(encoding="utf-8"),
        parse_constant=lambda value: (_ for _ in ()).throw(ValueError(value)),
    )


class RetainedStorage:
    def __init__(
        self,
        root,
        limits,
        *,
        profile,
        encode_fn,
        require_fn,
        exclude_manifest_names=("bundle.json",),
        check_source_bound=False,
    ):
        self.root = root
        self.limits = limits
        self.profile = profile
        self.encode_fn = encode_fn
        self.require_fn = require_fn
        self.exclude_manifest_names = set(exclude_manifest_names)
        self.check_source_bound = check_source_bound
        self.reserve = min(MAX_JSON, limits["retained_bytes"] // 4)

    def used(self):
        return sum(path.stat().st_size for path in self.root.rglob("*") if path.is_file())

    def remaining(self, extra=()):
        paths = {
            str(path.relative_to(self.root))
            for path in self.root.rglob("*")
            if path.is_file() and path.name not in self.exclude_manifest_names
        }
        paths.update(extra)
        paths.add("report.json")
        manifest = {
            "schema": 1,
            "profile": self.profile,
            "files": [{"path": name, "sha256": "0" * 64} for name in sorted(paths)],
        }
        return self.limits["retained_bytes"] - self.used() - self.reserve - len(self.encode_fn(manifest))

    def admit_files(self, count):
        self.require_fn(
            sum(path.is_file() for path in self.root.rglob("*")) + count + 2 <= self.limits["max_files"],
            "The retained file inventory budget is exhausted.",
            "exhausted",
            "storage",
        )

    def put(self, relative, data):
        path = self.root / relative
        if not path.exists():
            self.admit_files(1)
        old = path.stat().st_size if path.exists() else 0
        self.require_fn(
            len(data) - old <= self.remaining([str(Path(relative))]),
            "The retained output budget is exhausted.",
            "exhausted",
            "storage",
        )
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return path

    def save(self, relative, value):
        return self.put(relative, self.encode_fn(value))

    def copy(self, source, relative):
        if self.check_source_bound:
            self.require_fn(
                source.stat().st_size <= self.limits["retained_bytes"],
                "The source artifact exceeds its byte bound.",
                "exhausted",
                "storage",
            )
        return self.put(relative, source.read_bytes())


def artifact_bindings(storage, paths):
    return [{"path": str(path.relative_to(storage.root)), "sha256": digest(path)} for path in paths]


def verify_artifact_bindings(root, records, byte_limit, *, fields_fn, require_fn):
    require_fn(type(records) is list and records, "The observation lacks artifact bindings.", stage="binding")
    seen, paths, total = set(), [], 0
    for item in records:
        fields_fn(item, {"path", "sha256"}, "artifact binding", "binding")
        require_fn(type(item["path"]) is str, "An artifact path is not a string.", stage="binding")
        relative = Path(item["path"])
        require_fn(
            not relative.is_absolute()
            and ".." not in relative.parts
            and relative.parts
            and item["path"] not in seen,
            "An artifact path is unsafe or repeated.",
            stage="binding",
        )
        seen.add(item["path"])
        path = root / relative
        require_fn(
            path.is_file()
            and not path.is_symlink()
            and all(not parent.is_symlink() for parent in path.parents if parent != root.parent),
            "An artifact is absent or uses a symbolic link.",
            stage="binding",
        )
        total += path.stat().st_size
        require_fn(total <= byte_limit, "The retained artifact byte budget is exhausted.", "exhausted", "binding")
        paths.append((path, item["sha256"]))
    for path, expected in paths:
        require_fn(digest(path) == expected, f"An artifact digest differs: {path.relative_to(root)}", stage="binding")


def identify_python_interpreter(selected, storage, timeout, *, require_fn):
    executable = shutil.which(selected)
    require_fn(executable is not None, f"The selected Python interpreter is absent: {selected}", "unavailable", "tools")
    path = Path(executable).resolve()
    observation = execute([str(path), "-I", "--version"], storage.root, timeout)
    storage.save("python-version.json", observation)
    require_fn(observation["status"] != "timeout", "The Python identity command reached its deadline.", "timeout", "tools")
    require_fn(observation["status"] == "success", "The Python identity command did not complete.", "unavailable", "tools")
    return {"path": str(path), "sha256": digest(path), "version": observation}


def run_bounded_worker(
    storage,
    tool,
    script_path,
    request_path,
    result_path,
    label,
    limits,
    *,
    profile,
    expected_outcome,
    result_fields,
    result_key,
    detail_noun,
    file_slots,
    require_fn,
    fields_fn,
    problem_cls,
):
    storage.admit_files(file_slots)
    remaining = (
        storage.remaining(
            [str(result_path.relative_to(storage.root)), label + "-process.json", label + "-launch-error.json"]
        )
        - 32768
    )
    require_fn(remaining >= 4096, "The interpreter output budget is exhausted.", "exhausted", "storage")
    launch_error = storage.root / (label + "-launch-error.json")
    launch_error.parent.mkdir(parents=True, exist_ok=True)
    command = [tool["path"], "-I", "-B", str(script_path), "--worker", str(request_path), str(result_path), str(remaining)]
    wrapped = [sys.executable, "-I", "-B", "-c", WORKER_WRAPPER, str(remaining), str(launch_error), *command]
    observed = execute(wrapped, storage.root, limits["timeout_seconds"])
    observed["subject_arguments"] = command
    code = observed["exit_code"]
    observed["signal"] = -code if code is not None and code < 0 else None
    if launch_error.is_file():
        observed["launcher"] = load_json_bounded(launch_error, require_fn)
    storage.save(label + "-process.json", observed)
    require_fn(
        observed["status"] != "timeout",
        f"The {detail_noun} reached its command deadline.",
        "timeout",
        "execution",
    )
    require_fn(
        "launcher" not in observed and observed["status"] != "harness_error",
        f"The {detail_noun} could not start.",
        "harness_error",
        "execution",
    )
    if not result_path.is_file():
        outcome = "exhausted" if observed["signal"] == signal.SIGXFSZ else "harness_error"
        raise problem_cls(outcome, f"The {detail_noun} did not retain its result.", "execution")
    result = load_json_bounded(result_path, require_fn, limits["retained_bytes"])
    fields_fn(result, result_fields, "interpreter result", "execution")
    require_fn(
        type(result["schema"]) is int and result["schema"] == 1 and result["profile"] == profile,
        "The interpreter result uses another profile.",
        stage="execution",
    )
    if result["outcome"] != expected_outcome:
        require_fn(
            result["outcome"] in ("invalid", "unsupported", "exhausted", "timeout", "fail", "harness_error"),
            "The interpreter result uses an unknown outcome.",
            stage="execution",
        )
        raise problem_cls(result["outcome"], result["detail"], result["stage"])
    require_fn(
        observed["status"] == "success" and observed["exit_code"] == 0,
        "A producer success field cannot override process failure.",
        "harness_error",
        "execution",
    )
    require_fn(
        result["runtime"]["executable_sha256"] == tool["sha256"],
        "The executed interpreter differs from its selected identity.",
        stage="binding",
    )
    return observed, result[result_key]


def apply_source_variants(inputs, out, expected_names, primary_file, companions, banner_template, preserve_original=False):
    document = json.loads((inputs / "variants.json").read_text())
    entries = document["variants"]
    if document["schema"] != 1 or [entry["name"] for entry in entries] != list(expected_names):
        raise ValueError("The source controls differ from the frozen inventory.")
    original_path = inputs / "upstream" / primary_file
    original = original_path.read_text()
    sources = {"original": original}
    for entry in entries:
        name = entry["name"]
        source = sources[entry.get("base", "original")]
        for edit in entry["edits"]:
            if source.count(edit["old"]) != edit["count"]:
                raise ValueError(f"The source edit does not match its target: {name}")
            source = source.replace(edit["old"], edit["new"], edit["count"])
        sources[name] = source
        directory = out / "sources" / name
        directory.mkdir(parents=True)
        for companion in companions:
            shutil.copyfile(inputs / "upstream" / companion, directory / companion)
        destination = directory / primary_file
        if name == "original" and preserve_original:
            shutil.copyfile(original_path, destination)
        elif name == "original":
            destination.write_text(source, encoding="utf-8")
        else:
            destination.write_text(banner_template.format(name=name) + source, encoding="utf-8")
    return entries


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
