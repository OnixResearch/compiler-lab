#!/usr/bin/env python3
"""Run a pinned local compiler-lab and project complete comparison evidence."""

import hashlib
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import tempfile


LANES = {"c": "c_compiler", "cpp": "cpp_compiler"}
GENERATION = "scalar-v2"


def integer(value, minimum, maximum):
    if not re.fullmatch(r"[0-9]{1,20}", value) or not minimum <= int(value) <= maximum:
        raise ValueError("Input is outside its integer range")
    return int(value)


def pinned(value, width):
    if not re.fullmatch(rf"[0-9a-f]{{{width}}}", value):
        raise ValueError("Expected a full lowercase hexadecimal pin")
    return value


def artifact(identity):
    path = Path(identity["path"])
    if not path.is_absolute():
        raise ValueError("Artifact paths must be absolute")
    if not path.is_file() or not os.access(path, os.X_OK):
        raise FileNotFoundError(str(path))
    with path.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != identity["sha256"]:
            raise ValueError("Artifact SHA-256 does not match its pin")
    return str(path)


def project(report, record, compiler, code):
    config = report.raw["config"]
    if ((report.lane, report.seed, report.size, report.counts.requested) !=
            (record["lane"], record["seed"], record["size"], record["cases"])
            or config.get(LANES[report.lane]) != compiler
            or config.get("generation") != GENERATION
            or config.get("timeout_ms") != record["timeout_ms"]
            or config.get("compiler_matrix") is not False):
        return "incomplete", []
    if any(ob.outcome == "unavailable" for case in report.cases for ob in case.observations):
        return "unavailable", []
    # Reject mixed or unresolved evidence, even when the final counter is complete.
    if any(ob.outcome not in {"pass", "mismatch"} for case in report.cases for ob in case.observations):
        return "incomplete", []
    groups = set()
    for case in report.cases:
        if case.outcome == "pass":
            continue
        if case.outcome != "mismatch" or case.cause_index is None:
            return "incomplete", []
        ob = case.observations[case.cause_index]
        if ob.values is None or len(ob.values) != len(case.expected) or ob.values == case.expected:
            return "incomplete", []
        # Exact case signature, not a claim that different cases share a root cause.
        fields = [1, record["repository_id"], record["lab"]["revision"], record["compiler"]["family"],
                  report.lane, GENERATION, report.size, case.seed, ob.backend, ob.phase,
                  case.expected, ob.values]
        groups.add(hashlib.sha256(json.dumps(fields, separators=(",", ":")).encode()).hexdigest())
    if (report.outcome, code) != (("mismatch", 1) if groups else ("pass", 0)):
        return "incomplete", []
    return ("mismatch" if groups else "pass"), sorted(groups)


def run(env, out):
    record = {"schema": 1, "outcome": "incomplete", "groups": []}
    try:
        lane = env["CAMPAIGN_LANE"]
        if lane not in LANES:
            raise ValueError("Supported lanes: c, cpp")
        family = env["CAMPAIGN_COMPILER_FAMILY"]
        if not re.fullmatch(r"[a-z0-9][a-z0-9._-]{0,63}", family):
            raise ValueError("Invalid compiler family")
        revision = env["CAMPAIGN_COMPILER_REVISION"]
        if not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._:+~\-]{0,127}", revision):
            raise ValueError("Invalid compiler revision")
        record.update(
            repository_id=str(integer(env["GITHUB_REPOSITORY_ID"], 1, 2**64 - 1)),
            downstream_revision=env.get("GITHUB_SHA"),
            run_id=env.get("GITHUB_RUN_ID"), run_attempt=env.get("GITHUB_RUN_ATTEMPT"),
            lane=lane, generation=GENERATION,
            seed=integer(env["CAMPAIGN_SEED"], 0, 2**64 - 1),
            size=integer(env["CAMPAIGN_SIZE"], 3, 256),
            cases=integer(env["CAMPAIGN_CASES"], 1, 100),
            timeout_ms=integer(env["CAMPAIGN_TIMEOUT_MS"], 1, 120_000),
            budget_seconds=integer(env["CAMPAIGN_BUDGET_SECONDS"], 1, 1800),
            lab={"revision": pinned(env["CAMPAIGN_LAB_REVISION"], 40),
                 "path": env["CAMPAIGN_LAB_BINARY"], "sha256": pinned(env["CAMPAIGN_LAB_SHA256"], 64)},
            compiler={"family": family, "revision": revision,
                      "path": env["CAMPAIGN_COMPILER"], "sha256": pinned(env["CAMPAIGN_COMPILER_SHA256"], 64)},
        )
        source = Path(env["CAMPAIGN_LAB_SOURCE"])
        child_env = {key: env[key] for key in ("PATH", "HOME", "TMPDIR", "SYSTEMROOT") if key in env}
        child_env["LC_ALL"] = "C"
        # Load the validator from the commit object, not from the work tree.
        parser = subprocess.check_output(
            ["git", "--no-replace-objects", "-C", str(source), "show",
             f'{record["lab"]["revision"]}^{{commit}}:nix/campaign_report.py'],
            env=child_env, timeout=15,
        )
        import types
        validator = types.ModuleType("_pinned_campaign_report")
        sys.modules[validator.__name__] = validator
        exec(compile(parser, "nix/campaign_report.py", "exec"), validator.__dict__)
        binary, compiler = artifact(record["lab"]), artifact(record["compiler"])
        argv = [binary, "run", "--lane", lane, "--generation", GENERATION,
                "--out", str(out / "evidence"), f'--{LANES[lane].replace("_", "-")}={compiler}']
        for key in ("seed", "size", "cases", "timeout_ms"):
            argv.extend(("--" + key.replace("_", "-"), str(record[key])))
        with (out / "run.log").open("wb") as log:
            with subprocess.Popen(argv, cwd=out, env=child_env, stdout=log, stderr=subprocess.STDOUT,
                                  start_new_session=True) as process:
                try:
                    code = process.wait(timeout=record["budget_seconds"])
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    raise
        record["exit_code"] = code
        report_path = out / "evidence" / "campaign.json"
        if not report_path.is_file():
            raise ValueError("No final campaign report")
        report = validator.load_campaign_report(report_path)
        record["report_schema"] = report.schema
        record["outcome"], record["groups"] = project(report, record, compiler, code)
        if record["outcome"] == "unavailable":
            record["detail"] = report.detail or "A required campaign tool is unavailable"
    except FileNotFoundError as error:
        record.update(outcome="unavailable", detail=str(error))
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        record["detail"] = str(error)
    return record


def main():
    out = Path(tempfile.mkdtemp(prefix="compiler-campaign-", dir=os.environ.get("RUNNER_TEMP"))).resolve()
    record = run(os.environ, out)
    report = out / "campaign-result.json"
    report.write_text(json.dumps(record, indent=2) + "\n")
    outputs = {"directory": out, "report": report, "outcome": record["outcome"],
               "schema": 1, "groups": json.dumps(record["groups"], separators=(",", ":"))}
    with open(os.environ["GITHUB_OUTPUT"], "a") as stream:
        for name, value in outputs.items():
            print(f"{name}={value}", file=stream)


if __name__ == "__main__":
    main()
