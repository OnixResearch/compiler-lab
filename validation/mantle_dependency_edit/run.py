#!/usr/bin/env python3
"""Check a single local dependency edit with two explicitly selected Mantle producers."""

import argparse
import json
import os
from pathlib import Path
import platform
import re
import shlex
import shutil
import signal
import subprocess
import sys
import tarfile

from admit import digest, load, require

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
PINS = ROOT / "src/validation/build_system/mantle-pins.json"
DRIVER = ROOT / "nix/build-system-mantle.py"
TARGET = "x86_64-unknown-linux-gnu"
BINARY = "mantle-dependency-edit"
REPORTS = ("doctor-report", "build-plan-report", "build-json-report")
TOOLS = ("mantle", "nickel", "python", "shell", "busybox", "coreutils", "git", "tar",
         "linker", "ld", "bwrap", "fusermount3", "nix", "nix-store", "driver")
EDIT = "value/src/lib.rs"
BEFORE, AFTER = b"    41\n", b"    42\n"


class Stop(Exception):
    def __init__(self, status, detail):
        super().__init__(detail)
        self.status = status


def dump(path, obj):
    path.write_text(json.dumps(obj, sort_keys=True, indent=2) + "\n")


def inventory(root):
    result = {}
    for path in sorted(root.rglob("*")):
        require(not path.is_symlink(), f"Unexpected evidence symlink: {path}")
        if path.is_file():
            result[path.relative_to(root).as_posix()] = {
                "sha256": digest(path), "mode": path.stat().st_mode & 0o777}
    return result


def edit_workspace(workspace):
    before = inventory(workspace)
    path = workspace / EDIT
    old = path.read_bytes()
    require(old.count(BEFORE) == 1 and AFTER not in old, "Dependency edit preimage differs")
    path.write_bytes(old.replace(BEFORE, AFTER))
    after = inventory(workspace)
    require(before.keys() == after.keys() and [k for k in before if before[k] != after[k]] == [EDIT],
            "The edit must change only the local dependency source")
    return {"file": EDIT, "from": "41", "to": "42", "before": before, "after": after}


def ncl(value):
    require("%{" not in str(value), "Nickel string contains interpolation")
    return json.dumps(str(value), ensure_ascii=False)


def store_root(path):
    parts = Path(path).parts
    require(len(parts) >= 4 and parts[:3] == ("/", "nix", "store") and
            re.fullmatch(r"[a-z0-9]{32}-.+", parts[3]), f"Not a Nix store path: {path}")
    return Path(*parts[:4])


def path_at(value):
    p = Path(value)
    require(p.is_absolute(), f"Setup path is not absolute: {p}")
    if not p.exists():
        raise Stop("unavailable", f"Setup path is absent: {p}")
    return p


def expected_hash(path, expected):
    require(re.fullmatch(r"[0-9a-f]{64}", expected) and digest(path) == expected,
            f"SHA-256 differs: {path}")


def report_file(kind, suffix):
    return f"schemas/machine-contracts/{kind}.{suffix}"


class Commands:
    def __init__(self, timeout):
        self.timeout = timeout

    def run(self, directory, name, argv, env=None, cwd=None, failure="tool_failure", check=True):
        argv = list(map(str, argv))
        env = dict(env or {"LC_ALL": "C", "TZ": "UTC"})
        cwd = directory if cwd is None else cwd
        stdout, stderr = (directory / f"{name}.{ext}" for ext in ("stdout", "stderr"))
        record = {"argv": argv, "cwd": str(cwd), "env": env}
        try:
            with stdout.open("xb") as out, stderr.open("xb") as err:
                with subprocess.Popen(argv, cwd=cwd, env=env, stdout=out, stderr=err,
                                      start_new_session=True) as proc:
                    try:
                        record["exit"] = proc.wait(timeout=self.timeout)
                    except (subprocess.TimeoutExpired, KeyboardInterrupt) as exc:
                        try:
                            os.killpg(proc.pid, signal.SIGKILL)
                        except ProcessLookupError:
                            pass
                        proc.wait()
                        if isinstance(exc, KeyboardInterrupt):
                            raise
                        record["error"] = "timeout"
        except OSError as exc:
            record["error"] = str(exc)
        finally:
            dump(directory / f"{name}.command.json", record)
        if "error" in record or (check and record["exit"] != 0):
            status = "tool_timeout" if record.get("error") == "timeout" else failure
            raise Stop(status, f"{directory.name}/{name}: {record.get('error', record.get('exit'))}")
        return record["exit"], stdout


