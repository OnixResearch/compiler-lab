"""Admit the native report with the selected revision's JSON Schema and v1 bindings."""

import hashlib
import json
from pathlib import Path
import runpy
import sys


def unique(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"Duplicate JSON key: {key}")
        result[key] = value
    return result


def load(path):
    def reject(value):
        raise ValueError(f"Invalid JSON constant: {value}")

    return json.loads(Path(path).read_bytes(), object_pairs_hook=unique, parse_constant=reject)


def digest(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def require(condition, detail):
    if not condition:
        raise ValueError(detail)


def owned_file(path, root):
    path = Path(path)
    require(path.is_absolute() and path.resolve().is_relative_to(root.resolve())
            and path.is_file(), f"Not a file in {root}: {path}")
    return path.resolve()


def native_root(report, recipe, state, store):
    require((report["file"], report["state_dir"], report["output_dir"], report["store_dir"])
            == (str(recipe), str(state), str(store), "/nix/store"),
            "Report names a different recipe or store")
    rows = report["outcomes"]
    require(all(type(row["cached"]) is bool for row in rows), "Invalid native cache flag")
    cached = sum(row["cached"] for row in rows)
    require(report["counts"] == {"succeeded_total": len(rows), "cached_total": cached,
                                 "built_total": len(rows) - cached,
                                 "failed_total": len(report["failed"])}, "Native counts differ")
    require(not report["diagnostic_persistence_failures"], "Native evidence persistence failed")
    if report["failed"] or report["fod_mismatches"]:
        return None
    roots = [row for row in rows if row["label"] == "compiler-lab-validation"]
    require(len(roots) == 1, "Report does not identify one workspace root")
    root = roots[0]
    require(sorted(row["name"] for row in root["outputs"]) == ["out", "tests"],
            "Native root products differ")
    for row in root["outputs"]:
        owned_file(row["path"], store)
        owned_file(row["artifact_attestation"]["path"], state)
    return root


def main(argv):
    import jsonschema

    operation, schema_path, report_path, *args = argv
    report = load(report_path)
    schema = load(schema_path)
    jsonschema.Draft202012Validator.check_schema(schema)
    jsonschema.Draft202012Validator(schema).validate(report)
    if operation == "schema":
        require(not args, "Unexpected schema arguments")
        return
    require(operation == "product", "Unknown admission operation")
    recipe, state, store, interchange = map(Path, args[:4])
    driver, result = args[4:]
    root = native_root(report, recipe, state, store)
    require((root is not None) == (result == "success"), "Native status contradicts the process exit")
    helper = runpy.run_path(driver)
    binding = helper["admit_interchange"](interchange, root, report, root is not None)
    if root is None:
        print(json.dumps({"interchange": binding}))
        return
    outputs = {row["name"]: Path(row["path"]) for row in root["outputs"]}
    with outputs["tests"].open() as stream:
        require(helper["workspace_tests_passed"](stream), "Workspace test transcript did not pass")
    log = helper["native_log"](state, root)
    executed = log.is_file() and any("Running `" in line and "rustc" in line
                                     for line in log.read_text(errors="replace").splitlines())
    print(json.dumps({"out": str(outputs["out"]), "out_sha256": digest(outputs["out"]),
                      "tests": str(outputs["tests"]), "cached": root["cached"],
                      "compiler_execution": executed, "native_log": str(log) if log.is_file() else None,
                      "attestations": {row["name"]: row["artifact_attestation"]["path"]
                                       for row in root["outputs"]}, "interchange": binding}))


if __name__ == "__main__":
    main(sys.argv[1:])
