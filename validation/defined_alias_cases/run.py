"""Generate, check, and replay the defined byte alias validation lane."""

import argparse
import hashlib
import platform
import sys
from pathlib import Path

from .cases import DIRECTED, GEOMETRIES, PROFILE, decode, encode, fields, fixed_cases, generate, geometry, interpret
from .emit import LANGUAGES
from .native import artifact_paths, build, build_commands, digest, observe, tool_identity

REPORT_VERSION = 1
FIXED_IDS = tuple(f"{kind}-{direction}" for kind in GEOMETRIES for direction in ("forward", "reverse"))
CHECK_OUTPUT = "report.json"
CONTROLS = (("rust", "stale"), ("c", "guard"))


def case_record(case_id, case):
    return dict(id=case_id, case=case, sha256=hashlib.sha256(encode(case)).hexdigest(),
                geometry=geometry(case), expected=interpret(case))


def target():
    return dict(system=platform.system(), release=platform.release(), machine=platform.machine(),
                byteorder=sys.byteorder, pointer_bits=sys.maxsize.bit_length() + 1)


def plan(cases):
    for case_id in cases:
        for language in LANGUAGES:
            yield case_id, language, "clean"
    for language, variant in CONTROLS:
        yield DIRECTED, language, variant


def job_id(case_id, language, variant):
    return f"{case_id}/{language}-{variant}"


def evaluate(root, cases, builds):
    def collect(case_id, language, variant):
        record = cases[case_id]
        return observe(root, record["case"], record["expected"], builds[job_id(case_id, language, variant)])

    checks = {case_id: {language: collect(case_id, language, "clean") for language in LANGUAGES}
              for case_id in cases}
    controls = {variant: collect(DIRECTED, language, variant) for language, variant in CONTROLS}
    restored = {language: collect(DIRECTED, language, "clean") for language in LANGUAGES}
    directed = cases[DIRECTED]
    witnesses = directed["geometry"]["partial_access_witnesses"]
    stale, guard = controls["stale"], controls["guard"]
    guard_difference = [dict(offset=15, expected="0f", actual="0e")]
    verdicts = {
        "clean": all(run["status"] == "match" for case in checks.values() for run in case.values()),
        "directed_partial_overlap": (directed["geometry"]["kind"] == "partial-overlap"
                                     and directed["geometry"]["shared_bytes"] == 5
                                     and witnesses == [dict(store=0, load=1, shared_bytes=2,
                                                            store_range=[3, 7], load_range=[5, 9])]
                                     and directed["expected"][0]["scalar"] == "0000000008074433"),
        "stale_scalar_only": (stale["status"] == "mismatch"
                              and all(not row["scalar_match"] and row["bytes_match"]
                                      and row["scalar"] == "0000000008070605" for row in stale["rows"])),
        "guard_byte_only": (guard["status"] == "mismatch"
                            and all(row["scalar_match"] and not row["bytes_match"]
                                    and row["byte_differences"] == guard_difference for row in guard["rows"])),
        "restored": all(run["status"] == "match" for run in restored.values()),
    }
    return dict(status="pass" if all(verdicts.values()) else "fail", verdicts=verdicts,
                observations=dict(clean=checks, controls=controls, restored=restored))


def check(root, *, saved=None, cc="cc", rustc="rustc"):
    root = Path(root).resolve()
    cases = fixed_cases()
    if saved is not None:
        cases["saved"] = saved
    cases = {case_id: case_record(case_id, case) for case_id, case in cases.items()}
    root.mkdir(parents=True, exist_ok=True)
    if any(root.iterdir()):
        raise ValueError("native check requires an empty output directory")
    tools = dict(c=tool_identity(cc, "c", root=root), rust=tool_identity(rustc, "rust", root=root))
    builds = {}
    for case_id, language, variant in plan(cases):
        builds[job_id(case_id, language, variant)] = build(
            root, case_id, cases[case_id]["case"], language, variant, tools[language],
        )
    report = dict(profile=PROFILE, version=REPORT_VERSION, target=target(), tools=tools,
                  cases=list(cases.values()), builds=builds, **evaluate(root, cases, builds))
    (root / CHECK_OUTPUT).write_bytes(encode(report))
    return report