class Setup:
    def __init__(self, role, receipt, sha256, evidence, commands):
        self.role = role
        if not receipt.is_file():
            raise Stop("unavailable", f"{role} setup receipt is absent: {receipt}")
        expected_hash(receipt, sha256)
        setup = load(receipt)
        shutil.copyfile(receipt, evidence / "setup.json")
        require(setup["schema"] == 1 and setup["target"] == TARGET, "Unsupported setup target or schema")
        self.compiler = path_at(setup["toolchain"])
        tools = setup["tools"]
        self.tools = {name: path_at(tools[name if name == "mantle" else f"mantle-{name}"])
                      for name in TOOLS}
        self.tools.update({name: path_at(self.compiler / "bin" / name)
                           for name in ("cargo", "rustc", "rustdoc")})
        self.source = path_at(setup["sources"]["mantle"])
        profile_path = path_at(tools["mantle-contract-profile"])
        ids = setup["identities"]
        expected_hash(profile_path, ids["mantle-report-contract-profile-sha256"])
        profile = load(profile_path)
        self.profile = profile
        shutil.copyfile(profile_path, evidence / "report-contract-profile.json")
        original = profile["original"]
        self.revision = original["revision"]
        self.source_hash = original["nar_hash"]
        self.executable_hash = profile["runtime_tools"]["mantle"]["sha256"]
        require(re.fullmatch(r"[0-9a-f]{40}", self.revision) and
                ids["mantle-revision"] == self.revision and
                profile["runtime_tools"]["mantle"]["revision"] == self.revision and
                profile["schema"] == 1 and ids["mantle-report-contract-profile"] == profile["id"] and
                self.source == Path(original["source"]) and str(profile_path) == profile["profile_path"],
                "Setup and report profile provenance differ")
        pins = load(PINS)
        historical = pins["report_contract_profile"]
        if role == "baseline":
            require(self.revision == pins["revision"] and self.source_hash == pins["source_nar_hash"] and
                    profile["id"] == historical["id"] and
                    profile["patch"]["sha256"] == historical["patch_sha256"] and
                    profile["runtime_tools"]["mantle-nickel"]["revision"] == pins["nickel_revision"],
                    "Baseline is not the pinned Mantle release and report profile")
        else:
            require(self.revision != pins["revision"] and profile["id"] != historical["id"] and
                    profile.get("patch", {}).get("sha256") != historical["patch_sha256"] and
                    profile.get("interchange") == "mantle-0.1.0-v1",
                    "Candidate must select its own source and contracts and the supported interchange")
        self.contract = self.source
        if "corrected" in profile:
            patch = profile["patch"]
            expected_hash(path_at(patch["path"]), patch["sha256"])
            shutil.copyfile(patch["path"], evidence / "report-contract.patch")
            self.contract = path_at(setup["sources"]["mantle-contract-profile"])
            require(self.contract == Path(profile["corrected"]["source"]) and
                    self.contract.resolve() != self.source.resolve(), "Correction must use a separate source")
        else:
            require("patch" not in profile and "mantle-contract-profile" not in setup["sources"],
                    "Contract correction is not explicit")
        self.active = profile.get("corrected", original)
        runtime = profile["runtime_tools"]
        runtime_paths = {("compiler-" if name in ("cargo", "rustc", "rustdoc") else "mantle-") + name:
                         str(path) for name, path in self.tools.items() if name != "mantle"}
        runtime_paths["mantle"] = str(self.tools["mantle"])
        require(runtime_paths.keys() == runtime.keys(), "Runtime tool set differs")
        # Check every executable before calling even the Nix identity tool.
        for name, path in runtime_paths.items():
            require(runtime[name]["path"] == path, f"Runtime invocation path differs: {name}")
            if name != "mantle-coreutils":
                expected_hash(path, runtime[name]["sha256"])
                if name != "mantle-driver":
                    require(os.access(path, os.X_OK), f"Runtime tool is not executable: {name}")
        require(self.tools["driver"] == DRIVER, "Unexpected v1 admission driver")
        path_at(self.source / "lib" / "lib.ncl")
        require(self.tools["coreutils"].is_dir(), "Coreutils must be a package directory")
        self.check_nar(commands, evidence, "source-nar", self.source, self.source_hash)
        self.check_nar(commands, evidence, "coreutils-nar", self.tools["coreutils"],
                       runtime["mantle-coreutils"]["nar_hash"])
        if self.active is not original:
            self.check_nar(commands, evidence, "contract-nar", self.contract, self.active["nar_hash"])
        for name, entry in (("original", original), ("active", self.active)):
            root = Path(entry["source"])
            for kind in REPORTS:
                for suffix in ("schema.json", "contract.ncl"):
                    relative = report_file(kind, suffix)
                    expected = entry["sha256"][relative]
                    file = root / relative
                    if expected is None and name == "original" and self.active is not original:
                        require(not file.exists(), f"Unexpected original contract artifact: {relative}")
                    else:
                        expected_hash(path_at(file), expected)
                        dst = evidence / "contracts" / name / relative
                        dst.parent.mkdir(parents=True, exist_ok=True)
                        shutil.copyfile(file, dst)
        if role == "baseline":
            controls = evidence / "baseline-controls"
            controls.mkdir()
            commands.run(evidence, "baseline-profile", [self.tools["python"], DRIVER, "check-profile",
                         self.source, self.contract, profile_path, json.dumps(runtime_paths), controls],
                         failure="setup_refused")
        _, version = commands.run(evidence, "rustc-version", [self.tools["rustc"], "-vV"])
        require(f"host: {TARGET}" in version.read_text().splitlines(), "Compiler has a different host target")
        commands.run(evidence, "cargo-version", [self.tools["cargo"], "-V"])
        dump(evidence / "identity.json", {"role": role, "revision": self.revision,
             "source_nar": self.source_hash, "mantle_sha256": self.executable_hash,
             "setup_sha256": sha256, "profile_sha256": digest(profile_path), "target": TARGET})

    def check_nar(self, commands, evidence, name, path, expected):
        _, output = commands.run(evidence, name, [self.tools["nix"], "--extra-experimental-features",
                                 "nix-command flakes", "hash", "path", "--sri", "--type", "sha256", path])
        require(output.read_text().strip() == expected, f"NAR identity differs: {path}")

    def path(self, names, compiler=False):
        paths = [self.compiler / "bin"] if compiler else []
        paths += [self.tools[name] / "bin" if name == "coreutils" else self.tools[name].parent
                  for name in names]
        return os.pathsep.join(map(str, paths))


