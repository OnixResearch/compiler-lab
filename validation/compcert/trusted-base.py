#!/usr/bin/env python3
"""Hash the CompCert trusted base and compare two checkouts."""

import argparse
import hashlib
import json
import subprocess
from pathlib import Path

FILES = [
    "cfrontend/Csem.v",
    "common/Memory.v",
    "aarch64/Asm.v",
    "aarch64/TargetPrinter.ml",
    "x86/Asm.v",
    "x86/TargetPrinter.ml",
]


def digest(path):
    data = path.read_bytes()
    return {"sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data)}


def revision(root):
    result = subprocess.run(
        ["git", "-C", str(root), "rev-parse", "HEAD"],
        capture_output=True,
        text=True,
    )
    return result.stdout.strip() if result.returncode == 0 else None


def record(root):
    files = {}
    for name in FILES:
        path = root / name
        if not path.is_file():
            raise SystemExit(f"The trusted file is absent at {path}")
        files[name] = digest(path)
    aggregate = hashlib.sha256(
        "\n".join(f"{name}:{files[name]['sha256']}" for name in FILES).encode()
    ).hexdigest()
    return {
        "root": str(root.resolve()),
        "revision": revision(root),
        "files": files,
        "aggregate_sha256": aggregate,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compcert", required=True, type=Path)
    parser.add_argument("--compare", type=Path)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    left = record(args.compcert)
    receipt = {
        "schema": 1,
        "issue": 259,
        "kind": "compcert-trusted-base",
        "checkout": left,
    }
    limitations = [
        "The stock trusted base is recorded, not a proof of its definitions.",
        "A matching digest does not establish compiler correctness.",
        "The default lanes stay unchanged.",
    ]
    if args.compare is None:
        receipt["faster_compcert"] = "unavailable"
        limitations.insert(1, "No faster-compcert checkout is supplied.")
        receipt["limitations"] = limitations
    else:
        right = record(args.compare)
        changed = sorted(
            name for name in FILES if left["files"][name] != right["files"][name]
        )
        receipt["faster_compcert"] = right["revision"]
        if changed:
            limitations.insert(
                1, f"The compared trusted base differs in {', '.join(changed)}."
            )
        else:
            limitations.insert(1, "The compared trusted base matches the stock checkout.")
        receipt["limitations"] = limitations
        receipt["compare"] = {
            "checkout": right,
            "changed": changed,
            "equal": not changed,
        }
    args.out.write_text(json.dumps(receipt, indent=2) + "\n")
    print(f"aggregate: {left['aggregate_sha256']}")
    if "compare" in receipt:
        print(f"changed: {receipt['compare']['changed']}")
        return 0 if receipt["compare"]["equal"] else 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
