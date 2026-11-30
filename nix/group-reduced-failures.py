#!/usr/bin/env python3
"""Index reproduced reductions across campaigns for advisory triage."""

import argparse
import json
from pathlib import Path

from _reduced_failure_groups import index


FORMAT = """\
Manifest schema 1 (paths are relative to the manifest):
  {"schema":1, "runs":[{"run":"sample", "report":"a/campaign.json",
    "reductions":[{"case":0, "observation":1, "directory":"a/reduced",
                   "modes":"a/modes.json", "passes":"a/passes.json"}]}]}

Use zero-based case and observation indices. The directory is an existing
`compiler-lab reduce --out` bundle. Missing reduction evidence remains visible.
The manifest's optional `modes` array defaults to ["none", "speed"].
If the final evaluation contains checked Cranelift measurements, the command
can use them without a separate mode receipt. In that case, use case.json as
the input and reduction.json as the mode receipt for pass receipt digests.

A mode receipt has schema 1, `input_sha256` (exact reduced source bytes),
`reduction_sha256` (reduction.json bytes), and `trials`. Each trial has `mode`,
`observation` (index in the accepted final evaluation), `compiler` (family,
version, build), `target`, `backend` (the backend family or profile, without
its mode), and `effective` (an object with `optimization` and any other
effective settings). Build identifiers use blake3:<hex> or sha256:<hex>.
The final evaluation supplies outcomes. A flag or backend label alone does
not supply a measured configuration. This command does not run a compiler.

An optional pass file has schema 1 and a `receipts` array. Each receipt has
`input_sha256`, `reduction_sha256`, `mode_receipt_sha256`, `trial` (the selected
final observation index), its exact `compiler` and reduction `predicate`, an
ordered `pipeline` of pass names, `pass`, and `occurrence` (zero-based pipeline
index). The `before` and `after` records each contain `cut`, `outcome`, and
`values`. The cuts count completed passes. They must show the exact passing
and failing output vectors on adjacent cuts around the selected occurrence.

The output does not claim a common cause or count unique bugs. Treat receipts
as evidence from their producers, not as independently authenticated results.
"""


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, epilog=FORMAT,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("manifest", type=Path, help="Schema 1 manifest for final campaign reports")
    args = parser.parse_args(argv)
    try:
        result = index(args.manifest)
    except (OSError, ValueError, RecursionError) as error:
        parser.error(str(error))
    print(json.dumps(result, sort_keys=True, indent=2, ensure_ascii=True, allow_nan=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
