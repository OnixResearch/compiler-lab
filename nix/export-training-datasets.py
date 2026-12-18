#!/usr/bin/env python3
"""Convert a finished compiler-lab teacher tree to two local Parquet configurations."""

import argparse
from collections import Counter
from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import stat
import sys
from tempfile import TemporaryDirectory

import pyarrow as pa
import pyarrow.parquet as pq

import _training_dataset_schema as schema
from _training_dataset_schema import array, canonical, digest, obj, require, sha256, uint


SPLIT_KEY = "instruction kinds and operation combinations, without constants or order"
STATES = ("seen", "unseen", "unknown")
LAYOUT = {
    "teacher": ("train", "data/teacher/train-00000.parquet", schema.TEACHER_SCHEMA),
    "prompts": ("test", "data/prompts/test-00000.parquet", schema.PROMPTS_SCHEMA),
}
CARD = '''---
configs:
- config_name: teacher
  data_files:
  - split: train
    path: data/teacher/train-*.parquet
- config_name: prompts
  data_files:
  - split: test
    path: data/prompts/test-*.parquet
---

# Compiler Lab teacher data and evaluation prompts

This release preserves the source tree's structural groups and split. The source
`train` maps to `teacher/train`. The source `eval` maps to `prompts/test`.

```python
from datasets import load_dataset

train = load_dataset(release_dir, "teacher", split="train")
test = load_dataset(release_dir, "prompts", split="test")
```

Use `pyarrow.parquet.read_table` to read a shard directly, including a shard with
no rows. `manifest.json` lists the shards, counts, checksums, and split rule.

Both tables have non-null semantic and structural identity strings and a `prompt`
struct. The prompt contains canonical Rust source, an ordered specification, the
ABI, the entry symbol, the target triple, and the ordered target features.
Strings are UTF-8. Specification words, including switch labels, are unsigned
64-bit integers. Sizes, limits, and indices are unsigned 32-bit integers.

Steps are structs tagged by `kind`: `scalar`, `branch`, `loop`, `switch`, `load`,
`store`, `save`, and `narrow`. Fields that do not apply or were omitted in the
canonical specification are null. The ordered `cases` list uses
`{label, op, immediate}` structs. The default arm uses `{op, immediate}`.
An operand has a `kind` and a `slot` only when its kind is `saved`. An omitted
operand is `mixed`. Case schema 2 rules and buffer bounds are nullable when absent.
To reconstruct the source specification, omit null fields, restore switch arms
and defaults to arrays, and restore operands to their tag string or `{"saved": slot}`.
The semantic identity hashes compact JSON with sorted object keys, ordered
arrays, and exact decimal integers.

Only `teacher/train` contains the `teacher` struct. It contains byte directives,
the exact binary `final_bytes`, their SHA-256 digest, and compiler configuration.
It does not contain a mnemonic target. Only `prompts/test` contains the
`teacher_byte_overlap` annotation, outside the prompt. This enum contains `seen`,
`unseen`, or `unknown` for comparable teacher configurations. It does not identify
an answer or matching row. Structural separation does not establish byte novelty.
'''


@contextmanager
def directory(path, *, parent=None):
    fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=parent)
    try:
        yield fd
    finally:
        os.close(fd)


@contextmanager
def input_root(path):
    # Walk from / with no symlinks, including all components above the tree.
    # Keep the opened root as the anchor even if a path is renamed.
    from contextlib import ExitStack

    require(".." not in path.parts, "source root must not contain '..'")
    path = path.absolute()
    with ExitStack() as stack:
        fd = stack.enter_context(directory(path.anchor))
        for component in path.parts[1:]:
            fd = stack.enter_context(directory(component, parent=fd))
        yield fd


def read_file(parent, name):
    fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=parent)
    with os.fdopen(fd, "rb") as stream:
        info = os.fstat(stream.fileno())
        require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1,
                f"{name} must be a regular file with no hard links")
        return stream.read()