def verify_build(root, record, case_id, language, variant, tool):
    fields(record, ("status", "commands", "results", "artifacts"), "build record")
    if record["status"] != "ready":
        raise ValueError(f"no complete build for {job_id(case_id, language, variant)}")
    paths = artifact_paths(case_id, language, variant)
    if record["commands"] != build_commands(paths, language, tool["path"]):
        raise ValueError(f"build command mismatch for {job_id(case_id, language, variant)}")
    if (not isinstance(record["results"], list) or len(record["results"]) != 2
            or any(not isinstance(run, dict) or type(run.get("exit_code")) is not int or run["exit_code"] != 0
                   for run in record["results"])):
        raise ValueError(f"invalid build results for {job_id(case_id, language, variant)}")
    fields(record["artifacts"], paths, "artifacts")
    for key, relative in paths.items():
        artifact = record["artifacts"][key]
        fields(artifact, ("path", "sha256"), "artifact")
        path = root / relative
        if artifact["path"] != relative or path.resolve() != path or not path.is_file():
            raise ValueError(f"invalid or missing artifact: {relative}")
        if artifact["sha256"] != digest(path):
            raise ValueError(f"artifact hash mismatch: {relative}")


def replay(root):
    """Re-execute a trusted receipt without generating cases or rebuilding binaries."""
    root = Path(root).resolve()
    saved = decode((root / CHECK_OUTPUT).read_bytes())
    fields(saved, ("profile", "version", "target", "tools", "cases", "builds", "status", "verdicts", "observations"),
           "report")
    if saved["profile"] != PROFILE or type(saved["version"]) is not int or saved["version"] != REPORT_VERSION:
        raise ValueError("unsupported replay profile or version")
    if saved["target"] != target():
        raise ValueError("native target identity mismatch")
    cases = {}
    if not isinstance(saved["cases"], list) or len(saved["cases"]) not in (len(FIXED_IDS), len(FIXED_IDS) + 1):
        raise ValueError("invalid saved case list")
    for case_id, record in zip((*FIXED_IDS, "saved"), saved["cases"]):
        fields(record, ("id", "case", "sha256", "geometry", "expected"), "case record")
        expected = case_record(case_id, record["case"])
        if encode(expected) != encode(record):
            raise ValueError(f"saved case, geometry or oracle mismatch: {case_id}")
        cases[case_id] = record

    tools = saved["tools"]
    fields(tools, LANGUAGES, "compiler identities")
    for language, tool in tools.items():
        if not isinstance(tool, dict) or not isinstance(tool.get("path"), str) or tool.get("status") != "available":
            raise ValueError(f"no retained compiler identity: {language}")
        if tool_identity(tool["path"], language, root=root) != tool:
            raise ValueError(f"compiler identity mismatch: {language}")

    builds = saved["builds"]
    fields(builds, (job_id(*job) for job in plan(cases)), "builds")
    for case_id, language, variant in plan(cases):
        verify_build(root, builds[job_id(case_id, language, variant)], case_id, language, variant, tools[language])
    report = dict(saved, **evaluate(root, cases, builds))
    if encode(report) != encode(saved):
        raise ValueError("replay observations differ from the saved report")
    return report


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    gen = commands.add_parser("generate", help="save a deterministic case")
    gen.add_argument("--seed", type=int, default=0)
    gen.add_argument("--geometry", choices=GEOMETRIES, default="partial-overlap")
    gen.add_argument("--rows", type=int, default=8)
    gen.add_argument("--reverse", action="store_true")
    gen.add_argument("--out", type=Path, required=True)
    native = commands.add_parser("check", help="build and check the fixed native corpus and its controls")
    native.add_argument("--case", type=Path, help="optional saved case to check with the fixed corpus")
    native.add_argument("--cc", default="cc")
    native.add_argument("--rustc", default="rustc")
    native.add_argument("--out", type=Path, required=True, help="empty directory for artifacts and report.json")
    again = commands.add_parser("replay", help="verify hashes and execute a trusted native report again")
    again.add_argument("root", type=Path, help="directory from check")
    again.add_argument("--out", type=Path, help="write the reproduced report to a separate file")
    args = parser.parse_args(argv)
    try:
        if args.command == "generate":
            args.out.write_bytes(encode(generate(args.seed, args.geometry, args.rows, args.reverse)))
            return 0
        if args.command == "check":
            case = decode(args.case.read_bytes()) if args.case is not None else None
            if args.case is not None and case is None:
                raise ValueError("expected a saved case object, not null")
            report = check(args.out, saved=case, cc=args.cc, rustc=args.rustc)
            print(f"{report['status']}: {args.out / CHECK_OUTPUT}")
        else:
            if args.out is not None and args.out.resolve() == (args.root / CHECK_OUTPUT).resolve():
                raise ValueError("replay output must not replace the original report")
            report = replay(args.root)
            if args.out is None:
                sys.stdout.write(encode(report).decode())
            else:
                args.out.write_bytes(encode(report))
        return 0 if report["status"] == "pass" else 1
    except (OSError, ValueError) as exc:
        print(f"defined alias cases: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
