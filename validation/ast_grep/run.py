#!/usr/bin/env python3
"""Enumerate ast-grep structural proposals for a pinned Rust source snapshot."""

import argparse
import datetime as dt
import hashlib
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ISSUE = 108
LANGUAGE = "Rust"
RULE_ID = re.compile(r"^id:\s*(\S+)\s*$", re.M)
LIMITATIONS = [
    "The adapter proposes edits and makes no semantic-equivalence claim.",
    "A matched expression does not establish its type or overloaded meaning.",
    "The caller owns syntax admission, compilation, and oracle decisions.",
    "Tool identity covers the CLI binary, not a separate grammar package.",
    "The corpus is small and is not a compiler-coverage measurement.",
]


def digest(data):
    return hashlib.sha256(data).hexdigest()


def text_digest(text):
    return digest(text.encode())


def scan(exe, rule, source, timeout_ms):
    command = [str(exe), "scan", "--rule", str(rule), "--json", str(source)]
    try:
        proc = subprocess.run(command, capture_output=True, timeout=timeout_ms / 1000)
    except subprocess.TimeoutExpired:
        return {"status": "timeout", "exit": None, "matches": []}
    stderr = proc.stderr.decode("utf-8", "replace")[:200]
    if proc.returncode not in (0, 1):
        return {
            "status": "tool-failure",
            "exit": proc.returncode,
            "stderr": stderr,
            "matches": [],
        }
    try:
        matches = json.loads(proc.stdout)
    except json.JSONDecodeError:
        return {"status": "incomplete", "exit": proc.returncode, "matches": []}
    if not isinstance(matches, list):
        return {"status": "incomplete", "exit": proc.returncode, "matches": []}
    return {
        "status": "complete",
        "exit": proc.returncode,
        "stderr": stderr,
        "matches": matches,
    }


def identity(exe):
    if not Path(exe).is_file():
        raise SystemExit(f"The ast-grep executable is absent: {exe}")
    proc = subprocess.run([str(exe), "--version"], capture_output=True, text=True)
    if proc.returncode != 0:
        raise SystemExit(f"Cannot read the ast-grep version: {exe}")
    return {
        "path": str(exe),
        "version": proc.stdout.strip(),
        "sha256": digest(Path(exe).read_bytes()),
        "language": LANGUAGE,
    }


def load_rules(root):
    rules = {}
    for path in sorted(root.glob("*.yml")):
        match = RULE_ID.search(path.read_text())
        if match is None:
            raise SystemExit(f"The rule has no id: {path}")
        rule_id = match.group(1)
        if rule_id in rules:
            raise SystemExit(f"The rule id repeats: {rule_id}")
        rules[rule_id] = path
    if not rules:
        raise SystemExit(f"No rules exist under {root}")
    return rules


def tree_digest(paths):
    lines = [f"{path.name}:{digest(path.read_bytes())}" for path in paths]
    return digest("\n".join(lines).encode())


def build_candidate(rule_id, relative, source, match):
    span = match["range"]["byteOffset"]
    start, end = span["start"], span["end"]
    replacement = match.get("replacement")
    if replacement is None:
        return {"kind": "match", "rule": rule_id, "file": relative}
    offsets = match.get("replacementOffsets") or span
    rstart, rend = offsets["start"], offsets["end"]
    if not 0 <= start <= end <= len(source):
        return {"kind": "refused", "rule": rule_id, "file": relative, "reason": "match-range"}
    if not 0 <= rstart <= rend <= len(source):
        return {"kind": "refused", "rule": rule_id, "file": relative, "reason": "replacement-range"}
    updated = source[:rstart] + replacement.encode() + source[rend:]
    record = {
        "kind": "candidate",
        "id": f"{relative}:{start}:{end}:{rule_id}",
        "rule": rule_id,
        "file": relative,
        "start": rstart,
        "end": rend,
        "matched_start": start,
        "matched_end": end,
        "original_sha256": digest(source[rstart:rend]),
        "replacement": replacement,
        "replacement_sha256": text_digest(replacement),
        "source_sha256": digest(source),
        "candidate_sha256": digest(updated),
    }
    return record


def ordered(candidates):
    return sorted(
        candidates,
        key=lambda item: (item["file"], item["start"], item["end"], item["rule"]),
    )


