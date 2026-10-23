"""Check the pinned exit0 control with the upstream oft and LPS tools."""

import hashlib
import json
import os
from pathlib import Path
import resource
import subprocess
import sys
from types import SimpleNamespace


IMAGE = "ghcr.io/theorem-labs/oss-fuzz-theorems-checker@sha256:cc9ae43a9f4b0dd59d7c8d30727d36e039bfe72a2a9f9c4a99c68e413037e902"
MODEL = "f1006fe8178338a499b5e5c41be83006c4edd058"
BINARY = "6114056c715d99eed82baecc287611936b5836907afe8f7e79b9fb702e86d6a8"
STATEMENT = "OssFuzzTheorems.Tests.toy.exit0.Statements.plain_halts"


def verify_sources(root, pins):
    for name, pin in pins["files"].items():
        content = (root / name).read_bytes()
        if len(content) != pin["bytes"] or hashlib.sha256(content).hexdigest() != pin["sha256"]:
            raise ValueError("The source hash differs: " + name)


def main():
    work = Path("/work")
    root = work / "source"
    pins = json.loads((work / "pins.json").read_text())
    verify_sources(root, pins)
    os.environ["PYTHONDONTWRITEBYTECODE"] = "1"
    os.environ["TMPDIR"] = str(work / "temporary")
    Path(os.environ["TMPDIR"]).mkdir()
    try:
        _, hard = resource.getrlimit(resource.RLIMIT_STACK)
        resource.setrlimit(resource.RLIMIT_STACK, (hard, hard))
    except (ValueError, OSError):
        pass
    version = subprocess.check_output(["rocq", "--version"], text=True).strip()
    reported_version = version.splitlines()[0].partition("version ")[2].strip()
    if reported_version not in {"9.2", "9.2.0"}:
        raise ValueError("The Rocq version differs: " + version)
    sys.path.insert(0, str(root / "tools"))
    sys.path.insert(0, str(root / "python"))
    from oft import check
    import yaml
    if yaml.__version__ != pins["python_dependency"]["version"]:
        raise ValueError("The Python dependency version differs")

    # Dune uses the upstream ELF generator, elf-snapshot, and the LPS libraries.
    subprocess.run(
        ["dune", "build", "--root", str(root), "-j", "1", "@theories/default", "@tests/default"],
        cwd=root, check=True,
    )
    binary = root / "_build/default/tests/toy/exit0/exit0.plain"
    binary_sha256 = hashlib.sha256(binary.read_bytes()).hexdigest()
    if binary_sha256 != BINARY:
        raise ValueError("The binary hash differs")
    candidate = work / "candidate.bin"
    if candidate.exists() and candidate.read_bytes() != binary.read_bytes():
        raise ValueError("The candidate binary differs")
    (work / "exit0.plain").write_bytes(binary.read_bytes())

    # The toy library has one shared Tests namespace outside its harness.
    loadpath = work / "loadpath"
    namespace = loadpath / "OssFuzzTheorems"
    namespace.mkdir(parents=True)
    (namespace / "Tests").symlink_to(root / "_build/default/tests", target_is_directory=True)
    os.environ["ROCQPATH"] = str(loadpath)

    # The published toy uses the Tests namespace. Supply its metadata to oft.
    harness = SimpleNamespace(
        dir="tests/toy/exit0", data={"rocq": "OssFuzzTheorems.Tests.toy.exit0"},
        project=SimpleNamespace(name="toy"), name="exit0",
    )
    statement = SimpleNamespace(id="toy/exit0/plain_halts", kind="halts", harness=harness)
    proof = SimpleNamespace(path="tests/proofs/toy/exit0/plain_halts", refutes=False)
    audit = work / "oft-work"
    audit.mkdir()
    allowed = check.allowed_axioms(str(root), "toolchain/allowed-axioms.txt")
    check.check_proof(
        str(root), statement, proof, str(root / "_build/default"),
        allowed, str(audit), sys.stdout, {},
    )
    wrappers = list(audit.glob("proof-*/wrapper.log"))
    if len(wrappers) != 1:
        raise ValueError("The upstream checker did not produce one wrapper")
    assumptions = sorted(check.wrapper_assumptions(wrappers[0].read_text()))
    if not set(assumptions) <= allowed:
        raise ValueError("The proof uses an extra assumption")
    del os.environ["ROCQPATH"]

    # The upstream controls reject wrong statements and extra axioms.
    with (work / "controls.log").open("w") as log:
        subprocess.run(["bash", "tests/check.sh"], cwd=root, stdout=log, stderr=subprocess.STDOUT, check=True)
    verify_sources(root, pins)
    result = {
        "schema": 1,
        "kernel_checked": True,
        "checker_image": IMAGE,
        "rocq_version": version,
        "model_commit": MODEL,
        "upstream_commit": pins["commit"],
        "python_dependency": pins["python_dependency"],
        "binary_sha256": binary_sha256,
        "statement": STATEMENT,
        "statement_sha256": pins["files"]["tests/toy/exit0/Statements.v"]["sha256"],
        "build_config_sha256": hashlib.sha256((root / "dune-project").read_bytes()).hexdigest(),
        "assumptions": assumptions,
        "upstream_controls_passed": True,
        "scope": "Termination in LPS under the statement premises. Every execution exits with status 0 or 2.",
    }
    (work / "kernel.json").write_text(json.dumps(result, indent=2) + "\n")
    print("Upstream kernel check: pass")


if __name__ == "__main__":
    main()