def cargo_env(setup, root):
    for name in ("home", "cargo-home", "tmp", "target"):
        (root / name).mkdir()
    return {"PATH": setup.path(("coreutils", "git", "linker", "ld", "shell"), compiler=True),
            "RUSTC": str(setup.tools["rustc"]), "RUSTDOC": str(setup.tools["rustdoc"]),
            "RUSTFLAGS": f"-C linker={setup.tools['linker']}", "CC": str(setup.tools["linker"]),
            "HOME": str(root / "home"), "TMPDIR": str(root / "tmp"),
            "CARGO_HOME": str(root / "cargo-home"), "CARGO_TARGET_DIR": str(root / "target"),
            "CARGO_NET_OFFLINE": "true", "CARGO_TERM_COLOR": "never", "SOURCE_DATE_EPOCH": "1",
            "TZ": "UTC", "LC_ALL": "C"}


def prefetch(setup, workspace, evidence, scratch, commands):
    directory = evidence / "prefetch"
    directory.mkdir()
    _, metadata = commands.run(directory, "cargo-metadata",
                               [setup.tools["cargo"], "metadata", "--format-version", "1",
                                "--locked", "--offline"], cargo_env(setup, scratch), workspace,
                               failure="prefetch_failure")
    rows = load(metadata)["packages"]
    if (sorted(row["name"] for row in rows) != [BINARY, "mantle-edit-value"] or
            any(row["source"] is not None or not Path(row["manifest_path"]).resolve().is_relative_to(workspace)
                for row in rows)):
        raise Stop("prefetch_failure", "Fixture must need only its two local packages")


