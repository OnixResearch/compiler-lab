#!/usr/bin/env python3
"""Generate one SystemVerilog candidate with ast-grep and admit its RTL.

The runner checks the pinned grammar and engine, loads the native parser,
rewrites the reference assignment, and sends the candidate through the
existing simulation and Yosys equivalence lane. Control candidates must fail.
"""

import argparse
import hashlib
import json
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
LANE = Path(__file__).resolve().parent


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write_json(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2) + "\n")


def run(command, cwd=None, check=True):
    completed = subprocess.run(command, cwd=cwd, capture_output=True, text=True)
    if check and completed.returncode != 0:
        raise SystemExit(
            f"The command failed: {' '.join(str(item) for item in command)}\n"
            f"{completed.stdout}\n{completed.stderr}"
        )
    return completed


def fail(out, outcome, detail, **extra):
    receipt = {"schema": 1, "issue": 113, "outcome": outcome, "detail": detail}
    receipt.update(extra)
    write_json(out, receipt)
    print(json.dumps({"outcome": outcome, "detail": detail}))
    return 1


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--manifest", type=Path, default=LANE / "manifest.json")
    parser.add_argument(
        "--grammar-root",
        type=Path,
        default=ROOT / ".tools/tree-sitter-systemverilog",
    )
    parser.add_argument("--ast-grep", type=Path, default=ROOT / ".tools/bin/ast-grep")
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/compiler-lab")
    parser.add_argument("--cc", default="cc")
    parser.add_argument("--run-dir", type=Path, default=LANE / "run")
    parser.add_argument("--out", type=Path, default=LANE / "receipt.json")
    options = parser.parse_args()

    manifest_bytes = options.manifest.read_bytes()
    manifest = json.loads(manifest_bytes)
    grammar = manifest["grammar"]
    engine = manifest["engine"]

    for path, name in (
        (options.grammar_root, "grammar"),
        (options.ast_grep, "ast-grep"),
        (options.binary, "compiler-lab"),
    ):
        if not path.exists():
            return fail(options.out, "unavailable", f"The {name} path is absent at {path}")

    head = run(
        ["git", "-C", str(options.grammar_root), "rev-parse", "HEAD"]
    ).stdout.strip()
    if head != grammar["revision"]:
        return fail(
            options.out,
            "fail",
            "The grammar revision differs",
            expected=grammar["revision"],
            actual=head,
        )
    parser_path = options.grammar_root / "src/parser.c"
    if not parser_path.is_file() or sha256(parser_path) != grammar["parser_sha256"]:
        return fail(options.out, "fail", "The grammar parser identity differs")
    if sha256(options.ast_grep) != engine["sha256"]:
        return fail(options.out, "fail", "The ast-grep identity differs")
    version = run([str(options.ast_grep), "--version"]).stdout.strip()
    if version != engine["version"]:
        return fail(
            options.out,
            "fail",
            "The ast-grep version differs",
            expected=engine["version"],
            actual=version,
        )

    if options.run_dir.exists():
        shutil.rmtree(options.run_dir)
    options.run_dir.mkdir(parents=True)
    library = options.run_dir / "systemverilog.dylib"
    run(
        [
            options.cc,
            "-shared",
            "-fPIC",
            "-I",
            str(options.grammar_root / "src"),
            str(parser_path),
            "-o",
            str(library),
        ]
    )
    config = options.run_dir / "sgconfig.yml"
    config.write_text(
        "ruleDirs: []\n"
        "customLanguages:\n"
        "  systemverilog:\n"
        f"    libraryPath: {library}\n"
        "    extensions: [sv, v]\n"
        f"    expandoChar: {grammar['expando_char']}\n"
    )

    rule = LANE / manifest["rule"]
    reference = LANE / manifest["reference"]
    candidate = LANE / manifest["candidate"]
    scan = run(
        [
            str(options.ast_grep),
            "scan",
            "--config",
            str(config),
            "--custom-languages",
            "allow",
            "--rule",
            str(rule),
            "--json",
            str(reference),
        ]
    )
    matches = json.loads(scan.stdout)
    fixtures = {}
    for name, relative in manifest["fixtures"].items():
        completed = run(
            [
                str(options.ast_grep),
                "scan",
                "--config",
                str(config),
                "--custom-languages",
                "allow",
                "--rule",
                str(rule),
                "--json",
                str(LANE / relative),
            ],
            check=False,
        )
        if completed.returncode != 0:
            return fail(
                options.out,
                "fail",
                f"The {name} fixture scan failed",
                stderr=completed.stderr[-2000:],
            )
        found = json.loads(completed.stdout)
        expected = manifest["fixture_expectations"][name]
        outcome = "match" if len(found) == 1 else "ambiguous" if found else "no_match"
        fixtures[name] = {
            "path": relative,
            "sha256": sha256(LANE / relative),
            "matches": len(found),
            "expected": expected,
            "outcome": outcome,
        }
        if len(found) != expected:
            return fail(
                options.out,
                "fail",
                f"The {name} fixture matched {len(found)} times, not {expected}",
                fixtures=fixtures,
            )

    header_rule = LANE / manifest["header_control"]
    header_scan = run(
        [
            str(options.ast_grep),
            "scan",
            "--config",
            str(config),
            "--custom-languages",
            "allow",
            "--rule",
            str(header_rule),
            "--json",
            str(reference),
        ],
        check=False,
    )
    header_matches = json.loads(header_scan.stdout) if header_scan.returncode == 0 else []
    if len(header_matches) != 1 or header_matches[0]["text"].startswith("assign out = "):
        return fail(
            options.out,
            "fail",
            "The header edit control was not rejected",
            matches=header_matches,
        )
    header_control = {
        "path": manifest["header_control"],
        "sha256": sha256(header_rule),
        "matches": 1,
        "outcome": "rejected",
        "text": header_matches[0]["text"][:120],
    }

    unsupported_controls = []
    for language in manifest["unsupported_languages"]:
        unsupported_rule = options.run_dir / f"unsupported-{language}.yml"
        unsupported_rule.write_text(
            f"id: unsupported-{language}\n"
            f"language: {language}\n"
            "severity: hint\n"
            "message: This language is not registered for the HDL pilot.\n"
            "rule:\n"
            "  pattern: $A\n"
        )
        unsupported = run(
            [
                str(options.ast_grep),
                "scan",
                "--config",
                str(config),
                "--custom-languages",
                "allow",
                "--rule",
                str(unsupported_rule),
                "--json",
                str(reference),
            ],
            check=False,
        )
        if unsupported.returncode == 0:
            return fail(
                options.out,
                "fail",
                f"The unregistered {language} language was accepted",
            )
        unsupported_controls.append(
            {
                "language": language,
                "outcome": "rejected",
                "exit_code": unsupported.returncode,
                "detail": "ast-grep rejects an unregistered language",
            }
        )

    if len(matches) != 1:
        return fail(
            options.out,
            "fail",
            "The rule did not match exactly once",
            matches=len(matches),
        )
    match = matches[0]
    span = match.get("replacementOffsets") or match["range"]["byteOffset"]
    replacement = match.get("replacement")
    if not replacement:
        return fail(options.out, "fail", "The rule supplied no replacement")
    source = reference.read_text()
    old = source[span["start"] : span["end"]]
    if old == replacement:
        return fail(options.out, "fail", "The rule did not change the matched bytes")
    generated = source[: span["start"]] + replacement + source[span["end"] :]
    generated_path = options.run_dir / "candidate.sv"
    generated_path.write_text(generated)
    if generated != candidate.read_text():
        return fail(
            options.out,
            "fail",
            "The generated candidate differs from the retained candidate",
            generated_sha256=hashlib.sha256(generated.encode()).hexdigest(),
            retained_sha256=sha256(candidate),
        )

    rtl_out = options.run_dir / "rtl"
    rtl = run(
        [
            str(options.binary),
            "validate",
            "rtl-equivalence",
            "--reference",
            str(reference),
            "--candidate",
            str(generated_path),
            "--module",
            manifest["module"],
            "--contract",
            manifest["contract"],
            "--out",
            str(rtl_out),
        ],
        check=False,
    )
    rtl_report = json.loads((rtl_out / "report.json").read_text())
    if rtl_report.get("outcome") != "pass":
        return fail(
            options.out,
            "fail",
            "The generated candidate did not pass the RTL lane",
            report=rtl_report,
        )

    controls = {}
    for name, relative in manifest["controls"].items():
        control_out = options.run_dir / f"control-{name}"
        control = run(
            [
                str(options.binary),
                "validate",
                "rtl-equivalence",
                "--reference",
                str(reference),
                "--candidate",
                str(LANE / relative),
                "--module",
                manifest["module"],
                "--contract",
                manifest["contract"],
                "--out",
                str(control_out),
            ],
            check=False,
        )
        report = json.loads((control_out / "report.json").read_text())
        controls[name] = {
            "path": relative,
            "sha256": sha256(LANE / relative),
            "outcome": report.get("outcome"),
            "observations": report.get("observations"),
        }
        if report.get("outcome") == "pass":
            return fail(
                options.out,
                "fail",
                f"The {name} control passed the RTL lane",
                control=controls[name],
            )

    noop_rule = options.run_dir / "noop.yml"
    noop_rule.write_text(
        "id: shift-noop\n"
        "language: systemverilog\n"
        "severity: hint\n"
        "message: Propose an unchanged assignment.\n"
        "rule:\n"
        "  pattern: assign out = $unsigned($signed($A) >>> $B[5:0]);\n"
        "fix: assign out = $unsigned($signed($A) >>> $B[5:0]);\n"
    )
    noop_scan = run(
        [
            str(options.ast_grep),
            "scan",
            "--config",
            str(config),
            "--custom-languages",
            "allow",
            "--rule",
            str(noop_rule),
            "--json",
            str(reference),
        ]
    )
    noop_matches = json.loads(noop_scan.stdout)
    if len(noop_matches) != 1:
        return fail(options.out, "fail", "The no-op rule did not match exactly once")
    noop_span = noop_matches[0].get("replacementOffsets") or noop_matches[0]["range"]["byteOffset"]
    noop_old = source[noop_span["start"] : noop_span["end"]]
    noop_new = noop_matches[0].get("replacement")
    if noop_new != noop_old:
        return fail(options.out, "fail", "The no-op control changed the source")

    commit = run(["git", "-C", str(ROOT), "rev-parse", "HEAD"]).stdout.strip()
    receipt = {
        "schema": 1,
        "issue": 113,
        "outcome": "pass",
        "commit": commit,
        "manifest_sha256": hashlib.sha256(manifest_bytes).hexdigest(),
        "grammar": {
            "repository": grammar["repository"],
            "revision": head,
            "language": grammar["language"],
            "parser_sha256": grammar["parser_sha256"],
            "library_sha256": sha256(library),
        },
        "engine": {
            "path": str(options.ast_grep.relative_to(ROOT)),
            "version": version,
            "sha256": engine["sha256"],
        },
        "rule": {
            "path": manifest["rule"],
            "sha256": sha256(rule),
        },
        "match": {
            "start": match["range"]["byteOffset"]["start"],
            "end": match["range"]["byteOffset"]["end"],
            "text": match["text"],
            "replacement": replacement,
        },
        "reference": {
            "path": manifest["reference"],
            "sha256": sha256(reference),
        },
        "candidate": {
            "path": manifest["candidate"],
            "sha256": sha256(candidate),
            "generated_sha256": sha256(generated_path),
        },
        "rtl": {
            "outcome": rtl_report["outcome"],
            "binding_sha256": rtl_report["request"]["binding_sha256"],
            "observations": rtl_report["observations"],
            "tools": rtl_report["tools"],
        },
        "fixtures": fixtures,
        "header_control": header_control,
        "unsupported_controls": unsupported_controls,
        "unsupported_languages": manifest["unsupported_languages"],
        "controls": controls,
        "noop_control": {
            "outcome": "rejected",
            "text": noop_old,
            "replacement": noop_new,
        },
        "limits": [
            "The grammar is a custom native parser loaded by ast-grep.",
            "The rule matches one full assignment statement.",
            "The candidate changes one part select into an explicit mask.",
            "Simulation and Yosys equivalence cover the supplied RTL only.",
            "The pilot does not prove the SystemVerilog grammar or ast-grep.",
        ],
    }
    write_json(options.out, receipt)
    print(json.dumps({"outcome": "pass", "candidate": receipt["candidate"]["sha256"]}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