def parse(data):
    def unique(pairs):
        value = {}
        for key, item in pairs:
            require(key not in value, "duplicate JSON object key")
            value[key] = item
        return value

    def invalid(_):
        raise ValueError("invalid JSON constant")

    try:
        return obj(json.loads(data.decode("utf-8"), object_pairs_hook=unique, parse_constant=invalid))
    except (UnicodeError, json.JSONDecodeError) as error:
        raise ValueError("invalid UTF-8 JSON") from error


def configuration(teacher, prompt, executable):
    def match(value, pattern, name):
        require(isinstance(value, str) and re.fullmatch(pattern, value), f"invalid {name}")
        return value

    compiler = match(teacher["compiler"], r"cranelift-codegen [0-9]+\.[0-9]+\.[0-9]+", "compiler")
    require(teacher["compiler_lab_executable_sha256"] == executable, "teacher executable digest differs")
    optimization = teacher["optimization"]
    require(optimization in ("none", "speed", "speed_and_size"), "unknown optimization")
    flags = match(teacher["flags"], r'\[shared\]\n(?:[a-z0-9_]+ = (?:true|false|[0-9]+|"[a-z0-9_]+")\n)+',
                  "shared flags")
    require([line for line in flags.splitlines() if line.startswith("opt_level = ")]
            == [f'opt_level = "{optimization}"'], "optimization differs from shared flags")
    features = [match(flag, r"[a-z0-9_]+=[0-9]+", "target feature")
                for flag in array(prompt["target_features"])]
    require(features == teacher["isa_flags"], "prompt and teacher features differ")
    target = match(prompt["target"], r"[a-z0-9_]+(?:-[a-z0-9_.]+){2,4}", "target triple")
    abi = match(prompt["abi"], r"system_v|apple_aarch64|windows_fastcall", "native ABI")
    entry = "_candidate" if "apple" in target else "candidate"
    require(prompt["entry"] == entry, "entry differs from target")
    config = {"compiler": compiler, "compiler_lab_executable_sha256": executable,
              "optimization": optimization, "flags": flags, "isa_flags": features}
    # The overlap writer hashes a Rust struct in declaration order, not a JSON Value.
    overlap_settings = {"compiler": compiler, "compiler_lab_executable_sha256": executable,
                        "target": target, "abi": abi, "optimization": optimization,
                        "flags": flags, "isa_flags": sorted(features)}
    config_id = sha256(json.dumps(overlap_settings, separators=(",", ":")).encode())
    return config, config_id, target, abi, entry


def byte_directives(entry, data):
    lines = [".text", ".p2align 2", f".globl {entry}", f"{entry}:"]
    lines.extend(".byte " + ",".join(map(str, data[offset:offset + 16]))
                 for offset in range(0, len(data), 16))
    return "\n".join(lines) + "\n"


