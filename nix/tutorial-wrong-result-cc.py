#!/usr/bin/env python3
"""Deliberate scalar C wrong-result control. Not a compiler defect."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile


CALL = b"generated(inputs[index][0], inputs[index][1])"


def main(argv):
    compiler = os.environ.get("COMPILER_LAB_CONTROL_CC", "cc")
    if "-O2" not in argv:
        return subprocess.call([compiler, *argv])
    sources = [i for i, arg in enumerate(argv) if arg.endswith(".c")]
    if len(sources) != 1:
        print("The control needs one generated scalar C source.", file=sys.stderr)
        return 2
    index = sources[0]
    source = Path(argv[index])
    data = source.read_bytes()
    if data.count(CALL) != 1:
        print("The control needs one generated result expression.", file=sys.stderr)
        return 2
    with tempfile.TemporaryDirectory(prefix="compiler-lab-control-") as tmp:
        mutated = Path(tmp) / source.name
        mutated.write_bytes(data.replace(CALL, b"(" + CALL + b" ^ UINT64_C(1))"))
        return subprocess.call([compiler, *argv[:index], str(mutated), *argv[index + 1:]])


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