def state_dirs(state):
    state.mkdir()
    for name in ("home", "tmp", "outputs", "native"):
        (state / name).mkdir()


def sandbox(setup, directory, state):
    command = [setup.tools["bwrap"], "--die-with-parent", "--unshare-pid", "--unshare-user",
               "--unshare-net", "--ro-bind", "/", "/", "--bind", state, state,
               "--bind", directory, directory, "--proc", "/proc", "--dev", "/dev", "--"]
    env = {"HOME": str(state / "home"), "TMPDIR": str(state / "tmp"), "CRUNCH_NO_FUSE": "1",
           "SNIX_BUILD_SANDBOX_SHELL": str(setup.tools["busybox"]),
           "PATH": setup.path(("bwrap", "fusermount3", "nickel", "nix", "shell", "coreutils")),
           "LC_ALL": "C", "TZ": "UTC"}
    return command, env


def recipe(setup, workspace, directory, commands):
    temporary = directory / "source.tar"
    with tarfile.open(temporary, "w", format=tarfile.USTAR_FORMAT) as tar:
        for path in sorted(workspace.rglob("*")):
            if path.is_file():
                with path.open("rb") as stream:
                    info = tarfile.TarInfo(f"source/{path.relative_to(workspace).as_posix()}")
                    info.mode, info.size = 0o644, path.stat().st_size
                    tar.addfile(info, stream)
    source_hash = digest(temporary)
    # Use one archive URL for both edited builds. Only the state changes.
    archives = directory.parent / "archives"
    archives.mkdir(exist_ok=True)
    archive = archives / f"{source_hash}.tar"
    if not archive.exists():
        shutil.copyfile(temporary, archive)
    expected_hash(archive, source_hash)
    roots = {store_root(setup.compiler)} | {store_root(setup.tools[name]) for name in
            ("shell", "busybox", "coreutils", "git", "tar", "linker", "ld")}
    _, out = commands.run(directory, "tool-closure", [setup.tools["nix-store"], "--query", "--requisites",
                                                      *sorted(roots)])
    inputs = set(map(Path, out.read_text().splitlines()))
    require(roots <= inputs and all(path.is_dir() and path == store_root(path) for path in inputs),
            "Declared tool closure is incomplete")
    q = shlex.quote
    cargo = q(str(setup.tools["cargo"]))
    arguments = f"-vv --locked --offline --target {TARGET} --profile dev --workspace"
    script = f'''set -eu
mkdir -p /build/home /build/cargo-home /build/target
cd /build
for archive in /nix/store/*-lab-source-{source_hash}.tar; do
  test -f "$archive"
  {q(str(setup.tools['tar']))} -xf "$archive"
done
cd /build/source
{cargo} build {arguments} --bin {BINARY}
{cargo} test {arguments} > "$tests" 2>&1
cp /build/target/{TARGET}/debug/{BINARY} "$out"
'''
    env = {"PATH": setup.path(("coreutils", "git", "linker", "ld", "shell"), compiler=True),
           "HOME": "/build/home", "CARGO_HOME": "/build/cargo-home", "CARGO_TARGET_DIR": "/build/target",
           "CARGO_NET_OFFLINE": "true", "CARGO_TERM_COLOR": "never", "RUSTC": setup.tools["rustc"],
           "RUSTDOC": setup.tools["rustdoc"], "RUSTFLAGS": f"-C linker={setup.tools['linker']}",
           "CC": setup.tools["linker"], "SOURCE_DATE_EPOCH": "1", "TZ": "UTC", "LC_ALL": "C"}
    env_text = ", ".join(f"{ncl(key)} = {ncl(value)}" for key, value in env.items())
    path = directory / "build.ncl"
    path.write_text(f'''let mantle = import "lib.ncl" in
let source = mantle.fetchurl {{ name = "lab-source-{source_hash}.tar", url = {ncl(archive.as_uri())}, hash = "{source_hash}" }} in
{{
  name = "compiler-lab-validation",
  system = 'x86_64-linux,
  builder = {ncl(setup.tools['shell'])},
  args = ["-c", {ncl(script)}],
  outputs = ["out", "tests"],
  inputs = [source, {", ".join(map(ncl, sorted(inputs)))}],
  env = {{ {env_text} }},
  addressing_mode = 'input-addressed,
  sandbox = 'native,
}} | mantle.Derivation
''')
    return path


