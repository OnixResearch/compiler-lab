#!/usr/bin/env python3
"""Join tracked validation evidence, documented invocations, CLI dispatch, and compiled profiles."""

import argparse
import json
from pathlib import Path
import re
import subprocess
import tomllib


ROOT = Path(__file__).resolve().parents[1]
COMMAND = re.compile(r"\bcompiler-lab\s+validate\s+([a-z][\w-]*)\b")
PYTHON_RUNNER = re.compile(r"(?:^|\s)python3\s+(validation/[\w/-]+\.py)(?=\s|$)")
DIRECTORY = re.compile(r"\bvalidation/([\w-]+)/")
DISPATCH = re.compile(r'(?:(?:        #\[cfg\(feature = "([\w-]+)"\)\]\n))?'
                      r"        Checks::(\w+)\(options\) => (\w+::\w+)\(options\),")
DISABLED_HELP = re.compile(r"^  ([a-z][\w-]*): build with --features ([\w-]+)$", re.M)
REPLAY_SCHEMA = 1


def tracked_paths(root, pathspec):
    return subprocess.check_output(
        ["git", "ls-files", "-z", "--", *pathspec], cwd=root
    ).decode().rstrip("\0").split("\0")


def source_handlers(root):
    source = (root / "src/validation/mod.rs").read_text()
    body = source.split("pub fn execute(check: Checks)", 1)[1].split("\n    }", 1)[0]
    handlers = {}
    for feature, variant, handler in DISPATCH.findall(body):
        name = re.sub(r"(?<!^)(?=[A-Z])", "-", variant).lower()
        handlers[name] = {
            "handler": f"src/validation/mod.rs::{handler}",
            "required_feature": feature or None,
        }
    return handlers


def help_commands(help_text):
    """Return the compiled validate commands from the help text."""
    try:
        commands = help_text.split("Commands:\n", 1)[1].split("\n\n", 1)[0]
    except IndexError as error:
        raise ValueError("Validation help does not list its commands") from error
    return set(re.findall(r"^  ([a-z][\w-]*)\s", commands, flags=re.M)) - {"help"}


def declared_disabled(help_text):
    """Return each absent check and its feature from the help text."""
    return dict(DISABLED_HELP.findall(help_text))


def profile_inventory(help_text, capabilities):
    """Join the validate help with the compiled and disabled profiles."""
    active = help_commands(help_text)
    profiles = {row["id"] for row in capabilities.get("profiles", [])}
    if active != profiles:
        raise ValueError("Validation help and capabilities do not agree")
    disabled = {
        row["id"]: row["required_feature"] for row in capabilities.get("disabled_profiles", [])
    }
    if active & set(disabled):
        raise ValueError("A disabled profile also appears as a compiled profile")
    if declared_disabled(help_text) != disabled:
        raise ValueError("Validation help and disabled profiles do not agree")
    return active, disabled


def replay_expectations(capabilities):
    """Record the per-lane replay expectation without a lane run."""
    wasm = capabilities.get("disabled_wasm_mode")
    lanes = []
    for backend in capabilities["backends"]:
        rows = [op for op in backend["operations"] if op["operation"] == "replay_execution"]
        modes = list(backend["modes"])
        unavailable = []
        if backend["id"] == "wasm":
            if wasm and "wasm-spacewasm" in modes:
                raise ValueError("The wasm modes include the disabled strategy")
            if not wasm and "wasm-spacewasm" not in modes:
                raise ValueError("The wasm modes omit the compiled strategy")
            if wasm:
                unavailable.append({
                    "mode": wasm["id"],
                    "required_feature": wasm["required_feature"],
                })
        lanes.append({
            "lane": backend["id"],
            "modes": modes,
            "replay": rows[0]["state"] if rows else "absent",
            "unavailable_modes": unavailable,
        })
    return {
        "schema": 1,
        "bundle_schema": REPLAY_SCHEMA,
        "expectation": (
            "Replay keeps the saved configuration and report schema. "
            "An absent strategy reports unavailable and does not change the bundle."
        ),
        "lanes": lanes,
        "disabled_profiles": [
            {"id": row["id"], "required_feature": row["required_feature"]}
            for row in capabilities.get("disabled_profiles", [])
        ],
    }


