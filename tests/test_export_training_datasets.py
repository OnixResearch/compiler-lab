import copy
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

try:
    import pyarrow as pa
    import pyarrow.parquet as pq
except ImportError:
    pa = pq = None


ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "nix" / "export-training-datasets.py"
MAX_WORD = 18446744073709551615
EXECUTABLE = "a" * 64
ANSWER = "SYNTHETIC_PRIVATE_ANSWER"
PRIVATE_PATH = "evaluator/SYNTHETIC_PRIVATE_PATH.json"
SCALAR_SOURCE = '''#[inline(never)]
pub extern "C" fn candidate(mut x: u64, y: u64) -> u64 {
    x = x.wrapping_add(y ^ %du64);
    x ^ y.rotate_left(17)
}
'''
SWITCH_SOURCE = '''#[inline(never)]
pub extern "C" fn candidate(mut x: u64, y: u64) -> u64 {
    x = match x {
        18446744073709551615u64 => x ^ (y ^ 18446744073709551615u64),
        0u64 => x.wrapping_sub(y ^ 4u64),
        _ => x.wrapping_add(y ^ 7u64),
    };
    x ^ y.rotate_left(17)
}
'''
BUFFER_SOURCE = '''#[inline(never)]
#[allow(unused)]
pub unsafe extern "C" fn candidate(mut x: u64, y: u64, input: *const u64, output: *mut u64) -> u64 {
    unsafe { *output.add(0) = 0; }
    let first = x;
    let mut h = 0u64;
    let mut s0 = 0u64;
    let mut s1 = 0u64;
    let mut s2 = 0u64;
    let mut s3 = 0u64;
    x = unsafe { *input.add(0) };
    h = h.rotate_left(7) ^ x;
    s2 = x;
    h = h.rotate_left(7) ^ x;
    x = if (x & 17u64) == ((y ^ 8u64) & 17u64) { x.wrapping_add(s2) } else { x.wrapping_sub(s2) };
    h = h.rotate_left(7) ^ x;
    x = { let n = x as u32; let r = (s2) as u32; let value: u32 = n.wrapping_add(r); value as i32 as u64 };
    h = h.rotate_left(7) ^ x;
    unsafe { *output.add(0) = x; }
    h = h.rotate_left(7) ^ x;
    h ^ y.rotate_left(17)
}
'''


def hash_bytes(data):
    return hashlib.sha256(data).hexdigest()


def compact(value, *, sort=True):
    return json.dumps(value, sort_keys=sort, separators=(",", ":")).encode()


def store(path, value):
    path.write_bytes(compact(value) + b"\n")


def scalar(operation, immediate):
    return {"schema": 1, "word_bits": 64, "arithmetic": "wrapping", "shift_mask": 63,
            "final_rule": "x XOR rotate_left_u64(y,17), modulo 2^64",
            "steps": [{"kind": "scalar", "op": operation, "immediate": immediate}]}


def scalar_group(operation):
    return {"kinds": ["scalar"], "operations": [f'op:"{operation}"']}