def observe(commands, directory, product, expected, name="execute"):
    sha256 = digest(product)
    status, stdout = commands.run(directory, name, [product], check=False)
    expected_hash(product, sha256)
    data = stdout.read_bytes()
    return {"product": product.name, "sha256": sha256, "command": name,
            "exit": status, "stdout_hex": data.hex(), "expected_stdout_hex": expected.hex(),
            "matches": status == 0 and data == expected}


def admit(setup, directory, commands, isolated, env, kind, report, extra=()):
    # Nickel selects the import format by the report's extension.
    artifact = directory / f"{kind}.json"
    shutil.copyfile(report, artifact)
    report = artifact
    relative = report_file(kind, "schema.json")
    schema = setup.contract / relative
    expected_hash(schema, setup.active["sha256"][relative])
    contract_relative = report_file(kind, "contract.ncl")
    contract = setup.contract / contract_relative
    expected_hash(contract, setup.active["sha256"][contract_relative])
    expr = directory / f"{kind}.ncl"
    expr.write_text(f"let Report = import {ncl(contract)} in (import {ncl(report)}) | Report\n")
    commands.run(directory, f"{kind}-nickel",
                 [*isolated, setup.tools["nickel"], "export", "--format", "json", expr], env,
                 failure="report_refused")
    _, admitted = commands.run(directory, f"{kind}-schema",
                               [*isolated, setup.tools["python"], HERE / "admit.py",
                                "product" if extra else "schema", schema, report, *extra], env,
                               failure="report_refused")
    return load(admitted) if extra else None


def mantle_build(setup, workspace, directory, state, commands, expected, fresh):
    directory.mkdir()
    isolated, env = sandbox(setup, directory, state)
    native, store = state / "native", state / "outputs"
    base = [*isolated, setup.tools["mantle"], "--store", store, "--store-prefix", "/nix/store",
            "--store-backend", "snix", "--state-dir", native]
    imports = setup.source / "lib"
    if fresh:
        try:
            commands.run(directory, "namespace-probe", [*isolated, setup.tools["busybox"], "true"],
                         env, failure="unavailable")
        except Stop as exc:
            if exc.status == "unavailable":
                raise Stop("unavailable", f"Bubblewrap user, PID, or network namespace probe failed: {exc}") from exc
            raise
        _, doctor = commands.run(directory, "doctor", [*base, "--json", "doctor", "--profile", "build"],
                                 env, failure="unavailable")
        admit(setup, directory, commands, isolated, env, "doctor-report", doctor)
    path = recipe(setup, workspace, directory, commands)
    commands.run(directory, "evaluate", [*base, "eval", path, "-I", imports], env)
    _, plan = commands.run(directory, "plan", [*base, "--json", "build", "--plan", "--no-substitute",
                                               path, "-I", imports], env)
    admit(setup, directory, commands, isolated, env, "build-plan-report", plan)
    planned = load(plan)
    if [planned.get(key) for key in ("file", "state_dir", "output_dir", "store_dir")] != list(map(str, (path, native, store, "/nix/store"))):
        raise Stop("report_refused", "Plan names a different recipe or store")
    roots = [row for row in planned["entries"] if row["label"] == "compiler-lab-validation"]
    if len(roots) != 1 or roots[0]["action"] not in ("cached", "build") or (fresh and roots[0]["action"] != "build"):
        raise Stop("report_refused", "Plan does not identify one eligible root")
    interchange = directory / "interchange"
    exit_code, report = commands.run(directory, "realize", [*base, "--json", "build", "--no-substitute",
                                     "--jobs", "1", path, "-I", imports, "--interchange-dir", interchange], env,
                                     check=False)
    result = admit(setup, directory, commands, isolated, env, "build-json-report", report,
                   (path, native, store, interchange, DRIVER, "success" if exit_code == 0 else "failed"))
    if exit_code:
        raise Stop("tool_failure", f"Mantle realization exited {exit_code} with an admitted failure report")
    realized = [row for row in load(report)["outcomes"] if row["label"] == "compiler-lab-validation"][0]
    if roots[0]["drv_key"] != realized["drv_key"] or (fresh and result["cached"]):
        raise Stop("report_refused", "Realization does not bind the planned root or fresh state")
    if (fresh or not result["cached"]) and not result["compiler_execution"]:
        raise Stop("report_refused", "Native evidence does not show compiler execution")
    product = directory / BINARY
    shutil.copy2(result["out"], product)
    expected_hash(product, result["out_sha256"])
    shutil.copyfile(result["tests"], directory / "native-tests.txt")
    if result["native_log"]:
        shutil.copyfile(result["native_log"], directory / "native.log")
    for name, source in result["attestations"].items():
        shutil.copyfile(source, directory / f"{name}-attestation.json")
    output = observe(commands, directory, product, expected)
    dump(directory / "product.json", output)
    return output