def read_record(parent, item, semantic, structural, split, executable):
    raw = read_file(parent, "record.json")
    require(sha256(raw) == digest(item["record_sha256"]), "record digest differs")
    record = parse(raw)
    require(uint(record["schema"]) == 1, "unsupported record schema")
    require((record["semantic_identity"], record["structural_identity"], record["split"])
            == (semantic, structural, split), "record membership differs")
    prompt = obj(record["prompt"])
    teacher = obj(record["teacher"])
    spec = schema.specification(prompt["specification"])
    encoded = schema.encode_spec(spec)
    spec_hash = sha256(canonical(schema.decode_spec(encoded)))
    require(spec_hash == semantic == digest(teacher["specification_sha256"]), "semantic digest differs")
    definition = schema.group_definition(spec)
    require(sha256(definition.encode()) == structural and record["structural_group"] == definition,
            "structural digest or definition differs")
    config, config_id, target, abi, entry = configuration(teacher, prompt, executable)
    source_bytes = schema.rust_source(spec).encode()
    source = prompt["source"]
    require(source == source_bytes.decode() and sha256(source_bytes) == digest(teacher["source_sha256"]),
            "source is not the canonical Rust probe")
    require(read_file(parent, "source.rs") == source_bytes, "source.rs differs from canonical source")
    row = {"semantic_identity": semantic, "structural_identity": structural, "prompt": {
        "source": source, "specification": encoded, "abi": abi, "entry": entry,
        "target": target, "target_features": config["isa_flags"],
    }}
    if split == "train":
        final_bytes = read_file(parent, "final.bin")
        byte_hash = digest(teacher["bytes_sha256"])
        require(final_bytes and sha256(final_bytes) == byte_hash, "final.bin digest differs or file is empty")
        require(bytes(uint(byte, 255) for byte in array(teacher["final_bytes"])) == final_bytes,
                "record bytes differ from final.bin")
        assembly = byte_directives(entry, final_bytes)
        require(teacher["assembly"] == assembly and sha256(assembly.encode()) == digest(teacher["assembly_sha256"]),
                "record assembly differs from exact byte directives")
        require(read_file(parent, "teacher.s") == assembly.encode(), "teacher.s differs from exact byte directives")
        row["teacher"] = {"assembly": assembly, "final_bytes": final_bytes, "bytes_sha256": byte_hash,
                          "configuration": config}
    return row, definition, config_id


def validate_groups(report, expected):
    def check(group, structural):
        definition, split, members = expected[structural]
        require(group["structural_identity"] == structural and group["definition"] == definition
                and group["split"] == split, "group definition or split differs")
        listed = [digest(member) for member in array(group["members"])]
        require(Counter(listed) == Counter({member: 1 for member in members}), "group members differ")

    groups = obj(report["groups"])
    require(groups.keys() == expected.keys(), "group inventory differs")
    for structural, group in groups.items():
        check(obj(group), structural)
    expected_eval = {key for key, (_, split, _) in expected.items() if split == "eval"}
    listed_eval = set()
    for group in array(report["held_out_operation_combinations"]):
        structural = digest(obj(group)["structural_identity"])
        require(structural in expected_eval - listed_eval, "held-out group inventory differs")
        check(group, structural)
        listed_eval.add(structural)
    require(listed_eval == expected_eval, "held-out group inventory differs")


def annotate(overlap, evaluation, training_configs):
    # The source report owns byte equality. Do not read evaluation artifacts or match lists.
    require(obj(overlap)["schema"] == "compiler-lab.teacher-byte-overlap/v1", "unsupported overlap schema")
    annotations = obj(overlap["evaluation"])
    require(annotations.keys() == evaluation.keys(), "overlap inventory differs from evaluation inventory")
    counts = dict.fromkeys(STATES, 0)
    for semantic, (row, config_id) in evaluation.items():
        item = obj(annotations[semantic])
        status = item["status"]
        require(item["structural_identity"] == row["structural_identity"]
                and item["configuration_sha256"] == config_id, f"overlap membership differs for {semantic}")
        complete = config_id in training_configs
        require(item["complete_training_group"] is complete, f"overlap coverage differs for {semantic}")
        require(status in STATES and (complete or status == "unknown"), f"invalid overlap status for {semantic}")
        row["teacher_byte_overlap"] = status
        counts[status] += 1
    declared = obj(overlap["counts"])
    require(set(declared) == set(STATES) and all(uint(declared[key]) == counts[key] for key in STATES),
            "overlap counts differ")
    return counts


