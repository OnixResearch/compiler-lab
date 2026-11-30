#!/usr/bin/env python3
"""Set up the optional Mantle adapter and admit its native evidence.

Mantle uses AGPL-3.0-or-later. The pinned upstream flake selects bootstrap tools.
Realization needs x86_64 Linux, bubblewrap, and user namespaces.
Setup can use several GiB. No tool acquisition occurs at module import.
Use the central setup flags --mantle-source, --artifact-source,
--tigerstyle-source, --octet-source, --cairn-source, --valence-source, and --basalt-source for pinned Git repositories.
Source transport changes keep the upstream graph, revisions, and NAR hashes.
Report admission uses compiler-lab-mantle-report-contracts-v1 only.
Setup verifies the original revision and NAR before a separate Nix derivation
applies the report patch. Tools and recipes retain the original source.
Setup executes every declared positive and rejection fixture through Nickel.
Raw controls and source identities remain in the Mantle setup state.
The declared bintools supplies ld through the fixed recipe PATH.
Rust checks every declared executable path and digest before it starts this
driver. check-profile then checks the supplied runtime paths independently.
Upstream fixture rejections do not establish a named invariant. Focused
corrected-profile controls have a separate evidence group.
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

    def fetch(spec):
        expression = "let source = builtins.fetchTree { " + " ".join(
            key + " = " + json.dumps(value) + ";" for key, value in spec.items()
        ) + " }; in { path = source.outPath; narHash = source.narHash; rev = source.rev; }"
        data = json.loads(command([
            nix, "--extra-experimental-features", "nix-command flakes",
            "eval", "--impure", "--json", "--expr", expression,
        ]))
        if not isinstance(data, dict) or set(data) != {"path", "narHash", "rev"}:
            raise RuntimeError("Nix returned an unsupported source identity report")
        if not all(isinstance(data[key], str) for key in ["path", "narHash", "rev"]):
            raise RuntimeError("Nix returned malformed source identities")
        if data["rev"] != spec["rev"]:
            raise RuntimeError("Nix returned a different pinned source revision")
        return {"outPath": data["path"], "narHash": data["narHash"], "rev": data["rev"]}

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
        _, root = repository(mantle, pins["revision"], pins["source_nar_hash"])
    else:
        root = fetch({"type": "github", "owner": "OnixResearch", "repo": "mantle",
                      "rev": pins["revision"], "narHash": pins["source_nar_hash"]})
    if root["rev"] != pins["revision"] or root["narHash"] != pins["source_nar_hash"]:
        raise RuntimeError("The canonical Mantle source differs from its pinned revision or NAR identity")
    identities["mantle-source-nar"] = root["narHash"]
    identities["mantle-source-revision"] = root["rev"]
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


def source_hashes(source, pins, allow_missing=False):
    source = Path(source)
    profile = pins["report_contract_profile"]
    paths = {"schemas/machine-contracts/prelude.ncl", "schemas/machine-contracts/inventory.ncl",
             "schemas/machine-contracts/route-plan-report.schema.json",
             profile["upstream_generator_entry"], profile["generator_entry"]}
    paths.update(path.relative_to(source).as_posix()
                 for path in (source / profile["generator_modules"]).rglob("*.rs"))
    if not any(path.startswith(profile["generator_modules"] + "/") for path in paths):
        raise ValueError("The Mantle contract generator modules are absent")
    for report in profile["reports"]:
        paths.update("schemas/machine-contracts/" + report + suffix
                     for suffix in [".schema.json", ".contract.ncl"])
    for report in profile["controlled_reports"]:
        paths.add("schemas/machine-contracts/fixtures/" + report + ".negatives.json")
        paths.update(profile["positive_fixtures"][report])
    hashes = {path: None if allow_missing and not (source / path).exists() else sha256_file(source / path)
              for path in sorted(paths)}
    recipe = profile["compact_negative_fixtures"]
    hashes[recipe] = sha256_file(source / recipe) if (source / recipe).is_file() else None
    return hashes


def nar_hash(nix, source, command):
    return command([nix, "--extra-experimental-features", "nix-command flakes",
                    "hash", "path", "--sri", "--type", "sha256", source]).strip()


def derive_contract_source(state, nix, pins, source, command):
    profile = pins["report_contract_profile"]
    patch = PINS.parents[3] / profile["patch"]
    patch_digest = sha256_file(patch)
    if patch_digest != profile["patch_sha256"]:
        raise ValueError("The Mantle report patch differs from the declared profile")
    if nar_hash(nix, source, command) != pins["source_nar_hash"]:
        raise ValueError("The canonical Mantle NAR differs before contract derivation")
    expression = """let
      pkgs = import (builtins.getFlake %s).outPath {};
      canonical = builtins.storePath %s;
      patchFile = builtins.path { path = builtins.toPath %s; name = "mantle-report-contracts.patch"; };
    in pkgs.runCommand %s { nativeBuildInputs = [ pkgs.patch ]; } ''
      mkdir "$out"
      cp -a ${canonical}/. "$out/"
      chmod -R u+w "$out"
      cd "$out"
      patch --batch --fuzz=0 -p1 < ${patchFile}
    ''""" % (json.dumps("github:NixOS/nixpkgs/" + pins["nixpkgs_revision"]),
              json.dumps(str(source)), json.dumps(str(patch.resolve())), json.dumps(profile["id"]))
    expression_path = state / "report-contract-source.nix"
    expression_path.write_text(expression + "\n")
    derived = Path(command([
        nix, "--extra-experimental-features", "nix-command flakes",
        "build", "--impure", "--no-write-lock-file", "--print-out-paths",
        "--out-link", state / "contract-source", "--file", expression_path,
    ]).strip()).resolve()
    original_hashes = source_hashes(source, pins, allow_missing=True)
    corrected_hashes = source_hashes(derived, pins)
    if corrected_hashes[profile["compact_negative_fixtures"]] != profile["compact_negative_fixtures_sha256"]:
        raise ValueError("The corrected Mantle rejection fixture identity differs")
    if corrected_hashes[profile["generator_entry"]] != profile["generator_entry_sha256"]:
        raise ValueError("The corrected Mantle contract generator identity differs")
    generator_paths = [path for path in corrected_hashes
                       if path in [profile["generator_entry"], profile["upstream_generator_entry"]]
                       or path.startswith(profile["generator_modules"] + "/")]
    record = {
        "schema": 1, "id": profile["id"],
        "original": {"source": str(source), "revision": pins["revision"],
                     "nar_hash": pins["source_nar_hash"], "sha256": original_hashes},
        "corrected": {"source": str(derived), "nar_hash": nar_hash(nix, derived, command),
                      "sha256": corrected_hashes},
        "patch": {"path": str(patch.resolve()), "sha256": patch_digest},
        "generator": {"entry": profile["generator_entry"],
                      "upstream_entry": profile["upstream_generator_entry"],
                      "command": profile["generator_command"],
                      "original_sha256": {path: original_hashes.get(path) for path in generator_paths},
                      "corrected_sha256": {path: corrected_hashes[path] for path in generator_paths}},
        "derivation": {"expression": str(expression_path), "sha256": sha256_file(expression_path)},
        "original_rejections": "Original report rejection evidence remains unchanged. This profile does not admit original contracts.",
    }
    return derived, record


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
    corrected_source, contract_profile = derive_contract_source(
        state, nix, pins, canonical_source, command)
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
      { name = "git"; path = pkgs.git; }
      { name = "bintools"; path = pkgs.stdenv.cc.bintools; }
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
    source = canonical_source
    contract_profile["tools_source"] = {
        "flake_reference": ref, "flake_source": str((tools_root / "source").resolve()),
        "recipe_source": str(source), "revision": pins["revision"],
        "nar_hash": pins["source_nar_hash"],
        "flake_source_nar_hash": nar_hash(nix, (tools_root / "source").resolve(), command),
    }
    tools = {
        "mantle": str((tools_root / "mantle/bin/mantle").resolve()),
        "mantle-nickel": str((tools_root / "nickel/bin/nickel").resolve()),
        "mantle-python": str((tools_root / "python/bin/python3").resolve()),
        "mantle-driver": str(Path(__file__).resolve()),
        "mantle-shell": str((tools_root / "shell/bin/bash").resolve()),
        "mantle-busybox": str((tools_root / "busybox/bin/busybox").resolve()),
        "mantle-coreutils": str((tools_root / "coreutils").resolve()),
        "mantle-git": str(tools_root.joinpath("git").resolve() / "bin/git"),
        "mantle-tar": str((tools_root / "tar/bin/tar").resolve()),
        "mantle-linker": str(tools_root.joinpath("linker").resolve() / "bin/cc"),
        "mantle-ld": str(tools_root.joinpath("bintools").resolve() / "bin/ld"),
        "mantle-bwrap": str((tools_root / "bwrap/bin/bwrap").resolve()),
        "mantle-fusermount3": str((tools_root / "fuse/bin/fusermount3").resolve()),
        "mantle-nix": str((tools_root / "nix/bin/nix").resolve()),
        "mantle-nix-store": str(tools_root.joinpath("nix").resolve() / "bin/nix-store"),
    }
    versions = {}
    for name in ["mantle", "mantle-nickel", "mantle-bwrap"]:
        versions[name] = command([tools[name], "--version"]).strip()
    identities.update(versions)
    runtime_paths = dict(tools)
    runtime_paths.update({
        "compiler-" + name: str(compiler / "bin" / name)
        for name in ["rustc", "cargo", "rustdoc"]
    })
    contract_profile["runtime_tools"] = {
        name: {"path": path, **({"nar_hash": nar_hash(nix, path, command)}
                                if Path(path).is_dir() else {"sha256": sha256_file(path)})}
        for name, path in sorted(runtime_paths.items())
    }
    contract_profile["runtime_tools"]["mantle-nickel"].update(
        revision=pins["nickel_revision"], version=versions["mantle-nickel"])
    contract_profile["runtime_tools"]["mantle"].update(
        revision=pins["revision"], version=versions["mantle"])
    profile_path = state / "report-contract-profile.json"
    contract_profile["profile_path"] = str(profile_path)
    profile_path.write_text(json.dumps(contract_profile, indent=2) + "\n")
    controls = json.loads(command([
        tools["mantle-python"], tools["mantle-driver"], "contract-controls",
        corrected_source, tools["mantle-nickel"], state / "contract-controls",
    ]))
    contract_profile["controls"] = controls
    profile_path.write_text(json.dumps(contract_profile, indent=2) + "\n")
    tools["mantle-contract-profile"] = str(profile_path)
    identities["mantle-report-contract-profile"] = contract_profile["id"]
    identities["mantle-report-contract-profile-sha256"] = sha256_file(profile_path)
    identities["mantle-report-contract-provenance"] = json.dumps(contract_profile, sort_keys=True)
    identities["mantle-contract-source-nar"] = contract_profile["corrected"]["nar_hash"]
    identities["mantle-contract-patch-sha256"] = contract_profile["patch"]["sha256"]
    identities["mantle-compiler-under-test"] = str(compiler)
    identities["mantle-bootstrap-policy"] = "upstream locked flake, package checks disabled during tool setup"
    (state / "versions.json").write_text(json.dumps(identities, indent=2) + "\n")
    return {"sources": {"mantle": str(source), "mantle-contract-profile": str(corrected_source)},
            "tools": tools, "identities": identities}


def load(path, max_bytes=8 * 1024 * 1024):
    path = Path(path)
    if max_bytes is not None and path.stat().st_size > max_bytes:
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


def nickel_expression(contract, report):
    paths = [str(Path(path).resolve()) for path in [contract, report]]
    if any("%{" in path for path in paths):
        raise ValueError("A Mantle contract path contains Nickel interpolation")
    return "let Report = import %s in (import %s) | Report\n" % tuple(
        json.dumps(path) for path in paths)


def contract_controls(source, nickel, destination):
    import jsonschema
    source, destination = Path(source).resolve(), Path(destination).resolve()
    destination.mkdir(parents=True, exist_ok=True)
    pins = load(PINS)
    profile = pins["report_contract_profile"]
    records = []
    manifest = destination / "commands.json"

    def execute(report, case_id, artifact, positive, origin, suite, expected_path=None):
        directory = destination / suite / str(len(records))
        directory.mkdir(parents=True, exist_ok=True)
        artifact_path = directory / "report.json"
        artifact_path.write_text(json.dumps(artifact, ensure_ascii=False) + "\n")
        expression = directory / "admission.ncl"
        contract = source / ("schemas/machine-contracts/" + report + ".contract.ncl")
        expression.write_text(nickel_expression(contract, artifact_path))
        argv = [str(nickel), "export", "--format", "json", str(expression)]
        record = {"report": report, "id": case_id, "positive": positive, "origin": origin,
                  "suite": suite, "fixture_declared_path": expected_path, "argv": argv,
                  "expected_path": expected_path if suite == "corrected-profile-control" else None,
                  "claim": ("focused corrected-profile rejection" if suite == "corrected-profile-control"
                            else "positive admission" if positive
                            else "upstream fixture rejection only; no named-invariant claim"),
                  "artifact": str(artifact_path), "artifact_sha256": sha256_file(artifact_path),
                  "expression": str(expression), "expression_sha256": sha256_file(expression)}
        records.append(record)
        record.update(status=None, stdout="", stderr="", matched=False)
        try:
            completed = subprocess.run(argv, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
            record.update(status=completed.returncode, stdout=completed.stdout, stderr=completed.stderr)
            if positive:
                matched = completed.returncode == 0 and json.loads(completed.stdout) == artifact
            else:
                # Import, syntax, process, and tool failures do not establish contract rejection.
                matched = (completed.returncode == 1
                           and completed.stderr.startswith("error: contract broken by a value"))
            record["matched"] = matched
        except OSError as error:
            record["prerequisite_error"] = str(error)
            raise ValueError("The Mantle Nickel control prerequisite failed") from error
        finally:
            manifest.write_text(json.dumps(records, indent=2) + "\n")
        if not matched:
            raise ValueError("Mantle Nickel control failed: " + report + "/" + case_id)

    for report in profile["controlled_reports"]:
        schema = load(source / ("schemas/machine-contracts/" + report + ".schema.json"))
        jsonschema.Draft202012Validator.check_schema(schema)
        validator = jsonschema.Draft202012Validator(schema)
        positives = profile["positive_fixtures"][report]
        if not positives:
            raise ValueError("Mantle contract controls lack a positive fixture")
        for path in positives:
            artifact = load(source / path)
            validator.validate(artifact)
            execute(report, path, artifact, True, path, "corrected-profile-positive")
        path = "schemas/machine-contracts/fixtures/" + report + ".negatives.json"
        negatives = load(source / path)["cases"]
        ids = [case["id"] for case in negatives]
        if not ids or len(ids) != len(set(ids)):
            raise ValueError("Mantle rejection controls are absent or repeated")
        for case in negatives:
            execute(report, case["id"], case["artifact"], False, path,
                    "upstream-fixture-rejection", case["expected_path"])
    import copy
    recipe_path = profile["compact_negative_fixtures"]
    recipes = load(source / recipe_path)["cases"]
    for case in recipes:
        report = case["report"]
        if report not in profile["controlled_reports"]:
            raise ValueError("A Mantle compact fixture names an unsupported report")
        artifact = load(source / profile["positive_fixtures"][report][0])
        if case["op"] == "set":
            value = copy.deepcopy(case["value"])
        elif case["op"] == "repeat":
            value = [copy.deepcopy(case["value"]) for _ in range(case["count"])]
        else:
            raise ValueError("A Mantle compact fixture has an unsupported operation")
        if case["path"] == "":
            artifact = value
        else:
            segments = case["path"].split("/")[1:]
            if not case["path"].startswith("/"):
                raise ValueError("A Mantle compact fixture lacks a JSON pointer")
            segments = [segment.replace("~1", "/").replace("~0", "~") for segment in segments]
            parent = artifact
            for segment in segments[:-1]:
                parent = parent[int(segment)] if isinstance(parent, list) else parent[segment]
            key = int(segments[-1]) if isinstance(parent, list) else segments[-1]
            parent[key] = value
        execute(report, case["id"], artifact, False, recipe_path,
                "corrected-profile-control", case["expected_path"])
    return {"id": profile["id"], "success": True, "manifest": str(manifest),
            "manifest_sha256": sha256_file(manifest),
            "positive_count": sum(record["positive"] for record in records),
            "upstream_fixture_rejection_count": sum(
                record["suite"] == "upstream-fixture-rejection" for record in records),
            "focused_rejection_count": sum(
                record["suite"] == "corrected-profile-control" for record in records)}


def check_profile(original, corrected, profile_path, runtime_paths_json, evidence):
    pins = load(PINS)
    expected = pins["report_contract_profile"]
    profile = load(profile_path)
    if (profile["id"] != expected["id"] or profile["schema"] != 1
            or profile["original"]["revision"] != pins["revision"]
            or profile["original"]["nar_hash"] != pins["source_nar_hash"]
            or profile["patch"]["sha256"] != expected["patch_sha256"]):
        raise ValueError("Mantle report admission needs its explicit corrected profile")
    if (Path(original).resolve() != Path(profile["original"]["source"])
            or Path(corrected).resolve() != Path(profile["corrected"]["source"])
            or Path(original).resolve() == Path(corrected).resolve()):
        raise ValueError("Mantle recipe and corrected contract source identities differ")
    if sha256_file(profile["patch"]["path"]) != expected["patch_sha256"]:
        raise ValueError("The Mantle report patch identity differs")
    runtime_paths = json.loads(runtime_paths_json)
    recorded_tools = profile["runtime_tools"]
    if (recorded_tools["mantle-nickel"]["revision"] != pins["nickel_revision"]
            or recorded_tools["mantle"]["revision"] != pins["revision"]):
        raise ValueError("The Mantle runtime tool revision declaration differs")
    if set(runtime_paths) != set(recorded_tools) or profile_path != profile["profile_path"]:
        raise ValueError("The Mantle runtime tool declaration differs")
    for name, identity in recorded_tools.items():
        path = runtime_paths[name]
        if path != identity["path"]:
            raise ValueError("The Mantle raw runtime invocation path differs: " + name)
        if "sha256" in identity and sha256_file(path) != identity["sha256"]:
            raise ValueError("The Mantle runtime executable digest differs: " + name)
    if (runtime_paths["mantle-driver"] != __file__
            or runtime_paths["mantle-python"] != sys.executable):
        raise ValueError("The executing Mantle admission driver or interpreter differs")
    nix = runtime_paths["mantle-nix"]
    for kind, source in [("original", original), ("corrected", corrected)]:
        if source_hashes(source, pins, allow_missing=kind == "original") != profile[kind]["sha256"]:
            raise ValueError("The Mantle " + kind + " contract artifact identities differ")
    evidence = Path(evidence)
    records = []

    def command(argv):
        argv = [str(value) for value in argv]
        completed = subprocess.run(argv, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        records.append({"argv": argv, "status": completed.returncode,
                        "stdout": completed.stdout, "stderr": completed.stderr})
        (evidence / "contract-profile-identity-commands.json").write_text(json.dumps(records, indent=2) + "\n")
        if completed.returncode:
            raise ValueError("Mantle contract source identity prerequisite failed")
        return completed.stdout
    for name, identity in recorded_tools.items():
        if "nar_hash" in identity and nar_hash(nix, runtime_paths[name], command) != identity["nar_hash"]:
            raise ValueError("The Mantle runtime directory identity differs: " + name)

    for kind, source in [("original", original), ("corrected", corrected)]:
        if nar_hash(nix, source, command) != profile[kind]["nar_hash"]:
            raise ValueError("The Mantle " + kind + " source NAR identity differs")
    controls = profile["controls"]
    manifest = Path(controls["manifest"])
    if (controls["id"] != expected["id"] or controls["success"] is not True
            or controls["positive_count"] < len(expected["controlled_reports"])
            or controls["focused_rejection_count"] < len(expected["controlled_reports"])
            or sha256_file(manifest) != controls["manifest_sha256"]):
        raise ValueError("Mantle lacks successful corrected Nickel contract controls")
    expected_cases = set()
    for report in expected["controlled_reports"]:
        expected_cases.update((report, path, "corrected-profile-positive")
                              for path in expected["positive_fixtures"][report])
        path = Path(corrected) / ("schemas/machine-contracts/fixtures/" + report + ".negatives.json")
        expected_cases.update((report, case["id"], "upstream-fixture-rejection")
                              for case in load(path)["cases"])
    expected_cases.update((case["report"], case["id"], "corrected-profile-control")
                          for case in load(Path(corrected) / expected["compact_negative_fixtures"])["cases"])
    control_records = load(manifest, max_bytes=None)
    observed_cases = {(record["report"], record["id"], record["suite"]) for record in control_records}
    if observed_cases != expected_cases or len(control_records) != len(expected_cases):
        raise ValueError("The Mantle Nickel controls do not cover every declared fixture")
    for record in control_records:
        if record["positive"] != (record["suite"] == "corrected-profile-positive"):
            raise ValueError("A Mantle control has a different evidence classification")
        matched = (record["status"] == 0 if record["positive"] else
                   record["status"] == 1
                   and record["stderr"].startswith("error: contract broken by a value"))
        if not matched or record["matched"] is not True:
            raise ValueError("A Mantle Nickel control lacks its expected admission result")
        for name in ["artifact", "expression"]:
            if sha256_file(record[name]) != record[name + "_sha256"]:
                raise ValueError("A retained Mantle Nickel control input identity differs")
    shutil.copytree(manifest.parent, evidence / "contract-controls", dirs_exist_ok=True)
    (evidence / "report-contract-profile.json").write_text(json.dumps(profile, indent=2) + "\n")
    return profile


def schema_admit(source, schema_name, report_path, profile_path):
    import jsonschema
    profile = load(profile_path)
    pins = load(PINS)
    if (profile["id"] != pins["report_contract_profile"]["id"]
            or profile["original"]["revision"] != pins["revision"]
            or profile["original"]["nar_hash"] != pins["source_nar_hash"]
            or profile["patch"]["sha256"] != pins["report_contract_profile"]["patch_sha256"]
            or profile["controls"]["success"] is not True
            or Path(source).resolve() == Path(profile["original"]["source"])
            or Path(source).resolve() != Path(profile["corrected"]["source"])
            or schema_name not in pins["report_contract_profile"]["reports"]):
        raise ValueError("Mantle JSON Schema admission lacks its corrected profile")
    relative = "schemas/machine-contracts/" + schema_name + ".schema.json"
    schema_path = Path(source) / relative
    if sha256_file(schema_path) != profile["corrected"]["sha256"][relative]:
        raise ValueError("The corrected Mantle JSON Schema identity differs")
    schema = load(schema_path)
    jsonschema.Draft202012Validator.check_schema(schema)
    jsonschema.Draft202012Validator(schema).validate(load(report_path))
    return {"profile": profile, "report_sha256": sha256_file(report_path), "schema": relative,
            "schema_sha256": sha256_file(schema_path)}


def archive(source, vendor, destination):
    # Bind bytes and modes, not host timestamps or directory names.
    entries = []
    for prefix, root in [("source", Path(source)), ("vendor", Path(vendor))]:
        for directory, dirs, names in os.walk(root, followlinks=False):
            dirs.sort()
            if prefix == "source" and Path(directory) == root:
                dirs[:] = [name for name in dirs if name not in {".git", "target"}]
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


def workspace_tests_passed(lines):
    """An empty target is valid only if another target reports a pass."""
    passed = False
    running = None
    for line in lines:
        if line.startswith("running "):
            header = re.fullmatch(r"running ([0-9]+) tests?", line.rstrip("\r\n"))
            if header:
                if running is not None:
                    return False
                running = int(header[1])
        elif line.startswith("test result:"):
            counts = re.match(r"test result: ok\. ([0-9]+) passed; 0 failed; "
                              r"([0-9]+) ignored; ([0-9]+) measured; 0 filtered out;", line)
            if counts is None:
                return False
            successes, ignored, measured = map(int, counts.groups())
            if running != successes + ignored + measured:
                return False
            passed |= successes > 0
            running = None
    return passed and running is None


def admit(source, profile_path, report_path, interchange, expected_file, state, store, success):
    schema_admit(source, "build-json-report", report_path, profile_path)
    report = load(report_path)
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
                with path.open() as transcript:
                    tests_passed = workspace_tests_passed(transcript)
                shutil.copyfile(path, evidence / "native-tests.txt")
    binding = admit_interchange(interchange, root, report, success)
    if success and not tests_passed:
        raise ValueError("Mantle needs a completed workspace test run with a pass and no failures or filters")
    print(json.dumps({"products": products, "tests_passed": tests_passed, "compiler_execution": execution,
                      "reuse": {"granularity": "whole-workspace-derivation", "counts": counts, "root_cached": root["cached"] if root else False},
                      "interchange": binding}))


def contract_tests(source, profile_path, nickel, destination):
    import unittest
    source = Path(source)
    profile = load(profile_path)
    if (profile["id"] != load(PINS)["report_contract_profile"]["id"]
            or source.resolve() != Path(profile["corrected"]["source"])):
        raise ValueError("Mantle contract tests need the explicit corrected source profile")

    class ContractTests(unittest.TestCase):
        def test_upstream_request_identity(self):
            fixtures = load(source / "fixtures/mantle-build-contract/producer/fixtures-v1.json")
            request = fixtures["request"]
            self.assertEqual(request_identity(request), request["identity"])
            request["required_products"].reverse()
            self.assertNotEqual(request_identity(request), request["identity"])

        def test_native_report_compatibility(self):
            controls = contract_controls(source, nickel, destination)
            self.assertTrue(controls["success"])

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
    elif sys.argv[1] == "contract-controls":
        print(json.dumps(contract_controls(*sys.argv[2:])))
    elif sys.argv[1] == "check-profile":
        print(json.dumps(check_profile(*sys.argv[2:])))
    elif sys.argv[1] == "schema-admit":
        print(json.dumps(schema_admit(*sys.argv[2:])))
    elif sys.argv[1] == "contract-tests":
        contract_tests(*sys.argv[2:])
    else:
        raise SystemExit("Use the central build-system setup command")