def direct_cargo(setup, source, directory, scratch, commands):
    directory.mkdir()
    env = cargo_env(setup, scratch)
    commands.run(directory, "cargo-build", [setup.tools["cargo"], "build", "--locked", "--offline",
                 "--target", TARGET, "--profile", "dev", "--workspace", "--bin", BINARY], env, source)
    product = directory / BINARY
    shutil.copy2(scratch / "target" / TARGET / "debug" / BINARY, product)
    output = observe(commands, directory, product, b"42\n")
    dump(directory / "product.json", output)
    return output


def classify(products):
    require(set(products) == {"initial", "warm", "clean", "cargo", "stale-control"}, "Incomplete observations")
    control = products["stale-control"]
    if (not products["initial"]["matches"] or control["matches"] or control["exit"] != 0 or
            control["stdout_hex"] != b"41\n".hex() or control["sha256"] != products["initial"]["sha256"]):
        return "control_failed"
    if all(products[key]["matches"] for key in ("warm", "clean", "cargo")):
        return "pass"
    warm = products["warm"]
    if (products["clean"]["matches"] and products["cargo"]["matches"] and
            warm["exit"] == 0 and warm["stdout_hex"] == b"41\n".hex()):
        return "stale_warm_product"
    return "product_mismatch"


def exercise(setup, evidence, state, commands, phase, summary):
    working = state / "workspace"
    shutil.copytree(evidence.parent / "inputs" / "fixture", working)
    initial = inventory(working)
    shutil.copytree(working, evidence / "before")
    scratch = state / "prefetch"
    scratch.mkdir()
    try:
        prefetch(setup, working, evidence, scratch, commands)
    except (Stop, ValueError, OSError, TypeError, KeyError):
        summary["prefetch"] = "failed"
        raise
    summary["prefetch"] = "pass"
    require(inventory(working) == initial, "Prefetch changed the workspace")
    if phase == "prefetch":
        return "prefetch_only"
    warm, clean = state / "warm", state / "clean"
    state_dirs(warm)
    products = {"initial": mantle_build(setup, working, evidence / "initial", warm, commands, b"41\n", True)}
    require(inventory(working) == initial, "Initial realization changed source files")
    if not products["initial"]["matches"]:
        return "control_failed"
    edit = edit_workspace(working)
    dump(evidence / "edit.json", edit)
    shutil.copytree(working, evidence / "after")
    products["warm"] = mantle_build(setup, working, evidence / "warm", warm, commands, b"42\n", False)
    require(inventory(working) == edit["after"], "Warm realization changed source files")
    state_dirs(clean)
    products["clean"] = mantle_build(setup, working, evidence / "clean", clean, commands, b"42\n", True)
    require(inventory(working) == edit["after"], "Clean realization changed source files")
    require((evidence / "warm" / "build.ncl").read_bytes() ==
            (evidence / "clean" / "build.ncl").read_bytes(), "Edited Mantle recipes differ")
    cargo = state / "cargo"
    cargo.mkdir()
    products["cargo"] = direct_cargo(setup, working, evidence / "cargo", cargo, commands)
    require(inventory(working) == edit["after"], "Direct Cargo changed source files")
    control = evidence / "stale-control"
    control.mkdir()
    product = control / BINARY
    shutil.copy2(evidence / "initial" / BINARY, product)
    products["stale-control"] = observe(commands, control, product, b"42\n")
    dump(control / "product.json", products["stale-control"])
    return classify(products)