def collect(root):
    report = parse(read_file(root, "report.json"))
    require(uint(report["schema"]) == 1 and report["kind"] == "teacher_corpus"
            and report["outcome"] == "pass", "expected a complete schema 1 teacher corpus report")
    split_rule = obj(report["split_rule"])
    modulus = uint(split_rule["eval_modulus"])
    require(modulus >= 2 and uint(split_rule["eval_residue"]) == 0 and split_rule["group"] == SPLIT_KEY,
            "invalid structural split rule")
    executable = digest(report["compiler_lab_executable_sha256"])
    training, evaluation, groups, identities, training_configs = [], {}, {}, set(), set()
    for index, item in enumerate(array(report["records"])):
        try:
            obj(item)
            semantic, structural = digest(item["semantic_identity"]), digest(item["structural_identity"])
            split = "eval" if int(structural[:16], 16) % modulus == 0 else "train"
            require(item["outcome"] == "pass", "teacher outcome is not pass")
            require(item["split"] == split, "record is in the wrong structural split")
            require(semantic not in identities, "duplicate semantic identity")
            require(item["record"] == f"{split}/{semantic}/record.json", "record path is not canonical")
            with directory(split, parent=root) as split_fd, directory(semantic, parent=split_fd) as case_fd:
                row, definition, config_id = read_record(case_fd, item, semantic, structural, split, executable)
            identities.add(semantic)
            groups.setdefault(structural, (definition, split, set()))[2].add(semantic)
            if split == "train":
                training.append(row)
                training_configs.add(config_id)
            else:
                evaluation[semantic] = (row, config_id)
        except (ValueError, KeyError, OSError) as error:
            raise ValueError(f"report record #{index}: {error}") from error
    validate_groups(report, groups)
    counts = annotate(report["byte_overlap"], evaluation, training_configs)
    rows = {"teacher": training, "prompts": [row for row, _ in evaluation.values()]}
    for values in rows.values():
        values.sort(key=lambda row: row["semantic_identity"])
    return rows, modulus, counts


def export(tree, output):
    with input_root(tree) as root:
        rows, modulus, counts = collect(root)
    output = output.absolute()
    require(not output.resolve().is_relative_to(tree.resolve()), "release cannot be inside the source tree")
    require(not os.path.lexists(output), "release root already exists")
    manifest = {"schema": "compiler-lab.standard-training-datasets/v1", "writer": {"pyarrow": pa.__version__},
                "source_schema": 1, "split_rule": {"group": SPLIT_KEY, "eval_modulus": modulus,
                                                    "eval_residue": 0, "digest_prefix_hex_digits": 16},
                "source_split_map": {"train": "teacher/train", "eval": "prompts/test"},
                "teacher_byte_overlap": counts, "configurations": {}}
    with TemporaryDirectory(prefix=".training-datasets-", dir=output.parent) as temporary:
        release = Path(temporary) / "release"
        for name, (split, relative, types) in LAYOUT.items():
            path = release / relative
            path.parent.mkdir(parents=True)
            table = pa.Table.from_pylist(rows[name], schema=types)
            pq.write_table(table, path, version="2.6")
            retained = pq.read_table(path)
            require(retained.schema.equals(types, check_metadata=True) and retained.equals(table),
                    "staged Parquet schema or rows differ")
            for row in retained.to_pylist():
                spec = schema.decode_spec(row["prompt"]["specification"])
                require(sha256(canonical(spec)) == row["semantic_identity"], "staged semantic digest differs")
            shard = {"path": relative, "rows": table.num_rows, "sha256": sha256(path.read_bytes())}
            manifest["configurations"][name] = {"split": split, "shards": [shard]}
        (release / "README.md").write_text(CARD, encoding="utf-8")
        (release / "manifest.json").write_text(json.dumps(manifest, sort_keys=True, indent=2) + "\n", encoding="utf-8")
        require(not os.path.lexists(output), "release root already exists")
        release.rename(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tree", required=True, type=Path, help="finished dataset tree with report.json (no symlinks)")
    parser.add_argument("--out", required=True, type=Path, help="new local release root under an existing directory")
    args = parser.parse_args()
    try:
        export(args.tree, args.out)
    except (ValueError, KeyError, OSError, pa.ArrowException) as error:
        print(f"export-training-datasets: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
