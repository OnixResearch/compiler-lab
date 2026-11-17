#!/usr/bin/env python3
"""Measure MM0 proof generation and fresh checking on one fixed frozen fixture.

The fixture directory holds a caller theory `theory.mm0` and the untrusted MM1 proof
source `proof.mm1`. An optional `--retained-proof` is an earlier proof of the same
theory. The pinned producer and checker come from a setup directory that
`nix/setup-mm0-certificate.py --producer` created. No result here admits a certificate.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import resource
import shutil
import statistics
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
PINS = ROOT / "src/validation/mm0_certificate/pins.json"
CONTROLS = ROOT / "src/validation/mm0_certificate/controls"
# The producer starts one thread per CPU, and their arenas reserve address space.
# Its limit only bounds the measurement. Checker runs keep the pinned limit.
PRODUCER_ADDRESS_SPACE = 16 << 30


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def limits(pins, address_space):
    def apply():
        for name, value in [
            (resource.RLIMIT_AS, address_space),
            (resource.RLIMIT_CPU, pins["limits"]["cpu_seconds"]),
            (resource.RLIMIT_CORE, 0),
        ]:
            resource.setrlimit(name, (value, value))
    return apply


def measured(timer, program, arguments, directory, stdin, pins, label, address_space=None):
    """Run one bounded command under the pinned GNU time and return its record."""
    record = directory / (label + ".time")
    address_space = address_space or pins["limits"]["address_space_bytes"]
    started = time.monotonic_ns()
    with open(stdin, "rb") if stdin else open(os.devnull, "rb") as source:
        result = subprocess.run(
            [str(timer), "-f", "%e %M %x", "-o", str(record), str(program), *arguments],
            cwd=directory, stdin=source, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            env={"LC_ALL": "C"}, preexec_fn=limits(pins, address_space), timeout=600,
            check=False,
        )
    wall_ms = (time.monotonic_ns() - started) / 1e6
    fields = record.read_text().split()[-3:]
    run = {"exit_code": result.returncode, "wall_ms": round(wall_ms, 3),
           "time_elapsed_s": float(fields[0]), "peak_rss_kib": int(fields[1]),
           "stderr_bytes": len(result.stderr), "address_space_bytes": address_space}
    if result.returncode:
        raise RuntimeError(label + " exits " + str(result.returncode) + ": "
                           + result.stderr.decode(errors="replace")[-400:])
    return run


def summary(runs, key):
    values = [run[key] for run in runs]
    return {"min": min(values), "median": statistics.median(values), "max": max(values)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--setup", required=True, type=Path)
    parser.add_argument("--fixture", required=True, type=Path)
    parser.add_argument("--retained-proof", type=Path)
    parser.add_argument("--repeat", type=int, default=5)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    out = args.out.resolve()
    pins = json.loads(PINS.read_text())
    setup = json.loads((args.setup / "setup.json").read_text())
    if setup.get("outcome") != "prerequisites_ready" or "producer" not in setup:
        raise SystemExit("The setup directory needs a ready closure built with --producer.")
    tools = Path(setup["closure"])
    checker = tools / pins["checker"]["program"]
    timer = tools / pins["measurement"]["program"]
    producer = Path(setup["producer"]["path"])
    source = Path((tools / "share/compiler-lab/source.txt").read_text().strip())
    for path, digest in [(checker, pins["checker"]["binary_sha256"].get(setup["system"])),
                         (timer, pins["measurement"]["binary_sha256"].get(setup["system"])),
                         (producer, setup["producer"]["sha256"])]:
        if sha256(path) != digest:
            raise SystemExit(f"{path} differs from its recorded digest.")
    work = out / "work"
    work.mkdir()
    for name in ["peano.mm0", "peano_hex.mm0", "peano.mm1", "peano_hex.mm1"]:
        shutil.copyfile(source / "examples" / name, work / name)
    for name in ["theory.mm0", "proof.mm1"]:
        shutil.copyfile(args.fixture / name, work / name)
    report = {
        "schema": 1,
        "scope": "Generation and fresh checking of one fixed frozen fixture. No admission.",
        "fixture": {name: sha256(work / name) for name in ["theory.mm0", "proof.mm1"]},
        "producer_sha256": sha256(producer),
        "checker_sha256": sha256(checker),
        "limits": pins["limits"],
        "producer_address_space_bytes": PRODUCER_ADDRESS_SPACE,
        "repeat": args.repeat,
    }
    flatten = measured(timer, producer, ["join", "-H", "-b", "theory.mm0", "spec.mm0"],
                       work, None, pins, "flatten", PRODUCER_ADDRESS_SPACE)
    report["flatten"] = flatten | {"spec_sha256": sha256(work / "spec.mm0"),
                                   "spec_bytes": (work / "spec.mm0").stat().st_size}
    generation = []
    digests = set()
    for index in range(args.repeat):
        run = measured(timer, producer, ["compile", "-W", "proof.mm1", f"proof-{index}.mmb"],
                       work, None, pins, f"generate-{index}", PRODUCER_ADDRESS_SPACE)
        digests.add(sha256(work / f"proof-{index}.mmb"))
        generation.append(run)
    report["generation"] = {"runs": generation, "wall_ms": summary(generation, "wall_ms"),
                            "peak_rss_kib": summary(generation, "peak_rss_kib"),
                            "deterministic": len(digests) == 1, "proof_sha256": sorted(digests),
                            "proof_bytes": (work / "proof-0.mmb").stat().st_size}
    proofs = {"generated": work / "proof-0.mmb"}
    if args.retained_proof:
        shutil.copyfile(args.retained_proof, work / "retained.mmb")
        proofs["retained"] = work / "retained.mmb"
    report["checking"] = {}
    for label, proof in proofs.items():
        runs = [measured(timer, checker, [str(proof)], work, work / "spec.mm0", pins,
                         f"check-{label}-{index}") for index in range(args.repeat)]
        report["checking"][label] = {
            "proof_sha256": sha256(proof), "proof_bytes": proof.stat().st_size,
            "accepted": all(run["exit_code"] == 0 and run["stderr_bytes"] == 0 for run in runs),
            "runs": runs, "wall_ms": summary(runs, "wall_ms"),
            "peak_rss_kib": summary(runs, "peak_rss_kib")}
    startup = [measured(timer, checker, [str(CONTROLS / "different.mmb")], work,
                        CONTROLS / "different.mm0", pins, f"startup-{index}")
               for index in range(args.repeat)]
    report["startup"] = {"fixture": "controls/different.mmb", "runs": startup,
                         "wall_ms": summary(startup, "wall_ms"),
                         "peak_rss_kib": summary(startup, "peak_rss_kib")}
    (out / "measurement.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps({key: report[key] for key in ["flatten", "generation"] if key in report}
                     | {"checking": {label: {k: v for k, v in value.items() if k != "runs"}
                                     for label, value in report["checking"].items()}},
                     indent=2, default=str))
    return 0


if __name__ == "__main__":
    sys.exit(main())