def run(args):
    output = args.out.resolve()
    output.mkdir(mode=0o700)
    evidence = output / "evidence"
    evidence.mkdir()
    inputs = evidence / "inputs"
    inputs.mkdir()
    for file in (HERE / "run.py", HERE / "admit.py", DRIVER, PINS):
        shutil.copyfile(file, inputs / file.name)
    shutil.copytree(HERE / "fixture", inputs / "fixture")
    commands = Commands(args.timeout)
    receipt = {"schema": 1, "phase": args.phase, "timeout": args.timeout,
               "host": {"system": platform.system(), "machine": platform.machine()}, "revisions": {}}
    selected = {}
    for role in ("baseline", "candidate"):
        directory = evidence / role
        directory.mkdir()
        state = output / f"{role}-state"
        state.mkdir(mode=0o700)
        setup_path = getattr(args, role).resolve()
        sha256 = getattr(args, f"{role}_sha256")
        summary = {"setup": str(setup_path), "setup_sha256": sha256, "prefetch": "not_run"}
        receipt["revisions"][role] = summary
        try:
            if not setup_path.is_file():
                raise Stop("unavailable", f"{role} setup receipt is absent: {setup_path}")
            if receipt["host"] != {"system": "Linux", "machine": "x86_64"}:
                raise Stop("unavailable", "Mantle requires x86_64 Linux with bubblewrap and user namespaces")
            setup = Setup(role, setup_path, sha256, directory, commands)
            if role == "candidate" and "baseline" in selected:
                baseline = selected["baseline"]
                require((baseline.source_hash != setup.source_hash and
                         baseline.executable_hash != setup.executable_hash),
                        "Candidate cannot reuse the baseline source or executable")
            selected[role] = setup
            summary["status"] = exercise(setup, directory, state, commands, args.phase, summary)
        except Stop as exc:
            summary.update(status=exc.status, detail=str(exc))
        except (ValueError, OSError, TypeError, KeyError) as exc:
            summary.update(status="setup_refused" if role not in selected else "evidence_refused",
                           detail=str(exc))
    receipt["files"] = inventory(evidence)
    dump(output / "receipt.json", receipt)
    print(f"{digest(output / 'receipt.json')}  {output / 'receipt.json'}")
    print(json.dumps(receipt["revisions"], indent=2))
    return 0 if all(row["status"] == "pass" for row in receipt["revisions"].values()) else 1


