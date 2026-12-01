#!/usr/bin/env python3
"""Check one Java class against the scalar model and inspect its HotSpot compilation logs."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
if __package__ in (None, ""):
    sys.path.insert(0, str(ROOT))
from validation.hotspot_method.evidence import U64_MAX, compare_words, compilation

CASE_SHA256 = "e5d6a3836234309b8c1a17623336d9980ecf4b79a20a8c281cb25b67b3b9eac9"
WORDS_SHA256 = "b10f48a33ef5b7c0dcdb8872835493ee874dfe381098472ee3f4d5fc7ac74fa8"
MODES = {
    "interpreter": ["-Xint"],
    "default": [],
    "forced-c2": ["-Xcomp", "-Xbatch", "-XX:-TieredCompilation", "-XX:CompileCommand=quiet",
                  "-XX:CompileCommand=compileonly,Case::generated"],
}
# Do not let ambient JVM options change a launch or the class search path.
OMIT_ENV = {"JDK_JAVA_OPTIONS", "JDK_JAVAC_OPTIONS", "_JAVA_OPTIONS", "JAVA_TOOL_OPTIONS", "CLASSPATH"}


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def artifact(work, path):
    return {"path": str(path.relative_to(work)), "sha256": digest(path), "bytes": path.stat().st_size}


def command(work, label, argv, timeout):
    stdout = work / "logs" / f"{label}.stdout"
    stderr = stdout.with_suffix(".stderr")
    record = {"argv": list(map(str, argv)), "pid": None, "exit": None}
    with stdout.open("xb") as out, stderr.open("xb") as err:
        try:
            with subprocess.Popen(record["argv"], cwd=work, stdout=out, stderr=err, stdin=subprocess.DEVNULL,
                                  env={k: v for k, v in os.environ.items() if k not in OMIT_ENV}) as proc:
                record["pid"] = proc.pid
                try:
                    record["exit"] = proc.wait(timeout)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
                    record["detail"] = "Process timeout"
        except OSError as error:
            record["detail"] = str(error)
    record.update(stdout=artifact(work, stdout), stderr=artifact(work, stderr))
    return record


def launch(work, name, java, class_file, expected, timeout):
    # r[impl hotspot_method.shared_class]
    path = work / class_file["path"]
    before = digest(path) if path.is_file() else None
    row = {"class_before_sha256": before, "expected_sha256": WORDS_SHA256, "java_sha256": java["sha256"]}
    if before != class_file["sha256"]:
        return {**row, "class_status": "changed", "semantics": {"status": "not-run"},
                "compilation": {"status": "unverified", "detail": "Class identity changed before launch"}}

    log = Path("logs") / f"{name}.xml"
    argv = [java["path"], *MODES[name], "-XX:+UnlockDiagnosticVMOptions", "-XX:+LogCompilation",
            f"-XX:LogFile={log}", "-cp", "classes", "Case"]
    process = row["process"] = command(work, name, argv, timeout)
    stdout = (work / process["stdout"]["path"]).read_bytes()
    row["semantics"] = (compare_words(stdout, expected) if process["exit"] == 0 or stdout
                        else {"status": "not-observed"})
    after = row["class_after_sha256"] = digest(path) if path.is_file() else None
    row["class_status"] = "match" if before == after else "changed"
    if (work / log).is_file():
        row["log"] = artifact(work, work / log)
    row["compilation"] = (compilation(work / log, process["pid"]) if before == after
                          else {"status": "unverified", "detail": "Class identity changed during launch"})
    return row


def verdict(launches):
    # A complete output disagreement takes precedence over missing tier evidence.
    for name, row in launches.items():
        if row["class_status"] == "match" and row["process"]["exit"] == 0 and row["semantics"]["status"] != "match":
            return "semantic-mismatch", f"{name}: stdout differs from the ordered model words"
    for name, row in launches.items():
        if row["class_status"] != "match":
            return "unverified", f"{name}: the class digest changed"
        if row["process"]["exit"] != 0:
            return "launch-failure", f"{name}: the JVM did not exit successfully"
        tier = row["compilation"]["status"]
        if tier not in {"installed", "not-recorded"}:
            return tier, f"{name}: {row['compilation']['detail']}"
    if launches["interpreter"]["compilation"]["status"] != "not-recorded":
        return "control-failure", "The interpreter log contains a target C2 installation"
    if launches["forced-c2"]["compilation"]["status"] != "installed":
        return "not-recorded", "All outputs match. No normal target C2 installation in the forced log."
    return "pass", "All three launches match the model. The forced log identifies a normal target C2 installation."


def campaign(work, report, args):
    def run(label, argv):
        record = report["commands"][label] = command(work, label, argv, args.timeout)
        return record["exit"] == 0

    java = shutil.which(str(args.jdk / "bin/java") if args.jdk else "java")
    if java is None:
        return "unavailable", "No Java runtime. Select a HotSpot JDK with --jdk."
    home = Path(java).resolve().parent.parent
    if not (home / "release").is_file():
        return "unavailable", "No JDK release file beside the Java runtime. Select the JDK home with --jdk."
    report["jdk"] = {"home": str(home), "release_sha256": digest(home / "release")}
    tools = report["tools"] = {}
    for key, program in (("java", java), ("javac", home / "bin/javac"), ("compiler-lab", args.compiler_lab)):
        found = shutil.which(str(program))
        if found is None:
            return "unavailable", f"No executable: {program}"
        path = Path(found).resolve()
        tool = tools[key] = {"path": str(path), "sha256": digest(path)}
        if not run(f"{key}-version", [path, "--version"]):
            return "unverified", f"Cannot identify {key}"
        tool["version"] = (work / "logs" / f"{key}-version.stdout").read_text().strip()

    lab = tools["compiler-lab"]["path"]
    if not run("generate", [lab, "generate", "--generation", "scalar", "--seed", "17", "--size", "3", "--out", "bundle"]):
        return "unverified", "Cannot generate the scalar case"
    case = work / "bundle/case.json"
    fixture = report["fixture"] = {"generation": "scalar", "seed": 17, "size": 3, "case": artifact(work, case)}
    if fixture["case"]["sha256"] != CASE_SHA256:
        return "unverified", "The case differs from the frozen profile"
    if not run("model", [lab, "replay", "bundle", "--out", "model"]):
        return "unverified", "The scalar model replay failed"
    model_path = work / "model/report.json"
    fixture["model"] = artifact(work, model_path)
    model = json.loads(model_path.read_bytes())
    expected = model["expected"]
    if (model.get("passed") is not True or len(expected) != 116
            or any(type(word) is not int or not 0 <= word <= U64_MAX for word in expected)):
        return "unverified", "The model did not confirm 116 unsigned words"
    words = work / "expected.txt"
    words.write_bytes(b"".join(f"{word}\n".encode("ascii") for word in expected))
    fixture["expected"] = artifact(work, words)
    if fixture["expected"]["sha256"] != WORDS_SHA256:
        return "unverified", "The ordered model words differ from the frozen profile"

    fixture["source"] = artifact(work, work / "bundle/Case.java")
    (work / "classes").mkdir()
    if not run("compile", [tools["javac"]["path"], "-g", "-d", "classes", "bundle/Case.java"]):
        return "compiler-failure", "javac did not compile Case.java"
    class_file = report["class_file"] = artifact(work, work / "classes/Case.class")
    launches = report["launches"] = {name: launch(work, name, tools["java"], class_file, expected, args.timeout)
                                    for name in MODES}
    return verdict(launches)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jdk", type=Path, help="JDK home. The default uses java on PATH.")
    parser.add_argument("--compiler-lab", default=str(ROOT / "target/debug/compiler-lab"))
    parser.add_argument("--timeout", type=float, default=120, help="Seconds per process")
    base = ROOT / "runs/hotspot-method"
    parser.add_argument("--out", type=Path, default=base / "receipt.json")
    args = parser.parse_args()
    if not 0 < args.timeout <= 3600:
        parser.error("--timeout must be positive and at most 3600 seconds")
    base.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="run-", dir=base))
    (work / "logs").mkdir()
    report = {"schema": "compiler-lab.hotspot-method/v1", "work": str(work.relative_to(ROOT)), "commands": {}}
    try:
        outcome, detail = campaign(work, report, args)
    except (KeyError, OSError, TypeError, ValueError) as error:
        outcome, detail = "unverified", str(error)
    report.update(outcome=outcome, detail=detail)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report, indent=2) + "\n")
    print(f"HotSpot method: {outcome}. {detail}\nReceipt: {args.out}")
    return 0 if outcome == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())