def disabled_commands(binary, disabled):
    """Run each disabled command and require its documented refusal."""
    observed = []
    for name, feature in sorted(disabled.items()):
        message = f"error: validate {name} is not compiled. Build with --features {feature}."
        result = subprocess.run(
            [str(binary), "validate", name], capture_output=True, text=True
        )
        if result.returncode != 2 or message not in result.stderr:
            raise ValueError(f"{name} must exit 2 and name {feature}")
        observed.append({"command": f"validate {name}", "exit": 2, "message": message})
    return observed


def documented_routes(root, paths, handlers):
    for path in paths:
        for block in re.findall(r"^```(?:bash|sh|shell)\s*\n(.*?)^```", (root / path).read_text(), re.M | re.S):
            for line in block.replace("\\\n", " ").splitlines():
                command = COMMAND.search(line)
                if command and command[1] in handlers:
                    for directory in set(DIRECTORY.findall(line)):
                        yield directory, command[1], path
                runner = PYTHON_RUNNER.search(line)
                if runner:
                    yield runner[1].split("/")[1], runner[1], path


def blocked_receipt(root, files):
    for path in files:
        if not path.endswith("/receipt.json"):
            continue
        try:
            receipt = json.loads((root / path).read_text())
        except (OSError, ValueError):
            continue
        if isinstance(receipt, dict) and any(
            receipt.get(field) == "blocked" for field in ("status", "outcome", "result")
        ):
            return True
    return False


def reconcile(root, active, disabled):
    handlers = source_handlers(root)
    if set(handlers) != active | set(disabled) or active & set(disabled):
        raise ValueError("Validation help, capabilities, and source dispatch do not agree")
    for name, feature in disabled.items():
        if handlers[name]["required_feature"] != feature:
            raise ValueError(f"Incorrect disabled feature for {name}")
    manifest = tomllib.loads((root / "Cargo.toml").read_text())
    for handler in handlers.values():
        if handler["required_feature"] not in {None, *manifest["features"]}:
            raise ValueError("Validation dispatch uses an unknown feature")
    by_directory = {}
    for path in tracked_paths(root, ["validation/"]):
        parts = path.split("/")
        if len(parts) >= 3:
            by_directory.setdefault(parts[1], []).append(path)
    routes = {directory: {} for directory in by_directory}
    scripts = {directory: {} for directory in by_directory}
    for directory, command, source in documented_routes(
        root, tracked_paths(root, ["docs/*.md", "validation/**/README.md"]), handlers
    ):
        if directory in routes and command in handlers:
            routes[directory].setdefault(command, set()).add(source)
        elif command in by_directory.get(directory, []):
            scripts[directory].setdefault(command, set()).add(source)
    directories = []
    referenced = set()
    for directory, files in sorted(by_directory.items()):
        blocked = blocked_receipt(root, files)
        commands = [
            {"command": f"validate {name}", "compiled": name in active,
             "documentation": sorted(sources), **handlers[name]}
            for name, sources in sorted(routes[directory].items())
        ]
        referenced.update(routes[directory])
        external = [
            {"command": f"python3 {script}", "handler": script,
             "documentation": sorted(sources), "profile": "external"}
            for script, sources in sorted(scripts[directory].items())
        ]
        if blocked:
            classification = "blocked-evidence"
        elif commands or external:
            classification = "documented-command"
        else:
            classification = "unmatched-evidence"
        compiled = [row for row in commands if row["compiled"]]
        optional = [row for row in commands if not row["compiled"]]
        if compiled and optional:
            scope = "mixed"
        elif compiled:
            scope = "core"
        elif optional or blocked:
            scope = "optional"
        elif external:
            scope = "external"
        else:
            scope = "unmatched"
        directories.append({
            "directory": f"validation/{directory}",
            "classification": classification,
            "scope": scope,
            "commands": commands,
            "external_commands": external,
        })
    return {
        "directories": directories,
        "unmatched_directories": [
            row["directory"] for row in directories
            if not row["commands"] and not row["external_commands"]
        ],
        "unmatched_commands": [
            {"command": f"validate {name}", "compiled": name in active, **handlers[name]}
            for name in sorted(set(handlers) - referenced)
        ],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="Path to a compiler-lab executable")
    args = parser.parse_args()
    binary = args.binary.resolve()
    capabilities = json.loads(subprocess.check_output([binary, "capabilities"]))
    help_text = subprocess.check_output([binary, "validate", "--help"], text=True)
    try:
        active, disabled = profile_inventory(help_text, capabilities)
        report = reconcile(ROOT, active, disabled)
        report["disabled_commands"] = disabled_commands(binary, disabled)
        report["replay_expectations"] = replay_expectations(capabilities)
    except ValueError as error:
        parser.error(str(error))
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