def verify(output, expected):
    evidence = output / "evidence"
    path = output / "receipt.json"
    expected_hash(path, expected)
    receipt = load(path)
    require(receipt["schema"] == 1 and inventory(evidence) == receipt["files"], "Retained evidence differs")
    require(set(receipt["revisions"]) == {"baseline", "candidate"}, "Missing revision evidence")
    for role, row in receipt["revisions"].items():
        directory = evidence / role
        if (directory / "setup.json").is_file():
            expected_hash(directory / "setup.json", row["setup_sha256"])
        products = {}
        for stage in ("initial", "warm", "clean", "cargo", "stale-control"):
            work = directory / stage
            if not (work / "product.json").is_file():
                continue
            observation = load(work / "product.json")
            expected_output = b"41\n" if stage == "initial" else b"42\n"
            raw = (work / "execute.stdout").read_bytes()
            command = load(work / "execute.command.json")
            product = work / BINARY
            argv = command["argv"]
            original_suffix = ("evidence", role, stage, BINARY)
            require(len(argv) == 1 and Path(argv[0]).parts[-4:] == original_suffix,
                    "Executed path does not identify the retained product")
            check = {"product": BINARY, "sha256": digest(product), "command": "execute",
                     "exit": command["exit"], "stdout_hex": raw.hex(),
                     "expected_stdout_hex": expected_output.hex(),
                     "matches": command["exit"] == 0 and raw == expected_output}
            require(observation == check, "Recorded observation differs from product evidence")
            if stage in ("initial", "warm", "clean"):
                admitted = load(work / "build-json-report-schema.stdout")
                require(admitted["out_sha256"] == check["sha256"], "Product differs from admitted bytes")
            products[stage] = check
        if (directory / "edit.json").is_file():
            before, after = directory / "before", directory / "after"
            a, b = inventory(before), inventory(after)
            old = (before / EDIT).read_bytes()
            require(a == inventory(evidence / "inputs" / "fixture") and a.keys() == b.keys() and
                    [k for k in a if a[k] != b[k]] == [EDIT] and old.count(BEFORE) == 1 and
                    (after / EDIT).read_bytes() == old.replace(BEFORE, AFTER) and
                    load(directory / "edit.json") == {"file": EDIT, "from": "41", "to": "42",
                                                       "before": a, "after": b},
                    "Source snapshots do not bind the checked dependency edit")
        if row["status"] in ("pass", "product_mismatch", "stale_warm_product", "control_failed"):
            if set(products) == {"initial"}:
                require(row["status"] == "control_failed" and not products["initial"]["matches"],
                        "Incorrect initial result")
            else:
                require((directory / "edit.json").is_file() and
                        (directory / "warm" / "build.ncl").read_bytes() ==
                        (directory / "clean" / "build.ncl").read_bytes(),
                        "Missing checked edit or unequal edited recipes")
                require(classify(products) == row["status"], "Incorrect product verdict")
    return receipt


def replay(prior, expected, output):
    receipt = verify(prior, expected)
    inputs = prior / "evidence" / "inputs"
    for file in (HERE / "run.py", HERE / "admit.py", DRIVER, PINS):
        expected_hash(file, digest(inputs / file.name))
    require(inventory(HERE / "fixture") == inventory(inputs / "fixture"), "Replay fixture differs")
    options = {"out": output, "phase": receipt["phase"], "timeout": receipt["timeout"]}
    for role, row in receipt["revisions"].items():
        options[role] = Path(row["setup"])
        options[f"{role}_sha256"] = row["setup_sha256"]
    return run(argparse.Namespace(**options))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    build = sub.add_parser("run")
    for role in ("baseline", "candidate"):
        build.add_argument(f"--{role}", type=Path, required=True)
        build.add_argument(f"--{role}-sha256", required=True)
    build.add_argument("--out", type=Path, required=True)
    build.add_argument("--phase", choices=("prefetch", "validate"), default="validate")
    build.add_argument("--timeout", type=int, default=1800, help="Maximum seconds per process")
    check = sub.add_parser("verify")
    check.add_argument("--out", type=Path, required=True)
    check.add_argument("--receipt-sha256", required=True)
    rerun = sub.add_parser("replay")
    rerun.add_argument("--prior", type=Path, required=True)
    rerun.add_argument("--receipt-sha256", required=True)
    rerun.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    try:
        if args.command == "run":
            require(args.timeout > 0, "Timeout must be positive")
            return run(args)
        if args.command == "replay":
            return replay(args.prior, args.receipt_sha256, args.out)
        verify(args.out, args.receipt_sha256)
        print("Retained evidence matches the receipt. This does not execute products.")
        return 0
    except (ValueError, TypeError, KeyError, OSError) as exc:
        parser.exit(2, f"{exc}\n")


if __name__ == "__main__":
    sys.exit(main())
