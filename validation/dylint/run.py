#!/usr/bin/env python3
"""Run the pinned Dylint diagnostics and proposal pilot."""

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

SCHEMA = "compiler-lab.dylint-receipt/v1"
PROFILE_SCHEMA = "compiler-lab.dylint-profile/v1"
ROOT = Path(__file__).resolve().parent.parent.parent


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def dir_size(path):
    return sum(entry.stat().st_size for entry in Path(path).rglob("*") if entry.is_file())


def parse_findings(stdout, *, rustc=False):
    findings = []
    for line in stdout.splitlines():
        if not line.startswith("{"):
            continue
        record = json.loads(line)
        if rustc:
            if record.get("$message_type") != "diagnostic":
                continue
            message = record
        else:
            if record.get("reason") != "compiler-message":
                continue
            message = record.get("message") or {}
        code = (message.get("code") or {}).get("code")
        spans = message.get("spans") or []
        primary = next((span for span in spans if span.get("is_primary")), spans[0] if spans else {})
        suggestions = []
        suggestion_spans = list(spans)
        for child in message.get("children") or []:
            suggestion_spans.extend(child.get("spans") or [])
        for span in suggestion_spans:
            if span.get("suggested_replacement") is not None:
                suggestions.append(
                    {
                        "replacement": span.get("suggested_replacement"),
                        "applicability": span.get("suggestion_applicability"),
                        "span": {
                            "byte_start": span.get("byte_start"),
                            "byte_end": span.get("byte_end"),
                            "line_start": span.get("line_start"),
                            "line_end": span.get("line_end"),
                            "file_name": span.get("file_name"),
                        },
                    }
                )
        for group in message.get("suggestions") or []:
            for edit in group.get("suggestions") or []:
                suggestions.append(
                    {
                        "replacement": edit.get("suggested_replacement"),
                        "applicability": edit.get("applicability"),
                        "span": edit.get("span") or {},
                    }
                )
        findings.append(
            {
                "level": message.get("level"),
                "code": code,
                "message": message.get("message"),
                "file": primary.get("file_name"),
                "line": primary.get("line_start"),
                "spans": len(spans),
                "suggestions": suggestions,
            }
        )
    return findings


def apply_suggestion(data, finding, expected_sha256, file_name):
    """Return UTF-8 text only for the exact diagnostic input and one usable edit."""
    if hashlib.sha256(data).hexdigest() != expected_sha256:
        return None, "stale-source"
    suggestions = finding.get("suggestions") or []
    if not suggestions:
        return None, "missing"
    if len(suggestions) != 1:
        return None, "ambiguous"
    edit = suggestions[0]
    span = edit.get("span") or {}
    if span.get("file_name") != file_name:
        return None, "wrong-file"
    if edit.get("applicability") != "MachineApplicable":
        return None, "not-machine-applicable"
    start = span.get("byte_start")
    end = span.get("byte_end")
    replacement = edit.get("replacement")
    if type(start) is not int or type(end) is not int or not isinstance(replacement, str):
        return None, "unmappable"
    if start < 0 or end < start or end > len(data):
        return None, "unmappable"
    try:
        # Decode each slice so neither endpoint can split a UTF-8 character.
        before = data[:start].decode()
        data[start:end].decode()
        after = data[end:].decode()
        replacement.encode()
    except UnicodeError:
        return None, "invalid-utf8"
    return before + replacement + after, None