def annotate_overlaps(candidates):
    for index, current in enumerate(candidates):
        overlaps = []
        for earlier in candidates[:index]:
            if earlier["file"] != current["file"]:
                continue
            if current["start"] < earlier["end"] and earlier["start"] < current["end"]:
                overlaps.append(earlier["id"])
        current["overlaps"] = overlaps
    return candidates


def deduplicate(candidates):
    seen = {}
    unique = []
    for candidate in candidates:
        key = candidate["candidate_sha256"]
        if key in seen:
            seen[key] += 1
            continue
        seen[key] = 1
        unique.append(candidate)
    return unique, sum(count - 1 for count in seen.values())


def enumerate_corpus(exe, rules, corpus, timeout_ms, max_source_bytes):
    scans, candidates, problems = [], [], []
    for path in sorted(corpus.rglob("*.rs")):
        relative = str(path.relative_to(corpus))
        source = path.read_bytes()
        if len(source) > max_source_bytes:
            scans.append({"file": relative, "status": "source-budget", "bytes": len(source)})
            problems.append(f"source-budget: {relative}")
            continue
        for rule_id in sorted(rules):
            result = scan(exe, rules[rule_id], path, timeout_ms)
            scans.append(
                {
                    "file": relative,
                    "rule": rule_id,
                    "status": result["status"],
                    "exit": result["exit"],
                    "matches": len(result["matches"]),
                }
            )
            if result["status"] != "complete":
                problems.append(f"{result['status']}: {relative} {rule_id}")
                continue
            for match in result["matches"]:
                built = build_candidate(rule_id, relative, source, match)
                if built["kind"] == "refused":
                    problems.append(f"{built['reason']}: {relative} {rule_id}")
                elif built["kind"] == "candidate":
                    candidates.append(built)
    candidates = annotate_overlaps(ordered(candidates))
    return scans, candidates, problems


def verify_fixtures(exe, rules, fixtures_path, timeout_ms):
    fixtures = json.loads(fixtures_path.read_text())
    declared = fixtures.get("rules", {})
    results = {"status": "pass", "rules": {}, "problems": []}
    missing = sorted(set(rules) - set(declared))
    extra = sorted(set(declared) - set(rules))
    if missing:
        results["problems"].append(f"missing fixtures: {', '.join(missing)}")
    if extra:
        results["problems"].append(f"unknown rules: {', '.join(extra)}")
    with tempfile.TemporaryDirectory() as temporary:
        root = Path(temporary)
        for rule_id in sorted(set(rules) & set(declared)):
            entry = declared[rule_id]
            row = {}
            for kind in ("positive", "negative", "replacement"):
                path = root / f"{rule_id}-{kind}.rs"
                path.write_text(entry[kind])
                result = scan(exe, rules[rule_id], path, timeout_ms)
                row[kind] = result["status"]
                row[f"{kind}_matches"] = len(result["matches"])
                if kind == "replacement" and result["status"] == "complete":
                    if len(result["matches"]) == 1:
                        built = build_candidate(rule_id, path.name, path.read_bytes(), result["matches"][0])
                        actual = None
                        if built["kind"] == "candidate":
                            source = path.read_bytes()
                            actual = source[: built["start"]] + built["replacement"].encode() + source[built["end"] :]
                        row["replacement_matches_expected"] = actual == entry["expected"].encode()
                    else:
                        row["replacement_matches_expected"] = False
            row["match"] = (
                row["positive"] == "complete"
                and row["positive_matches"] >= 1
                and row["negative"] == "complete"
                and row["negative_matches"] == 0
                and row["replacement"] == "complete"
                and row["replacement_matches"] == 1
                and row.get("replacement_matches_expected") is True
            )
            results["rules"][rule_id] = row
            if not row["match"]:
                results["problems"].append(f"fixture mismatch: {rule_id}")
    if results["problems"]:
        results["status"] = "fail"
    return results


def select_candidates(candidates, budget):
    unique, duplicates = deduplicate(candidates)
    selected = unique[:budget]
    return selected, unique, duplicates, len(unique) > budget


