#!/usr/bin/env python3
"""Local integration tests. Require Python 3.11+, a native cc, and Git."""

import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import textwrap
import unittest


BISECT = Path(__file__).with_name("bisect-compiler-regressions.py").resolve()
PROGRAM = """\
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>
#ifndef SHIFT
#define SHIFT 0
#endif
int main(int argc, char **argv) {
    int input;
    if (argc != 2 || scanf("%d", &input) != 1) return 2;
#ifdef WAIT
    for (;;) pause();
#endif
    int addend = atoi(argv[1]);
    printf("%d %d\\n", input + addend + SHIFT, -addend);
#ifdef FAIL
    return 3;
#endif
    return 0;
}
"""


def pinned(path):
    with path.open("rb") as stream:
        sha256 = hashlib.file_digest(stream, "sha256").hexdigest()
    return {"path": str(path), "sha256": sha256}


class BisectTest(unittest.TestCase):
    def setUp(self):
        self.cc = shutil.which("cc")
        if not self.cc:
            self.skipTest("requires a local C compiler")
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        source = self.root / "case.c"
        source.write_text(PROGRAM, encoding="ascii")
        stdin = self.root / "input"
        stdin.write_bytes(b"10\n")
        self.path = os.pathsep.join(dict.fromkeys((str(Path(self.cc).parent), "/usr/bin", "/bin")))
        self.target = subprocess.check_output([self.cc, "-O1", "-dumpmachine"], text=True).strip()
        self.data = {"schema": 1, "family": "local C fixture", "phase": "runtime-stdout",
                     "target": self.target, "target_flags": [], "compile_flags": ["-O1"],
                     "run_args": ["3"], "source": pinned(source), "stdin": pinned(stdin),
                     "reference": pinned(Path(self.cc)), "path": self.path,
                     "expected_stdout": "13 -3\n", "bad_stdout": "14 -3\n", "order": "release",
                     "limits": {"repetitions": 2, "trials": 30, "seconds": 60, "build_seconds": 10,
                                "compile_seconds": 10, "run_seconds": 2, "output_bytes": 8192}}

    def driver(self, name, behavior):
        # This driver compiles the C witness with a controlled change to one integer.
        path = self.root / name
        path.write_text(f"#!{sys.executable}\n" + textwrap.dedent(f"""\
            import os
            from pathlib import Path
            import sys

            args = sys.argv[1:]
            behavior = {behavior!r}
            cc = {self.cc!r}
            if args == ["--version"]:
                print({name!r})
                sys.exit(0)
            if "-dumpmachine" in args:
                if behavior == "target":
                    print("different-target")
                    sys.exit(0)
                os.execv(cc, [cc, *args])
            assert args == ["-O1", "./case.c", "-o", "test"], args
            assert not Path("test").exists()
            if behavior == "incompatible":
                sys.exit("fixture rejects -O1 during compilation")
            if behavior == "alternate":
                marker = Path({str(self.root / (name + '.marker'))!r})
                behavior = 1 if marker.exists() else 0
                marker.touch()
            options = {{"timeout": ["-DWAIT"], "runtime_failure": ["-DFAIL", "-DSHIFT=1"]}}
            flags = options.get(behavior, [f"-DSHIFT={{behavior}}"])
            os.execv(cc, [cc, *flags, *args])
            """), encoding="utf-8")
        path.chmod(0o755)
        return {"id": name, "executable": pinned(path)}

    def search(self, entries, status, exit_code=1):
        self.data["entries"] = entries
        manifest = self.root / "manifest.json"
        manifest.write_text(json.dumps(self.data), encoding="utf-8")
        result = subprocess.run([sys.executable, str(BISECT), "--trust-local-test", str(manifest)],
                                text=True, capture_output=True, timeout=90, check=False)
        self.assertEqual(result.returncode, exit_code, result.stderr or result.stdout)
        report = json.loads(result.stdout)
        self.assertEqual(report["status"], status)
        return report

    def test_verified_transition(self):
        entries = [self.driver(f"v{i}", shift) for i, shift in enumerate([0, 0, 0, 1, 1])]
        report = self.search(entries, "transition", 0)
        self.assertEqual(report["bounds"], {"last_good": "v2", "first_bad": "v3"})
        self.assertEqual(report["monotonicity"], "verified on supplied order")
        self.assertEqual(report["trials_used"], 12)
        directories = set()
        for record in [report["reference"], *report["entries"]]:
            for trial in record["trials"]:
                run = trial["steps"][-1]
                self.assertEqual(run["phase"], "run")
                self.assertEqual(run["stdout"], self.data["expected_stdout" if record["status"] == "good"
                                                           else "bad_stdout"])
                directories.add(run["cwd"])
                self.assertFalse(Path(run["cwd"]).exists())
        self.assertEqual(len(directories), 12)
        self.assertEqual(report["entries"][0]["trials"][0]["compiler"]["sha256"],
                         entries[0]["executable"]["sha256"])

    def test_incompatible_timeout_and_unavailable_keep_the_interval(self):
        entries = [self.driver("good", 0), self.driver("flag", "incompatible"),
                   self.driver("timeout", "timeout"), self.driver("target", "target"),
                   self.driver("missing", 1), self.driver("bad", 1)]
        Path(entries[-2]["executable"]["path"]).unlink()
        self.data["limits"]["run_seconds"] = 0.5
        report = self.search(entries, "interval")
        self.assertEqual(report["bounds"], {"last_good": "good", "first_bad": "bad"})
        self.assertEqual([(e["id"], e["status"]) for e in report["unclassified_between_bounds"]],
                         [("flag", "incompatible"), ("timeout", "timeout"),
                          ("target", "incompatible"), ("missing", "unavailable")])
        rejected = report["entries"][1]["trials"][0]["steps"][-1]
        self.assertEqual(rejected["phase"], "compile")
        self.assertIn("rejects -O1", rejected["stderr"])
        self.assertEqual(report["entries"][2]["trials"][0]["steps"][-1]["phase"], "run")

    def test_unstable_midpoint(self):
        report = self.search([self.driver("good", 0), self.driver("alternate", "alternate"),
                              self.driver("bad", 1)], "interval")
        midpoint = report["entries"][1]
        self.assertEqual(midpoint["status"], "unstable")
        self.assertEqual([t["status"] for t in midpoint["trials"]], ["good", "bad"])

    def test_exhausted_budget_does_not_start_a_partial_sample(self):
        self.data["limits"]["trials"] = 7
        report = self.search([self.driver("good", 0), self.driver("middle", 0),
                              self.driver("bad", 1)], "interval")
        self.assertEqual(report["trials_used"], 6)
        self.assertEqual(report["unclassified_between_bounds"], [
            {"id": "middle", "status": "skipped", "reason": "trial or wall-time limit"}])

    def test_audit_finds_nonmonotonic_evidence_after_narrowing(self):
        entries = [self.driver(f"v{i}", shift) for i, shift in enumerate([0, 1, 0, 1, 1])]
        report = self.search(entries, "nonmonotonic")
        self.assertIsNone(report["bounds"])
        self.assertEqual(report["contradiction"], {"earlier_bad": "v1", "later_good": "v2"})

    def test_invalid_endpoints_do_not_search(self):
        middle = self.driver("interior", 0)
        for start, end, start_status, end_status in [
            (1, 0, "bad", "good"), (0, 0, "good", "good"),
            (0, "incompatible", "good", "incompatible"),
            (0, "runtime_failure", "good", "runtime_failure"),
            (0, 2, "good", "predicate_mismatch"),
        ]:
            with self.subTest(start=start, end=end):
                report = self.search([self.driver("start", start), middle,
                                      self.driver("end", end)], "invalid_bracket")
                self.assertEqual([e["status"] for e in report["entries"]],
                                 [start_status, "skipped", end_status])
                self.assertIsNone(report["bounds"])

    def test_reference_identity_mismatch_prevents_endpoint_trials(self):
        self.data["reference"]["sha256"] = "0" * 64
        report = self.search([self.driver("good", 0), self.driver("bad", 1)], "invalid_reference")
        self.assertEqual(report["reference"]["status"], "identity_mismatch")
        self.assertEqual([e["status"] for e in report["entries"]], ["skipped", "skipped"])

    def test_local_commit_build_and_invalid_ancestry(self):
        git = shutil.which("git", path=self.path)
        if not git:
            self.skipTest("requires local Git")
        repo = self.root / "repo"
        repo.mkdir()
        env = {"PATH": self.path, "HOME": str(self.root), "LC_ALL": "C",
               "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull,
               "GIT_AUTHOR_DATE": "2000-01-01T00:00:00+00:00",
               "GIT_COMMITTER_DATE": "2000-01-01T00:00:00+00:00"}

        def local_git(*args):
            return subprocess.run([git, "-C", str(repo), "-c", "user.name=Fixture",
                                   "-c", "user.email=fixture@localhost", *args],
                                  check=True, env=env, text=True, capture_output=True).stdout.strip()

        local_git("init", "-q")
        (repo / "driver.c").write_text(textwrap.dedent(f"""\
            #include <stdio.h>
            #include <string.h>
            #include <unistd.h>
            #include "revision.h"
            int main(int argc, char **argv) {{
                if (argc == 2 && !strcmp(argv[1], "--version")) {{
                    puts("local commit driver " SHIFT);
                    return 0;
                }}
                if (argc == 3 && !strcmp(argv[2], "-dumpmachine")) {{
                    puts({json.dumps(self.target)});
                    return 0;
                }}
                char *args[argc + 2];
                args[0] = {json.dumps(self.cc)};
                args[1] = "-DSHIFT=" SHIFT;
                for (int i = 1; i <= argc; i++) args[i + 1] = argv[i];
                execv(args[0], args);
                return 127;
            }}
            """), encoding="ascii")
        entries = []
        for index, shift in enumerate([0, 0, 1]):
            (repo / "revision.h").write_text(f'#define SHIFT "{shift}"\n/* {index} */\n', encoding="ascii")
            local_git("add", "driver.c", "revision.h")
            local_git("commit", "-qm", f"fixture {index}")
            entries.append({"id": local_git("rev-parse", "HEAD")})
        (repo / "driver.c").write_text("not a valid C program\n", encoding="ascii")
        self.data.update(order="commit", build={"repository": str(repo), "driver": pinned(Path(self.cc)),
                                               "inputs": ["driver.c", "revision.h"], "flags": [],
                                               "units": ["driver.c"]})
        report = self.search(entries, "transition", 0)
        self.assertEqual(report["bounds"], {"last_good": entries[1]["id"], "first_bad": entries[2]["id"]})
        self.assertEqual(report["ancestry"]["commits"][2]["parents"], [entries[1]["id"]])
        trial = report["entries"][1]["trials"][0]
        self.assertEqual(trial["version"], "local commit driver 0\n")
        self.assertEqual(trial["bootstrap"]["sha256"], self.data["build"]["driver"]["sha256"])
        self.assertEqual([i["path"] for i in trial["build_inputs"]], ["driver.c", "revision.h"])
        self.assertEqual(len(trial["compiler"]["sha256"]), 64)
        for invalid in ([entries[0], entries[-1]], list(reversed(entries))):
            with self.subTest(order=invalid):
                report = self.search(invalid, "invalid_ancestry", 2)
                self.assertEqual(report["trials_used"], 0)
                self.assertIn("not a direct parent", report["reason"])


if __name__ == "__main__":
    unittest.main()
