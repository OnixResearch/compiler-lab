#!/usr/bin/env python3
"""Set up the optional Mantle adapter and admit its native evidence.

Mantle uses AGPL-3.0-or-later. The pinned upstream flake selects bootstrap tools.
Realization needs x86_64 Linux, bubblewrap, and user namespaces.
Setup can use several GiB. No tool acquisition occurs at module import.
Use the central setup flags --mantle-source, --artifact-source,
--tigerstyle-source, --octet-source, --cairn-source, --valence-source, and --basalt-source for pinned Git repositories.
Source transport changes keep the upstream graph, revisions, and NAR hashes.
"""

import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile

PINS = Path(__file__).resolve().parents[1] / "src/validation/build_system/mantle-pins.json"


def pinned_local_sources(args, state, nix, pins, identities, command, environment):
    source_roots = {
        "mantle": getattr(args, "mantle_source", None),
        "onix-artifact": getattr(args, "artifact_source", None),
        "tigerstyle-rs": getattr(args, "tigerstyle_source", None),
        "octet": getattr(args, "octet_source", None),
        "cairn": getattr(args, "cairn_source", None),
        "valence": getattr(args, "valence_source", None),
        "basalt": getattr(args, "basalt_source", None),
    }
    selected = {name: source_roots[pin["source_root"]] for name, pin in pins["local_source_pins"].items()}
    selected_cargo = {name: source_roots[pin["source_root"]] for name, pin in pins["cargo_source_pins"].items()}
    mantle = getattr(args, "mantle_source", None)
    if not any(source_roots.values()):
        return "github:OnixResearch/mantle/" + pins["revision"], None

    def fetch(spec):
        expression = "let source = builtins.fetchTree { " + " ".join(
            key + " = " + json.dumps(value) + ";" for key, value in spec.items()
        ) + " }; in { path = source.outPath; narHash = source.narHash; }"
        data = json.loads(command([
            nix, "--extra-experimental-features", "nix-command flakes",
            "eval", "--impure", "--json", "--expr", expression,
        ]))
        if not isinstance(data, dict) or set(data) != {"path", "narHash"}:
            raise RuntimeError("Nix returned an unsupported source identity report")
        if not all(isinstance(data[key], str) for key in ["path", "narHash"]):
            raise RuntimeError("Nix returned malformed source identities")
        return {"outPath": data["path"], "narHash": data["narHash"]}

    def repository(path, revision, nar_hash=None):
        path = Path(path).resolve()
        if not path.is_dir():
            raise RuntimeError("A local Mantle source repository is absent: " + str(path))
        spec = {"type": "git", "url": path.as_uri(), "rev": revision}
        if nar_hash:
            spec["narHash"] = nar_hash
        # fetchTree selects the exact commit. It excludes unrelated worktree files.
        return spec, fetch(spec)

    if mantle:
        _, root = repository(mantle, pins["revision"])
    else:
        root = fetch({"type": "github", "owner": "OnixResearch", "repo": "mantle", "rev": pins["revision"]})
    identities["mantle-source-nar"] = root["narHash"]
    source = Path(root["outPath"])
    if not any(selected.values()) and not any(selected_cargo.values()):
        return "path:" + str(source), source
    transport = Path(tempfile.mkdtemp(prefix="source-transport-", dir=state))
    shutil.copytree(source, transport, dirs_exist_ok=True)
    lock_path = transport / "flake.lock"
    # Store copies retain read-only modes. Only this transport lockfile changes.
    lock_path.chmod(lock_path.stat().st_mode | 0o200)
    transport_lock = json.loads(lock_path.read_text())
    git_transports = {}
    for name, path in selected.items():
        if not path:
            continue
        expected = pins["local_source_pins"][name]
        node = transport_lock["nodes"][name]["locked"]
        if node["rev"] != expected["revision"] or node["narHash"] != expected["narHash"]:
            raise RuntimeError("The Mantle source lock differs from the committed pin: " + name)
        spec, observed = repository(path, expected["revision"], expected["narHash"])
        if observed["narHash"] != expected["narHash"]:
            raise RuntimeError("A local Mantle input has a different NAR hash: " + name)
        if node["type"] == "github":
            remote = "github.com/" + node["owner"] + "/" + node["repo"]
            urls = ["ssh://git@" + remote + ".git", "https://" + remote + ".git", "https://" + remote]
        else:
            urls = [node["url"]]
            if node["url"].startswith("ssh://github.com/"):
                urls.append(node["url"].replace("ssh://github.com/", "ssh://git@github.com/", 1))
        git_transports.update((url, spec["url"]) for url in urls)
        # Change transport only. Keep the original graph, revision, and NAR identity.
        node["url"] = spec["url"]
        node.pop("ref", None)
        if node["type"] == "github":
            node["type"] = "git"
            del node["owner"]
            del node["repo"]
        identities["mantle-local-" + name] = observed["narHash"]
    lock_path.write_text(json.dumps(transport_lock, indent=2) + "\n")
    shutil.copyfile(lock_path, state / "source-transport-lock.json")
    cargo_lock = (source / "Cargo.lock").read_text()
    for name, path in selected_cargo.items():
        if not path:
            continue
        expected = pins["cargo_source_pins"][name]
        revision = expected["revision"]
        cargo_source = "git+" + expected["repository"] + "?rev=" + revision + "#" + revision
        if 'source = "' + cargo_source + '"' not in cargo_lock:
            raise RuntimeError("The Mantle Cargo lock differs from the committed pin: " + name)
        spec, observed = repository(path, revision, expected["narHash"])
        if observed["narHash"] != expected["narHash"]:
            raise RuntimeError("A local Mantle Cargo source has a different NAR hash: " + name)
        git_transports[expected["repository"]] = spec["url"]
        identities["mantle-cargo-" + name] = observed["narHash"]
    # Nix runs Git for Cargo Git acquisition. Scope URL transport to this setup.
    # Keep canonical Cargo.lock bytes and all original source identities.
    config = state / "git-transport.conf"
    config.write_text("".join(
        "[url " + json.dumps(destination) + "]\n\tinsteadOf = " + json.dumps(origin) + "\n"
        for origin, destination in sorted(git_transports.items())
    ))
    (state / "git-transport.json").write_text(json.dumps({
        "scope": "Credential-free setup transport only. Cargo.lock and source identities stay unchanged.",
        "urls": git_transports,
    }, indent=2) + "\n")
    environment["GIT_CONFIG_NOSYSTEM"] = "1"
    environment["GIT_CONFIG_GLOBAL"] = str(config)
    return "path:" + str(transport), source


