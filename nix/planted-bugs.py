#!/usr/bin/env python3
"""Run CLIF campaigns against Cranelift builds that hold one planted miscompile.

Each bug in nix/planted-bugs.json replaces one exact rule in a copy of the pinned
crate source. The script builds compiler-lab against that copy, runs one campaign
per generation profile, and records how many cases the first detection took.
A control campaign with the unchanged build must pass on the same seeds.
"""
import argparse
import json
import os
import pathlib
import shutil
import subprocess
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent


def crate_source(name, version):
    """The unpacked registry source of one pinned crate, which the normal build fetched."""
    home = pathlib.Path(os.environ.get("CARGO_HOME", pathlib.Path.home() / ".cargo"))
    matches = sorted(home.glob(f"registry/src/*/{name}-{version}/Cargo.toml"))
    if not matches:
        raise SystemExit(f"{name} {version} is absent from {home}/registry/src. Run cargo build first")
    return matches[0].parent


def copy_checkout(destination):
    """Copy the tracked and untracked unignored files, so the build sees the working tree."""
    listed = subprocess.run(
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
        cwd=ROOT, capture_output=True, check=True,
    ).stdout.split(b"\0")
    for name in listed:
        if not name:
            continue
        relative = pathlib.Path(os.fsdecode(name))
        source = ROOT / relative
        if source.is_file():
            target = destination / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(source, target)


def plant(crate, bug):
    path = crate / bug["file"]
    text = path.read_text()
    count = text.count(bug["find"])
    if count != 1:
        raise SystemExit(f"{bug['id']}: the rule occurs {count} times, not once")
    path.write_text(text.replace(bug["find"], bug["replace"]))


def build(source, crate, name, target, log):
    target.mkdir(parents=True, exist_ok=True)
    seed = ROOT / "target" / "release"
    if seed.is_dir() and not (target / "release").exists():
        # A copy of the unchanged build keeps every registry dependency current.
        # GNU cp clones with --reflink. The macOS system cp clones with -c.
        command = (["/bin/cp", "-cR"] if pathlib.Path("/bin/cp").is_file()
                   and os.uname().sysname == "Darwin" else ["cp", "-R", "--reflink=auto"])
        subprocess.run([*command, str(seed), str(target / "release")], check=False)
    command = [
        "cargo", "build", "--release", "--offline",
        "--config", f'patch.crates-io.{name}.path="{crate}"',
    ]
    with log.open("w") as stream:
        subprocess.run(command, cwd=source, env=dict(os.environ, CARGO_TARGET_DIR=str(target)),
                       stdout=stream, stderr=subprocess.STDOUT, check=True)
    return target / "release" / "compiler-lab"


