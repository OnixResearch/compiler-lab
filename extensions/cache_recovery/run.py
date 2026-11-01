#!/usr/bin/env python3
"""Exercise the pinned ccache CLI and retain native fault evidence."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shlex
import shutil
import signal
import subprocess
import sys
import time
import uuid

HERE = Path(__file__).resolve().parent
REVISIONS = (
    ("cold", 100, 10, 1, 1000), ("no-op", 100, 10, 1, 1000),
    ("source", 200, 10, 1, 1000), ("dependency", 200, 20, 1, 1000),
    ("configuration", 200, 20, 2, 1000),
    ("compiler-identity", 200, 20, 2, 2000), ("revert", 100, 10, 1, 1000),
)
FAULTS = ("failed-publication", "interrupted-publication", "interrupted-recovery", "cancellation")


class Stop(RuntimeError):
    """The schedule cannot establish success."""


def require(condition, message):
    if not condition:
        raise Stop(message)


def save(path, value):
    path = Path(path)
    temporary = path.with_suffix(path.suffix + ".partial")
    temporary.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")
    temporary.replace(path)


def digest(path):
    result = hashlib.sha256()
    with Path(path).open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            result.update(block)
    return result.hexdigest()


def inventory(root):
    return {str(path.relative_to(root)): digest(path) for path in sorted(Path(root).rglob("*"))
            if path.is_file() and not path.is_symlink()}


def successful(record):
    return record.get("status") == "success" and record.get("exit_code") == 0


def compare(products, expected):
    if len(products) != 3 or not all(product.get("status") == "pass" for product in products):
        return False
    return (len({product.get("object_sha256") for product in products}) == 1
            and all(product.get("stdout") == f"{expected}\n" for product in products))


def metrics(text):
    result = {}
    for line in text.splitlines():
        fields = line.split()
        require(len(fields) == 2 and fields[1].isdigit(), "Cache metrics do not use the pinned interface")
        result[fields[0]] = int(fields[1])
    require(all(key in result for key in ("direct_cache_hit", "preprocessed_cache_hit", "cache_miss")),
            "Required cache counters are absent")
    return result


class Session:
    def __init__(self, root, config):
        self.root = root
        self.config = config
        self.active = None
        self.records = []
        self.namespace = "compiler-lab-" + uuid.uuid4().hex
        for name in ("commands", "work", "snapshots", "cache", "unrelated-cache", "faults", "tools", "tmp", "home"):
            (root / name).mkdir()
        self.environment = {key: value for key, value in os.environ.items()
                            if not key.startswith(("CCACHE_", "LAB_FAULT_", "DYLD_", "LD_"))}
        self.environment.update({"LANG": "C", "LC_ALL": "C", "HOME": str(root / "home"),
                                 "TMPDIR": str(root / "tmp")})
        self.base_environment = dict(self.environment)
        (root / "private-cache.conf").write_text(
            "compiler_check = content\ndirect_mode = true\n"
            "stats = true\nmax_size = 64M\nremote_storage =\n", encoding="utf-8")
        for name in ("run.py", "manifest.json", "publication_fault.c", "publication_fault.cpp"):
            shutil.copyfile(HERE / name, root / "tools" / name)

    def limits(self):
        used = sum(path.stat().st_size for path in self.root.rglob("*") if path.is_file())
        require(used <= self.config["max_bytes"], "resource_stop: evidence storage limit")
        require(shutil.disk_usage(self.root).free >= self.config["min_free_bytes"],
                "resource_stop: free space limit")

    def cache_env(self, directory, namespace=None):
        environment = dict(self.base_environment)
        environment.update({"CCACHE_DIR": str(directory), "CCACHE_CONFIGPATH": str(self.root / "private-cache.conf"),
                            "CCACHE_NAMESPACE": namespace or self.namespace,
                            "CCACHE_TEMPDIR": str(self.root / "tmp")})
        return environment

    def execute(self, name, command, environment=None, fault=None):
        self.limits()
        environment = environment or self.base_environment
        command = [str(part) for part in command]
        record = {"name": name, "command": command, "cwd": str(self.root / "work"),
                  "environment": environment, "status": "incomplete", "exit_code": None,
                  "pid": None, "pgid": None, "started_ns": time.time_ns()}
        stdout = self.root / "commands" / (name + ".stdout")
        stderr = self.root / "commands" / (name + ".stderr")
        record.update(stdout_path=str(stdout.relative_to(self.root)), stderr_path=str(stderr.relative_to(self.root)))
        started = time.monotonic()
        try:
            with stdout.open("xb") as out, stderr.open("xb") as err:
                self.active = subprocess.Popen(command, cwd=record["cwd"], env=environment,
                                               stdin=subprocess.DEVNULL, stdout=out, stderr=err,
                                               start_new_session=True)
                record.update(pid=self.active.pid, pgid=self.active.pid)
                while self.active.poll() is None:
                    self.limits()
                    require(stdout.stat().st_size + stderr.stat().st_size < 2 * 1024 * 1024,
                            "resource_stop: process output limit")
                    require(time.monotonic() - started < self.config["timeout_seconds"], "timeout: process deadline")
                    if fault and fault["receipt"].exists():
                        lines = fault["receipt"].read_text().splitlines()
                        if len(lines) == 4:
                            require(int(lines[0]) == self.active.pid, "Fault receipt names a different process")
                            source, target = Path(lines[1]), Path(lines[2])
                            require(source.is_relative_to(self.root / "cache")
                                    and target.is_relative_to(self.root / "cache"), "Fault paths leave the owned cache")
                            fault["observation"] = {"pid": int(lines[0]), "source": str(source), "target": str(target),
                                                    "mode": lines[3], "boundary": "closed-result-before-rename"}
                            if source.exists():
                                copy = fault["receipt"].with_suffix(".temporary-result")
                                shutil.copyfile(source, copy)
                                fault["observation"]["temporary_sha256"] = digest(copy)
                            fault["observation"]["target_existed"] = target.exists()
                            if fault["mode"] == "hold":
                                os.killpg(self.active.pid, signal.SIGKILL)
                                record["status"] = "cancelled" if fault["cancel"] else "interrupted"
                                break
                    time.sleep(0.01)
                record["exit_code"] = self.active.wait()
                if record["status"] == "incomplete":
                    record["status"] = "success" if record["exit_code"] == 0 else "failure"
        except FileNotFoundError as error:
            record.update(status="unavailable", error=str(error))
        except (Stop, OSError, KeyboardInterrupt) as error:
            record.update(status="cancelled" if isinstance(error, KeyboardInterrupt) else "non_success", error=str(error))
        finally:
            if self.active is not None:
                try:
                    os.killpg(self.active.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                record["exit_code"] = self.active.wait()
                self.active = None
            record["stdout"] = stdout.read_text(errors="replace") if stdout.exists() else ""
            record["stderr"] = stderr.read_text(errors="replace") if stderr.exists() else ""
            record["finished_ns"] = time.time_ns()
            save(self.root / "commands" / (name + ".json"), record)
            self.records.append(record)
        require(record["status"] not in ("non_success", "unavailable", "cancelled") or bool(fault and fault["cancel"]),
                record.get("error", record["status"]))
        return record

    def stats(self, name, directory):
        process = self.execute(name, [self.config["ccache"], "--print-stats"], self.cache_env(directory))
        require(successful(process), "Cache metrics command failed")
        return metrics(process["stdout"])

    def sources(self, revision):
        name, source, dependency, configuration, identity = revision
        work = self.root / "work"
        main = '#include <stdio.h>\n#include "dependency.h"\nint main(void) { printf("%d\\n", '
        main += f'{source} + DEPENDENCY + CONFIGURATION + COMPILER_IDENTITY); return 0; }}\n'
        (work / "main.c").write_text(main)
        (work / "dependency.h").write_text(f"#define DEPENDENCY {dependency}\n")
        # Old timestamps let direct-mode dependency checks use this bounded fixture.
        os.utime(work / "main.c", (946684800, 946684800))
        os.utime(work / "dependency.h", (946684800, 946684800))
        driver = self.root / "tools" / "clang"
        driver.write_text("#!/bin/sh\nexec " + shlex.quote(self.config["compiler"])
                          + f' -DCOMPILER_IDENTITY={identity} "$@"\n')
        driver.chmod(0o700)
        snapshot = self.root / "snapshots" / name
        snapshot.mkdir()
        for path in (work / "main.c", work / "dependency.h", driver):
            shutil.copyfile(path, snapshot / path.name)
        save(snapshot / "inputs.json", {"revision": list(revision), "compiler": self.config["compiler"],
                                       "configuration": configuration, "expected": source + dependency + configuration + identity})
        return driver

    def product(self, name, driver, configuration, directory=None):
        obj = self.root / "work" / (name + ".o")
        binary = self.root / "work" / (name + ".bin")
        require(not obj.exists() and not binary.exists(), "A product output already exists")
        command = [driver, "-std=c11", "-O2", f"-DCONFIGURATION={configuration}", "-c", "main.c", "-o", obj]
        environment = self.base_environment if directory is None else self.cache_env(directory)
        if directory is not None:
            command.insert(0, self.config["ccache"])
        compilation = self.execute(name + "-compile", command, environment)
        product = {"status": "non_success", "compile": compilation, "object_path": str(obj.relative_to(self.root))}
        if not successful(compilation) or not obj.is_file():
            return product
        product["object_sha256"] = digest(obj)
        link = self.execute(name + "-link", [self.config["compiler"], obj, "-o", binary])
        product["link"] = link
        if not successful(link) or not binary.is_file():
            return product
        execution = self.execute(name + "-execute", [binary])
        product.update(execution=execution, binary_path=str(binary.relative_to(self.root)),
                       binary_sha256=digest(binary), stdout=execution["stdout"])
        product["status"] = "pass" if successful(execution) else "non_success"
        return product

    def triple(self, name, driver, configuration, expected):
        fresh = self.root / ("fresh-" + name)
        fresh.mkdir()
        before = self.stats(name + "-stats-before", self.root / "cache")
        products = [self.product(name + "-retained", driver, configuration, self.root / "cache"),
                    self.product(name + "-fresh", driver, configuration, fresh),
                    self.product(name + "-direct", driver, configuration)]
        after = self.stats(name + "-stats-after", self.root / "cache")
        delta = {key: after[key] - before.get(key, 0) for key in after}
        require(compare(products, expected), "Retained, fresh, and direct products do not agree")
        return {"name": name, "expected": expected, "products": products, "metrics_before": before,
                "metrics_after": after, "metrics_delta": delta, "status": "pass"}

    def fault(self, name, driver, configuration, mode, cancel=False):
        before = self.stats(name + "-stats-before", self.root / "cache")
        receipt = self.root / "faults" / (name + ".receipt")
        fault = {"receipt": receipt, "mode": mode, "cancel": cancel}
        environment = self.cache_env(self.root / "cache")
        environment.update({"LAB_FAULT_ROOT": str(self.root / "cache"), "LAB_FAULT_RECEIPT": str(receipt),
                            "LAB_FAULT_MODE": mode})
        library = str(self.root / "tools" / "publication_fault.so")
        environment["DYLD_INSERT_LIBRARIES" if platform.system() == "Darwin" else "LD_PRELOAD"] = library
        obj = self.root / "work" / (name + ".o")
        process = self.execute(name, [self.config["ccache"], driver, "-std=c11", "-O2",
                                     f"-DCONFIGURATION={configuration}", "-c", "main.c", "-o", obj], environment, fault)
        if "observation" not in fault and receipt.exists():
            lines = receipt.read_text().splitlines()
            if len(lines) == 4:
                fault["observation"] = {"pid": int(lines[0]), "source": lines[1], "target": lines[2],
                                        "mode": lines[3], "boundary": "closed-result-before-rename"}
        require("observation" in fault, "missing_capability: result rename interposition did not occur")
        observation = fault["observation"]
        require(observation["pid"] == process["pid"], "Publication receipt PID differs")
        source = Path(observation["source"])
        require(source.is_relative_to(self.root / "cache"), "The temporary result leaves the owned cache")
        if source.exists() and "temporary_sha256" not in observation:
            copy = receipt.with_suffix(".temporary-result")
            shutil.copyfile(source, copy)
            observation["temporary_sha256"] = digest(copy)
        target = Path(observation["target"])
        require(target.is_relative_to(self.root / "cache") and not target.exists(),
                "A failed publication produced a committed result")
        if mode == "hold":
            require(process["exit_code"] == -signal.SIGKILL, "The fault did not stop the owned process")
            require(observation.get("temporary_sha256"), "The publication boundary lacks a temporary result")
        after = self.stats(name + "-stats-after", self.root / "cache")
        return {"name": name, "process": process, "observation": observation,
                "publication_status": "failed" if mode == "fail" else "interrupted",
                "metrics_before": before, "metrics_after": after,
                "metrics_delta": {key: after[key] - before.get(key, 0) for key in after},
                "product_admission": "rejected", "status": "detected"}


def validate(root):
    root = Path(root)
    report = json.loads((root / "report.json").read_text())
    require(report.get("schema") == 1 and report.get("kind") == "compiler-lab-cache-recovery", "Unsupported evidence family")
    require(report.get("status") == "pass", "The native schedule did not pass")
    require(report.get("finite_models") == [] and report.get("imported_traces") == [], "Evidence categories differ")
    rows = report.get("native_observations", [])
    require([row["name"] for row in rows] == [row[0] for row in REVISIONS] + ["recovery", "cancel-recovery"],
            "The revision schedule is incomplete")
    expectations = {row[0]: sum(row[1:]) for row in REVISIONS}
    expectations.update(recovery=1333, **{"cancel-recovery": 1444})
    for row in rows:
        require(row["expected"] == expectations[row["name"]], "The runtime expectation differs from the pinned fixture")
        before, after, delta = row["metrics_before"], row["metrics_after"], row["metrics_delta"]
        require(delta == {key: after[key] - before.get(key, 0) for key in after}, "Cache counter arithmetic differs")
        hits = delta["direct_cache_hit"] + delta["preprocessed_cache_hit"]
        require(hits >= 1 if row["name"] in ("no-op", "revert") else delta["cache_miss"] >= 1,
                "The cache counters do not establish the native revision")
        require(compare(row.get("products", []), row["expected"]), "A product comparison differs")
        for product in row["products"]:
            require(all(successful(product.get(key, {})) for key in ("compile", "link", "execution")),
                    "A product lacks successful native processes")
            for key in ("compile", "link", "execution"):
                process = product[key]
                saved = json.loads((root / "commands" / (process["name"] + ".json")).read_text())
                require(process == saved, "The embedded command differs from its retained record")
            require(product["stdout"] == product["execution"]["stdout"], "The runtime output differs from its command")
            for key, hash_key in (("object_path", "object_sha256"), ("binary_path", "binary_sha256")):
                path = root / product[key]
                require(path.resolve().is_relative_to(root.resolve()) and digest(path) == product[hash_key], "Product digest differs")
    controls = report.get("deliberate_controls", [])
    require([row["name"] for row in controls] == list(FAULTS) + ["stale-artifact", "partial-artifact"],
            "The control schedule is incomplete")
    require(all(row.get("status") == "detected" for row in controls), "A control did not detect its fault")
    for index, control in enumerate(controls[:4]):
        require(control.get("product_admission") == "rejected", "A failed publication admitted a product")
        process, observation = control["process"], control["observation"]
        require(observation["pid"] == process["pid"] == process["pgid"], "The owned fault process identity differs")
        require(observation["boundary"] == "closed-result-before-rename", "The fault boundary differs")
        require(observation["mode"] == ("fail" if index == 0 else "hold"), "The fault mode differs")
        if index:
            require(process["exit_code"] == -signal.SIGKILL and observation.get("temporary_sha256"),
                    "An interruption lacks its stop or temporary result")
    for control in controls[4:]:
        require(control.get("comparison") == "rejected"
                and not compare([control["product"], *rows[-1]["products"][1:]], rows[-1]["expected"]),
                "A deliberate artifact did not fail product comparison")
    require(report.get("isolation", {}).get("status") == "pass", "Cancellation isolation did not pass")
    isolation = report["isolation"]
    require(isolation.get("unrelated_alive_after_cancel") is True
            and isolation.get("cache_before") == isolation.get("cache_after") and bool(isolation.get("cache_before")),
            "Cancellation lacks unchanged unrelated state")
    require(report.get("identities", {}).get("ccache_sha256") == report["config"]["ccache_sha256"], "The pinned executable identity differs")
    require(report["identities"].get("source") == json.loads((HERE / "manifest.json").read_text()),
            "The service source pin differs")
    for relative, wanted in report.get("files", {}).items():
        path = root / relative
        require(path.resolve().is_relative_to(root.resolve()) and path.is_file() and digest(path) == wanted,
                "A retained evidence file differs")
    require(bool(report.get("files")), "The replay inventory is absent")
    return report


def run(output, config):
    root = Path(output).resolve()
    root.mkdir(parents=True, exist_ok=False)
    report = {"schema": 1, "kind": "compiler-lab-cache-recovery", "status": "incomplete", "config": config,
              "native_observations": [], "deliberate_controls": [], "finite_models": [], "imported_traces": [],
              "host": {"system": platform.system(), "machine": platform.machine()}, "identities": {}}
    save(root / "report.json", report)
    session = None
    sentinel = None
    previous_handlers = {}
    def cancel(signum, frame):
        raise KeyboardInterrupt("Cancellation signal")
    try:
        for signum in (signal.SIGTERM, signal.SIGINT):
            previous_handlers[signum] = signal.signal(signum, cancel)
        require(platform.system() in ("Linux", "Darwin"), "missing_capability: native rename interposition requires Linux or Darwin")
        require(all("\n" not in str(value) for value in (root, config["ccache"], config["compiler"])), "Paths cannot contain a newline")
        session = Session(root, config)
        for key in ("ccache", "compiler"):
            path = Path(config[key])
            require(path.is_absolute() and path.is_file(), "unavailable: required tool " + str(path))
            report["identities"][key + "_sha256"] = digest(path)
        require(report["identities"]["ccache_sha256"] == config["ccache_sha256"], "The ccache executable differs from its pin")
        identity = session.execute("ccache-version", [config["ccache"], "--version"])
        require(successful(identity) and identity["stdout"].splitlines()[0] == "ccache version 4.13.6", "The ccache release differs")
        compiler_identity = session.execute("compiler-version", [config["compiler"], "--version"])
        require(successful(compiler_identity), "Compiler identity is unavailable")
        report["identities"].update(ccache_version=identity["stdout"], compiler_version=compiler_identity["stdout"],
                                    source=json.loads((HERE / "manifest.json").read_text()), namespace=session.namespace)
        flags = ["-dynamiclib", root / "tools" / "publication_fault.cpp", "-lc++"] if platform.system() == "Darwin" else ["-shared"]
        build_hook = session.execute("interposer-compile", [config["compiler"], "-O2", "-fPIC",
                                     root / "tools" / "publication_fault.c", "-o", root / "tools" / "publication_fault.so", *flags])
        require(successful(build_hook), "missing_capability: the publication interposer cannot compile")
        for revision in REVISIONS:
            driver = session.sources(revision)
            row = session.triple(revision[0], driver, revision[3], sum(revision[1:]))
            hits = row["metrics_delta"]["direct_cache_hit"] + row["metrics_delta"]["preprocessed_cache_hit"]
            require(hits >= 1 if revision[0] in ("no-op", "revert") else row["metrics_delta"]["cache_miss"] >= 1,
                    "The native reuse counters do not establish the selected revision")
            report["native_observations"].append(row)
        # This namespace and process act as unrelated state for the cancellation control.
        unrelated = root / "unrelated-cache"
        before_product = session.product("unrelated-before", driver, 1, unrelated)
        require(before_product["status"] == "pass", "The unrelated cache fixture did not build")
        before_cache = inventory(unrelated)
        sentinel_out = (root / "commands" / "unrelated-service.stdout").open("xb")
        sentinel = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(86400)"],
                                    stdout=sentinel_out, stderr=subprocess.STDOUT, start_new_session=True)
        sentinel_out.close()
        report["isolation"] = {"unrelated_pid": sentinel.pid, "unrelated_pgid": sentinel.pid,
                               "unrelated_command": [sys.executable, "-c", "import time; time.sleep(86400)"],
                               "cache_before": before_cache, "status": "incomplete"}
        revision = ("fault-input", 300, 30, 3, 1000)
        driver = session.sources(revision)
        for name in FAULTS[:3]:
            mode = "fail" if name == "failed-publication" else "hold"
            report["deliberate_controls"].append(session.fault(name, driver, 3, mode))
        report["native_observations"].append(session.triple("recovery", driver, 3, sum(revision[1:])))
        revision = ("cancel-input", 400, 40, 4, 1000)
        driver = session.sources(revision)
        report["deliberate_controls"].append(session.fault("cancellation", driver, 4, "hold", cancel=True))
        after_cache = inventory(unrelated)
        require(sentinel.poll() is None and before_cache == after_cache, "Cancellation changed unrelated state")
        report["isolation"].update(status="pass", cache_after=after_cache, unrelated_alive_after_cancel=True)
        report["native_observations"].append(session.triple("cancel-recovery", driver, 4, sum(revision[1:])))
        # Controls change retained products only. They do not describe native cache behavior.
        cold = report["native_observations"][0]["products"][0]
        recovered = report["native_observations"][-1]
        for name in ("stale-artifact", "partial-artifact"):
            control_path = root / "faults" / (name + ".o")
            original = root / cold["object_path"] if name == "stale-artifact" else root / recovered["products"][0]["object_path"]
            data = original.read_bytes()
            control_path.write_bytes(data if name == "stale-artifact" else data[:len(data) // 2])
            binary = control_path.with_suffix(".bin")
            link = session.execute(name + "-link", [config["compiler"], control_path, "-o", binary])
            bad = {"status": "non_success", "stdout": "", "object_sha256": digest(control_path)}
            execution = None
            if successful(link):
                execution = session.execute(name + "-execute", [binary])
                bad.update(status="pass" if successful(execution) else "non_success", stdout=execution["stdout"])
            detected = not compare([bad, *recovered["products"][1:]], recovered["expected"])
            require(detected, "The deliberate artifact control did not fail")
            report["deliberate_controls"].append({"name": name, "status": "detected", "category": "deliberate_control",
                                                  "artifact_path": str(control_path.relative_to(root)),
                                                  "artifact_sha256": digest(control_path), "comparison": "rejected",
                                                  "link": link, "execution": execution, "product": bad})
        report["status"] = "pass"
    except (Stop, OSError, ValueError, KeyError, KeyboardInterrupt) as error:
        report.update(status="cancelled" if isinstance(error, KeyboardInterrupt) else "non_success", reason=str(error))
    finally:
        if sentinel is not None:
            try:
                os.killpg(sentinel.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            report.setdefault("isolation", {})["owned_sentinel_cleanup_exit"] = sentinel.wait()
        for signum, handler in previous_handlers.items():
            signal.signal(signum, handler)
        report["commands"] = session.records if session else []
        report["files"] = {key: value for key, value in inventory(root).items() if key != "report.json"}
        save(root / "report.json", report)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True)
    command = sub.add_parser("run")
    command.add_argument("--output", type=Path, required=True)
    command.add_argument("--ccache", required=True)
    command.add_argument("--ccache-sha256", required=True)
    command.add_argument("--compiler", required=True)
    command.add_argument("--timeout-seconds", type=float, default=30)
    command.add_argument("--max-bytes", type=int, default=256 * 1024 * 1024)
    command.add_argument("--min-free-bytes", type=int, default=64 * 1024 * 1024)
    replay = sub.add_parser("validate")
    replay.add_argument("report_directory", type=Path)
    args = parser.parse_args()
    try:
        if args.action == "validate":
            validate(args.report_directory)
            print("pass")
            return 0
        require(args.timeout_seconds > 0 and args.max_bytes > 0 and args.min_free_bytes >= 0, "Resource limits are invalid")
        config = {key: value for key, value in vars(args).items() if key not in ("action", "output")}
        report = run(args.output, config)
        print(json.dumps({"status": report["status"], "reason": report.get("reason")}))
        return 0 if report["status"] == "pass" else 1
    except (Stop, OSError, ValueError, KeyError) as error:
        print(str(error), file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
