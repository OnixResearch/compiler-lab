"""Check the operation mask command contract.

These tests use the built CLI and a temporary output directory.
They do not build a compiler or a second binary.
"""

import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
LAB = Path(os.environ.get("COMPILER_LAB", ROOT / "target/debug/compiler-lab"))


def mask_record(names, seed=None):
    """Build one canonical version 1 mask record."""
    names = sorted(names)
    text = "operation-mask-v1\n" + "".join(f"{name}\n" for name in names)
    record = {
        "policy_version": 1,
        "operations": names,
        "digest": hashlib.sha256(text.encode("ascii")).hexdigest(),
    }
    if seed is not None:
        record["mask_seed"] = seed
    return record


def operation_names(value, found=None):
    """Collect operation names from a decoded case step tree."""
    found = set() if found is None else found
    if isinstance(value, dict):
        for key, item in value.items():
            if key in ("op", "then_op", "else_op") and isinstance(item, str):
                found.add(item)
            elif key == "default" and isinstance(item, list) and item:
                found.add(item[0])
            elif key == "cases" and isinstance(item, list):
                for entry in item:
                    if isinstance(entry, list) and len(entry) >= 2:
                        found.add(entry[1])
            else:
                operation_names(item, found)
    elif isinstance(value, list):
        for item in value:
            operation_names(item, found)
    return found