def campaign(binary, profile, arguments, out):
    started = time.monotonic()
    process = subprocess.run(
        [str(binary), "run", "--lane", "clif", "--generation", profile,
         "--cases", str(arguments.cases), "--size", str(arguments.size),
         "--seed", str(arguments.seed), "--timeout-ms", "120000", "--out", str(out)],
        capture_output=True, text=True,
    )
    elapsed = time.monotonic() - started
    out.parent.mkdir(parents=True, exist_ok=True)
    (out.parent / f"{out.name}.stderr").write_text(process.stderr)
    report_path = out / "campaign.json"
    if not report_path.is_file():
        return {"profile": profile, "error": process.stderr[-2000:], "exit_code": process.returncode}
    report = json.loads(report_path.read_text())
    first = None
    unexpected = set()
    for index, result in enumerate(report["results"]):
        outcomes = {observation["outcome"] for observation in result["observations"]}
        unexpected.update(outcomes - {"pass", "mismatch"})
        if first is None and "mismatch" in outcomes:
            first = index, result
    complete = report["completed_cases"] == arguments.cases
    record = {
        "profile": profile,
        "cases_run": report["completed_cases"],
        "failed_cases": report["failed_cases"],
        "unverified_cases": report["unverified_cases"],
        "detected": first is not None,
        "valid": complete and not unexpected and process.returncode == int(first is not None),
        "unexpected_outcomes": sorted(unexpected),
        "exit_code": process.returncode,
        "elapsed_seconds": round(elapsed, 3),
        "cases_per_hour": round(report["completed_cases"] * 3600 / elapsed) if elapsed else None,
        "report": str(report_path),
    }
    if first is not None:
        index, result = first
        record["cases_to_detection"] = index + 1
        record["first_failure"] = {
            "index": index,
            "seed": result["seed"],
            "backends": sorted({observation["backend"] for observation in result["observations"]
                                if observation["outcome"] == "mismatch"}),
        }
    return record


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bugs", default=str(ROOT / "nix" / "planted-bugs.json"))
    parser.add_argument("--only", action="append", default=[], help="Run only this bug id")
    parser.add_argument("--profiles", default="scalar,scalar-v2")
    parser.add_argument("--cases", type=int, default=200)
    parser.add_argument("--size", type=int, default=24)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--control", default=str(ROOT / "target" / "release" / "compiler-lab"),
                        help="The unchanged compiler-lab binary for the control campaigns")
    parser.add_argument("--work", default="/tmp/compiler-lab-planted")
    parser.add_argument("--out", required=True)
    arguments = parser.parse_args()
    out = pathlib.Path(arguments.out).resolve()
    out.mkdir(parents=True, exist_ok=False)
    work = pathlib.Path(arguments.work).resolve()
    work.mkdir(parents=True, exist_ok=True)
    profiles = arguments.profiles.split(",")
    definitions = json.loads(pathlib.Path(arguments.bugs).read_text())
    if definitions["schema"] != 1:
        raise SystemExit("The planted bug list holds an unknown schema")
    if "scalar-v2" not in profiles:
        parser.error("The profiles must include scalar-v2, which the controls gate")
    known = {bug["id"] for bug in definitions["bugs"]}
    if not known or set(arguments.only) - known:
        parser.error(f"Select a bug from {', '.join(sorted(known))}")
    report = {"schema": 1, "cases": arguments.cases, "size": arguments.size,
              "seed": arguments.seed, "profiles": profiles, "controls": [], "bugs": []}
    control = pathlib.Path(arguments.control)
    if not control.is_file():
        raise SystemExit(f"The control binary is absent at {control}. Run cargo build --release")
    for profile in profiles:
        record = campaign(control, profile, arguments, out / "control" / profile)
        report["controls"].append(record)
        if not record.get("valid") or record["detected"]:
            report["outcome"] = "fail"
            (out / "report.json").write_text(json.dumps(report, indent=2) + "\n")
            raise SystemExit(f"The unchanged build fails the {profile} control: {record}")
    source = work / "source"
    if source.exists():
        shutil.rmtree(source)
    copy_checkout(source)
    for bug in definitions["bugs"]:
        if arguments.only and bug["id"] not in arguments.only:
            continue
        crate = work / bug["id"] / f"{bug['crate']}-{bug['version']}"
        if crate.exists():
            shutil.rmtree(crate)
        shutil.copytree(crate_source(bug["crate"], bug["version"]), crate, symlinks=True)
        plant(crate, bug)
        started = time.monotonic()
        binary = build(source, crate, bug["crate"], work / bug["id"] / "target",
                       out / f"{bug['id']}-build.log")
        entry = {"id": bug["id"], "description": bug["description"], "file": bug["file"],
                 "build_seconds": round(time.monotonic() - started, 1), "campaigns": []}
        for profile in profiles:
            entry["campaigns"].append(campaign(binary, profile, arguments, out / bug["id"] / profile))
        entry["caught"] = all(record.get("valid") for record in entry["campaigns"]) and any(
            record["profile"] == "scalar-v2" and record["detected"] for record in entry["campaigns"]
        )
        report["bugs"].append(entry)
        (out / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    report["outcome"] = "pass" if all(bug["caught"] for bug in report["bugs"]) else "fail"
    (out / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps({bug["id"]: {record["profile"]: record.get("cases_to_detection")
                                  for record in bug["campaigns"]} for bug in report["bugs"]},
                     indent=2))
    return 0 if report["outcome"] == "pass" else 1


if __name__ == "__main__":
    raise SystemExit(main())
