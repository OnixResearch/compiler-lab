"""Tests for the raw session normalizer. Does not weaken the checker."""

import unittest

from validation.lattice_branches import check
from validation.lattice_branches import normalize

ROLES = {name: number for name, number in check.ROLES.items()}
VALUES = {name: value for _, _, _, name, value in check.CHOICES.values()}


def message(source, target, label, tag, value=None):
    return dict(source_role=source, destination_role=target, label=label,
                payload_tag=tag, value=value)


def record(branch):
    label, sender, receiver, name, value = check.CHOICES[branch]
    owner = VALUES[name]
    attempts = [
        dict(kind="choice", messages=[message(1, 2, label, 0), message(1, 3, label, 0)]),
        dict(kind="transfer", messages=[message(1, 2, label, 3)]),
        dict(kind="transfer", messages=[message(1, 3, label, 3)]),
        dict(kind="owned-transfer",
             messages=[message(ROLES[sender], ROLES[receiver], 3, owner, owner)]),
    ]
    owners = [
        dict(value=VALUES["x"], payload_tag=VALUES["x"],
             owner=3 if branch == "left" else 2),
        dict(value=VALUES["y"], payload_tag=VALUES["y"],
             owner=2 if branch == "right" else 3),
    ]
    cursors = [dict(role=role, protocol=dict(kind="end")) for role in check.ROLES.values()]
    return dict(status="complete", plan=dict(session=f"synthetic:{branch}"),
                attempts=attempts, owners=owners, cursors=cursors)


class NormalizeTests(unittest.TestCase):
    def test_both_branches_match_the_checker(self):
        for branch in check.CHOICES:
            capture = normalize.normalize(branch, record(branch))
            self.assertEqual(len(capture["events"]), 10)
            result = check.compare_trace(branch, capture)
            self.assertEqual(result["status"], "match")

    def test_owned_transfer_carries_the_fixture_value(self):
        capture = normalize.normalize("right", record("right"))
        transfer = [event for event in capture["events"] if event["id"].startswith("transfer")]
        self.assertEqual({event["ref"] for event in transfer}, {"fixture:y"})
        self.assertEqual({event["value"] for event in transfer}, {"y"})
        self.assertEqual(capture["owners"], {"x": "B", "y": "B"})

    def test_unexpected_attempt_order_is_rejected(self):
        raw = record("left")
        raw["attempts"].reverse()
        with self.assertRaises(ValueError):
            normalize.normalize("left", raw)

    def test_nonterminal_cursor_is_rejected(self):
        raw = record("left")
        raw["cursors"][0]["protocol"] = dict(kind="end")
        raw["cursors"][1]["protocol"] = dict(kind="send")
        with self.assertRaises(ValueError):
            normalize.normalize("left", raw)


if __name__ == "__main__":
    unittest.main()