@unittest.skipIf(pa is None, "optional PyArrow is not installed")
class ExportTrainingDatasetsTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name).resolve()
        self.tree = self.root / "tree"
        self.tree.mkdir()
        self.release = self.root / "release"
        self.report = {"schema": 1, "kind": "teacher_corpus", "outcome": "pass", "records": [],
                       "groups": {}, "compiler_lab_executable_sha256": EXECUTABLE,
                       "split_rule": {"group": "instruction kinds and operation combinations, without constants or order",
                                      "eval_modulus": 5, "eval_residue": 0},
                       "byte_overlap": {"schema": "compiler-lab.teacher-byte-overlap/v1",
                                        "counts": {"seen": 0, "unseen": 0, "unknown": 0},
                                        "evaluation": {}, "configurations": {}, "unassigned_training": {}}}
        self.specs = {}
        self.code = {}
        self.sources = {}
        self.private = self.tree / PRIVATE_PATH
        self.private.parent.mkdir()
        self.private.write_text(ANSWER, encoding="utf-8")

    def add(self, spec, group, source, code=b"\x00\xff", status=None, match=None):
        identity = hash_bytes(compact(spec))
        definition = compact(group).decode()
        structural = hash_bytes(definition.encode())
        modulus = self.report["split_rule"]["eval_modulus"]
        split = "eval" if int(structural[:16], 16) % modulus == 0 else "train"
        self.assertEqual(split, "eval" if status else "train")
        path = self.tree / split / identity
        path.mkdir(parents=True)
        target = "aarch64-apple-darwin"
        abi = "apple_aarch64"
        entry = "_candidate"
        features = ["has_lse=1", "has_fp16=1"]
        optimization = "none" if status == "unknown" else "speed"
        flags = f'[shared]\nopt_level = "{optimization}"\nis_pic = false\n'
        teacher = {"compiler": "cranelift-codegen 0.137.0", "compiler_lab_executable_sha256": EXECUTABLE,
                   "optimization": optimization, "flags": flags, "isa_flags": features}
        assembly = ".text\n.p2align 2\n.globl _candidate\n_candidate:\n.byte " + ",".join(map(str, code)) + "\n"
        record = {"schema": 1, "semantic_identity": identity, "structural_identity": structural,
                  "structural_group": definition, "split": split, "checker": PRIVATE_PATH,
                  "prompt": {"source": source, "specification": spec, "target": target, "entry": entry,
                             "abi": abi, "target_features": features, "metadata": {"path": PRIVATE_PATH}},
                  "teacher": {**teacher, "assembly": assembly, "assembly_sha256": hash_bytes(assembly.encode()),
                              "final_bytes": list(code), "bytes_sha256": hash_bytes(code),
                              "source_sha256": hash_bytes(source.encode()), "specification_sha256": identity,
                              "compiler_input": ANSWER, "private": {"path": PRIVATE_PATH}},
                  "mnemonic_target": {"status": "admitted", "mnemonic_source": PRIVATE_PATH}}
        (path / "source.rs").write_text(source, encoding="utf-8")
        (path / "teacher.s").write_text(assembly, encoding="utf-8")
        (path / "final.bin").write_bytes(code)
        store(path / "record.json", record)
        for name in ("checker.json", "feedback.json", "comparison.json", "artifact.json"):
            (path / name).symlink_to(self.private)
        item = {"semantic_identity": identity, "structural_identity": structural, "split": split,
                "outcome": "pass", "record": str((path / "record.json").relative_to(self.tree)),
                "record_sha256": hash_bytes((path / "record.json").read_bytes())}
        self.report["records"].append(item)
        self.report["groups"].setdefault(structural, {"structural_identity": structural,
                                                     "definition": definition, "split": split,
                                                     "members": []})["members"].append(identity)
        settings = {"compiler": teacher["compiler"], "compiler_lab_executable_sha256": EXECUTABLE,
                    "target": target, "abi": abi, "optimization": optimization, "flags": flags,
                    "isa_flags": sorted(features)}
        config_id = hash_bytes(compact(settings, sort=False))
        overlap = self.report["byte_overlap"]
        config = overlap["configurations"].setdefault(config_id, {"settings": settings, "training_records": 0,
                                                                 "incomplete_training": {}})
        if status is None:
            config["training_records"] += 1
        else:
            overlap["counts"][status] += 1
            overlap["evaluation"][identity] = {"status": status, "configuration_sha256": config_id,
                                               "complete_training_group": status != "unknown",
                                               "structural_identity": structural, "bytes": len(code),
                                               "bytes_sha256": hash_bytes(code), "detail": ANSWER,
                                               "matching_training_records": [] if match is None else [match],
                                               "metadata": {"location": PRIVATE_PATH}}
        self.specs[identity], self.sources[identity] = spec, source
        self.code[identity] = code
        return item

    def fixture(self):
        switch = scalar("add", 0)
        switch["steps"] = [{"kind": "switch", "cases": [[MAX_WORD, "xor", MAX_WORD], [0, "sub", 4]],
                            "default": ["add", 7]}]
        switch_group = {"kinds": ["switch"], "operations": ['switch_arm_op:"sub"', 'switch_arm_op:"xor"',
                                                              'switch_default_op:"add"']}
        buffer = scalar("add", 0)
        buffer.update({"case_schema": 2, "final_rule": "h XOR rotate_left_u64(y,17), modulo 2^64, where h starts at 0 "
                       "and becomes rotate_left_u64(h,7) XOR x after every step",
                       "operands": "mixed is y XOR immediate, constant is the immediate, input is y, "
                       "first is the first argument, saved reads a slot that a save step wrote, "
                       "and a slot without a save holds 0",
                       "narrow_rule": "a narrow step applies its operation to the low bits of x and of the operand, "
                       "masks shift counts to bits - 1, and then sign-extends or zero-extends the low bits of the result",
                       "division_rule": "a zero divisor keeps x, and signed division of the minimum by -1 keeps x",
                       "buffers": {"input_len": 1, "output_len": 1, "output_initialization": "zero before each call",
                                   "observations": "return word followed by output words in index order",
                                   "arguments": "X0=x, X1=y, X2=read-only input pointer, X3=distinct writable output pointer"},
                       "steps": [{"kind": "load", "index": 0}, {"kind": "save", "slot": 2},
                                 {"kind": "branch", "condition": "equal", "then_op": "add", "else_op": "sub",
                                  "immediate": 0, "pivot": 8, "mask": 17, "operand": {"saved": 2}},
                                 {"kind": "narrow", "bits": 32, "signed": True, "op": "add", "immediate": 0,
                                  "operand": {"saved": 2}}, {"kind": "store", "index": 0}]})
        buffer_group = {"buffered": True, "kinds": ["branch", "load", "narrow", "save", "store"],
                        "operations": ['condition:"equal"', 'else_op:"sub"', 'op:"add"', 'then_op:"add"']}
        add_group, rotate_group = scalar_group("add"), scalar_group("rotate_left")
        # Choose a frozen modulus with the desired distribution, before writing records.
        def prefix(group):
            return int(hash_bytes(compact(group))[:16], 16)

        modulus = next(n for n in range(2, 100_000) if prefix(rotate_group) % n == 0 and
                       all(prefix(group) % n for group in (add_group, switch_group, buffer_group)))
        self.report["split_rule"]["eval_modulus"] = modulus
        train = self.add(scalar("add", MAX_WORD), add_group, SCALAR_SOURCE % MAX_WORD)
        self.add(scalar("add", 0), add_group, SCALAR_SOURCE % 0, b"\x01\xfe")
        self.add(switch, switch_group, SWITCH_SOURCE, b"\x02\xfd")
        self.add(buffer, buffer_group, BUFFER_SOURCE, b"\x03\xfc")
        for immediate, status, code in ((0, "seen", b"\x00\xff"), (1, "unseen", b"\x11\x22"),
                                        (2, "unknown", b"\x33\x44")):
            source = (SCALAR_SOURCE % immediate).replace(f"wrapping_add(y ^ {immediate}u64)",
                                                        f"rotate_left(((y ^ {immediate}u64) & 63) as u32)")
            self.add(scalar("rotate_left", immediate), rotate_group, source, code, status,
                     train["semantic_identity"] if status == "seen" else None)
        return train

    def run_export(self, *, output=None, tree=None, fail=None):
        report = dict(self.report, held_out_operation_combinations=[group for group in self.report["groups"].values()
                                                                   if group["split"] == "eval"],
                      detail={"path": PRIVATE_PATH, "answer": ANSWER})
        report_path = self.tree / "report.json"
        store(report_path, report)
        report_bytes = report_path.read_bytes()
        output = output or self.release
        result = subprocess.run([sys.executable, str(SCRIPT), "--tree", str(tree or self.tree),
                                 "--out", str(output)], text=True, capture_output=True, check=False)
        self.assertEqual(report_path.read_bytes(), report_bytes)
        if fail:
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(fail, result.stderr)
            self.assertNotIn(ANSWER, result.stderr)
            self.assertFalse(output.exists())
        else:
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertTrue(output.is_dir())

    def paths(self, release):
        return {str(path.relative_to(release)): path for path in release.rglob("*") if path.is_file()}

    def assert_rows(self, manifest, tables):
        sys.path.insert(0, str(SCRIPT.parent))
        try:
            from _training_dataset_schema import decode_spec
        finally:
            sys.path.pop(0)
        self.assertEqual(manifest["teacher_byte_overlap"], {"seen": 1, "unseen": 1, "unknown": 1})
        self.assertEqual(set(tables["teacher"].column_names), {"semantic_identity", "structural_identity", "prompt", "teacher"})
        self.assertEqual(set(tables["prompts"].column_names), {"semantic_identity", "structural_identity", "prompt", "teacher_byte_overlap"})
        train, test = (tables[name].to_pylist() for name in ("teacher", "prompts"))
        self.assertEqual((len(train), len(test)), (4, 3))
        for rows in (train, test):
            ids = [row["semantic_identity"] for row in rows]
            self.assertEqual(ids, sorted(ids))
            for row in rows:
                prompt = row["prompt"]
                self.assertEqual(set(prompt), {"source", "specification", "abi", "entry", "target", "target_features"})
                identity = row["semantic_identity"]
                decoded = decode_spec(prompt["specification"])
                self.assertEqual(decoded, self.specs[identity])
                self.assertEqual(hash_bytes(compact(decoded)), identity)
                self.assertEqual(prompt["source"], self.sources[identity])
        train_groups = {row["structural_identity"] for row in train}
        self.assertEqual(len(train_groups), 3)
        self.assertTrue(train_groups.isdisjoint(row["structural_identity"] for row in test))
        self.assertEqual({row["teacher_byte_overlap"] for row in test}, {"seen", "unseen", "unknown"})
        for row in test:
            identity = row["semantic_identity"]
            self.assertEqual(row["teacher_byte_overlap"], self.report["byte_overlap"]["evaluation"][identity]["status"])
        for row in train:
            code = self.code[row["semantic_identity"]]
            self.assertEqual(row["teacher"]["final_bytes"], code)
            self.assertEqual(row["teacher"]["bytes_sha256"], hash_bytes(code))
        step = tables["teacher"].schema.field("prompt").type.field("specification").type.field("steps").type.value_type
        self.assertEqual(step.field("immediate").type, pa.uint64())
        self.assertEqual(step.field("cases").type.value_type.field("label").type, pa.uint64())

    def tables(self):
        files = self.paths(self.release)
        self.assertEqual(set(files), {"README.md", "manifest.json", "data/teacher/train-00000.parquet",
                                      "data/prompts/test-00000.parquet"})
        manifest = json.loads(files["manifest.json"].read_bytes())
        tables = {}
        for name, config in manifest["configurations"].items():
            shard, = config["shards"]
            path = files[shard["path"]]
            self.assertEqual(hash_bytes(path.read_bytes()), shard["sha256"])
            tables[name] = pq.read_table(path)
            self.assertEqual(tables[name].num_rows, shard["rows"])
        return manifest, tables, files

    def test_arrow_order_overlap_and_disclosure(self):
        training = self.fixture()
        self.run_export()
        manifest, tables, files = self.tables()
        self.assert_rows(manifest, tables)
        for name, path in files.items():
            private_markers = [ANSWER, PRIVATE_PATH]
            if name.startswith("data/prompts/"):
                seen = next(item for item in self.report["byte_overlap"]["evaluation"].values() if item["status"] == "seen")
                private_markers += [training["semantic_identity"], seen["bytes_sha256"], "matching_training_records",
                                    "configuration_sha256", "final_bytes", ".globl"]
            for marker in private_markers:
                self.assertNotIn(marker.encode(), path.read_bytes())
                if name.endswith(".parquet"):
                    self.assertNotIn(marker, repr(pq.read_table(path).to_pylist()))
                    self.assertNotIn(marker, repr(pq.read_metadata(path).metadata))
                    self.assertEqual(set(pq.read_metadata(path).metadata), {b"ARROW:schema"})
        self.report["records"].reverse()
        second = self.root / "reordered"
        self.run_export(output=second)
        self.assertEqual({key: path.read_bytes() for key, path in files.items()},
                         {key: path.read_bytes() for key, path in self.paths(second).items()})

    def test_datasets_reads_both_configurations_offline(self):
        try:
            import datasets
        except ImportError:
            self.skipTest("optional Hugging Face Datasets is not installed")
        self.fixture()
        self.run_export()
        manifest, arrow, _ = self.tables()
        download = datasets.DownloadConfig(local_files_only=True)
        tables = {}
        with patch.object(datasets.config, "HF_DATASETS_OFFLINE", True):
            for name, config in manifest["configurations"].items():
                loaded = datasets.load_dataset(str(self.release), name, split=config["split"],
                                               download_config=download, cache_dir=str(self.root / "cache"))
                tables[name] = loaded.data.table
                self.assertEqual(list(loaded), arrow[name].to_pylist())
        self.assert_rows(manifest, tables)

    def test_empty_split_has_typed_parquet(self):
        group = scalar_group("add")
        self.report["split_rule"]["eval_modulus"] = next(
            n for n in range(2, 100) if int(hash_bytes(compact(group))[:16], 16) % n)
        self.add(scalar("add", MAX_WORD), group, SCALAR_SOURCE % MAX_WORD)
        self.run_export()
        manifest, tables, _ = self.tables()
        self.assertEqual(tables["prompts"].num_rows, 0)
        self.assertEqual(tables["prompts"].schema.field("teacher_byte_overlap").type, pa.string())
        self.assertEqual(manifest["teacher_byte_overlap"], {"seen": 0, "unseen": 0, "unknown": 0})

    def test_empty_training_marks_evaluation_unknown(self):
        operation = "rotate_left"
        source = (SCALAR_SOURCE % 0).replace("wrapping_add(y ^ 0u64)", "rotate_left(((y ^ 0u64) & 63) as u32)")
        self.add(scalar(operation, 0), scalar_group(operation), source, status="unknown")
        self.run_export()
        manifest, tables, _ = self.tables()
        self.assertEqual(tables["teacher"].num_rows, 0)
        self.assertEqual(tables["teacher"].schema.field("teacher").type.field("final_bytes").type, pa.binary())
        self.assertEqual(tables["prompts"]["teacher_byte_overlap"].to_pylist(), ["unknown"])
        self.assertEqual(manifest["teacher_byte_overlap"], {"seen": 0, "unseen": 0, "unknown": 1})

    def test_rejects_wrong_split_changed_group_and_duplicate(self):
        item = self.fixture()
        item["split"] = "eval"
        self.run_export(fail="wrong structural split")
        item["split"] = "train"
        self.report["records"].append(copy.deepcopy(item))
        self.run_export(fail="duplicate semantic identity")
        self.report["records"].pop()
        self.report["groups"][item["structural_identity"]]["definition"] = ANSWER
        self.run_export(fail="group definition or split differs")

    def test_rejects_missing_file_and_label_mismatch(self):
        item = self.fixture()
        record = self.tree / item["record"]
        data = record.read_bytes()
        record.unlink()
        self.run_export(fail="record.json")
        record.write_bytes(data)
        (record.parent / "final.bin").write_bytes(b"\x00\x01")
        self.run_export(fail="final.bin digest differs")

    def test_rejects_stale_record_digest_and_private_spec_field(self):
        item = self.fixture()
        path = self.tree / item["record"]
        record = json.loads(path.read_bytes())
        record["prompt"]["specification"]["steps"][0]["private_answer"] = ANSWER
        store(path, record)
        self.run_export(fail="record digest differs")
        item["record_sha256"] = hash_bytes(path.read_bytes())
        self.run_export(fail="invalid fields for step tag")

    def test_rejects_path_escape_and_links(self):
        item = self.fixture()
        relative = item["record"]
        for declared in (PRIVATE_PATH, f"../{PRIVATE_PATH}", str(self.private)):
            with self.subTest(declared=declared):
                item["record"] = declared
                self.run_export(fail="record path is not canonical")
        item["record"] = relative
        linked_root = self.root / "linked"
        linked_root.symlink_to(self.tree, target_is_directory=True)
        self.run_export(tree=linked_root, fail="linked")
        record = self.tree / relative
        original = record.read_bytes()
        record.unlink()
        record.symlink_to(self.private)
        self.run_export(fail="record.json")
        record.unlink()
        os.link(self.private, record)
        self.run_export(fail="no hard links")
        record.unlink()
        record.write_bytes(original)
        parent = record.parent
        parent.rename(parent.with_name("detached"))
        parent.symlink_to(self.private.parent, target_is_directory=True)
        self.run_export(fail=parent.name)

    def test_rejects_rehashed_noncanonical_source_and_bad_overlap_count(self):
        item = self.fixture()
        path = self.tree / item["record"]
        record = json.loads(path.read_bytes())
        original = record["prompt"]["source"]
        source = original + f"// {ANSWER} {PRIVATE_PATH}\n"
        record["prompt"]["source"] = source
        record["teacher"]["source_sha256"] = hash_bytes(source.encode())
        store(path, record)
        item["record_sha256"] = hash_bytes(path.read_bytes())
        (path.parent / "source.rs").write_text(source, encoding="utf-8")
        self.run_export(fail="source is not the canonical Rust probe")
        record["prompt"]["source"] = original
        record["teacher"]["source_sha256"] = hash_bytes(original.encode())
        store(path, record)
        item["record_sha256"] = hash_bytes(path.read_bytes())
        (path.parent / "source.rs").write_text(original, encoding="utf-8")
        self.report["byte_overlap"]["counts"]["seen"] = 0
        self.run_export(fail="overlap counts differ")


if __name__ == "__main__":
    unittest.main()