def run_dylint(cargo, fixture, lint_path, pattern, env, timeout, out_dir, label):
    command = [cargo, "dylint", "--path", str(lint_path)]
    if pattern:
        command += ["--pattern", pattern]
    command += [
        "--manifest-path",
        str(fixture / "Cargo.toml"),
        "--",
        "--message-format=json",
    ]
    out_dir.mkdir(parents=True, exist_ok=True)
    json_path = out_dir / f"{label}.json"
    error_path = out_dir / f"{label}.err"
    try:
        result = subprocess.run(
            command,
            cwd=fixture,
            env=env,
            capture_output=True,
            text=True,
            timeout=timeout,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return {
            "label": label,
            "outcome": "timeout",
            "exit": None,
            "findings": [],
            "command": command,
        }
    json_path.write_text(result.stdout)
    error_path.write_text(result.stderr)
    try:
        findings = parse_findings(result.stdout)
    except json.JSONDecodeError:
        return {
            "label": label,
            "outcome": "malformed",
            "exit": result.returncode,
            "findings": [],
            "command": command,
            "json": str(json_path.relative_to(ROOT)),
            "json_sha256": digest(json_path),
        }
    outcome = "complete" if result.returncode == 0 else "nonzero"
    return {
        "label": label,
        "outcome": outcome,
        "exit": result.returncode,
        "findings": findings,
        "command": command,
        "json": str(json_path.relative_to(ROOT)),
        "json_sha256": digest(json_path),
        "stderr": result.stderr.strip().splitlines()[-3:],
    }


def cargo_run(cargo, fixture, env, timeout):
    result = subprocess.run(
        [cargo, "run", "--offline", "--quiet"],
        cwd=fixture,
        env=env,
        capture_output=True,
        text=True,
        timeout=timeout,
        check=False,
    )
    return result.returncode, result.stdout.strip()


def rustc_control(rustup, toolchain, timeout):
    fixture = Path(__file__).with_name("e0384.rs")
    file_name = fixture.name
    command = [rustup, "run", toolchain, "rustc", "--error-format=json", file_name, "-o", "answer"]
    report = {"status": "fail", "command": command}
    with tempfile.TemporaryDirectory(prefix="dylint-e0384-") as tmp:
        root = Path(tmp)
        original = root / file_name
        shutil.copyfile(fixture, original)
        expected = digest(original)
        report["source_sha256"] = expected
        report["source"] = original.read_bytes().decode()
        try:
            failed = subprocess.run(command, cwd=root, capture_output=True, timeout=timeout)
            raw = failed.stderr.decode()
            report.update(original_exit=failed.returncode, diagnostic=raw,
                          diagnostic_sha256=hashlib.sha256(failed.stderr).hexdigest())
            errors = [f for f in parse_findings(raw, rustc=True) if f["code"] == "E0384" and f["level"] == "error"]
            if failed.returncode != 1 or len(errors) != 1:
                report["error"] = "expected one E0384 error and rustc exit 1"
                return report
            finding = errors[0]
            copy_dir = root / "edited"
            copy_dir.mkdir()
            candidate = copy_dir / file_name
            shutil.copyfile(original, candidate)
            data = candidate.read_bytes()
            text, error = apply_suggestion(data, finding, expected, file_name)
            if error:
                report["error"] = error
                return report
            edit = finding["suggestions"][0]
            report["selected_edit"] = edit
            if edit["span"]["byte_start"] != edit["span"]["byte_end"] or edit["replacement"] != "mut ":
                report["error"] = "expected mut insertion"
                return report
            stale = data + b"// stale\n"
            rejected, error = apply_suggestion(stale, finding, expected, file_name)
            report.update(stale_sha256=hashlib.sha256(stale).hexdigest(), stale_error=error,
                          stale_rejected=rejected is None and error == "stale-source")
            candidate.write_bytes(text.encode())
            report["edited_sha256"] = digest(candidate)
            built = subprocess.run(command, cwd=copy_dir, capture_output=True, timeout=timeout)
            report["edited_exit"] = built.returncode
            if built.returncode != 0:
                report["error"] = built.stderr.decode()
                return report
            result = subprocess.run([str(copy_dir / "answer")], cwd=copy_dir, capture_output=True, timeout=timeout)
            report.update(program_exit=result.returncode, stdout_hex=result.stdout.hex(),
                          stdout_sha256=hashlib.sha256(result.stdout).hexdigest())
            if result.returncode == 0 and result.stdout == b"42\n" and report["stale_rejected"]:
                report["status"] = "pass"
        except (OSError, ValueError, subprocess.TimeoutExpired) as exc:
            report["error"] = str(exc)
    return report


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--dylint-root", default=".tools/dylint")
    parser.add_argument("--compiler-lab", default="target/debug/compiler-lab")
    parser.add_argument("--out")
    parser.add_argument("--rustc-only", action="store_true", help="run only the pinned E0384 proposal gate")
    parser.add_argument("--timeout", type=float, default=300)
    parser.add_argument("--replay", default="")
    parser.add_argument("--max-storage-mib", type=int, default=4096)
    args = parser.parse_args()

    lane = Path(__file__).resolve().parent
    default_out = "runs/dylint/e0384.json" if args.rustc_only else "validation/dylint/receipt.json"
    out = ROOT / (args.out or default_out)
    profile = json.loads((lane / "profile.json").read_text())
    if profile.get("schema") != PROFILE_SCHEMA:
        sys.exit("unexpected profile schema")
    if args.rustc_only:
        report = rustc_control("rustup", profile["toolchain"], args.timeout)
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(json.dumps(report, indent=2) + "\n")
        print(f"E0384: {report['status']}, report: {out}")
        sys.exit(0 if report["status"] == "pass" else 1)
    dylint_root = Path(args.dylint_root)
    if not dylint_root.is_absolute():
        dylint_root = ROOT / dylint_root
    cargo_dylint = dylint_root / "bin" / "cargo-dylint"
    dylint_link = dylint_root / "bin" / "dylint-link"
    if not cargo_dylint.is_file() or not dylint_link.is_file():
        sys.exit(f"missing Dylint binaries under {dylint_root}")
    cargo = shutil.which("cargo")
    rustup = shutil.which("rustup")
    if cargo is None or rustup is None:
        sys.exit("missing cargo or rustup")
    toolchain = profile["toolchain"]
    version_result = subprocess.run(
        [rustup, "run", toolchain, "rustc", "--version"],
        capture_output=True,
        text=True,
        check=False,
    )
    rustc_version = version_result.stdout.strip()
    components = subprocess.run(
        [rustup, "component", "list", "--toolchain", toolchain, "--installed"],
        capture_output=True,
        text=True,
        check=False,
    ).stdout.splitlines()
    if version_result.returncode != 0 or "nightly" not in rustc_version:
        sys.exit(f"wrong toolchain: {rustc_version}")
    if not any("rustc-dev" in item for item in components):
        sys.exit("missing rustc-dev component")
    rustc_info = subprocess.run(
        [rustup, "run", toolchain, "rustc", "-vV"],
        capture_output=True,
        text=True,
        check=False,
    ).stdout
    target = ""
    for line in rustc_info.splitlines():
        if line.startswith("host:"):
            target = line.split(":", 1)[1].strip()

    work = ROOT / "runs" / "dylint" / target
    shutil.rmtree(work, ignore_errors=True)
    work.mkdir(parents=True)
    template = work / "fixture"
    shutil.copytree(lane / "fixtures", template)
    cargo_target = work / "cargo-target"
    env = os.environ.copy()
    # Let each fixture select its declared toolchain, including the absent-tool control.
    env.pop("RUSTUP_TOOLCHAIN", None)
    env["RUSTUP_AUTO_INSTALL"] = "0"
    env["PATH"] = str(dylint_root / "bin") + os.pathsep + env.get("PATH", "")
    env["CARGO_TARGET_DIR"] = str(cargo_target)
    lints = lane / "lints"
    empty_lints = lints / "empty_lint"

    source_name = "src/main.rs"
    expected_sha256 = digest(template / source_name)
    main_result = run_dylint(
        cargo,
        template,
        lints,
        "*",
        env,
        args.timeout,
        work / "reports",
        "main",
    )
    findings = main_result["findings"]
    effect = [finding for finding in findings if finding["code"] == profile["lints"]["effect"]]
    manual = [finding for finding in findings if finding["code"] == profile["lints"]["manual"]]
    effect_lines = [finding["line"] for finding in effect]
    manual_suggestion = (
        manual[0]["suggestions"][0]["replacement"]
        if manual and manual[0]["suggestions"]
        else None
    )
    parts = [finding for finding in findings if finding["code"] == profile["lints"]["parts"]]
    parts_suggestions = len(parts[0]["suggestions"]) if parts else 0
    accepted_main = (
        main_result["outcome"] == "complete"
        and len(effect) == profile["expected_effect"]
        and effect_lines == profile["effect_lines"]
        and len(manual) == profile["expected_manual"]
        and manual[0]["line"] == profile["manual_line"]
        and manual_suggestion == "42"
        and len(parts) == profile["expected_parts"]
        and parts[0]["line"] == profile["parts_line"]
        and parts_suggestions == 2
    )

    if args.replay:
        previous = json.loads(Path(args.replay).read_text())
        checks = {
            "schema": previous.get("schema") == SCHEMA,
            "profile_sha256": previous["profile"]["sha256"]
            == digest(lane / "profile.json"),
            "fixture_sha256": previous["profile"]["fixture_sha256"]
            == digest(lane / "fixtures" / "src" / "main.rs"),
            "cargo_dylint_sha256": previous["toolchain"]["cargo_dylint_sha256"]
            == digest(cargo_dylint),
            "dylint_link_sha256": previous["toolchain"]["dylint_link_sha256"]
            == digest(dylint_link),
            "rustc": previous["toolchain"]["rustc"] == rustc_version,
            "target": previous["toolchain"]["target"] == target,
            "outcome": previous["main"]["outcome"] == main_result["outcome"],
            "command": previous["main"]["command"] == main_result["command"],
            "findings": previous["main"]["findings"] == main_result["findings"],
        }
        ok = all(checks.values())
        print(f"replay: {ok}, checks={checks}")
        if not ok:
            sys.exit(1)
        return

    empty_result = run_dylint(
        cargo,
        template,
        empty_lints,
        None,
        env,
        args.timeout,
        work / "reports",
        "empty",
    )
    empty_findings = empty_result["findings"]
    empty_rejected = len(empty_findings) == 0

    compile_fixture = work / "fixtures" / "compile"
    shutil.copytree(lane / "fixtures", compile_fixture)
    compile_source = compile_fixture / "src" / "main.rs"
    compile_text = compile_source.read_text().replace("    41 + 1", "    41 +")
    compile_source.write_text(compile_text)
    compile_result = run_dylint(
        cargo,
        compile_fixture,
        lints,
        "*",
        env,
        args.timeout,
        work / "reports",
        "compile",
    )
    compile_rejected = compile_result["outcome"] in ("nonzero", "malformed")

    deny_fixture = work / "fixtures" / "deny"
    shutil.copytree(lane / "fixtures", deny_fixture)
    deny_source = deny_fixture / "src" / "main.rs"
    deny_source.write_text(
        "#![deny(non_local_effect_before_unhandled_error)]\n" + deny_source.read_text()
    )
    deny_result = run_dylint(
        cargo,
        deny_fixture,
        lints,
        "*",
        env,
        args.timeout,
        work / "reports",
        "deny",
    )
    deny_effect = [
        finding
        for finding in deny_result["findings"]
        if finding["code"] == profile["lints"]["effect"]
    ]
    deny_accepted = deny_result["outcome"] == "nonzero" and len(deny_effect) == 5

    timeout_result = run_dylint(
        cargo,
        template,
        lints,
        "*",
        env,
        0.001,
        work / "reports",
        "timeout",
    )

    stable_fixture = work / "fixtures" / "stable"
    shutil.copytree(lane / "fixtures", stable_fixture)
    (stable_fixture / "rust-toolchain.toml").write_text(
        '[toolchain]\nchannel = "nightly-2020-01-01"\ncomponents = ["llvm-tools-preview"]\n'
    )
    stable_result = run_dylint(
        cargo,
        stable_fixture,
        lints,
        "*",
        env,
        args.timeout,
        work / "reports",
        "stable",
    )
    stable_rejected = stable_result["outcome"] != "complete"

    missing_result = run_dylint(
        cargo,
        template,
        lints / "missing",
        None,
        env,
        args.timeout,
        work / "reports",
        "missing",
    )
    missing_rejected = missing_result["outcome"] in ("nonzero", "malformed", "timeout")

    try:
        parse_findings('{"reason":"compiler-message"}\n{"reason":')
        malformed_rejected = False
    except json.JSONDecodeError:
        malformed_rejected = True
    crash_script = work / "crash-cargo.sh"
    crash_script.write_text(
        "#!/bin/sh\n"
        "printf '%s\\n' '{\"reason\":\"compiler-message\",\"message\":{\"level\":\"warning\",\"message\":\"manual answer expression\",\"code\":{\"code\":\"manual_answer\"},\"spans\":[],\"children\":[]}}'\n"
        "exit 1\n"
    )
    crash_script.chmod(0o755)
    crash_result = run_dylint(
        str(crash_script),
        template,
        lints,
        "*",
        env,
        args.timeout,
        work / "reports",
        "crash",
    )
    crash_rejected = (
        crash_result["outcome"] != "complete" and bool(crash_result["findings"])
    )

    suggested_fixture = work / "gate" / "suggested"
    shutil.copytree(template, suggested_fixture)
    source = (suggested_fixture / source_name).read_bytes()
    original_exit, original_output = cargo_run(cargo, template, env, args.timeout)
    suggested, suggestion_error = (
        apply_suggestion(source, manual[0], expected_sha256, source_name)
        if len(manual) == 1 else (None, "ambiguous" if manual else "missing")
    )
    gate = {
        "source_sha256": expected_sha256,
        "original_exit": original_exit,
        "original_output": original_output,
        "suggestion": manual_suggestion,
        "suggestion_error": suggestion_error,
    }
    if suggested is not None:
        (suggested_fixture / source_name).write_bytes(suggested.encode())
        suggested_exit, suggested_output = cargo_run(cargo, suggested_fixture, env, args.timeout)
        gate["suggested_exit"] = suggested_exit
        gate["suggested_output"] = suggested_output
        gate["suggested_accepted"] = suggested_exit == 0 and suggested_output == "42"
        (suggested_fixture / "src" / "main.rs").write_text(suggested.replace("42", "43", 1))
        wrong_exit, wrong_output = cargo_run(cargo, suggested_fixture, env, args.timeout)
        gate["wrong_output"] = wrong_output
        gate["wrong_rejected"] = wrong_output != "42"
        source_fuzz = work / "gate" / "source-fuzz"
        source_fuzz.mkdir(parents=True, exist_ok=True)
        correct_fixture = work / "gate" / "correct"
        shutil.copytree(template, correct_fixture)
        (correct_fixture / "src" / "main.rs").write_text(suggested)
        shutil.copytree(correct_fixture, source_fuzz / "suggested")
        manifest = {
            "schema": 1,
            "seeds": [
                {
                    "id": "dylint-manual",
                    "source": "suggested/src/main.rs",
                    "origin": "compiler-lab",
                    "revision": "local",
                    "edition": "2024",
                    "category": "ordinary",
                    "flags": [],
                    "dependencies": [],
                }
            ],
        }
        (source_fuzz / "manifest.json").write_text(json.dumps(manifest))
        compiler_lab = Path(args.compiler_lab)
        if not compiler_lab.is_absolute():
            compiler_lab = ROOT / compiler_lab
        fuzz_out = work / "gate" / "source-fuzz-out"
        fuzz_result = subprocess.run(
            [
                str(compiler_lab),
                "validate",
                "source-fuzz",
                "--out",
                str(fuzz_out),
                "campaign",
                "--manifest",
                str(source_fuzz / "manifest.json"),
                "--trials",
                "1",
            ],
            cwd=ROOT,
            capture_output=True,
            text=True,
            timeout=args.timeout,
            check=False,
        )
        report_path = fuzz_out / "report.json"
        fuzz_report = json.loads(report_path.read_text()) if report_path.is_file() else {}
        screens = fuzz_report.get("screens") or []
        eligible = bool(screens and screens[0].get("eligible"))
        fuzz_outcome = fuzz_report.get("outcome", "missing-report")
        gate["source_fuzz"] = {
            "exit": fuzz_result.returncode,
            "outcome": fuzz_outcome,
            "eligible": eligible,
        }
        gate["source_fuzz_accepted"] = (
            fuzz_result.returncode == 0 and fuzz_outcome == "pass" and eligible
        )
        stale_source = source + b"\n// stale\n"
        stale_text, stale_error = apply_suggestion(stale_source, manual[0], expected_sha256, source_name)
        gate["stale_error"] = stale_error
        gate["stale_sha256"] = hashlib.sha256(stale_source).hexdigest()
        gate["stale_rejected"] = stale_text is None and stale_error == "stale-source"
        _, ambiguous_error = (
            apply_suggestion(source, parts[0], expected_sha256, source_name) if parts else (None, "missing")
        )
        gate["ambiguous_rejected"] = ambiguous_error == "ambiguous"
        gate["unicode_source"] = "café".encode() in source
        gate["status"] = "pass" if (
            gate.get("suggested_accepted")
            and gate.get("wrong_rejected")
            and gate["stale_rejected"]
            and gate.get("ambiguous_rejected")
            and gate["unicode_source"]
            and gate.get("source_fuzz_accepted")
        ) else "fail"
    else:
        gate["status"] = "fail"

    builtin = rustc_control(rustup, toolchain, args.timeout)
    used = dir_size(work)
    storage = {
        "bytes": used,
        "limit_mib": args.max_storage_mib,
        "within": used <= args.max_storage_mib * 1024 * 1024,
    }
    storage_control = {
        "limit_mib": 1,
        "bytes": used,
        "outcome": "storage-limit" if used > 1024 * 1024 else "accepted",
    }

    summary = {
        "main_accepted": accepted_main,
        "empty_rejected": empty_rejected,
        "compile_rejected": compile_rejected,
        "deny_accepted": deny_accepted,
        "timeout_rejected": timeout_result["outcome"] == "timeout",
        "stable_rejected": stable_rejected,
        "missing_rejected": missing_rejected,
        "malformed_rejected": malformed_rejected,
        "crash_rejected": crash_rejected,
        "storage_rejected": storage_control["outcome"] == "storage-limit",
        "gate": gate["status"],
        "rustc_gate": builtin["status"],
    }
    summary["status"] = (
        "pass"
        if all(
            summary[key]
            for key in (
                "main_accepted",
                "empty_rejected",
                "compile_rejected",
                "deny_accepted",
                "timeout_rejected",
                "stable_rejected",
                "missing_rejected",
                "malformed_rejected",
                "crash_rejected",
                "storage_rejected",
            )
        )
        and summary["gate"] == "pass"
        and summary["rustc_gate"] == "pass"
        and storage["within"]
        else "fail"
    )

    receipt = {
        "schema": SCHEMA,
        "toolchain": {
            "cargo": cargo,
            "cargo_dylint_sha256": digest(cargo_dylint),
            "dylint_link_sha256": digest(dylint_link),
            "rustc": rustc_version,
            "target": target,
            "components": components,
            "dylint": profile["dylint"],
        },
        "profile": {
            "path": str((lane / "profile.json").relative_to(ROOT)),
            "sha256": digest(lane / "profile.json"),
            "lints": profile["lints"],
            "fixture_sha256": digest(lane / "fixtures" / "src" / "main.rs"),
        },
        "main": main_result,
        "storage": storage,
        "controls": {
            "empty": empty_result,
            "compile": compile_result,
            "deny": deny_result,
            "timeout": timeout_result,
            "stable": stable_result,
            "missing": missing_result,
            "malformed": malformed_rejected,
            "crash": crash_rejected,
            "storage": storage_control,
        },
        "proposal_gate": gate,
        "rustc_gate": builtin,
        "summary": summary,
        "limits": profile["limits"],
    }
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(
        f"Dylint: main={accepted_main}, effect={len(effect)}, manual={len(manual)}, "
        f"controls={summary['status']}, gate={gate['status']}"
    )
    print(f"wrote {out}")
    if summary["status"] != "pass":
        sys.exit(1)


if __name__ == "__main__":
    main()
