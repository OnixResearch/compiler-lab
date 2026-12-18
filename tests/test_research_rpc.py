"""Check the live Unix research endpoint against CLI evidence."""

import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "examples"))
from research_rpc import FRAME_BYTES, ResearchClient, RpcError, decode_case, decode_word, encode_case

BINARY = Path(os.environ.get("COMPILER_LAB_BIN", ROOT / "target/debug/compiler-lab")).resolve()
WORD = 2**64 - 1
CASE = {"schema": 1, "seed": WORD, "inputs": [[WORD, 0], [2**53 + 1, 0]], "steps": []}


def wait_for(check, seconds=8):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        value = check()
        if value:
            return value
        time.sleep(0.025)
    raise AssertionError("fixture did not reach the expected state")


class WordEncodingTests(unittest.TestCase):
    def test_all_case_word_positions_round_trip(self):
        case = dict(CASE, buffers={"input": [WORD], "output_len": 1}, steps=[
            {"kind": "branch", "immediate": WORD, "pivot": WORD, "mask": WORD},
            {"kind": "switch", "cases": [[WORD, "xor", WORD]], "default": ["add", WORD]},
        ])
        wire = encode_case(case)
        self.assertEqual(wire["buffers"]["input"], [str(WORD)])
        self.assertEqual(wire["steps"][0]["mask"], str(WORD))
        self.assertEqual(wire["steps"][1]["cases"], [[str(WORD), "xor", str(WORD)]])
        self.assertEqual(wire["steps"][1]["default"], ["add", str(WORD)])
        self.assertEqual(decode_case(wire), case)
        for invalid in [WORD, str(WORD + 1), "-1", "+1", "01", "1e0", "١"]:
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                decode_word(invalid)


def running(pid):
    state = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)], capture_output=True,
                           text=True, check=False).stdout.strip()
    return bool(state) and not state.startswith("Z")


