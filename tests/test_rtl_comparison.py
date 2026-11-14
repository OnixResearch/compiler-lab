"""Check synthesis comparisons keep one comparability key and every attempt."""

import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
LAB = ROOT / "target/debug/compiler-lab"
FIXTURES = ROOT / "src/validation/rtl_synthesis/fixtures"
TOOLS = all(shutil.which(tool) for tool in ("yosys", "iverilog", "vvp"))


@unittest.skipUnless(TOOLS, "yosys, iverilog, and vvp are absent")
class RtlComparisonTests(unittest.TestCase):
    def synthesize(self, out, *candidates, includes=(), parameters=(), reference=None):
        arguments = [str(LAB), "validate", "rtl-synthesis"]
        arguments += ["--reference", str(reference or FIXTURES / "reference.v")]
        for name in candidates:
            arguments += ["--candidate", str(FIXTURES / name)]
        for include in includes:
            arguments += ["--candidate-include", str(include)]
        for parameter in parameters:
            arguments += ["--parameter", parameter]
        arguments += ["--out", str(out), "--min-free-mib", "128"]
        return subprocess.run(
            arguments, cwd=ROOT, capture_output=True, text=True, timeout=600
        )

    def compare(self, out, baseline, candidates, *extra):
        arguments = [str(LAB), "validate", "rtl-comparison"]
        arguments += ["--baseline", str(baseline)]
        for candidate in candidates:
            arguments += ["--candidate", str(candidate)]
        arguments += ["--out", str(out), "--min-free-mib", "128", *extra]
        return subprocess.run(
            arguments, cwd=ROOT, capture_output=True, text=True, timeout=600
        )

    def report(self, out):
        return json.loads((out / "report.json").read_text())

    def test_two_candidates_rank_under_one_key_and_keep_dominated_points(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            self.assertEqual(
                self.synthesize(baseline, "candidate-barrel.v").returncode, 0
            )
            candidate = root / "candidate"
            self.assertEqual(
                self.synthesize(candidate, "candidate-direct.v").returncode, 0
            )
            out = root / "run"
            result = self.compare(out, baseline, [candidate])
            self.assertEqual(result.returncode, 0, result.stderr)
            report = self.report(out)
            self.assertEqual(report["profile"], "rtl-comparison-v1")
            self.assertEqual(report["outcome"], "pass")
            records = report["records"]
            self.assertEqual([item["role"] for item in records], ["baseline", "candidate"])
            self.assertEqual((records[0]["cells"], records[0]["wires"]), (378, 325))
            self.assertEqual((records[1]["cells"], records[1]["wires"]), (378, 319))
            self.assertEqual(report["frontier"], [1])
            self.assertEqual(report["dominated"], [0])
            wires = [item for item in report["ranked"] if item["metric"] == "generic-wires"]
            self.assertEqual([item["value"] for item in wires], [325, 319])
            self.assertEqual(wires[0]["improvement_ppm"], 0)
            self.assertGreater(wires[1]["improvement_ppm"], 0)
            self.assertEqual(wires[1]["improvement_formula"].split(",")[0], "(baseline - candidate) * 1000000 / baseline")
            self.assertEqual(wires[1]["direction"], "lower-is-better")
            self.assertEqual(wires[1]["stage"], "generic-synthesis")
            self.assertEqual(report["incomparable"], [])
            self.assertEqual(len(report["unsupported"]), 3)
            self.assertEqual(report["search_accounting"]["admitted"], 2)

    def test_repeated_bundles_cannot_inflate_the_frontier(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            candidate = root / "candidate"
            other = root / "other"
            for bundle, fixture in (
                (baseline, "candidate-barrel.v"),
                (candidate, "candidate-direct.v"),
                (other, "candidate-direct.v"),
            ):
                result = self.synthesize(bundle, fixture)
                self.assertEqual(result.returncode, 0, result.stderr)

            cases = [
                ("same-path", [candidate, candidate]),
                ("nonadjacent", [candidate, other, candidate]),
                ("parent", [candidate, candidate / ".." / "candidate"]),
                ("relative", [candidate, Path(os.path.relpath(candidate, ROOT))]),
                ("baseline", [baseline]),
            ]
            if os.name == "posix":
                alias = root / "candidate-alias"
                alias.symlink_to(candidate, target_is_directory=True)
                cases += [
                    ("alias-last", [candidate, alias]),
                    ("alias-first", [alias, candidate]),
                ]
                baseline_alias = root / "baseline-alias"
                baseline_alias.symlink_to(baseline, target_is_directory=True)
                cases.append(("baseline-alias", [baseline_alias]))
            for name, candidates in cases:
                with self.subTest(case=name):
                    out = root / f"comparison-{name}"
                    result = self.compare(out, baseline, candidates)
                    self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
                    self.assertFalse((out / "report.json").exists())
                    self.assertFalse((out / "comparison.json").exists())

            out = root / "distinct-bundles"
            result = self.compare(out, baseline, [candidate, other])
            self.assertEqual(result.returncode, 0, result.stderr)
            report = self.report(out)
            self.assertEqual(report["frontier"], [1, 2])
            self.assertEqual(report["dominated"], [0])
            self.assertEqual(report["search_accounting"]["records"], 3)
            self.assertEqual(report["search_accounting"]["admitted"], 3)
            self.assertEqual(len(report["search_accounting"]["attempts"]), 2)

    def test_multi_file_closures_rank_each_implementation_once(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            helper = ROOT / "src/validation/rtl_equivalence/fixtures/helper.v"
            extra_helper = root / "extra-helper.v"
            extra_helper.write_text(
                helper.read_text().replace("signed_scale_helper", "signed_scale_extra_helper")
            )
            for name, candidates, includes in (
                ("baseline", ("candidate-barrel.v",), ()),
                ("candidate", ("candidate-direct.v",), ()),
                ("baseline-closure", ("candidate-barrel.v",), (helper,)),
                ("candidate-closure", ("candidate-direct.v",), (helper,)),
                ("multiple", ("candidate-barrel.v", "candidate-direct.v"), (helper,)),
                (
                    "extra-closure", ("candidate-direct.v",),
                    (helper, extra_helper),
                ),
            ):
                result = self.synthesize(root / name, *candidates, includes=includes)
                self.assertEqual(result.returncode, 0, result.stderr)

            for name, baseline, candidate, indices, wires, frontier, dominated in (
                (
                    "baseline-include", "baseline-closure", "candidate",
                    [("baseline", 0), ("candidate", 0)],
                    [325, 319], [1], [0],
                ),
                (
                    "candidate-include", "baseline", "candidate-closure",
                    [("baseline", 0), ("candidate", 0)],
                    [325, 319], [1], [0],
                ),
                (
                    "both-includes", "baseline-closure", "candidate-closure",
                    [("baseline", 0), ("candidate", 0)],
                    [325, 319], [1], [0],
                ),
                (
                    "multiple-candidates", "baseline", "multiple",
                    [("baseline", 0), ("candidate", 0), ("candidate", 1)],
                    [325, 325, 319], [2], [0, 1],
                ),
                (
                    "multiple-baselines", "multiple", "candidate",
                    [("baseline", 0), ("baseline", 1), ("candidate", 0)],
                    [325, 319, 319], [1, 2], [0],
                ),
                (
                    "extra-includes", "baseline", "extra-closure",
                    [("baseline", 0), ("candidate", 0)],
                    [325, 319], [1], [0],
                ),
            ):
                with self.subTest(case=name):
                    out = root / f"comparison-{name}"
                    result = self.compare(
                        out, root / baseline, [root / candidate]
                    )
                    self.assertEqual(result.returncode, 0, result.stderr)
                    report = self.report(out)
                    self.assertEqual(
                        [(item["role"], item["candidate"]) for item in report["records"]],
                        indices,
                    )
                    rows = [
                        row for row in report["ranked"]
                        if row["metric"] == "generic-wires"
                    ]
                    self.assertEqual(
                        [
                            (row["record"], row["value"], row["improvement_ppm"])
                            for row in rows
                        ],
                        [
                            (index, value, 0 if value == 325 else 18461)
                            for index, value in enumerate(wires)
                        ],
                    )
                    self.assertEqual(report["frontier"], frontier)
                    self.assertEqual(report["dominated"], dominated)
                    self.assertEqual(report["search_accounting"]["records"], len(indices))
                    self.assertEqual(report["search_accounting"]["admitted"], len(indices))

    def test_pareto_positions_keep_original_records_after_refusals(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            result = self.synthesize(baseline, "candidate-barrel.v")
            self.assertEqual(result.returncode, 0, result.stderr)
            candidate = root / "candidate"
            result = self.synthesize(candidate, "candidate-direct.v")
            self.assertEqual(result.returncode, 0, result.stderr)
            slower = root / "slower"
            shutil.copytree(baseline, slower)
            refused = root / "refused"
            shutil.copytree(candidate, refused)
            document = self.report(refused)
            next(
                item
                for item in document["measurements"]
                if item["metric"] == "generic-cells"
            )["stage"] = ""
            (refused / "report.json").write_text(json.dumps(document))
            for position in range(3):
                with self.subTest(refused_position=position):
                    candidates = [candidate, slower]
                    candidates.insert(position, refused)
                    out = root / f"comparison-{position}"
                    result = self.compare(out, baseline, candidates)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    report = self.report(out)
                    self.assertEqual(
                        report["frontier"], [1 + candidates.index(candidate)]
                    )
                    self.assertEqual(
                        report["dominated"], [0, 1 + candidates.index(slower)]
                    )
                    for index in report["frontier"] + report["dominated"]:
                        self.assertTrue(report["records"][index]["admitted"])
                    for metric, expected in (
                        (
                            "generic-cells",
                            {
                                0: 378,
                                1 + candidates.index(candidate): 378,
                                1 + candidates.index(slower): 378,
                            },
                        ),
                        (
                            "generic-wires",
                            {
                                0: 325,
                                1 + candidates.index(candidate): 319,
                                1 + candidates.index(slower): 325,
                            },
                        ),
                    ):
                        self.assertEqual(
                            {
                                row["record"]: row["value"]
                                for row in report["ranked"]
                                if row["metric"] == metric
                            },
                            expected,
                        )

            with self.subTest(refused_role="baseline"):
                mixed = root / "mixed-baseline"
                result = self.synthesize(
                    mixed, "candidate-barrel.v", "candidate-direct.v"
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                document = self.report(mixed)
                next(
                    item
                    for item in document["measurements"]
                    if item["candidate"] == 0 and item["metric"] == "generic-cells"
                )["stage"] = ""
                (mixed / "report.json").write_text(json.dumps(document))
                out = root / "comparison-baseline"
                result = self.compare(out, mixed, [baseline])
                self.assertEqual(result.returncode, 0, result.stderr)
                report = self.report(out)
                self.assertFalse(report["records"][0]["admitted"])
                self.assertEqual(report["frontier"], [1])
                self.assertEqual(report["dominated"], [2])
                for metric, expected in (
                    ("generic-cells", {1: 378, 2: 378}),
                    ("generic-wires", {1: 319, 2: 325}),
                ):
                    self.assertEqual(
                        {
                            row["record"]: row["value"]
                            for row in report["ranked"]
                            if row["metric"] == metric
                        },
                        expected,
                    )

    def test_blank_trust_boundaries_refuse_the_bundle(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            candidate = root / "candidate"
            for bundle, fixture in (
                (baseline, "candidate-barrel.v"),
                (candidate, "candidate-direct.v"),
            ):
                result = self.synthesize(bundle, fixture)
                self.assertEqual(result.returncode, 0, result.stderr)
            for role in ("baseline", "candidate"):
                for index, boundary in enumerate(("", " \t\r\n", "\u2003", "\u00a0")):
                    with self.subTest(role=role, boundary=boundary):
                        name = f"{role}-{index}"
                        changed = root / f"blank-{name}"
                        shutil.copytree(
                            baseline if role == "baseline" else candidate, changed
                        )
                        document = self.report(changed)
                        document["trust_boundary"] = boundary
                        (changed / "report.json").write_text(json.dumps(document))
                        out = root / f"comparison-{name}"
                        result = self.compare(
                            out,
                            changed if role == "baseline" else baseline,
                            [changed if role == "candidate" else candidate],
                        )
                        self.assertEqual(result.returncode, 2, result.stderr)
                        self.assertFalse((out / "report.json").exists())
                        self.assertFalse((out / "comparison.json").exists())

    def test_blank_measurement_sources_never_rank(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            candidate = root / "candidate"
            for bundle, fixture in (
                (baseline, "candidate-barrel.v"),
                (candidate, "candidate-direct.v"),
            ):
                result = self.synthesize(bundle, fixture)
                self.assertEqual(result.returncode, 0, result.stderr)
            expected_counts = {
                item["metric"]: item["value"]
                for item in self.report(baseline)["measurements"]
                if item["metric"] in ("generic-cells", "generic-wires")
            }
            for role in ("baseline", "candidate"):
                for metric in ("generic-cells", "generic-wires"):
                    for index, source in enumerate(("", " \t\n", "\u2003")):
                        with self.subTest(role=role, metric=metric, source=source):
                            name = f"{role}-{metric}-{index}"
                            changed = root / f"changed-{name}"
                            shutil.copytree(
                                baseline if role == "baseline" else candidate, changed
                            )
                            document = self.report(changed)
                            measurement = next(
                                item
                                for item in document["measurements"]
                                if item["candidate"] == 0 and item["metric"] == metric
                            )
                            measurement["source"] = source
                            (changed / "report.json").write_text(json.dumps(document))
                            out = root / f"comparison-{name}"
                            result = self.compare(
                                out,
                                changed if role == "baseline" else baseline,
                                [changed if role == "candidate" else candidate],
                            )
                            if role == "baseline":
                                self.assertEqual(result.returncode, 2, result.stderr)
                                self.assertFalse((out / "report.json").exists())
                                self.assertFalse((out / "comparison.json").exists())
                            else:
                                self.assertEqual(result.returncode, 1, result.stderr)
                                report = self.report(out)
                                self.assertEqual(report["outcome"], "unverified")
                                self.assertFalse(report["records"][1]["admitted"])
                                self.assertEqual(
                                    report["search_accounting"]["admitted"], 1
                                )
                                self.assertEqual(
                                    {
                                        (row["record"], row["metric"]): (
                                            row["value"],
                                            row["baseline"],
                                            row["improvement_ppm"],
                                        )
                                        for row in report["ranked"]
                                    },
                                    {
                                        (0, metric): (value, value, 0)
                                        for metric, value in expected_counts.items()
                                    },
                                )
                                self.assertEqual(report["frontier"], [0])
                                self.assertEqual(report["dominated"], [])

    def test_missing_or_other_measurement_stages_never_rank(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            result = self.synthesize(baseline, "candidate-barrel.v")
            self.assertEqual(result.returncode, 0, result.stderr)
            candidate = root / "candidate"
            result = self.synthesize(candidate, "candidate-direct.v")
            self.assertEqual(result.returncode, 0, result.stderr)
            expected_wires = self.report(baseline)["netlists"][0]["wires"]
            for role in ("baseline", "candidate"):
                for kind, stage in (("empty", ""), ("other", "post-implementation")):
                    for scope, metrics in (
                        ("cells", ("generic-cells",)),
                        ("wires", ("generic-wires",)),
                        ("both", ("generic-cells", "generic-wires")),
                    ):
                        with self.subTest(role=role, stage=stage, metrics=metrics):
                            name = f"{role}-{kind}-{scope}"
                            changed = root / f"changed-{name}"
                            shutil.copytree(
                                baseline if role == "baseline" else candidate, changed
                            )
                            document = self.report(changed)
                            for measurement in document["measurements"]:
                                if (
                                    measurement["candidate"] == 0
                                    and measurement["metric"] in metrics
                                ):
                                    measurement["stage"] = stage
                            (changed / "report.json").write_text(json.dumps(document))
                            out = root / f"comparison-{name}"
                            result = self.compare(
                                out,
                                changed if role == "baseline" else baseline,
                                [changed if role == "candidate" else candidate],
                            )
                            if role == "baseline":
                                self.assertEqual(result.returncode, 2, result.stderr)
                                self.assertFalse((out / "report.json").exists())
                            else:
                                self.assertEqual(result.returncode, 1, result.stderr)
                                report = self.report(out)
                                self.assertEqual(report["outcome"], "unverified")
                                self.assertFalse(report["records"][1]["admitted"])
                                self.assertEqual(
                                    report["search_accounting"]["admitted"], 1
                                )
                                self.assertEqual(
                                    [
                                        item["value"]
                                        for item in report["ranked"]
                                        if item["metric"] == "generic-wires"
                                    ],
                                    [expected_wires],
                                )

    def test_missing_failed_or_duplicate_observations_never_rank(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            result = self.synthesize(baseline, "candidate-barrel.v")
            self.assertEqual(result.returncode, 0, result.stderr)
            candidate = root / "candidate"
            result = self.synthesize(candidate, "candidate-direct.v")
            self.assertEqual(result.returncode, 0, result.stderr)
            cases = [
                (stage, fault)
                for stage in ("synthesis", "netlist-simulation", "netlist-equivalence")
                for fault in (
                    "fail", "unavailable", "unsupported", "unverified",
                    "timeout", "storage_limit", "harness_error",
                    "missing", "duplicate", "foreign",
                )
            ]
            cases += [
                ("all", "empty"), ("all", "absent"), ("all", "extra-failure")
            ]
            for role in ("baseline", "candidate"):
                for stage, fault in cases:
                    with self.subTest(role=role, stage=stage, fault=fault):
                        changed = root / f"changed-{role}-{stage}-{fault}"
                        shutil.copytree(
                            baseline if role == "baseline" else candidate, changed
                        )
                        document = self.report(changed)
                        if fault == "empty":
                            document["observations"] = []
                        elif fault == "absent":
                            del document["observations"]
                        elif fault == "extra-failure":
                            document["observations"].append({
                                "candidate": 0,
                                "stage": "interface",
                                "outcome": "unsupported",
                                "detail": "Injected observation admission control.",
                            })
                        elif fault == "missing":
                            document["observations"] = [
                                item for item in document["observations"]
                                if item["stage"] != stage
                            ]
                        else:
                            observation = next(
                                item for item in document["observations"]
                                if item["stage"] == stage
                            )
                            if fault == "duplicate":
                                document["observations"].append(dict(observation))
                            elif fault == "foreign":
                                observation["candidate"] = 1
                            else:
                                observation["outcome"] = fault
                        (changed / "report.json").write_text(json.dumps(document))
                        out = root / f"comparison-{role}-{stage}-{fault}"
                        result = self.compare(
                            out,
                            changed if role == "baseline" else baseline,
                            [changed if role == "candidate" else candidate],
                        )
                        if role == "baseline" or fault == "foreign":
                            self.assertEqual(result.returncode, 2, result.stderr)
                            self.assertFalse((out / "report.json").exists())
                        else:
                            self.assertEqual(result.returncode, 1, result.stderr)
                            report = self.report(out)
                            self.assertEqual(report["outcome"], "unverified")
                            self.assertFalse(report["records"][1]["admitted"])
                            self.assertEqual(
                                [
                                    (row["record"], row["metric"], row["value"])
                                    for row in report["ranked"]
                                ],
                                [(0, "generic-cells", 378), (0, "generic-wires", 325)],
                            )
                            self.assertEqual(report["frontier"], [0])
                            self.assertEqual(report["dominated"], [])
                            self.assertEqual(report["search_accounting"]["admitted"], 1)

    def test_observations_stay_with_their_implementation(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            result = self.synthesize(baseline, "candidate-barrel.v")
            self.assertEqual(result.returncode, 0, result.stderr)
            candidate = root / "candidate"
            result = self.synthesize(candidate, "candidate-direct.v")
            self.assertEqual(result.returncode, 0, result.stderr)
            multiple = root / "multiple"
            result = self.synthesize(
                multiple, "candidate-barrel.v", "candidate-direct.v"
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            for role, admitted, wires, frontier, dominated in (
                (
                    "baseline", [False, True, True],
                    [(1, 319, 0), (2, 319, 0)], [1, 2], [],
                ),
                (
                    "candidate", [True, False, True],
                    [(0, 325, 0), (2, 319, 18461)], [2], [0],
                ),
            ):
                with self.subTest(role=role):
                    changed = root / f"changed-{role}"
                    shutil.copytree(multiple, changed)
                    document = self.report(changed)
                    document["observations"] = [
                        item for item in document["observations"]
                        if not (
                            item["candidate"] == 0
                            and item["stage"] == "netlist-equivalence"
                        )
                    ]
                    (changed / "report.json").write_text(json.dumps(document))
                    out = root / f"comparison-{role}"
                    result = self.compare(
                        out,
                        changed if role == "baseline" else baseline,
                        [changed if role == "candidate" else candidate],
                    )
                    self.assertEqual(result.returncode, 0, result.stderr)
                    report = self.report(out)
                    self.assertEqual(
                        [item["admitted"] for item in report["records"]], admitted
                    )
                    self.assertEqual(
                        [
                            (row["record"], row["value"], row["improvement_ppm"])
                            for row in report["ranked"]
                            if row["metric"] == "generic-wires"
                        ],
                        wires,
                    )
                    self.assertEqual(report["frontier"], frontier)
                    self.assertEqual(report["dominated"], dominated)
                    self.assertEqual(report["search_accounting"]["admitted"], 2)

    def test_duplicate_netlist_identities_refuse_the_bundle(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            candidate = root / "candidate"
            for bundle in (baseline, candidate):
                result = self.synthesize(
                    bundle, "candidate-barrel.v", "candidate-direct.v"
                )
                self.assertEqual(result.returncode, 0, result.stderr)
            for role in ("baseline", "candidate"):
                with self.subTest(role=role):
                    changed = root / f"duplicate-{role}"
                    shutil.copytree(
                        baseline if role == "baseline" else candidate, changed
                    )
                    document = self.report(changed)
                    alternate = dict(document["netlists"][1])
                    shutil.copyfile(
                        changed / "candidate1" / alternate["file"],
                        changed / "candidate0/alternate-netlist.v",
                    )
                    alternate["candidate"] = 0
                    alternate["file"] = "alternate-netlist.v"
                    document["netlists"].append(alternate)
                    (changed / "report.json").write_text(json.dumps(document))
                    out = root / f"comparison-{role}"
                    result = self.compare(
                        out,
                        changed if role == "baseline" else baseline,
                        [changed if role == "candidate" else candidate],
                    )
                    self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
                    self.assertFalse((out / "report.json").exists())

    def test_inconsistent_counts_never_enter_the_ranking(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            result = self.synthesize(baseline, "candidate-barrel.v")
            self.assertEqual(result.returncode, 0, result.stderr)
            candidate = root / "candidate"
            result = self.synthesize(candidate, "candidate-direct.v")
            self.assertEqual(result.returncode, 0, result.stderr)
            baseline_report = self.report(baseline)
            expected_counts = {
                "generic-cells": baseline_report["netlists"][0]["cells"],
                "generic-wires": baseline_report["netlists"][0]["wires"],
            }
            for role in ("baseline", "candidate"):
                for owner in ("netlist", "measurement"):
                    for metric, field in (
                        ("generic-cells", "cells"),
                        ("generic-wires", "wires"),
                    ):
                        with self.subTest(role=role, owner=owner, metric=metric):
                            name = f"{role}-{owner}-{field}"
                            changed = root / f"changed-{name}"
                            shutil.copytree(
                                baseline if role == "baseline" else candidate, changed
                            )
                            document = self.report(changed)
                            if owner == "netlist":
                                document["netlists"][0][field] += 1
                            else:
                                measurement = next(
                                    item
                                    for item in document["measurements"]
                                    if item["candidate"] == 0 and item["metric"] == metric
                                )
                                measurement["value"] += 1
                            (changed / "report.json").write_text(json.dumps(document))
                            out = root / f"comparison-{name}"
                            result = self.compare(
                                out,
                                changed if role == "baseline" else baseline,
                                [changed if role == "candidate" else candidate],
                            )
                            if role == "baseline":
                                self.assertEqual(result.returncode, 2, result.stderr)
                                self.assertFalse((out / "report.json").exists())
                            else:
                                self.assertEqual(result.returncode, 1, result.stderr)
                                report = self.report(out)
                                self.assertEqual(report["outcome"], "unverified")
                                self.assertFalse(report["records"][1]["admitted"])
                                self.assertEqual(
                                    report["search_accounting"]["admitted"], 1
                                )
                                self.assertEqual(
                                    {
                                        metric: [
                                            item["value"]
                                            for item in report["ranked"]
                                            if item["metric"] == metric
                                        ]
                                        for metric in expected_counts
                                    },
                                    {
                                        metric: [value]
                                        for metric, value in expected_counts.items()
                                    },
                                )

    def test_changed_synthesis_identities_never_rank(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            candidate = root / "candidate"
            for bundle, fixture in (
                (baseline, "candidate-barrel.v"),
                (candidate, "candidate-direct.v"),
            ):
                self.assertEqual(self.synthesize(bundle, fixture).returncode, 0)
            for role in ("baseline", "candidate"):
                for provider in ("yosys", "simcells"):
                    with self.subTest(role=role, provider=provider):
                        changed = root / f"changed-{role}-{provider}"
                        shutil.copytree(
                            baseline if role == "baseline" else candidate, changed
                        )
                        document = self.report(changed)
                        digest = document["tools"][provider]["sha256"]
                        document["tools"][provider]["sha256"] = (
                            ("0" if digest[0] != "0" else "1") + digest[1:]
                        )
                        (changed / "report.json").write_text(json.dumps(document))
                        out = root / f"comparison-{role}-{provider}"
                        result = self.compare(
                            out,
                            changed if role == "baseline" else baseline,
                            [changed if role == "candidate" else candidate],
                        )
                        self.assertEqual(result.returncode, 1, result.stderr)
                        report = self.report(out)
                        self.assertEqual(report["outcome"], "unverified")
                        self.assertEqual(report["frontier"], [0])
                        self.assertEqual(
                            {row["record"] for row in report["ranked"]}, {0}
                        )
                        self.assertEqual(
                            report["search_accounting"]["incomparable"], 1
                        )

    def test_invalid_synthesis_identities_refuse_the_bundle(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            candidate = root / "candidate"
            for bundle, fixture in (
                (baseline, "candidate-barrel.v"),
                (candidate, "candidate-direct.v"),
            ):
                self.assertEqual(self.synthesize(bundle, fixture).returncode, 0)
            cases = [("all", "missing")]
            cases += [
                (provider, fault)
                for provider in ("yosys", "simcells")
                for fault in (
                    "missing", "missing-digest", "empty", "short", "nonhex",
                )
            ]
            for role in ("baseline", "candidate"):
                for provider, fault in cases:
                    with self.subTest(role=role, provider=provider, fault=fault):
                        changed = root / f"invalid-{role}-{provider}-{fault}"
                        shutil.copytree(
                            baseline if role == "baseline" else candidate, changed
                        )
                        document = self.report(changed)
                        if provider == "all":
                            del document["tools"]
                        elif fault == "missing":
                            del document["tools"][provider]
                        elif fault == "missing-digest":
                            del document["tools"][provider]["sha256"]
                        else:
                            document["tools"][provider]["sha256"] = {
                                "empty": "", "short": "a" * 63, "nonhex": "z" * 64,
                            }[fault]
                        (changed / "report.json").write_text(json.dumps(document))
                        out = root / f"comparison-{role}-{provider}-{fault}"
                        result = self.compare(
                            out,
                            changed if role == "baseline" else baseline,
                            [changed if role == "candidate" else candidate],
                        )
                        self.assertEqual(result.returncode, 2, result.stderr)
                        self.assertFalse((out / "report.json").exists())
                        self.assertFalse((out / "comparison.json").exists())

    def test_incomplete_contract_key_fields_refuse_the_bundle(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            candidate = root / "candidate"
            for bundle, fixture in (
                (baseline, "candidate-barrel.v"),
                (candidate, "candidate-direct.v"),
            ):
                self.assertEqual(self.synthesize(bundle, fixture).returncode, 0)
            cases = [("all", "empty-contract")]
            cases += [
                (field, fault)
                for field in (
                    "id", "cell_model", "constraints", "implementation_seed",
                    "domain", "ports", "reference",
                )
                for fault in ("missing", "null", "empty", "whitespace", "non-string")
            ]
            for field, fault in cases:
                for roles in (
                    ("baseline",), ("candidate",), ("baseline", "candidate"),
                ):
                    with self.subTest(field=field, fault=fault, roles=roles):
                        name = f"{field}-{fault}-{'-'.join(roles)}"
                        selected = {"baseline": baseline, "candidate": candidate}
                        for role in roles:
                            changed = root / f"{name}-{role}"
                            shutil.copytree(selected[role], changed)
                            document = self.report(changed)
                            contract = document["contract"]
                            if field == "all":
                                contract.clear()
                            elif fault == "missing":
                                del contract[field]
                            else:
                                contract[field] = {
                                    "null": None,
                                    "empty": "",
                                    "whitespace": " \t\r\n\u2003",
                                    "non-string": {"kind": "unspecified"},
                                }[fault]
                            (changed / "report.json").write_text(json.dumps(document))
                            (changed / "contract.json").write_text(json.dumps(contract))
                            selected[role] = changed
                        out = root / f"comparison-{name}"
                        result = self.compare(
                            out, selected["baseline"], [selected["candidate"]]
                        )
                        self.assertEqual(result.returncode, 2, result.stderr)
                        self.assertFalse((out / "report.json").exists())
                        self.assertFalse((out / "comparison.json").exists())

    def test_frozen_contract_matches_bound_request(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for parameters, fixtures in (
                ((), ("candidate-barrel.v", "candidate-direct.v")),
                (("MASK=63",), ("candidate-parameter.v", "candidate-parameter.v")),
            ):
                group = root / ("parameterized" if parameters else "default")
                group.mkdir()
                reference = FIXTURES / "reference.v"
                if parameters:
                    reference = group / "reference.v"
                    reference.write_text(
                        (FIXTURES / "reference.v").read_text().replace(
                            "(input", "#(parameter MASK = 0) (input", 1
                        ).replace("{58'b0, y[5:0]}", "(y & MASK)", 1)
                    )
                baseline = group / "baseline"
                candidate = group / "candidate"
                for bundle, fixture in zip((baseline, candidate), fixtures):
                    self.assertEqual(
                        self.synthesize(
                            bundle, fixture, parameters=parameters, reference=reference
                        ).returncode,
                        0,
                    )
                if parameters:
                    out = group / "valid"
                    accepted = self.compare(out, baseline, [candidate])
                    self.assertEqual(accepted.returncode, 0, accepted.stderr)
                    report = self.report(out)
                    self.assertEqual(report["outcome"], "pass")
                    self.assertEqual(report["frontier"], [0, 1])
                    self.assertEqual(report["dominated"], [])
                    self.assertTrue(
                        all(row["improvement_ppm"] == 0 for row in report["ranked"])
                    )
                cases = [
                    ("id", "changed", "unbound-contract"),
                    ("module", "changed", "other_module"),
                    ("module", "missing", None),
                    ("module", "null", None),
                    ("parameters", "missing", None),
                    ("parameters", "null", None),
                    ("parameters", "scalar", "MASK=63"),
                    ("parameters", "object", {"MASK": 63}),
                    ("parameters", "changed", ["MASK=0"]),
                    ("parameters", "non-string", [63]),
                ]
                if parameters:
                    cases += [
                        ("parameters", "dropped", []),
                        ("parameters", "extra", ["MASK=63", "MASK=63"]),
                    ]
                for field, fault, value in cases:
                    for roles in (
                        ("baseline",), ("candidate",), ("baseline", "candidate"),
                    ):
                        with self.subTest(
                            parameters=parameters, field=field, fault=fault, roles=roles
                        ):
                            name = f"{field}-{fault}-{'-'.join(roles)}"
                            selected = {"baseline": baseline, "candidate": candidate}
                            for role in roles:
                                changed = group / f"{name}-{role}"
                                shutil.copytree(selected[role], changed)
                                document = self.report(changed)
                                if fault == "missing":
                                    del document["contract"][field]
                                else:
                                    document["contract"][field] = value
                                (changed / "report.json").write_text(
                                    json.dumps(document)
                                )
                                (changed / "contract.json").write_text(
                                    json.dumps(document["contract"])
                                )
                                selected[role] = changed
                            out = group / f"comparison-{name}"
                            result = self.compare(
                                out, selected["baseline"], [selected["candidate"]]
                            )
                            self.assertEqual(result.returncode, 2, result.stderr)
                            self.assertFalse((out / "report.json").exists())
                            self.assertFalse((out / "comparison.json").exists())

    def test_changed_contract_declarations_prevent_comparison(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            candidate = root / "candidate"
            for bundle, fixture in (
                (baseline, "candidate-barrel.v"),
                (candidate, "candidate-direct.v"),
            ):
                self.assertEqual(self.synthesize(bundle, fixture).returncode, 0)
            for field, value in (
                ("cell_model", "A characterized library"),
                ("domain", "Only x = 0 input valuations."),
                ("ports", "32-bit x, 64-bit y, 64-bit out"),
                ("reference", "Unsigned logical right shift."),
            ):
                for role in ("baseline", "candidate"):
                    with self.subTest(field=field, role=role):
                        changed = root / f"changed-{field}-{role}"
                        shutil.copytree(
                            baseline if role == "baseline" else candidate, changed
                        )
                        for name in ("contract.json", "report.json"):
                            document = json.loads((changed / name).read_text())
                            contract = (
                                document if name == "contract.json"
                                else document["contract"]
                            )
                            contract[field] = value
                            (changed / name).write_text(json.dumps(document))
                        out = root / f"run-{field}-{role}"
                        result = self.compare(
                            out,
                            changed if role == "baseline" else baseline,
                            [changed if role == "candidate" else candidate],
                        )
                        self.assertEqual(result.returncode, 1, result.stderr)
                        report = self.report(out)
                        self.assertEqual(report["outcome"], "unverified")
                        self.assertEqual(len(report["incomparable"]), 1)
                        self.assertEqual(
                            {row["record"] for row in report["ranked"]}, {0}
                        )

    def test_a_tampered_frozen_contract_blocks_the_bundle(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            self.assertEqual(
                self.synthesize(baseline, "candidate-direct.v").returncode, 0
            )
            document = json.loads((baseline / "contract.json").read_text())
            document["cell_model"] = "A characterized library"
            (baseline / "contract.json").write_text(json.dumps(document))
            result = self.compare(root / "run", baseline, [baseline])
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("frozen contract", result.stderr)

    @unittest.skipUnless(os.name == "posix", "This check needs POSIX symbolic links.")
    def test_external_retained_files_cannot_enter_the_ranking(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            candidate = root / "candidate"
            self.assertEqual(
                self.synthesize(baseline, "candidate-barrel.v").returncode, 0
            )
            self.assertEqual(
                self.synthesize(candidate, "candidate-direct.v").returncode, 0
            )
            for role in ("baseline", "candidate"):
                for kind in (
                    "reference", "candidate", "netlist",
                    "report.json", "request.json", "contract.json",
                ):
                    with self.subTest(role=role, kind=kind):
                        changed = root / f"{role}-{kind}"
                        shutil.copytree(baseline if role == "baseline" else candidate, changed)
                        document = self.report(changed)
                        if kind == "netlist":
                            entry = document["netlists"][0]
                            path = changed / f"candidate{entry['candidate']}" / entry["file"]
                        elif kind.endswith(".json"):
                            path = changed / kind
                        else:
                            entry = document["request"][kind][0]
                            path = changed / "source" / entry["role"] / entry["name"]
                        external = root / f"{changed.name}-external.v"
                        external.write_bytes(path.read_bytes())
                        path.unlink()
                        path.symlink_to(external)
                        out = root / f"run-{role}-{kind}"
                        result = self.compare(
                            out,
                            changed if role == "baseline" else baseline,
                            [changed if role == "candidate" else candidate],
                        )
                        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
                        self.assertFalse((out / "report.json").exists())

    @unittest.skipUnless(os.name == "posix", "This check needs POSIX symbolic links.")
    def test_internal_retained_file_links_preserve_the_ranked_values(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            candidate = root / "candidate"
            self.assertEqual(
                self.synthesize(baseline, "candidate-barrel.v").returncode, 0
            )
            self.assertEqual(
                self.synthesize(candidate, "candidate-direct.v").returncode, 0
            )
            control_out = root / "control"
            control_result = self.compare(control_out, baseline, [candidate])
            self.assertEqual(control_result.returncode, 0, control_result.stderr)
            control = self.report(control_out)
            for bundle in (baseline, candidate):
                document = self.report(bundle)
                paths = [
                    bundle / "source" / item["role"] / item["name"]
                    for item in document["request"]["reference"] + document["request"]["candidate"]
                ]
                paths += [
                    bundle / f"candidate{item['candidate']}" / item["file"]
                    for item in document["netlists"]
                ]
                paths += [
                    bundle / name
                    for name in ("report.json", "request.json", "contract.json")
                ]
                copies = bundle / "copies"
                copies.mkdir()
                for index, path in enumerate(paths):
                    copy = copies / f"{index}.v"
                    copy.write_bytes(path.read_bytes())
                    path.unlink()
                    path.symlink_to(Path(os.path.relpath(copy, path.parent)))
            out = root / "run"
            result = self.compare(out, baseline, [candidate])
            self.assertEqual(result.returncode, 0, result.stderr)
            report = self.report(out)
            self.assertEqual(report["ranked"], control["ranked"])
            self.assertEqual(report["frontier"], control["frontier"])
            self.assertEqual(report["dominated"], control["dominated"])

    def test_a_tampered_netlist_or_request_is_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            self.assertEqual(
                self.synthesize(baseline, "candidate-direct.v").returncode, 0
            )
            netlist = baseline / "candidate0" / "netlist-0.v"
            netlist.write_text(netlist.read_text() + "\n// changed\n")
            result = self.compare(root / "netlist", baseline, [baseline])
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("netlist", result.stderr)
            rebuilt = root / "rebuilt"
            self.assertEqual(
                self.synthesize(rebuilt, "candidate-direct.v").returncode, 0
            )
            report = json.loads((rebuilt / "report.json").read_text())
            report["request"]["module"] = "another_module"
            (rebuilt / "report.json").write_text(json.dumps(report))
            result = self.compare(root / "request", rebuilt, [rebuilt])
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("binding", result.stderr)

    def test_a_separate_request_record_cannot_drift_from_the_report(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            rebuilt = root / "rebuilt"
            self.assertEqual(
                self.synthesize(rebuilt, "candidate-direct.v").returncode, 0
            )
            separate = json.loads((rebuilt / "request.json").read_text())
            separate["parameters"] = ["FOO=1"]
            (rebuilt / "request.json").write_text(json.dumps(separate))
            result = self.compare(root / "drift", rebuilt, [rebuilt])
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("separate request", result.stderr)

    def test_records_without_source_implementations_cannot_rank(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            candidate = root / "candidate"
            for bundle, names in (
                (baseline, ("candidate-barrel.v", "candidate-direct.v")),
                (candidate, ("candidate-direct.v", "candidate-barrel.v")),
            ):
                result = self.synthesize(bundle, *names)
                self.assertEqual(result.returncode, 0, result.stderr)
            control = root / "control"
            result = self.compare(control, baseline, [candidate])
            self.assertEqual(result.returncode, 0, result.stderr)
            report = self.report(control)
            self.assertEqual(
                [(item["role"], item["candidate"]) for item in report["records"]],
                [("baseline", 0), ("baseline", 1), ("candidate", 0), ("candidate", 1)],
            )
            for role, original in (("baseline", baseline), ("candidate", candidate)):
                for missing in (0, 1):
                    for field in ("netlists", "observations", "measurements"):
                        with self.subTest(role=role, missing=missing, field=field):
                            changed = root / f"orphan-{role}-{missing}-{field}"
                            shutil.copytree(original, changed)
                            request = json.loads((changed / "request.json").read_text())
                            request["candidate"] = [
                                item for item in request["candidate"]
                                if item["candidate_index"] != missing
                            ]
                            keys = [
                                "schema", "contract", "module", "parameters",
                                "target", "reference", "candidate",
                            ]
                            payload = {key: request[key] for key in keys}
                            request["binding_sha256"] = hashlib.sha256(
                                json.dumps(
                                    payload, sort_keys=True, separators=(",", ":"),
                                    ensure_ascii=False,
                                ).encode()
                            ).hexdigest()
                            (changed / "request.json").write_text(json.dumps(request))
                            for filename in ("report.json", "synthesis.json"):
                                path = changed / filename
                                document = json.loads(path.read_text())
                                document["request"] = request
                                for other in ("netlists", "observations", "measurements"):
                                    if other != field:
                                        document[other] = [
                                            item for item in document[other]
                                            if item["candidate"] != missing
                                        ]
                                path.write_text(json.dumps(document))
                            out = root / f"compare-{role}-{missing}-{field}"
                            result = self.compare(
                                out,
                                changed if role == "baseline" else baseline,
                                [changed if role == "candidate" else candidate],
                            )
                            self.assertEqual(
                                result.returncode, 2, result.stdout + result.stderr
                            )
                            self.assertFalse((out / "report.json").exists())
                            self.assertFalse((out / "comparison.json").exists())

    def test_source_inventory_roles_cannot_replay_or_rank_in_another_group(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            candidate = root / "candidate"
            equivalence = root / "equivalence"
            self.assertEqual(
                self.synthesize(baseline, "candidate-barrel.v").returncode, 0
            )
            self.assertEqual(
                self.synthesize(candidate, "candidate-direct.v").returncode, 0
            )
            result = subprocess.run(
                [
                    str(LAB), "validate", "rtl-equivalence",
                    "--reference", str(FIXTURES / "reference.v"),
                    "--candidate", str(FIXTURES / "candidate-direct.v"),
                    "--out", str(equivalence), "--min-free-mib", "128",
                ],
                cwd=ROOT, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            for inventory, other in (
                ("reference", "candidate"), ("candidate", "reference")
            ):
                for remove_files in (False, True):
                    changed = {}
                    for role, original in (
                        ("baseline", baseline),
                        ("candidate", candidate),
                        ("equivalence", equivalence),
                    ):
                        selected = root / f"roles-{inventory}-{remove_files}-{role}"
                        shutil.copytree(original, selected)
                        request = json.loads((selected / "request.json").read_text())
                        removed_roles = {item["role"] for item in request[inventory]}
                        request[inventory] = [dict(item) for item in request[other]]
                        keys = [
                            "schema", "contract", "module", "parameters",
                            "reference", "candidate",
                        ]
                        if "target" in request:
                            keys.append("target")
                        payload = {key: request[key] for key in keys}
                        request["binding_sha256"] = hashlib.sha256(
                            json.dumps(
                                payload, sort_keys=True, separators=(",", ":"),
                                ensure_ascii=False,
                            ).encode()
                        ).hexdigest()
                        (selected / "request.json").write_text(json.dumps(request))
                        for filename in ("report.json", "synthesis.json"):
                            path = selected / filename
                            if path.is_file():
                                document = json.loads(path.read_text())
                                document["request"] = request
                                path.write_text(json.dumps(document))
                        if remove_files:
                            for source_role in removed_roles:
                                shutil.rmtree(selected / "source" / source_role)
                        changed[role] = selected
                    for lane, role in (
                        ("rtl-synthesis", "candidate"),
                        ("rtl-equivalence", "equivalence"),
                    ):
                        with self.subTest(
                            inventory=inventory, remove_files=remove_files, lane=lane
                        ):
                            out = root / f"replay-{inventory}-{remove_files}-{lane}"
                            result = subprocess.run(
                                [
                                    str(LAB), "validate", lane,
                                    "--replay", str(changed[role]),
                                    "--out", str(out), "--min-free-mib", "128",
                                ],
                                cwd=ROOT, capture_output=True, text=True, timeout=600,
                            )
                            self.assertEqual(
                                result.returncode, 2, result.stdout + result.stderr
                            )
                            self.assertFalse((out / "report.json").exists())
                    for role in ("baseline", "candidate", "both"):
                        with self.subTest(
                            inventory=inventory, remove_files=remove_files, role=role
                        ):
                            out = root / f"compare-{inventory}-{remove_files}-{role}"
                            result = self.compare(
                                out,
                                baseline if role == "candidate" else changed["baseline"],
                                [candidate if role == "baseline" else changed["candidate"]],
                            )
                            self.assertEqual(
                                result.returncode, 2, result.stdout + result.stderr
                            )
                            self.assertFalse((out / "report.json").exists())
                            self.assertFalse((out / "comparison.json").exists())

    def test_empty_reference_inventories_cannot_replay_or_rank(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            candidate = root / "candidate"
            equivalence = root / "equivalence"
            self.assertEqual(
                self.synthesize(baseline, "candidate-barrel.v").returncode, 0
            )
            self.assertEqual(
                self.synthesize(candidate, "candidate-direct.v").returncode, 0
            )
            result = subprocess.run(
                [
                    str(LAB), "validate", "rtl-equivalence",
                    "--reference", str(FIXTURES / "reference.v"),
                    "--candidate", str(FIXTURES / "candidate-direct.v"),
                    "--out", str(equivalence), "--min-free-mib", "128",
                ],
                cwd=ROOT, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            for remove_files in (False, True):
                changed = {}
                for role, original in (
                    ("baseline", baseline),
                    ("candidate", candidate),
                    ("equivalence", equivalence),
                ):
                    selected = root / f"empty-{remove_files}-{role}"
                    shutil.copytree(original, selected)
                    request = json.loads((selected / "request.json").read_text())
                    request["reference"] = []
                    keys = ["schema", "contract", "module", "parameters", "reference", "candidate"]
                    if "target" in request:
                        keys.append("target")
                    payload = {key: request[key] for key in keys}
                    request["binding_sha256"] = hashlib.sha256(
                        json.dumps(payload, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()
                    ).hexdigest()
                    (selected / "request.json").write_text(json.dumps(request))
                    for name in ("report.json", "synthesis.json"):
                        path = selected / name
                        if path.is_file():
                            document = json.loads(path.read_text())
                            document["request"] = request
                            path.write_text(json.dumps(document))
                    if remove_files:
                        shutil.rmtree(selected / "source/reference")
                    changed[role] = selected
                for lane, role in (
                    ("rtl-synthesis", "candidate"),
                    ("rtl-equivalence", "equivalence"),
                ):
                    with self.subTest(remove_files=remove_files, lane=lane):
                        out = root / f"replay-{remove_files}-{lane}"
                        result = subprocess.run(
                            [
                                str(LAB), "validate", lane,
                                "--replay", str(changed[role]),
                                "--out", str(out), "--min-free-mib", "128",
                            ],
                            cwd=ROOT, capture_output=True, text=True, timeout=600,
                        )
                        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
                        self.assertFalse((out / "report.json").exists())
                for role in ("baseline", "candidate", "both"):
                    with self.subTest(remove_files=remove_files, role=role):
                        out = root / f"compare-{remove_files}-{role}"
                        result = self.compare(
                            out,
                            baseline if role == "candidate" else changed["baseline"],
                            [candidate if role == "baseline" else changed["candidate"]],
                        )
                        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
                        self.assertFalse((out / "report.json").exists())

    def test_unknown_request_schemas_cannot_replay_or_rank(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            candidate = root / "candidate"
            equivalence = root / "equivalence"
            self.assertEqual(
                self.synthesize(baseline, "candidate-barrel.v").returncode, 0
            )
            self.assertEqual(
                self.synthesize(candidate, "candidate-direct.v").returncode, 0
            )
            result = subprocess.run(
                [
                    str(LAB), "validate", "rtl-equivalence",
                    "--reference", str(FIXTURES / "reference.v"),
                    "--candidate", str(FIXTURES / "candidate-direct.v"),
                    "--out", str(equivalence), "--min-free-mib", "128",
                ],
                cwd=ROOT, capture_output=True, text=True, timeout=600,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            control_out = root / "control"
            control_result = self.compare(control_out, baseline, [candidate])
            self.assertEqual(control_result.returncode, 0, control_result.stderr)
            control = self.report(control_out)
            for version in (1, 0, 2, 4294967295):
                changed = {}
                for role, original in (
                    ("baseline", baseline),
                    ("candidate", candidate),
                    ("equivalence", equivalence),
                ):
                    selected = root / f"schema-{version}-{role}"
                    shutil.copytree(original, selected)
                    request = json.loads((selected / "request.json").read_text())
                    request["schema"] = version
                    keys = ["schema", "contract", "module", "parameters", "reference", "candidate"]
                    if "target" in request:
                        keys.append("target")
                    payload = {key: request[key] for key in keys}
                    request["binding_sha256"] = hashlib.sha256(
                        json.dumps(payload, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()
                    ).hexdigest()
                    (selected / "request.json").write_text(json.dumps(request))
                    for name in ("report.json", "synthesis.json"):
                        path = selected / name
                        if path.is_file():
                            document = json.loads(path.read_text())
                            document["request"] = request
                            path.write_text(json.dumps(document))
                    changed[role] = selected
                expected = 0 if version == 1 else 2
                for lane, role in (
                    ("rtl-synthesis", "candidate"),
                    ("rtl-equivalence", "equivalence"),
                ):
                    with self.subTest(version=version, lane=lane):
                        out = root / f"replay-{version}-{lane}"
                        result = subprocess.run(
                            [
                                str(LAB), "validate", lane,
                                "--replay", str(changed[role]),
                                "--out", str(out), "--min-free-mib", "128",
                            ],
                            cwd=ROOT, capture_output=True, text=True, timeout=600,
                        )
                        self.assertEqual(result.returncode, expected, result.stdout + result.stderr)
                        if version == 1:
                            self.assertEqual(self.report(out)["outcome"], "pass")
                        else:
                            self.assertFalse((out / "report.json").exists())
                for role in ("baseline", "candidate"):
                    with self.subTest(version=version, role=role):
                        out = root / f"compare-{version}-{role}"
                        result = self.compare(
                            out,
                            changed[role] if role == "baseline" else baseline,
                            [changed[role] if role == "candidate" else candidate],
                        )
                        self.assertEqual(result.returncode, expected, result.stdout + result.stderr)
                        if version == 1:
                            report = self.report(out)
                            self.assertEqual(report["key_sha256"], control["key_sha256"])
                            self.assertEqual(report["ranked"], control["ranked"])
                        else:
                            self.assertFalse((out / "report.json").exists())

    def test_an_unadmitted_baseline_admits_no_comparison(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            failed = root / "failed"
            self.assertNotEqual(
                self.synthesize(failed, "bad-outside-vectors.v").returncode, 0
            )
            admitted = root / "admitted"
            self.assertEqual(
                self.synthesize(admitted, "candidate-direct.v").returncode, 0
            )
            result = self.compare(root / "run", failed, [admitted])
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("no baseline record", result.stderr)

    def test_the_declared_key_digest_is_enforced(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            baseline = root / "baseline"
            self.assertEqual(
                self.synthesize(baseline, "candidate-direct.v").returncode, 0
            )
            candidate = root / "candidate"
            self.assertEqual(
                self.synthesize(candidate, "candidate-direct.v").returncode, 0
            )
            out = root / "run"
            self.assertEqual(self.compare(out, baseline, [candidate]).returncode, 0)
            digest = self.report(out)["key_sha256"]
            refused = self.compare(
                root / "refused",
                baseline,
                [candidate],
                "--expect-key-sha256",
                "0" * 64,
            )
            self.assertNotEqual(refused.returncode, 0)
            accepted = self.compare(
                root / "accepted",
                baseline,
                [candidate],
                "--expect-key-sha256",
                digest,
            )
            self.assertEqual(accepted.returncode, 0, accepted.stderr)


if __name__ == "__main__":
    unittest.main()
