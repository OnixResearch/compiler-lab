"""Synthetic checks for the Mantle dependency edit lane. No Mantle checkout is required."""

import argparse
from contextlib import redirect_stdout
import copy
import importlib.util
import io
from pathlib import Path
import shutil
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

LANE = Path(__file__).resolve().parents[1] / "validation/mantle_dependency_edit"
sys.path.insert(0, str(LANE))
try:
    spec = importlib.util.spec_from_file_location("mantle_edit_runner", LANE / "run.py")
    lane = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(lane)
    from admit import native_root
finally:
    sys.path.remove(str(LANE))


class DependencyEditTests(unittest.TestCase):
    def setUp(self):
        space = tempfile.TemporaryDirectory()
        self.addCleanup(space.cleanup)
        self.root = Path(space.name).resolve()

    def script(self, path, body):
        path.write_text("#!/bin/sh\n" + body + "\n")
        path.chmod(0o700)
        return path

    def test_checked_preimage_changes_only_the_dependency(self):
        workspace = self.root / "workspace"
        shutil.copytree(LANE / "fixture", workspace)
        edit = lane.edit_workspace(workspace)
        self.assertEqual([name for name in edit["before"] if edit["before"][name] != edit["after"][name]],
                         [lane.EDIT])
        self.assertEqual((workspace / lane.EDIT).read_bytes(),
                         (LANE / "fixture" / lane.EDIT).read_bytes().replace(lane.BEFORE, lane.AFTER))
        with self.assertRaisesRegex(ValueError, "preimage"):
            lane.edit_workspace(workspace)

    def test_exact_product_output_and_verified_stale_control(self):
        products = {}
        for phase, body in {"initial": "printf '41\\n'", "warm": "printf '42\\n'",
                            "clean": "printf '42\\n' # independent product", "cargo": "printf '42\\n' # Cargo",
                            "stale-control": "printf '41\\n'"}.items():
            directory = self.root / phase
            directory.mkdir()
            product = self.script(directory / lane.BINARY, body)
            products[phase] = lane.observe(lane.Commands(5), directory, product,
                                           b"41\n" if phase == "initial" else b"42\n")
        self.assertEqual(lane.classify(products), "pass")
        self.assertNotEqual(products["warm"]["sha256"], products["clean"]["sha256"])
        stale = copy.deepcopy(products)
        stale["warm"] = stale["stale-control"]
        self.assertEqual(lane.classify(stale), "stale_warm_product")
        for name, body in [("extra-newline", "printf '42\\n\\n'"),
                           ("exit-status", "printf '42\\n'; exit 1")]:
            directory = self.root / name
            directory.mkdir()
            warm = self.script(directory / lane.BINARY, body)
            changed = {**products, "warm": lane.observe(lane.Commands(5), directory, warm, b"42\n")}
            self.assertEqual(lane.classify(changed), "product_mismatch")
        products["stale-control"]["sha256"] = products["clean"]["sha256"]
        self.assertEqual(lane.classify(products), "control_failed")

    def test_report_binds_request_counts_and_private_product(self):
        state, store, recipe = (self.root / name for name in ("state", "store", "build.ncl"))
        state.mkdir()
        store.mkdir()
        attestation = state / "receipt.json"
        lane.dump(attestation, {})
        outputs = []
        for name in ("out", "tests"):
            (store / name).touch()
            outputs.append({"name": name, "path": str(store / name),
                            "artifact_attestation": {"path": str(attestation)}})
        report = {"file": str(recipe), "state_dir": str(state), "output_dir": str(store),
                  "store_dir": "/nix/store", "failed": [], "fod_mismatches": [],
                  "diagnostic_persistence_failures": [],
                  "outcomes": [{"label": "compiler-lab-validation", "cached": False, "outputs": outputs}],
                  "counts": {"succeeded_total": 1, "cached_total": 0, "built_total": 1, "failed_total": 0}}
        self.assertEqual(native_root(report, recipe, state, store)["outputs"], outputs)
        for key, value, message in [("file", "/different.ncl", "different recipe"),
                                    ("counts", {}, "counts differ")]:
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, message):
                native_root({**report, key: value}, recipe, state, store)
        (store / "out").unlink()
        (store / "out").symlink_to(attestation)
        with self.assertRaisesRegex(ValueError, "Not a file in"):
            native_root(report, recipe, state, store)

    def test_wrong_candidate_executable_refused_before_invocation(self):
        compiler = self.root / "compiler"
        (compiler / "bin").mkdir(parents=True)
        programs = {}
        for name in ("cargo", "rustc", "rustdoc"):
            programs[f"compiler-{name}"] = self.script(compiler / "bin" / name, "exit 91")
        for name in lane.TOOLS:
            key = name if name == "mantle" else f"mantle-{name}"
            programs[key] = lane.DRIVER if name == "driver" else self.script(self.root / name, "exit 91")
        runtime = {name: {"path": str(path), "sha256": lane.digest(path)}
                   for name, path in programs.items()}
        runtime["mantle"]["revision"] = "a" * 40
        runtime["mantle"]["sha256"] = "0" * 64
        profile = self.root / "profile.json"
        lane.dump(profile, {"schema": 1, "id": "candidate-contract", "profile_path": str(profile),
                            "runtime_tools": runtime, "interchange": "mantle-0.1.0-v1",
                            "original": {"source": str(self.root), "revision": "a" * 40, "nar_hash": "unused"}})
        receipt = self.root / "setup.json"
        lane.dump(receipt, {"schema": 1, "target": lane.TARGET, "toolchain": str(compiler),
                            "tools": {**{name: str(path) for name, path in programs.items()},
                                      "mantle-contract-profile": str(profile)},
                            "sources": {"mantle": str(self.root)},
                            "identities": {"mantle-revision": "a" * 40,
                                           "mantle-report-contract-profile": "candidate-contract",
                                           "mantle-report-contract-profile-sha256": lane.digest(profile)}})
        evidence = self.root / "evidence"
        evidence.mkdir()
        commands = Mock()
        with self.assertRaisesRegex(ValueError, r"SHA-256 differs: .*/mantle$"):
            lane.Setup("candidate", receipt, lane.digest(receipt), evidence, commands)
        commands.run.assert_not_called()

    def test_prefetch_success_does_not_admit_missing_namespace(self):
        baseline, candidate = self.root / "baseline.json", self.root / "candidate.json"
        for path in (baseline, candidate):
            lane.dump(path, {})
        args = argparse.Namespace(out=self.root / "run", phase="validate", timeout=5,
                                  baseline=baseline, baseline_sha256=lane.digest(baseline),
                                  candidate=candidate, candidate_sha256=lane.digest(candidate))
        setups = [Mock(source_hash="baseline-source", executable_hash="baseline-tool"),
                  Mock(source_hash="candidate-source", executable_hash="candidate-tool")]
        unavailable = lane.Stop("unavailable", "bubblewrap user namespace unavailable")
        with (patch.object(lane, "Setup", side_effect=setups) as setup,
              patch.object(lane.platform, "system", return_value="Linux"),
              patch.object(lane.platform, "machine", return_value="x86_64"),
              patch.object(lane, "prefetch") as prefetch,
              patch.object(lane, "mantle_build", side_effect=unavailable) as build,
              redirect_stdout(io.StringIO())):
            self.assertEqual(lane.run(args), 1)
        for index, role in enumerate(("baseline", "candidate")):
            self.assertEqual(setup.call_args_list[index].args[:2], (role, getattr(args, role)))
            self.assertIs(build.call_args_list[index].args[0], setups[index])
            self.assertEqual(build.call_args_list[index].args[3], args.out / f"{role}-state" / "warm")
            self.assertIs(prefetch.call_args_list[index].args[0], setups[index])
        receipt = args.out / "receipt.json"
        sha256 = lane.digest(receipt)
        record = lane.verify(args.out, sha256)
        for row in record["revisions"].values():
            self.assertEqual((row["prefetch"], row["status"]), ("pass", "unavailable"))
            self.assertIn("user namespace", row["detail"])
        with patch.object(lane, "run", return_value=1) as rerun:
            self.assertEqual(lane.replay(args.out, sha256, self.root / "replay"), 1)
            self.assertEqual(rerun.call_args.args[0].candidate_sha256, args.candidate_sha256)
            self.assertEqual(rerun.call_args.args[0].baseline, baseline)
        (args.out / "evidence/baseline/before" / lane.EDIT).write_text("different bytes")
        with self.assertRaisesRegex(ValueError, "Retained evidence differs"):
            lane.verify(args.out, sha256)

    def test_prefetch_only_never_starts_realization(self):
        evidence = self.root / "evidence"
        (evidence / "inputs").mkdir(parents=True)
        shutil.copytree(LANE / "fixture", evidence / "inputs" / "fixture")
        baseline = evidence / "baseline"
        baseline.mkdir()
        state = self.root / "state"
        state.mkdir()
        record = {}
        with patch.object(lane, "prefetch"), patch.object(lane, "mantle_build") as realize:
            self.assertEqual(lane.exercise(Mock(), baseline, state, lane.Commands(5), "prefetch", record),
                             "prefetch_only")
        self.assertEqual(record["prefetch"], "pass")
        realize.assert_not_called()
        self.assertFalse((state / "warm").exists())

    def test_tool_failure_is_not_a_product_mismatch(self):
        tool = self.script(self.root / "mantle", "exit 9")
        with self.assertRaises(lane.Stop) as stopped:
            lane.Commands(5).run(self.root, "realize", [tool])
        self.assertEqual(stopped.exception.status, "tool_failure")
        self.assertEqual(lane.load(self.root / "realize.command.json")["exit"], 9)
        self.assertFalse((self.root / "product.json").exists())


if __name__ == "__main__":
    unittest.main()