@unittest.skipUnless(hasattr(socket, "AF_UNIX"), "Unix sockets required")
class ResearchEndpointTests(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory(prefix="clrpc-", dir="/tmp")
        self.addCleanup(self.scratch.cleanup)
        self.root = Path(self.scratch.name)
        self.socket = self.root / "rpc.sock"
        self.evidence = self.root / "evidence"
        self.tools = self.root / "tools"
        self.tools.mkdir()
        self.marker = self.root / "pids"
        self.env = dict(os.environ, PATH=str(self.tools), RPC_TEST_PIDS=str(self.marker))
        # A fixed tool identity with a slow child. No peer supplies an executable path.
        cc = self.tools / "cc"
        cc.write_text('#!/bin/sh\n/bin/sleep 60 &\nprintf "%s %s\\n" "$$" "$!" > "$RPC_TEST_PIDS"\nwait\n')
        cc.chmod(0o700)
        self.server = subprocess.Popen([BINARY, "serve-local-research", "--socket", self.socket,
                                        "--session-root", self.evidence], env=self.env,
                                       stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        self.addCleanup(self.stop_server)

        def ready():
            if self.server.poll() is not None:
                self.fail(self.server.stderr.read().decode(errors="replace"))
            return self.socket.exists()

        wait_for(ready)

    def stop_server(self):
        if self.server.poll() is None:
            self.server.terminate()
            try:
                self.server.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.server.kill()
                self.server.wait(timeout=3)
        self.server.stderr.close()

    def client(self):
        peer = ResearchClient(self.socket)
        self.addCleanup(peer.close)
        return peer

    def cli(self, *args, exit_code=0):
        result = subprocess.run([BINARY, *args], capture_output=True, text=True,
                                env=self.env, check=False, timeout=35)
        self.assertEqual(result.returncode, exit_code, result.stdout + result.stderr)

    def bundle(self, name, case, **config):
        bundle = self.root / name
        bundle.mkdir()
        (bundle / "case.json").write_text(json.dumps(case))
        (bundle / "config.json").write_text(json.dumps({
            "schema": 1, "lane": "clif", "daemons": [], "toolchain": "1.99.0",
            "timeout_ms": 10_000, **config,
        }))
        return bundle

    def equal_report(self, reply, path):
        cli = json.loads((path / "report.json").read_text())
        self.assertEqual(reply["outcome"], cli["outcome"])
        self.assertEqual([decode_word(word) for word in reply["expected"]], cli["expected"])
        fields = ("backend", "phase", "outcome", "values")
        obs = []
        for item in reply["observations"]:
            decoded = dict(item)
            if item["values"] is not None:
                decoded["values"] = list(map(decode_word, item["values"]))
            obs.append(decoded)
        self.assertEqual(obs, [{key: item[key] for key in fields} for item in cli["observations"]])

    def assert_error(self, kind, method, *args, **params):
        with self.assertRaises(RpcError) as failure:
            method(*args, **params)
        self.assertEqual(failure.exception.kind, kind)
        return failure.exception

    def test_generate_compare_and_replay_match_cli(self):
        peer = self.client()
        self.assertEqual(peer.hello()["word_encoding"], "u64-decimal-string")
        cli_bundle = self.root / "generated"
        self.cli("generate", "--seed", str(WORD), "--size", "7", "--out", cli_bundle)
        generated = peer.generate(seed=WORD, size=7)
        self.assertEqual(generated["outcome"], "generated")
        self.assertEqual(decode_case(generated["case"]), json.loads((cli_bundle / "case.json").read_text()))
        generated_replay = self.root / "generated-replay"
        self.cli("replay", cli_bundle, "--out", generated_replay)
        self.equal_report(peer.replay(generated["evidence_handle"]), generated_replay)
        self.equal_report(peer.compare(generated["case"]), generated_replay)

        cli_max = self.root / "max-replay"
        self.cli("replay", self.bundle("max-case", CASE), "--out", cli_max)
        compared = peer.compare(CASE)
        self.assertEqual(compared["outcome"], "pass")
        self.assertEqual(compared["expected"], [str(WORD), str(2**53 + 1)])
        self.assertEqual(compared["case"]["inputs"][0][0], str(WORD))
        self.assertEqual(compared["target"], {"lane": "clif", "compiler": "cranelift"})
        self.equal_report(compared, cli_max)
        self.equal_report(peer.replay(compared["evidence_handle"]), cli_max)

    def test_missing_compiler_uses_cli_outcome(self):
        peer = self.client()
        cli_out = self.root / "missing"
        self.cli("replay", self.bundle("c-case", CASE, lane="c", c_compiler="clang"),
                 "--out", cli_out, exit_code=1)
        reply = peer.compare(CASE, lane="c", compiler="clang")
        self.assertEqual(reply["outcome"], "unavailable")
        self.assertEqual(reply["target"], {"lane": "c", "compiler": "clang"})
        self.equal_report(reply, cli_out)
        self.equal_report(peer.replay(reply["evidence_handle"]), cli_out)

    def test_handles_and_cancellation_are_session_owned(self):
        first = self.client()
        second = self.client()
        retained = first.generate(seed=WORD)["evidence_handle"]
        self.assertRegex(retained, r"^[0-9a-f]{32}$")
        self.assert_error("unknown_evidence_handle", second.replay, retained)
        self.assert_error("unknown_evidence_handle", first.replay, "../../private/config.json")
        request = first.submit_compare(CASE, lane="c", compiler="cc", timeout_ms=30_000)
        pids = self.worker_pids()
        self.assert_error("request_not_active", second.cancel, request)
        other = second.generate(seed=2)["evidence_handle"]
        self.assertTrue(all(map(running, pids)))
        self.assertEqual(first.cancel(request)["outcome"], "cancellation_requested")
        self.assertEqual(first.wait(request), {
            "outcome": "cancelled", "incomplete": True, "evidence_handle": None,
        })
        wait_for(lambda: not any(map(running, pids)))
        self.assert_error("request_not_active", first.cancel, request)
        self.assertEqual(first.replay(retained)["outcome"], "pass")
        self.assertEqual(second.replay(other)["outcome"], "pass")

    def test_request_deadline_stops_owned_work(self):
        peer = self.client()
        request = peer.submit_compare(CASE, lane="c", compiler="cc", timeout_ms=1000)
        pids = self.worker_pids()
        self.assertEqual(peer.wait(request), {
            "outcome": "timeout", "incomplete": True, "evidence_handle": None,
        })
        wait_for(lambda: not any(map(running, pids)))
        self.assertEqual(peer.generate()["outcome"], "generated")

    def worker_pids(self):
        def read_pids():
            if self.marker.exists():
                pids = list(map(int, self.marker.read_text().split()))
                if len(pids) == 2:
                    return pids
        return wait_for(read_pids)

    def test_disconnect_stops_owned_work_and_releases_evidence(self):
        peer = self.client()
        retained = peer.generate()["evidence_handle"]
        peer.submit_compare(CASE, lane="c", compiler="cc", timeout_ms=30_000)
        pids = self.worker_pids()
        peer.close()
        wait_for(lambda: not any(map(running, pids)))
        wait_for(lambda: not list(self.evidence.iterdir()))
        replacement = self.client()
        self.assert_error("unknown_evidence_handle", replacement.replay, retained)
        self.assertEqual(replacement.hello()["limits"]["active_requests"], 1)
        self.assert_error("disconnected", peer.hello)

    def test_invalid_frames_and_methods_do_not_start_work(self):
        peer = self.client()
        self.assert_error("unknown_method", peer.call, "run")
        self.assert_error("unknown_method", peer.call, "score")
        self.assert_error("invalid_params", peer.call, "compare", case=encode_case(CASE),
                          lane="c", compiler="cc", command="/bin/sh")
        self.assert_error("unsupported_target", peer.compare, CASE, lane="c", compiler="/bin/sh")
        self.assert_error("invalid_params", peer.call, "compare", case=CASE, lane="c", compiler="cc")
        self.assert_error("invalid_params", peer.compare, dict(CASE, contract={}), lane="c", compiler="cc")
        self.assertFalse(self.marker.exists())
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as raw:
            raw.settimeout(5)
            raw.connect(str(self.socket))
            raw.sendall(b'{"jsonrpc":"2.0","schema_version":999,"id":1,"method":"compare","params":{}}\n')
            with raw.makefile("rb") as stream:
                error = json.loads(stream.readline())
                self.assertEqual(error["id"], 1)
                self.assertEqual(error["error"]["data"]["kind"], "unsupported_version")
                raw.sendall(b"{")
                raw.shutdown(socket.SHUT_WR)
                self.assertEqual(json.loads(stream.readline())["error"]["data"]["kind"], "truncated_frame")
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as raw:
            raw.settimeout(5)
            raw.connect(str(self.socket))
            raw.sendall(b" " * (FRAME_BYTES + 1))
            with raw.makefile("rb") as stream:
                self.assertEqual(json.loads(stream.readline())["error"]["data"]["kind"], "frame_too_large")
        self.assertFalse(self.marker.exists())


if __name__ == "__main__":
    unittest.main()