class OperationMaskCliTests(unittest.TestCase):
    def setUp(self):
        if not LAB.exists():
            self.skipTest("Build the compiler-lab binary first")

    def invoke(self, *arguments):
        return subprocess.run(
            [str(LAB), *map(str, arguments)],
            capture_output=True,
            text=True,
            check=False,
            timeout=120,
        )

    def generate(self, out, *arguments):
        return self.invoke("generate", "--out", out, *arguments)

    def test_invalid_masks_refuse_before_output_creation(self):
        cases = [
            (("--operations", "zzz"), "Unknown mask operation"),
            (("--operations", "xor,xor"), "Duplicate mask operation"),
            (("--mask-seed", "1"), "mask-count"),
            (("--mask-count", "2"), "mask-seed"),
            (("--mask-seed", "1", "--mask-count", "0"), "Operation mask size"),
            (("--mask-seed", "1", "--mask-count", "23"), "Operation mask size"),
            (
                ("--operations", "xor", "--mask-seed", "1", "--mask-count", "1"),
                "cannot be used with",
            ),
            (("--generation", "scalar", "--operations", "xor"), "scalar-v2"),
            (("--generation", "bounded-buffers", "--operations", "xor"), "scalar-v2"),
        ]
        with tempfile.TemporaryDirectory() as directory:
            for index, (arguments, message) in enumerate(cases):
                with self.subTest(arguments=arguments):
                    out = Path(directory) / f"invalid-{index}"
                    result = self.generate(out, *arguments)
                    self.assertEqual(result.returncode, 2, result.stderr)
                    self.assertIn(message, result.stderr)
                    self.assertFalse(out.exists(), result.stdout)

    def test_run_and_guided_share_the_mask_contract(self):
        with tempfile.TemporaryDirectory() as directory:
            for command in ("run", "guided"):
                with self.subTest(command=command):
                    out = Path(directory) / f"{command}-profile"
                    result = self.invoke(
                        command,
                        "--generation",
                        "scalar",
                        "--operations",
                        "xor",
                        "--out",
                        out,
                    )
                    self.assertEqual(result.returncode, 2, result.stderr)
                    self.assertIn("scalar-v2", result.stderr)
                    self.assertFalse(out.exists(), result.stdout)

                    conflict = Path(directory) / f"{command}-conflict"
                    result = self.invoke(
                        command,
                        "--operations",
                        "xor",
                        "--mask-seed",
                        "1",
                        "--mask-count",
                        "1",
                        "--out",
                        conflict,
                    )
                    self.assertEqual(result.returncode, 2, result.stderr)
                    self.assertFalse(conflict.exists(), result.stdout)

    def test_seeded_draw_repeats_the_same_mask_and_case_bytes(self):
        with tempfile.TemporaryDirectory() as directory:
            first = Path(directory) / "first"
            second = Path(directory) / "second"
            for out in (first, second):
                result = self.generate(
                    out,
                    "--seed",
                    "42",
                    "--size",
                    "5",
                    "--mask-seed",
                    "7",
                    "--mask-count",
                    "4",
                )
                self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(
                (first / "case.json").read_bytes(),
                (second / "case.json").read_bytes(),
            )
            first_config = json.loads((first / "config.json").read_text())
            second_config = json.loads((second / "config.json").read_text())
            self.assertEqual(first_config["mask"], second_config["mask"])
            self.assertEqual(first_config["mask"]["mask_seed"], 7)
            self.assertEqual(first_config["mask"]["policy_version"], 1)

    def test_masked_case_replays_and_retains_its_identity(self):
        with tempfile.TemporaryDirectory() as directory:
            original = Path(directory) / "original"
            result = self.generate(
                original,
                "--seed",
                "1",
                "--size",
                "3",
                "--operations",
                "xor",
            )
            self.assertEqual(result.returncode, 0, result.stderr)

            case = json.loads((original / "case.json").read_text())
            self.assertEqual(operation_names(case), {"xor"})
            config = json.loads((original / "config.json").read_text())
            expected = mask_record(["xor"])
            self.assertEqual(config["mask"], expected)

            binding = json.loads((original / "operation-mask.json").read_text())
            self.assertEqual(binding["policy_version"], 1)
            self.assertEqual(binding["mask_sha256"], expected["digest"])
            self.assertEqual(len(binding["trial_blake3"]), 64)

            replay = Path(directory) / "replay"
            result = self.invoke("replay", original, "--out", replay)
            self.assertEqual(result.returncode, 0, result.stderr)
            replay_config = json.loads((replay / "config.json").read_text())
            self.assertEqual(replay_config["mask"], expected)
            self.assertEqual(
                json.loads((replay / "operation-mask.json").read_text()),
                binding,
            )

    def test_same_case_bytes_under_another_mask_refuse_replay(self):
        with tempfile.TemporaryDirectory() as directory:
            original = Path(directory) / "original"
            result = self.generate(
                original,
                "--seed",
                "1",
                "--size",
                "3",
                "--operations",
                "xor",
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            before = (original / "case.json").read_bytes()
            self.assertEqual(
                operation_names(json.loads(before)),
                {"xor"},
            )

            config_path = original / "config.json"
            config = json.loads(config_path.read_text())
            config["mask"] = mask_record(["add", "xor"])
            config_path.write_text(json.dumps(config, indent=2) + "\n")
            self.assertEqual((original / "case.json").read_bytes(), before)

            replay = Path(directory) / "other-mask"
            result = self.invoke("replay", original, "--out", replay)
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertIn("operation mask", result.stderr.lower())
            self.assertFalse(replay.exists(), result.stdout)

    def test_changed_case_content_refuses_replay(self):
        with tempfile.TemporaryDirectory() as directory:
            original = Path(directory) / "original"
            result = self.generate(
                original,
                "--seed",
                "1",
                "--size",
                "3",
                "--operations",
                "xor",
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            changed = Path(directory) / "changed"
            shutil.copytree(original, changed)

            case_path = changed / "case.json"
            case = json.loads(case_path.read_text())
            case["inputs"][0][0] ^= 1
            case_path.write_text(json.dumps(case, indent=2) + "\n")

            replay = Path(directory) / "changed-replay"
            result = self.invoke("replay", changed, "--out", replay)
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertIn("operation mask", result.stderr.lower())
            self.assertFalse(replay.exists(), result.stdout)


if __name__ == "__main__":
    unittest.main()