def replay(receipt):
    root = Path(receipt["corpus"]["root"])
    problems = []
    for record in receipt["corpus"]["files"]:
        path = root / record["path"]
        if not path.is_file():
            problems.append(f"missing-source: {record['path']}")
            continue
        if digest(path.read_bytes()) != record["sha256"]:
            problems.append(f"stale-source: {record['path']}")
    for candidate in receipt["candidates"]:
        path = root / candidate["file"]
        if not path.is_file():
            problems.append(f"missing-source: {candidate['file']}")
            continue
        source = path.read_bytes()
        if digest(source) != candidate["source_sha256"]:
            problems.append(f"stale-source: {candidate['file']}")
            continue
        updated = (
            source[: candidate["start"]]
            + candidate["replacement"].encode()
            + source[candidate["end"] :]
        )
        if digest(updated) != candidate["candidate_sha256"]:
            problems.append(f"stale-candidate: {candidate['id']}")
    return problems


def controls(exe, rules, fixtures, timeout_ms):
    results = {}
    rule = rules[sorted(rules)[0]]
    entry = fixtures["rules"][sorted(fixtures["rules"])[0]]
    with tempfile.TemporaryDirectory() as temporary:
        root = Path(temporary)
        source = root / "seed.rs"
        source.write_text(entry["positive"])
        fake_sources = {
            "malformed": "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo ast-grep-control; exit 0; fi\necho '['\n",
            "tool-failure": "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo ast-grep-control; exit 0; fi\nexit 2\n",
            "timeout": "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo ast-grep-control; exit 0; fi\nsleep 2\n",
        }
        expected = {"malformed": "incomplete", "tool-failure": "tool-failure", "timeout": "timeout"}
        for name, body in fake_sources.items():
            fake = root / f"{name}.sh"
            fake.write_text(body)
            fake.chmod(0o755)
            result = scan(fake, rule, source, 100 if name == "timeout" else timeout_ms)
            results[name] = {
                "expected": expected[name],
                "observed": result["status"],
                "match": result["status"] == expected[name],
            }
        corpus = root / "corpus"
        corpus.mkdir()
        (corpus / "seed.rs").write_text("pub fn f(a: u32, b: u32) -> u32 { (a << b) << b }\n")
        scans, candidates, problems = enumerate_corpus(
            exe, rules, corpus, timeout_ms, 1 << 20
        )
        overlapping = any(candidate["overlaps"] for candidate in candidates)
        results["overlap"] = {
            "expected": "present",
            "observed": "present" if overlapping else "absent",
            "match": overlapping,
        }
        selected, unique, duplicates, exhausted = select_candidates(candidates, 1)
        results["budget"] = {
            "expected": "exhausted",
            "observed": "exhausted" if exhausted and len(selected) == 1 else "not-exhausted",
            "match": exhausted and len(selected) == 1,
        }
        receipt = {
            "corpus": {
                "root": str(corpus),
                "files": [
                    {"path": path.name, "sha256": digest(path.read_bytes())}
                    for path in sorted(corpus.glob("*.rs"))
                ],
            },
            "candidates": candidates,
        }
        results["replay"] = {
            "expected": "accepted",
            "observed": "accepted" if not replay(receipt) else "refused",
            "match": not replay(receipt),
        }
        (corpus / "seed.rs").write_text(
            (corpus / "seed.rs").read_text() + "\n// changed\n"
        )
        stale = replay(receipt)
        results["stale-source"] = {
            "expected": "stale-source",
            "observed": "stale-source" if stale else "accepted",
            "match": bool(stale),
        }
        synthetic = {
            "range": {"byteOffset": {"start": 1, "end": 2}},
            "replacementOffsets": {"start": 0, "end": 3},
            "text": "b",
            "replacement": "xy",
        }
        built = build_candidate("expanded-range", "seed.rs", b"abcdef", synthetic)
        expanded = (
            built.get("kind") == "candidate"
            and built["start"] == 0
            and built["end"] == 3
            and built["candidate_sha256"] == digest(b"xydef")
        )
        results["expanded-range"] = {
            "expected": "accepted",
            "observed": "accepted" if expanded else "refused",
            "match": expanded,
        }
        try:
            identity(root / "absent-ast-grep")
            missing = False
        except SystemExit:
            missing = True
        results["missing-tool"] = {
            "expected": "refused",
            "observed": "refused" if missing else "accepted",
            "match": missing,
        }
        diagnostic = root / "diagnostic.sh"
        diagnostic.write_text(
            "#!/bin/sh\n"
            "if [ \"$1\" = \"--version\" ]; then echo ast-grep-control; exit 0; fi\n"
            "echo '[{\"range\": {\"byteOffset\": {\"start\": 0, \"end\": 1}}, "
            "\"text\": \"a\", \"replacement\": \"b\"}]'\n"
            "exit 1\n"
        )
        diagnostic.chmod(0o755)
        result = scan(diagnostic, rule, source, timeout_ms)
        results["diagnostic-exit"] = {
            "expected": "complete",
            "observed": result["status"],
            "exit": result["exit"],
            "match": result["status"] == "complete" and result["exit"] == 1,
        }
    results["status"] = "pass" if all(item["match"] for item in results.values()) else "fail"
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ast-grep", type=Path)
    parser.add_argument("--rules", type=Path, default=Path(__file__).parent / "rules")
    parser.add_argument("--corpus", type=Path, default=Path(__file__).parent / "corpus")
    parser.add_argument(
        "--fixtures", type=Path, default=Path(__file__).parent / "fixtures.json"
    )
    parser.add_argument("--out", type=Path)
    parser.add_argument("--replay", type=Path)
    parser.add_argument("--expect", type=Path)
    parser.add_argument("--timeout-ms", type=int, default=30000)
    parser.add_argument("--max-candidates", type=int, default=8)
    parser.add_argument("--max-source-bytes", type=int, default=65536)
    args = parser.parse_args()
    if args.replay is not None:
        receipt = json.loads(args.replay.read_text())
        problems = replay(receipt)
        for problem in problems:
            print(problem)
        return 1 if problems else 0
    if args.out is None:
        raise SystemExit("--out is needed for enumeration")
    if args.ast_grep is None:
        raise SystemExit("--ast-grep is needed for enumeration")
    rules = load_rules(args.rules)
    tool = identity(args.ast_grep)
    rules_digest = tree_digest([rules[rule_id] for rule_id in sorted(rules)])
    corpus_files = [
        {"path": path.name, "sha256": digest(path.read_bytes()), "bytes": path.stat().st_size}
        for path in sorted(args.corpus.rglob("*.rs"))
    ]
    expected_identity = None
    if args.expect is not None:
        expected = json.loads(args.expect.read_text())
        expect_problems = []
        if expected.get("tool", {}).get("sha256") != tool["sha256"]:
            expect_problems.append("tool")
        if expected.get("rules", {}).get("digest") != rules_digest:
            expect_problems.append("rules")
        if expected.get("corpus", {}).get("files") != corpus_files:
            expect_problems.append("corpus")
        expected_identity = {
            "path": str(args.expect),
            "match": not expect_problems,
            "problems": expect_problems,
        }
    fixtures = verify_fixtures(args.ast_grep, rules, args.fixtures, args.timeout_ms)
    scans, candidates, problems = enumerate_corpus(
        args.ast_grep, rules, args.corpus, args.timeout_ms, args.max_source_bytes
    )
    selected, unique, duplicates, exhausted = select_candidates(
        candidates, args.max_candidates
    )
    check = controls(args.ast_grep, rules, json.loads(args.fixtures.read_text()), args.timeout_ms)
    receipt = {
        "schema": 1,
        "issue": ISSUE,
        "tool": tool,
        "rules": {
            "root": str(args.rules),
            "ids": sorted(rules),
            "digest": rules_digest,
        },
        "corpus": {"root": str(args.corpus), "files": corpus_files},
        "expected_identity": expected_identity,
        "settings": {
            "timeout_ms": args.timeout_ms,
            "max_candidates": args.max_candidates,
            "max_source_bytes": args.max_source_bytes,
        },
        "fixtures": fixtures,
        "scans": scans,
        "candidates": unique,
        "selected": [candidate["id"] for candidate in selected],
        "duplicates": duplicates,
        "budget_exhausted": exhausted,
        "enumeration": "complete" if not problems else "partial",
        "problems": problems,
        "controls": check,
        "generated_at": dt.datetime.now(dt.timezone.utc).replace(microsecond=0).isoformat(),
        "limitations": LIMITATIONS,
    }
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(receipt, indent=2) + "\n")
    passed = (
        fixtures["status"] == "pass"
        and receipt["enumeration"] == "complete"
        and check["status"] == "pass"
        and (expected_identity is None or expected_identity["match"])
    )
    print(
        f"rules={len(rules)} candidates={len(unique)} selected={len(selected)} "
        f"fixtures={fixtures['status']} controls={check['status']}"
    )
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