def setup(args, root):
    pins = json.loads(PINS.read_text())
    identities = {
        "mantle-revision": pins["revision"],
        "mantle-license": pins["license"],
        "mantle-bootstrap-rust-overlay": pins["bootstrap_rust_overlay_revision"],
        "mantle-bootstrap-toolchain": pins["bootstrap_toolchain"],
        "mantle-nickel-revision": pins["nickel_revision"],
    }
    if platform.system() != "Linux" or platform.machine() != "x86_64":
        identities["mantle-realization"] = "unsupported: pinned interchange supports x86_64 Linux only"
        return {"sources": {}, "tools": {}, "identities": identities}
    root = Path(root).resolve()
    state = root / "mantle"
    state.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(PINS, state / "pins.json")
    nix = shutil.which("nix")
    if not nix:
        raise RuntimeError("Mantle setup needs Nix")
    compiler = Path(args.compiler_root).resolve()
    if not (compiler / "bin/rustc").is_file() or not (compiler / "bin/cargo").is_file():
        raise RuntimeError("Mantle needs the declared compiler root with cargo and rustc")
    records = []
    environment = os.environ.copy()
    environment["NIX_PATH"] = ""
    environment["NIX_USER_CONF_FILES"] = "/dev/null"
    environment["NIX_REMOTE"] = "daemon"

    def command(argv):
        argv = [str(value) for value in argv]
        completed = subprocess.run(argv, env=environment, text=True,
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        records.append({"argv": argv, "status": completed.returncode,
                        "stdout": completed.stdout, "stderr": completed.stderr})
        (state / "commands.json").write_text(json.dumps(records, indent=2) + "\n")
        if completed.returncode:
            raise subprocess.CalledProcessError(completed.returncode, argv,
                                                completed.stdout, completed.stderr)
        return completed.stdout

    ref, canonical_source = pinned_local_sources(args, state, nix, pins, identities, command, environment)
    expr = """let
      upstream = builtins.getFlake %s;
      pkgs = import (builtins.getFlake %s).outPath {};
      py = pkgs.python3.withPackages (p: [p.jsonschema p.blake3]);
    in pkgs.linkFarm "compiler-lab-mantle-tools" [
      { name = "mantle"; path = upstream.packages.${pkgs.stdenv.hostPlatform.system}.default.overrideAttrs (_: { doCheck = false; }); }
      { name = "source"; path = upstream.outPath; }
      { name = "nickel"; path = (builtins.getFlake %s).packages.${pkgs.stdenv.hostPlatform.system}.default; }
      { name = "python"; path = py; }
      { name = "shell"; path = pkgs.bash; }
      { name = "busybox"; path = pkgs.pkgsStatic.busybox; }
      { name = "coreutils"; path = pkgs.coreutils; }
      { name = "tar"; path = pkgs.gnutar; }
      { name = "linker"; path = pkgs.stdenv.cc; }
      { name = "bwrap"; path = pkgs.bubblewrap; }
      { name = "fuse"; path = pkgs.fuse3; }
      { name = "nix"; path = pkgs.nix; }
    ]""" % (json.dumps(ref), json.dumps("github:NixOS/nixpkgs/" + pins["nixpkgs_revision"]),
              json.dumps("github:tweag/nickel/" + pins["nickel_revision"]))
    try:
        output = command([
            nix, "--extra-experimental-features", "nix-command flakes",
            "build", "--impure", "--no-write-lock-file", "--print-out-paths",
            "--out-link", state / "tools", "--expr", expr,
        ])
    except subprocess.CalledProcessError as error:
        sources = ", ".join(pins["source_prerequisites"])
        raise RuntimeError("Mantle setup failed for " + ref + ". See " + str(state / "commands.json")
                           + ". Check access to pinned sources: " + sources) from error
    tools_root = Path(output.strip()).resolve()
    source = (tools_root / "source").resolve()
    if canonical_source is not None:
        source = canonical_source
    tools = {
        "mantle": str((tools_root / "mantle/bin/mantle").resolve()),
        "mantle-nickel": str((tools_root / "nickel/bin/nickel").resolve()),
        "mantle-python": str((tools_root / "python/bin/python3").resolve()),
        "mantle-driver": str(Path(__file__).resolve()),
        "mantle-shell": str((tools_root / "shell/bin/bash").resolve()),
        "mantle-busybox": str((tools_root / "busybox/bin/busybox").resolve()),
        "mantle-coreutils": str((tools_root / "coreutils").resolve()),
        "mantle-tar": str((tools_root / "tar/bin/tar").resolve()),
        "mantle-linker": str(tools_root.joinpath("linker").resolve() / "bin/cc"),
        "mantle-bwrap": str((tools_root / "bwrap/bin/bwrap").resolve()),
        "mantle-fusermount3": str((tools_root / "fuse/bin/fusermount3").resolve()),
        "mantle-nix": str((tools_root / "nix/bin/nix").resolve()),
        "mantle-nix-store": str(tools_root.joinpath("nix").resolve() / "bin/nix-store"),
    }
    versions = {}
    for name in ["mantle", "mantle-nickel", "mantle-bwrap"]:
        versions[name] = command([tools[name], "--version"]).strip()
    identities.update(versions)
    identities["mantle-source-nar"] = command([
        nix, "--extra-experimental-features", "nix-command flakes",
        "hash", "path", "--sri", "--type", "sha256", source,
    ]).strip()
    identities["mantle-compiler-under-test"] = str(compiler)
    identities["mantle-bootstrap-policy"] = "upstream locked flake, package checks disabled during tool setup"
    (state / "versions.json").write_text(json.dumps(identities, indent=2) + "\n")
    return {"sources": {"mantle": str(source)}, "tools": tools, "identities": identities}


def load(path):
    path = Path(path)
    if path.stat().st_size > 8 * 1024 * 1024:
        raise ValueError("Mantle JSON exceeds 8 MiB")
    def unique(pairs):
        result = {}
        for key, value in pairs:
            if key in result:
                raise ValueError("Duplicate Mantle JSON field: " + key)
            result[key] = value
        return result
    return json.loads(path.read_text(), object_pairs_hook=unique)


def sha256_file(path):
    digest = hashlib.sha256()
    with Path(path).open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def archive(source, vendor, destination):
    # Bind bytes and modes, not host timestamps or directory names.
    entries = []
    for prefix, root in [("source", Path(source)), ("vendor", Path(vendor))]:
        for directory, dirs, names in os.walk(root, followlinks=False):
            dirs[:] = sorted(d for d in dirs if d not in {".git", "target"})
            for name in sorted(dirs + names):
                path = Path(directory) / name
                if path.is_symlink() or not (path.is_file() or path.is_dir()):
                    raise ValueError("Mantle source contains a link or special file: " + str(path))
                entries.append((prefix + "/" + path.relative_to(root).as_posix(), path))
    with tarfile.open(destination, "w", format=tarfile.USTAR_FORMAT) as bundle:
        for name, path in sorted(entries):
            item = bundle.gettarinfo(str(path), arcname=name)
            item.uid = item.gid = item.mtime = 0
            item.uname = item.gname = ""
            if item.isfile():
                with path.open("rb") as data:
                    bundle.addfile(item, data)
            else:
                bundle.addfile(item)
    print(sha256_file(destination))


def identity(domain, parts):
    import blake3
    return "b3:" + blake3.blake3((domain + "".join("|" + part for part in parts)).encode()).hexdigest()


def frame(domain, values):
    import blake3
    digest = blake3.blake3(domain.encode())
    for label, value in values:
        if isinstance(value, int):
            value = value.to_bytes(8, "little")
        elif isinstance(value, str):
            value = value.encode()
        for part in [label.encode(), value]:
            digest.update(len(part).to_bytes(8, "little"))
            digest.update(part)
    return "b3:" + digest.hexdigest()


def request_identity(request):
    fields = [("schema", request["schema"])]
    fields += [(wire, request[key]) for wire, key in [
        ("idempotency", "idempotency_key"), ("effect", "effect_identity"), ("attempt", "attempt_identity"),
        ("candidate", "candidate_identity"), ("pipeline", "pipeline_revision_identity"),
        ("plan", "plan_identity"), ("policy", "policy_identity"), ("platform", "platform")]]
    fields += [("required_product_count", len(request["required_products"]))]
    fields += [("required_product", name) for name in request["required_products"]]
    return frame("mantle.build-request.identity.v1", fields)


def exact(value, fields):
    if not isinstance(value, dict) or set(value) != set(fields.split()):
        raise ValueError("Mantle interchange fields differ from the pinned contract")


def digest(value):
    if not isinstance(value, str) or re.fullmatch(r"b3:[0-9a-f]{64}", value) is None:
        raise ValueError("Invalid Mantle interchange identity")


def label(value):
    if not isinstance(value, str) or re.fullmatch(r"[a-z][a-z0-9._:-]{0,127}", value) is None:
        raise ValueError("Invalid Mantle interchange label")


def native_log(state, row):
    selected = row.get("log_file") or row.get("saved_log_path")
    path = Path(selected) if selected else Path(state) / "logs" / (Path(row["drv_key"]).name + ".log")
    path = path.resolve()
    if not path.is_relative_to(Path(state).resolve()):
        raise ValueError("Mantle log escapes private state")
    return path


def admit_interchange(directory, root, report, success):
    import blake3
    request = load(Path(directory) / "request.json")
    observed = load(Path(directory) / "observation.json")
    exact(request, "schema identity idempotency_key effect_identity attempt_identity candidate_identity pipeline_revision_identity plan_identity policy_identity platform required_products")
    exact(observed, "schema identity request_identity outcome products builder_identity worker_identity store_identity cache logs metrics receipt_identity non_claims")
    if request["schema"] != "mantle.build-request.v1" or observed["schema"] != "mantle.build-observation.v1":
        raise ValueError("Unsupported Mantle interchange schema")
    for record in [request, observed]:
        for key, value in record.items():
            if key.endswith("identity") or key == "idempotency_key":
                if value is not None:
                    digest(value)
    label(request["platform"])
    required = request["required_products"]
    if len(required) > 256 or required != sorted(set(required)):
        raise ValueError("Noncanonical required products")
    for value in required:
        label(value)
    if request["identity"] != request_identity(request):
        raise ValueError("Mantle request identity differs")
    expected_builder = identity("mantle.build-engine.identity.v1", ["0.1.0"])
    expected_store = identity("mantle.build-store.identity.v1", ["/nix/store"])
    if not success and len(report["failed"]) != 1:
        raise ValueError("Mantle failure needs one native cause")
    derivation = root["drv_key"] if success else report["failed"][0]["drv_key"]
    plan = identity("mantle.build-plan.identity.v1", [derivation])
    expected = {
        "plan_identity": plan,
        "idempotency_key": identity("mantle.build-idempotency.identity.v1", [plan, expected_store]),
        "effect_identity": identity("mantle.build-effect.identity.v1", [plan]),
        "attempt_identity": identity("mantle.build-attempt.identity.v1", [plan, "1"]),
        "candidate_identity": identity("mantle.build-candidate.identity.v1", [plan]),
        "pipeline_revision_identity": identity("mantle.build-pipeline.identity.v1", ["0.1.0"]),
        "policy_identity": identity("mantle.build-policy.identity.v1", [report["hermeticity_mode"], "no-substitute", "1"]),
    }
    if any(request[key] != value for key, value in expected.items()):
        raise ValueError("Mantle request does not bind the native plan and policy")
    raw_logs = []
    log = native_log(report["state_dir"], root if success else report["failed"][0])
    if log.is_file():
        raw_logs.append(blake3.blake3(log.read_bytes()).hexdigest())
    expected_logs = [identity("mantle.build-log.identity.v1", [value]) for value in raw_logs]
    if observed["logs"] != expected_logs:
        raise ValueError("Mantle log identities differ from retained native logs")
    receipt_parts = [
        blake3.blake3(Path(output["artifact_attestation"]["path"]).read_bytes()).hexdigest()
        for output in sorted(root["outputs"], key=lambda output: output["name"])
    ] if success else raw_logs
    if observed["receipt_identity"] != identity("mantle.build-receipt.identity.v1", receipt_parts):
        raise ValueError("Mantle receipt identity differs from native evidence")
    if success:
        kind = "local" if root["cached"] else "none"
        source = identity("mantle.build-cache-source.identity.v1", ["/nix/store", derivation]) if root["cached"] else None
        if observed["cache"] != {"kind": kind, "source_identity": source}:
            raise ValueError("Mantle cache identity differs from its native root")
    if observed["request_identity"] != request["identity"] or observed["builder_identity"] != expected_builder or observed["store_identity"] != expected_store:
        raise ValueError("Mantle request, builder, or store differs")
    if request["platform"] != "x86_64-linux" or observed["worker_identity"] != identity("mantle.build-worker.identity.v1", [request["platform"]]):
        raise ValueError("Mantle platform differs")
    if observed["outcome"] != ("success" if success else "failed") or observed["receipt_identity"] is None:
        raise ValueError("Mantle outcome or receipt differs")
    exact(observed["cache"], "kind source_identity")
    cache = observed["cache"]
    if cache["kind"] not in ["none", "local"] or (cache["kind"] == "none") != (cache["source_identity"] is None):
        raise ValueError("Mantle cache observation contradicts offline policy")
    if cache["source_identity"] is not None:
        digest(cache["source_identity"])
    products = observed["products"]
    if len(products) > 256 or [p["name"] for p in products] != sorted(set(p["name"] for p in products)):
        raise ValueError("Mantle products are not canonical")
    if success and required != ["out", "tests"]:
        raise ValueError("Mantle required products differ")
    if success and required != [p["name"] for p in products]:
        raise ValueError("Mantle product set differs")
    fields = [("schema", observed["schema"]), ("request", observed["request_identity"]), ("outcome", observed["outcome"]), ("product_count", len(products))]
    for product in products:
        exact(product, "name artifact_identity store_identity")
        label(product["name"])
        digest(product["artifact_identity"])
        digest(product["store_identity"])
        if product["store_identity"] != observed["store_identity"]:
            raise ValueError("Mantle product store differs")
        if success:
            native = next(p for p in root["outputs"] if p["name"] == product["name"])
            actual = "b3:" + blake3.blake3(Path(native["path"]).read_bytes()).hexdigest()
            if product["artifact_identity"] != actual:
                raise ValueError("Mantle product bytes differ")
        fields += [("product_name", product["name"]), ("product_artifact", product["artifact_identity"]), ("product_store", product["store_identity"])]
    fields += [("builder", observed["builder_identity"]), ("worker", observed["worker_identity"]), ("store", observed["store_identity"]), ("cache_kind", cache["kind"])]
    if cache["source_identity"] is not None:
        fields += [("cache_source", cache["source_identity"])]
    for collection, singular in [("logs", "log"), ("metrics", "metric")]:
        rows = observed[collection]
        if len(rows) > 256:
            raise ValueError("Mantle interchange collection exceeds its limit")
        fields += [(singular + "_count", len(rows))]
        for row in rows:
            if collection == "logs":
                digest(row)
                fields += [("log", row)]
            else:
                exact(row, "name value")
                label(row["name"])
                if type(row["value"]) is not int or not 0 <= row["value"] < 2**64:
                    raise ValueError("Invalid Mantle metric")
                fields += [("metric_name", row["name"]), ("metric_value", row["value"])]
    fields += [("receipt", observed["receipt_identity"])]
    non_claims = [
        "build observation does not prove build correctness", "build observation does not prove sandbox completeness",
        "cache observation does not prove cache truth", "product admission does not prove product semantics",
        "build observation does not prove reproducibility", "build observation does not establish release readiness"]
    if observed["non_claims"] != non_claims:
        raise ValueError("Mantle non-claims differ")
    fields += [("non_claim_count", len(non_claims))] + [("non_claim", item) for item in non_claims]
    if observed["identity"] != frame("mantle.build-observation.identity.v1", fields):
        raise ValueError("Mantle observation identity differs")
    return {"request": request, "observation": observed}


def admit(source, report_path, interchange, expected_file, state, store, success):
    import jsonschema
    report = load(report_path)
    schema = load(Path(source) / "schemas/machine-contracts/build-json-report.schema.json")
    jsonschema.Draft202012Validator(schema).validate(report)
    if report["file"] != expected_file or report["state_dir"] != state or report["output_dir"] != store or report["store_dir"] != "/nix/store":
        raise ValueError("Mantle report names another request")
    outcomes = report["outcomes"]
    counts = report["counts"]
    cached = sum(row["cached"] for row in outcomes)
    expected_counts = {"succeeded_total": len(outcomes), "cached_total": cached, "built_total": len(outcomes) - cached, "failed_total": len(report["failed"])}
    if counts != expected_counts or report["diagnostic_persistence_failures"]:
        raise ValueError("Mantle counts or evidence persistence differ")
    roots = [row for row in outcomes if row["label"] == "compiler-lab-validation"]
    root = roots[0] if len(roots) == 1 else None
    if success and (report["failed"] or report["fod_mismatches"] or root is None):
        raise ValueError("Mantle success lacks one successful root")
    if not success and not report["failed"]:
        raise ValueError("Mantle failure lacks a native cause")
    evidence = Path(report_path).parent
    execution = False
    for row in outcomes:
        for output in row["outputs"]:
            receipt = Path(output["artifact_attestation"]["path"]).resolve()
            if not receipt.is_relative_to(Path(state).resolve()) or not receipt.is_file():
                raise ValueError("Mantle receipt escapes private state")
            receipt_dir = evidence / "native-receipts"
            receipt_dir.mkdir(exist_ok=True)
            name = hashlib.sha256((row["drv_key"] + ":" + output["name"]).encode()).hexdigest()
            shutil.copyfile(receipt, receipt_dir / (name + ".json"))
        path = native_log(state, row)
        if path.is_file():
            text = path.read_text(errors="replace")
            execution |= not row["cached"] and "Running `" in text and "rustc" in text
            shutil.copyfile(path, evidence / ("native-log-" + path.name))
    for failure in report["failed"]:
        path = native_log(state, failure)
        if path.is_file():
            shutil.copyfile(path, evidence / ("native-failure-" + path.name))
    products = []
    tests_passed = False
    if root:
        if sorted(p["name"] for p in root["outputs"]) != ["out", "tests"]:
            raise ValueError("Mantle native outputs differ")
        for output in root["outputs"]:
            path = Path(output["path"]).resolve()
            if not path.is_relative_to(Path(store).resolve()) or not path.is_file():
                raise ValueError("Mantle product escapes private output store")
            attestation = Path(output["artifact_attestation"]["path"]).resolve()
            if not attestation.is_relative_to(Path(state).resolve()) or not attestation.is_file():
                raise ValueError("Mantle attestation escapes private state")
            shutil.copyfile(attestation, evidence / (output["name"] + "-attestation.json"))
            if output["name"] == "out":
                products.append(str(path))
            else:
                text = path.read_text()
                tests_passed = "test result: ok." in text and "test result: FAILED" not in text
                shutil.copyfile(path, evidence / "native-tests.txt")
    binding = admit_interchange(interchange, root, report, success)
    if success and not tests_passed:
        raise ValueError("Mantle test transcript lacks successful tests")
    print(json.dumps({"products": products, "tests_passed": tests_passed, "compiler_execution": execution,
                      "reuse": {"granularity": "whole-workspace-derivation", "counts": counts, "root_cached": root["cached"] if root else False},
                      "interchange": binding}))


def contract_tests(source):
    import jsonschema
    import unittest
    source = Path(source)

    class ContractTests(unittest.TestCase):
        def test_upstream_request_identity(self):
            fixtures = load(source / "fixtures/mantle-build-contract/producer/fixtures-v1.json")
            request = fixtures["request"]
            self.assertEqual(request_identity(request), request["identity"])
            request["required_products"].reverse()
            self.assertNotEqual(request_identity(request), request["identity"])

        def test_native_report_compatibility(self):
            schema = load(source / "schemas/machine-contracts/build-json-report.schema.json")
            report = load(source / "schemas/machine-contracts/fixtures/build-json-report.valid.json")
            validator = jsonschema.Draft202012Validator(schema)
            validator.validate(report)
            for changed in [
                dict(report, schema="crunch-build-report-v2"),
                dict(report, unrecognized=True),
                {key: value for key, value in report.items() if key != "counts"},
            ]:
                with self.assertRaises(jsonschema.ValidationError):
                    validator.validate(changed)

        def test_duplicate_json_fields(self):
            with tempfile.TemporaryDirectory() as directory:
                path = Path(directory) / "duplicate.json"
                path.write_text('{"schema":1,"schema":2}')
                with self.assertRaises(ValueError):
                    load(path)

        def test_canonical_bounded_values(self):
            for value in ["b3:" + "A" * 64, "sha256:" + "0" * 64, "b3:00"]:
                with self.assertRaises(ValueError):
                    digest(value)
            for value in ["", "Upper", "a/b", "a" * 129]:
                with self.assertRaises(ValueError):
                    label(value)

    suite = unittest.defaultTestLoader.loadTestsFromTestCase(ContractTests)
    if not unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful():
        raise SystemExit(1)


if __name__ == "__main__":
    if sys.argv[1] == "archive":
        archive(*sys.argv[2:])
    elif sys.argv[1] == "admit":
        admit(*sys.argv[2:-1], success=sys.argv[-1] == "success")
    elif sys.argv[1] == "contract-tests":
        contract_tests(sys.argv[2])
    else:
        raise SystemExit("Use the central build-system setup command")
