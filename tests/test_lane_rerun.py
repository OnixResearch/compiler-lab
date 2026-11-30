"""Check which Cargo artifact the pinned lane runner can execute."""

import json
from pathlib import Path
import subprocess
import sys
import unittest

SELECT = Path(__file__).resolve().parents[1] / "nix/lane-cli-path.py"


def artifact(name, kind, path):
    return {"reason": "compiler-artifact", "target": {"name": name, "kind": [kind]}, "executable": path}


def select(*messages):
    return subprocess.run(
        [sys.executable, SELECT], input="".join(json.dumps(m) + "\n" for m in messages),
        text=True, capture_output=True,
    )


class LaneCliTest(unittest.TestCase):
    def test_selects_the_cli_in_the_configured_target(self):
        path = "/external target/native/debug/compiler-lab"
        result = select(
            artifact("compiler-lab", "bin", path),
            artifact("compiler-lab", "example", "/examples/compiler-lab"),
            artifact("helper", "bin", "/bin/helper"),
            {"reason": "build-finished", "success": True},
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.splitlines(), [path])

    def test_missing_or_ambiguous_cli_stops_dispatch(self):
        for paths in ([], ["/first/compiler-lab", "/second/compiler-lab"]):
            with self.subTest(paths=paths):
                result = select(*(artifact("compiler-lab", "bin", p) for p in paths))
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(f"Found {len(paths)}", result.stderr)
                self.assertEqual(result.stdout, "")


if __name__ == "__main__":
    unittest.main()
