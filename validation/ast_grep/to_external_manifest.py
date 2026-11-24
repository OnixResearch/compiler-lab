#!/usr/bin/env python3
"""Convert an ast-grep receipt into external candidate manifests.

Reads the receipt at validation/ast_grep/receipt.json and the corpus files.
Writes one manifest per corpus file with candidates into a destination
directory, plus one candidate source file per proposal.

The adapter makes no semantic claim. This converter only maps the retained
byte ranges and replacements to the manifest form.
"""

import argparse
import hashlib
import json
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent


def blake3(data: bytes) -> str:
    tool = shutil.which("b3sum")
    if tool is None:
        raise SystemExit("b3sum is not on PATH")
    return subprocess.run([tool], input=data, capture_output=True, check=True).stdout.decode().split()[0]


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--receipt", type=Path, default=ROOT / "validation/ast_grep/receipt.json")
    parser.add_argument("--corpus", type=Path, default=ROOT / "validation/ast_grep/corpus")
    parser.add_argument("--out", type=Path, default=ROOT / "validation/external_candidates/generated")
    args = parser.parse_args()

    receipt_path = args.receipt.resolve()
    receipt = json.loads(receipt_path.read_text())
    args.out.mkdir(parents=True, exist_ok=True)

    by_file = {}
    for candidate in receipt["candidates"]:
        by_file.setdefault(candidate["file"], []).append(candidate)

    written = []
    for name, candidates in sorted(by_file.items()):
        seed = (args.corpus / name).read_bytes()
        (args.out / f"seed-{name}").write_bytes(seed)
        regions = []
        entries = []
        for candidate in sorted(candidates, key=lambda item: (item["start"], item["end"])):
            before = seed[candidate["start"]:candidate["end"]]
            if before != candidate["replacement"].encode() and hashlib.sha256(before).hexdigest() != candidate["original_sha256"]:
                raise SystemExit(f"{candidate['id']}: the original span differs from its identity")
            after = candidate["replacement"].encode()
            output = seed[:candidate["start"]] + after + seed[candidate["end"]:]
            if hashlib.sha256(output).hexdigest() != candidate["candidate_sha256"]:
                raise SystemExit(f"{candidate['id']}: the candidate bytes differ from their identity")
            stem = candidate["id"].replace(":", "-").replace("/", "-")
            source = f"{stem}.rs"
            (args.out / source).write_bytes(output)
            regions.append({
                "start": candidate["start"],
                "end": candidate["end"],
                "original_blake3": blake3(before),
            })
            entries.append({
                "id": stem,
                "source": source,
                "source_blake3": blake3(output),
                "edits": [{
                    "start": candidate["start"],
                    "end": candidate["end"],
                    "before": before.decode(),
                    "after": after.decode(),
                }],
                "producer": {
                    "kind": "ast-grep",
                    "rule": candidate["rule"],
                    "receipt": str(receipt_path.relative_to(ROOT)),
                },
            })
        manifest = {
            "schema": 1,
            "seed": {
                "id": f"ast-grep-{Path(name).stem}",
                "source": f"seed-{name}",
                "origin": "ast-grep corpus",
                "revision": "0" * 40,
                "edition": "2021",
                "crate_type": "lib",
                "category": "ordinary",
                "dependencies": [],
                "flags": [],
            },
            "envelope": {"regions": regions},
            "budget": {"candidates": len(entries), "compiles": len(entries)},
            "candidates": entries,
        }
        target = args.out / f"manifest-{Path(name).stem}.json"
        target.write_text(json.dumps(manifest, indent=2) + "\n")
        written.append((target, len(entries)))

    for target, count in written:
        print(f"{target.resolve().relative_to(ROOT)}: {count} candidates")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
