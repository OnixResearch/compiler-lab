import copy
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "nix"))
import _reduced_failure_groups as grouping


def store(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2), encoding="utf-8")
    return path


def load(path):
    return json.loads(path.read_text(encoding="utf-8"))


def checksum(path):
    return sha256(path.read_bytes()).hexdigest()


def observation(backend, values):
    process = {"status": "success", "exit_code": 0}
    return {"backend": backend, "outcome": "pass" if values == [0] else "mismatch",
            "phase": "execute", "process": process, "compile_process": process,
            "values": values, "note": ""}


def program(seed, slot):
    return {"schema": 2, "seed": seed, "inputs": [[seed, 0]], "steps": [
        {"kind": "save", "slot": slot},
        {"kind": "branch", "condition": "equal", "pivot": 0, "then_op": "xor", "else_op": "sub",
         "immediate": 0, "operand": {"saved": slot}},
        {"kind": "narrow", "bits": 32, "signed": False, "op": "add", "immediate": 1},
    ]}


class ReducedGroupsTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.manifest = self.root / "manifest.json"
        self.runs = []

    def fixture(self, name, *, seed=100, slot=0, shape=None, target="aarch64-apple-darwin",
                pass_name="combine", speed=(1,), extra_observation=False, build="a"):
        run_dir = self.root / name
        reduced_dir = run_dir / "reduced"
        reference = observation("c-o0", [0])
        failure = observation("c-o2", [1])
        original = {"schema": 1, "seed": seed, "expected": [0], "observations": [reference, failure],
                    "outcome": "mismatch", "passed": False}
        if extra_observation:
            original["observations"].append(observation("c-o2", [2]))
        bundle = f"case-000000-seed-{seed}"
        campaign = {"schema": 1, "config": {"schema": 1, "lane": "c"}, "size": 1, "seed": seed,
                    "requested_cases": 1, "completed_cases": 1, "passed_cases": 0, "failed_cases": 1,
                    "unverified_cases": 0, "outcome": "mismatch", "results": [original],
                    "failure_groups": {"same/group": [bundle]}, "failure_subgroups": {"sig~1": [bundle]},
                    "failure_signatures": {"sig~1": {"schema": 1, "backend": "c-o2", "phase": "execute",
                        "outcome": "mismatch", "diagnostic": None,
                        "process": {"status": "success", "exit_code": 0, "build_status": None, "build_exit_code": None},
                        "witness": {"first_mismatch_word": 0, "input_index": 0, "input": [seed, 0],
                                    "output_stride": 1, "expected_window": [0], "actual_window": [1],
                                    "mismatched_words": [0], "expected_len": 1, "actual_len": 1}}}}
        report = store(run_dir / "campaign.json", campaign)
        store(reduced_dir / "original" / "report.json", original)
        store(reduced_dir / "original" / "case.json", {"schema": 1, "seed": seed, "inputs": [[seed, 0]], "steps": []})
        case = shape if shape is not None else program(seed, slot)
        store(reduced_dir / "case.json", case)
        final = {"schema": 1, "seed": seed, "expected": [0],
                 "observations": [reference, failure, observation("c-o3", list(speed))]}
        store(reduced_dir / "report.json", final)
        predicate = {"backend": "c-o2", "phase": "execute", "outcome": "mismatch",
                     "exit_code": 0, "diagnostic": None, "references": ["c-o0"]}
        export = {"source": "case.c", "status": "verified", "verified": True}
        reduction = store(reduced_dir / "reduction.json", {"schema": 1, "outcome": "pass", "success": True,
            "failure": predicate, "reproduction": {**export, "directory": "export"}, "final_evaluation": 1,
            "evaluations": 1, "attempts": [{"evaluation": 1, "accepted": True, "error": None,
                                             "report": final, "case": case}]})
        store(reduced_dir / "export" / "reproduction.json", {**export, **predicate,
              "schema": 1, "expected": [0], "observed": [1], "compiler": {"blake3": build * 64}})
        source = reduced_dir / "export" / "case.c"
        for path in (source, reduced_dir / "case.c"):
            path.write_text(f"/* reduced source for {name} */\nint v{slot};\n", encoding="utf-8")
        compiler = {"family": "clang", "version": f"version-{build}", "build": "blake3:" + build * 64}
        mode_path = store(run_dir / "modes.json", {"schema": 1, "input_sha256": checksum(source),
             "reduction_sha256": checksum(reduction), "trials": [
                 {"mode": mode, "observation": i, "compiler": compiler, "target": target, "backend": "c",
                  "effective": {"optimization": mode, "standard": "c11"}}
                 for i, mode in enumerate(("none", "speed_and_size", "speed"))]})
        pass_path = store(run_dir / "passes.json", {"schema": 1, "receipts": [{
            "input_sha256": checksum(source), "reduction_sha256": checksum(reduction),
            "mode_receipt_sha256": checksum(mode_path), "compiler": compiler, "trial": 1, "predicate": predicate,
            "pipeline": ["combine", pass_name, "cleanup"], "pass": pass_name, "occurrence": 1,
            "before": {"cut": 1, "outcome": "pass", "values": [0]},
            "after": {"cut": 2, "outcome": "mismatch", "values": [1]},
        }]})
        mapping = {"case": 0, "observation": 1, "directory": f"{name}/reduced", "modes": f"{name}/modes.json",
                   "passes": f"{name}/passes.json"}
        run = {"run": name, "report": f"{name}/campaign.json", "reductions": [mapping]}
        if extra_observation:
            run["reductions"].append(dict(mapping, observation=2))
        self.runs.append(run)
        return report, reduction, mode_path, pass_path, mapping

    def build(self, **kwargs):
        store(self.manifest, {"schema": 1, "runs": self.runs})
        return grouping.index(self.manifest, **kwargs)

    # r[verify reduced_groups.shape]
    def test_renamed_locals_and_colliding_lookup_keep_full_shapes(self):
        self.fixture("a")
        self.fixture("b", slot=3, seed=900, build="b")
        changed = program(100, 0)
        changed["steps"][1]["else_op"] = "add"
        self.fixture("c", shape=changed)
        result = self.build(shape_lookup=lambda _: "collision")
        self.assertEqual(len(result["groups"]), 2)
        self.assertEqual({group["shape_key"] for group in result["groups"]}, {"collision"})
        groups = {tuple(m["run"] for m in g["members"]): g for g in result["groups"]}
        self.assertEqual(set(groups), {("a", "b"), ("c",)})
        a, b = groups["a", "b"]["members"]
        self.assertNotEqual(a["source"]["sha256"], b["source"]["sha256"])
        self.assertNotEqual(a["mode_trials"][0]["compiler"], b["mode_trials"][0]["compiler"])
        self.assertEqual(a["signature_references"]["failure_groups"], ["/failure_groups/same~1group/0"])
        self.assertEqual(a["signature_references"]["signature_candidates"], ["/failure_signatures/sig~01"])
        self.assertEqual(a["signature_references"]["matched_signatures"], ["/failure_signatures/sig~01"])

    def test_width_operand_and_memory_changes_remain_visible(self):
        case = program(1, 1)
        case["steps"].append({"kind": "store", "index": 0})
        case["buffers"] = {"input": [1], "output_len": 1}
        original = grouping.case_shape(case)
        for index, field, change in ((1, "operand", {"saved": 2}), (1, "select", True), (2, "bits", 8),
                                     (3, "kind", "load")):
            other = copy.deepcopy(case)
            other["steps"][index][field] = change
            with self.subTest(field=field):
                self.assertNotEqual(original, grouping.case_shape(other))

    def test_missing_rejected_and_unsupported_evidence_remain_visible(self):
        self.fixture("missing")
        self.runs[-1]["reductions"].clear()
        _, reduction, _, _, _ = self.fixture("rejected")
        rejected = load(reduction)
        rejected["attempts"][0]["accepted"] = False
        store(reduction, rejected)
        unsupported = program(100, 0)
        unsupported["steps"][0]["kind"] = "unknown"
        self.fixture("unknown", shape=unsupported)
        _, reduction, _, _, _ = self.fixture("changed-export")
        (reduction.parent / "export" / "case.c").write_text("not the reduced source")
        result = self.build()
        self.assertEqual(result["groups"], [])
        self.assertEqual([(m["run"], m["reason"]) for m in result["insufficient_evidence"]], [
            ("changed-export", "standalone source differs from reduced source"),
            ("missing", "no reduction for this observation"), ("rejected", "final evaluation was rejected")])
        self.assertEqual([(m["run"], m["reason"]) for m in result["unclassified"]], [("unknown", "unsupported step kind")])

    def test_unverified_or_unbound_standalone_export_is_not_admitted(self):
        for name, delta in (("status", {"verified": False}), ("wrong-output", {"observed": [3]})):
            _, reduction, _, _, _ = self.fixture(name)
            path = reduction.parent / "export" / "reproduction.json"
            store(path, load(path) | delta)
        result = self.build()
        self.assertEqual(result["groups"], [])
        self.assertEqual({m["reason"] for m in result["insufficient_evidence"]},
                         {"standalone reproduction is not verified for this witness"})

    # r[verify reduced_groups.modes]
    def test_mode_outcome_target_and_missing_trial(self):
        self.fixture("a")
        self.fixture("different-outcome", speed=[0])
        self.fixture("target", target="x86_64-linux-gnu")
        _, _, modes, _, _ = self.fixture("missing-mode")
        record = load(modes)
        record["trials"].pop()
        store(modes, record)
        _, _, modes, _, _ = self.fixture("wrong-input")
        store(modes, load(modes) | {"input_sha256": "0" * 64})
        result = self.build()
        self.assertEqual({tuple(m["run"] for m in g["members"]) for g in result["groups"]},
                         {("a",), ("different-outcome",), ("target",)})
        self.assertEqual([(m["run"], m["mode_comparison"]) for m in result["insufficient_evidence"]],
                         [("missing-mode", "unknown"), ("wrong-input", "unknown")])
        self.assertNotIn("speed", {trial["mode"] for trial in result["insufficient_evidence"][0]["mode_trials"]})

    def test_checked_native_report_supplies_modes_without_sidecar(self):
        report, reduction, _, _, mapping = self.fixture("checked")
        del mapping["modes"], mapping["passes"]
        campaign = load(report)
        record = load(reduction)
        final = record["attempts"][0]["report"]
        campaign["config"]["lane"] = "clif"
        original = campaign["results"][0]
        for case in (original, final):
            case["observations"] = [observation("clif-interpreter", [0]),
                                    observation("clif-checked-speed", [1]),
                                    observation("clif-checked-none", [0])]
            for item in case["observations"]:
                item["phase"] = "compile_and_execute"
            case["compilations"] = {f"clif-checked-{mode}": {
                "schema": 1, "subject_kind": "case", "profile": "checked", "optimization": mode,
                "compiler": "cranelift-codegen 0.137.0", "compiler_binary_blake3": "a" * 64,
                "case_blake3": "b" * 64, "target": "aarch64-apple-darwin",
                "isa_flags": [], "flags": "", "effective": {"optimization": mode},
                "compilation": "pass", "ir_verification": "pass", "allocation_checking": "pass",
            } for mode in ("none", "speed")}
        record["failure"].update(backend="clif-checked-speed", phase="compile_and_execute", references=["clif-interpreter"])
        store(report, campaign)
        store(reduction.parent / "original" / "report.json", original)
        store(reduction.parent / "report.json", final)
        store(reduction, record)
        group, = self.build()["groups"]
        self.assertEqual([(trial["mode"], trial["outcome"]) for trial in group["descriptor"]["profile"]],
                         [("none", "pass"), ("speed", "reproduced")])

    # r[verify reduced_groups.pass]
    def test_passes_bind_input_build_occurrence_predicate_and_observed_cuts(self):
        self.fixture("a")
        self.fixture("b", slot=1, build="b")
        self.fixture("different-pass", pass_name="simplify")
        _, _, _, _, mapping = self.fixture("no-pass")
        del mapping["passes"]
        for name, key, value in (("wrong-source", "input_sha256", "0" * 64),
                                 ("wrong-build", "compiler", {"build": "x"}),
                                 ("wrong-occurrence", "occurrence", 2),
                                 ("wrong-predicate", "predicate", {"outcome": "pass"}),
                                 ("wrong-cut", "after", {"cut": 2, "outcome": "mismatch", "values": [4]}),
                                 ("wrong-mode-receipt", "mode_receipt_sha256", "1" * 64),
                                 ("wrong-trial", "trial", 2)):
            _, _, _, path, _ = self.fixture(name)
            data = load(path)
            data["receipts"][0][key] = value
            store(path, data)
        result = self.build()
        group, = result["groups"]
        self.assertEqual(group["counts"]["members"], 11)
        by_pass = {entry["descriptor"]["pass"]: entry for entry in group["pass_subgroups"]}
        self.assertEqual({name: [m["run"] for m in entry["members"]] for name, entry in by_pass.items()},
                         {"combine": ["a", "b"], "simplify": ["different-pass"]})
        self.assertTrue(all(m["receipt_pointers"] == ["/receipts/0"] for m in by_pass["combine"]["members"]))
        self.assertEqual([m["run"] for m in group["members"] if m["pass_status"] == "unknown"],
                         ["no-pass", "wrong-build", "wrong-cut", "wrong-mode-receipt", "wrong-occurrence",
                          "wrong-predicate", "wrong-source", "wrong-trial"])

    # r[verify reduced_groups.advisory]
    def test_counts_and_cli_are_deterministic_and_reports_do_not_change(self):
        self.fixture("b")
        self.fixture("a", extra_observation=True)
        inputs = {path: checksum(path) for path in self.root.rglob("*") if path.is_file()}
        result = self.build()
        group, = result["groups"]
        self.assertTrue(result["advisory"])
        self.assertEqual(group["counts"], {"members": 3, "cases": 2, "campaigns": 2})
        self.assertEqual([m["observation_pointer"] for m in group["members"]],
                         ["/results/0/observations/1", "/results/0/observations/2", "/results/0/observations/1"])
        self.runs.reverse()
        self.runs[-1]["reductions"].reverse()
        self.assertEqual(self.build(), result)
        cli = subprocess.run([sys.executable, str(ROOT / "nix" / "group-reduced-failures.py"), str(self.manifest)],
                             check=True, capture_output=True, text=True)
        self.assertEqual(json.loads(cli.stdout), result)
        self.assertEqual({path: checksum(path) for path in inputs}, inputs)


if __name__ == "__main__":
    unittest.main()
