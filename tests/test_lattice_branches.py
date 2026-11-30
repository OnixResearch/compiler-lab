import hashlib
import json
from pathlib import Path
import tempfile
import unittest

from validation.lattice_branches import check


def capture(branch):
    # Synthetic comparison input. This does not represent a Lattice session.
    label, source, target, value, tag = check.CHOICES[branch]
    events = []
    for key, sender, receiver, message_label, payload_tag, ref, owned in (
        ("choose-B", "A", "B", label, 0, None, None),
        ("choose-C", "A", "C", label, 0, None, None),
        ("notify-B", "A", "B", label, 3, f"choice:{branch}", None),
        ("notify-C", "A", "C", label, 3, f"choice:{branch}", None),
        ("transfer", source, target, 3, tag, f"fixture:{value}", value),
    ):
        for kind in ("send", "receive"):
            events.append(dict(id=f"{key}:{kind}", source=sender, target=receiver,
                               label=message_label, tag=payload_tag, ref=ref, value=owned))
    return dict(status="complete", session=f"synthetic:{branch}", events=events,
                owners={"x": "C", "y": "C"} if branch == "left" else {"x": "B", "y": "B"},
                cursors={"A": "end", "B": "end", "C": "end"})


class TraceTests(unittest.TestCase):
    def test_both_branches_and_independent_choice_order(self):
        for branch in ("left", "right"):
            trace = capture(branch)
            self.assertEqual(check.compare_trace(branch, trace)["status"], "match")
            trace["events"][:4] = [trace["events"][i] for i in (2, 0, 3, 1)]
            self.assertEqual(check.compare_trace(branch, trace)["status"], "match")

    def test_dropped_receive_and_incomplete_capture_are_distinct(self):
        trace = capture("right")
        trace["events"].pop()
        result = check.compare_trace("right", trace)
        self.assertEqual(result, dict(status="missing_event", obligation="transfer:receive",
                                      prefix=trace["events"]))
        for status in ("timeout", "incomplete"):
            trace["status"] = status
            self.assertEqual(check.compare_trace("right", trace)["status"], status)

    def test_mislabeled_receive_and_wrong_direction(self):
        for field, value in (("label", 2), ("source", "C"), ("ref", "fixture:y")):
            trace = capture("left")
            trace["events"][-1][field] = value
            result = check.compare_trace("left", trace)
            self.assertEqual(result["status"], "envelope_mismatch")
            self.assertEqual(result["obligation"], "transfer:receive")
            self.assertEqual(result["prefix"], trace["events"][:-1])
        trace = capture("left")
        trace["events"][1]["label"] = 2
        result = check.compare_trace("left", trace)
        self.assertEqual(result["status"], "envelope_mismatch")
        self.assertEqual(result["obligation"], "choose-B:receive")

    def test_order_duplicates_and_ownership(self):
        trace = capture("left")
        trace["events"][-2:] = trace["events"][-2:][::-1]
        self.assertEqual(check.compare_trace("left", trace)["status"], "out_of_order")
        trace = capture("left")
        trace["events"].append(trace["events"][-1])
        self.assertEqual(check.compare_trace("left", trace)["status"], "unexpected_event")
        trace = capture("left")
        trace["owners"]["x"] = "B"
        self.assertEqual(check.compare_trace("left", trace)["status"], "terminal_mismatch")


class InputTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.directory = Path(tmp.name)
        self.manifest = dict(schema=1, profile=dict(check.PROFILE), sha256={},
                             contract_sha256=check.contract_sha256())
        for name in check.FILES:
            self.artifact(name + ".packed", b"synthetic opaque input")
        self.artifact("global.json", dict(
            roles=[dict(id=n, kind={"kind": "native"}, span={"start": 0, "end": 0})
                   for n in (1, 2, 3)],
            values=[dict(id=n, initial_owner=n + 1, payload_tag=n) for n in (1, 2)],
            protocol=check.global_protocol(),
        ))
        for role, n in check.ROLES.items():
            self.artifact(f"local-{role}.json", dict(role=n, role_kind={"kind": "native"},
                                                     protocol=check.local_protocol(role)))
        self.binding = self.write("manifest.json", self.manifest)

    def write(self, name, value):
        raw = value if isinstance(value, bytes) else json.dumps(value).encode()
        (self.directory / name).write_bytes(raw)
        return hashlib.sha256(raw).hexdigest()

    def artifact(self, name, value):
        self.manifest["sha256"][name] = self.write(name, value)

    def receipt(self, intake, sessions):
        self.write("runtime.json", dict(schema=1, profile=check.PROFILE, limits=check.LIMITS,
                                        manifest_sha256=self.binding, driver_sha256="0" * 64,
                                        intake=intake, sessions=sessions))
        return check.inspect(self.directory)

    def test_model_match_is_not_intake_or_executor_evidence(self):
        result = check.inspect(self.directory)
        self.assertEqual(result["model"]["status"], "snapshot_match")
        self.assertEqual(result["intake"]["status"], "not_observed")
        self.assertEqual(result["executor"]["status"], "not_observed")

    def test_missing_local_and_corrupt_packed_input(self):
        self.write("global.packed", b"corrupt")
        self.assertEqual(check.inspect(self.directory)["model"],
                         dict(status="corrupt_input", artifact="global.packed"))
        self.write("global.packed", b"synthetic opaque input")
        (self.directory / "local-B.json").unlink()
        self.assertEqual(check.inspect(self.directory)["model"],
                         dict(status="missing_input", artifact="local-B.json"))

    def test_local_mismatch_with_fresh_digests(self):
        path = self.directory / "local-C.json"
        local = json.loads(path.read_text())
        local["protocol"]["branches"][0]["body"]["next"] = {"kind": "end"}
        self.artifact(path.name, local)
        self.write("manifest.json", self.manifest)
        self.assertEqual(check.inspect(self.directory)["model"],
                         dict(status="local_mismatch", artifact="local-C.json"))

    def test_wrong_cohort_is_not_a_semantic_counterexample(self):
        self.manifest["profile"]["source_schema"] = "choregraph.role-choreography.v2"
        self.write("manifest.json", self.manifest)
        result = check.inspect(self.directory)
        self.assertEqual(result["model"]["status"], "incompatible_profile")
        self.assertEqual(result["intake"]["status"], "not_observed")

    def test_refused_and_unverified_complete_receipts(self):
        result = self.receipt("refused", {})
        self.assertEqual(result["intake"], dict(status="unverified", reported="refused"))
        self.assertEqual(result["executor"]["status"], "not_observed")
        result = self.receipt("accepted", {b: capture(b) for b in ("left", "right")})
        self.assertEqual(result["executor"]["status"], "unverified")
        self.assertEqual({b: r["status"] for b, r in result["executor"]["branches"].items()},
                         dict(left="match", right="match"))

    def test_one_session_and_stale_receipt_binding(self):
        result = self.receipt("accepted", {"left": capture("left")})
        self.assertEqual(result["executor"]["branches"]["right"]["status"], "missing_session")
        self.binding = "1" * 64
        self.assertEqual(self.receipt("accepted", {})["intake"]["status"], "invalid_receipt")

    def test_json_byte_bound_and_duplicate_keys(self):
        for raw in (b" " * (check.LIMITS["file_bytes"] + 1), b'{"schema":1,"schema":1}'):
            self.write("runtime.json", raw)
            self.assertEqual(check.inspect(self.directory)["intake"]["status"], "corrupt_input")


if __name__ == "__main__":
    unittest.main()
