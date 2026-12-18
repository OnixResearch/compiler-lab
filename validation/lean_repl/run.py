#!/usr/bin/env python3
"""Drive the pinned Lean REPL over one frozen theorem.

The adapter uses command and tactic modes, keeps proof-state identities, tests
two branches from one state, pickles a state, and cold-checks the materialized
source. The accepted theorem is not inferred from a REPL status string.
"""

import argparse
import hashlib
import json
import os
import queue
import shutil
import subprocess
import sys
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
LANE = Path(__file__).resolve().parent


def sha256(bytes_value):
    return hashlib.sha256(bytes_value).hexdigest()


def write_json(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2) + "\n")


def fail(out, detail, **extra):
    receipt = {"schema": 1, "issue": 218, "outcome": "fail", "detail": detail}
    receipt.update(extra)
    write_json(out, receipt)
    print(json.dumps({"outcome": "fail", "detail": detail}))
    return 1


def run_lean(lean, source, timeout_ms):
    started = time.monotonic()
    try:
        completed = subprocess.run(
            [str(lean), str(source)],
            capture_output=True,
            text=True,
            timeout=timeout_ms / 1000,
        )
    except subprocess.TimeoutExpired:
        return {
            "outcome": "timeout",
            "elapsed_ms": round((time.monotonic() - started) * 1000),
            "stdout": "",
            "stderr": "The Lean process exceeded its wall budget",
            "axioms": [],
        }
    elapsed_ms = round((time.monotonic() - started) * 1000)
    stdout = completed.stdout
    stderr = completed.stderr
    axioms = []
    if "depends on axioms:" in stdout:
        tail = stdout.split("depends on axioms:", 1)[1].strip()
        axioms = [item.strip(" []") for item in tail.split(",")]
    if "error" in stdout or "error" in stderr:
        outcome = "fail"
    elif "sorryAx" in axioms:
        outcome = "sorry"
    elif axioms:
        outcome = "axioms"
    elif "does not depend on any axioms" in stdout:
        outcome = "pass"
    else:
        outcome = "unverified"
    return {
        "outcome": outcome,
        "elapsed_ms": elapsed_ms,
        "stdout": stdout[-4000:],
        "stderr": stderr[-4000:],
        "axioms": axioms,
    }


def materialize(template, steps, proof_override=None):
    proof = proof_override if proof_override is not None else "\n".join(f"  {step}" for step in steps)
    source = template.replace("{{PROOF}}", proof)
    if source.count("theorem ") != 1:
        raise ValueError("The materialized source does not hold exactly one theorem")
    return source


def load_proposal(path):
    proposal = json.loads(path.read_text())
    if proposal.get("schema") != 1:
        raise ValueError("The proposal schema is not 1")
    steps = proposal.get("steps")
    if not isinstance(steps, list) or not steps:
        raise ValueError("The proposal holds no steps")
    if not all(isinstance(step, str) and step.strip() for step in steps):
        raise ValueError("A proposal step is not a nonempty string")
    return proposal


class Repl:
    def __init__(self, binary, timeout_ms, environment=None):
        self.timeout_ms = timeout_ms
        self.process = subprocess.Popen(
            [str(binary)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            bufsize=1,
            env=environment,
        )
        self.lines = queue.Queue()

        def reader():
            for line in self.process.stdout:
                self.lines.put(line)
            self.lines.put(None)

        threading.Thread(target=reader, daemon=True).start()

    def request(self, value):
        try:
            self.process.stdin.write(json.dumps(value) + "\n\n")
            self.process.stdin.flush()
        except (BrokenPipeError, OSError):
            return {"_transport": "closed"}
        parts = []
        deadline = time.monotonic() + self.timeout_ms / 1000
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                self.close()
                return {"_transport": "timeout"}
            try:
                line = self.lines.get(timeout=remaining)
            except queue.Empty:
                self.close()
                return {"_transport": "timeout"}
            if line is None:
                return {"_transport": "closed"}
            if line.strip() == "":
                if parts:
                    break
                continue
            parts.append(line)
        text = "".join(parts)
        try:
            return json.loads(text)
        except json.JSONDecodeError:
            return {"_transport": "malformed", "raw": text[-2000:]}

    def close(self):
        if self.process.poll() is not None:
            return
        try:
            self.process.stdin.close()
        except (BrokenPipeError, OSError):
            pass
        self.process.terminate()
        try:
            self.process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.process.kill()


def tactic_outcome(response):
    if response.get("message"):
        return "rejected"
    if response.get("proofStatus") == "Completed" and response.get("goals") == []:
        return "pass"
    return "fail"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--manifest", type=Path, default=LANE / "manifest.json")
    parser.add_argument("--repl", type=Path)
    parser.add_argument("--lean", type=Path)
    parser.add_argument("--run-dir", type=Path, default=LANE / "run")
    parser.add_argument("--out", type=Path, default=LANE / "receipt.json")
    parser.add_argument("--replay", type=Path)
    options = parser.parse_args()

    manifest_bytes = options.manifest.read_bytes()
    manifest = json.loads(manifest_bytes)
    if manifest.get("schema") != 1:
        return fail(options.out, "The REPL manifest schema is not 1")
    repl_binary = options.repl or ROOT / manifest["repl"]["binary"]
    lean = options.lean or ROOT / manifest["lean"]["path"]
    if not repl_binary.is_file():
        return fail(options.out, "The REPL binary is absent", path=str(repl_binary))
    if sha256(repl_binary.read_bytes()) != manifest["repl"]["sha256"]:
        return fail(options.out, "The REPL binary identity differs")
    if not lean.is_file():
        return fail(options.out, "The Lean binary is absent", path=str(lean))
    version = subprocess.run([str(lean), "--version"], capture_output=True, text=True)
    if manifest["lean"]["version"] not in version.stdout:
        return fail(
            options.out,
            "The Lean version differs",
            expected=manifest["lean"]["version"],
            actual=version.stdout.strip(),
        )
    environment = os.environ.copy()
    environment["ELAN_HOME"] = str(ROOT / ".tools/lean-repl/elan")
    environment["PATH"] = f"{lean.parent}:{environment.get('PATH', '')}"

    challenge_path = LANE / manifest["challenge"]
    template = challenge_path.read_text()
    if template.count("theorem ") != 1 or manifest["statement"] not in template:
        return fail(options.out, "The challenge template or statement differs")

    if options.replay is not None:
        source = options.replay
        result = run_lean(lean, source, manifest["budget"]["wall_ms"])
        receipt = {
            "schema": 1,
            "issue": 218,
            "outcome": "pass" if result["outcome"] == "pass" else "fail",
            "mode": "replay",
            "lean": {
                "path": str(lean.relative_to(ROOT)),
                "version": version.stdout.strip(),
                "sha256": sha256(lean.read_bytes()),
            },
            "candidate": {
                "path": str(source),
                "sha256": sha256(source.read_bytes()),
            },
            "replay": result,
            "limits": manifest["limits"],
        }
        write_json(options.out, receipt)
        print(json.dumps({"outcome": receipt["outcome"], "mode": "replay"}))
        return 0 if receipt["outcome"] == "pass" else 1

    proposal_path = LANE / manifest["proposal"]
    proposal_bytes = proposal_path.read_bytes()
    try:
        proposal = load_proposal(proposal_path)
    except (json.JSONDecodeError, ValueError) as error:
        return fail(options.out, f"The proposal is invalid: {error}")

    if options.run_dir.exists():
        shutil.rmtree(options.run_dir)
    options.run_dir.mkdir(parents=True)

    repl = Repl(repl_binary, manifest["budget"]["wall_ms"], environment)
    transcript = []
    command = {
        "cmd": f"theorem {manifest['theorem']} (n : Nat) : n + 0 = n := by sorry"
    }
    response = repl.request(command)
    transcript.append({"request": command, "response": response})
    sorries = response.get("sorries")
    if not isinstance(sorries, list) or len(sorries) != 1:
        return fail(options.out, "The REPL returned no single sorry state", transcript=transcript)
    root_state = sorries[0].get("proofState")
    if type(root_state) is not int:
        return fail(options.out, "The REPL returned no proof state", transcript=transcript)

    state = root_state
    for tactic in proposal["steps"]:
        request = {"tactic": tactic, "proofState": state}
        response = repl.request(request)
        transcript.append({"request": request, "response": response})
        outcome = tactic_outcome(response)
        if outcome != "pass":
            return fail(options.out, "A proposal tactic did not complete", transcript=transcript)
        state = response.get("proofState", state)
    accepted_state = state

    branch_requests = [
        {"tactic": "exact 0", "proofState": root_state},
        {"tactic": "rfl", "proofState": root_state},
    ]
    branch_outcomes = []
    for request in branch_requests:
        response = repl.request(request)
        transcript.append({"request": request, "response": response})
        branch_outcomes.append(tactic_outcome(response))
    if branch_outcomes != ["fail", "pass"]:
        return fail(options.out, "The branch control did not separate", branch=branch_outcomes)

    pickle_path = options.run_dir / "state.olean"
    pickle_request = {"pickleTo": str(pickle_path), "proofState": root_state}
    pickle_response = repl.request(pickle_request)
    transcript.append({"request": pickle_request, "response": pickle_response})
    if not pickle_path.is_file():
        return fail(options.out, "The REPL wrote no pickle", transcript=transcript)
    repl.close()

    restarted = Repl(repl_binary, manifest["budget"]["wall_ms"], environment)
    stale_request = {"tactic": "rfl", "proofState": root_state}
    stale_response = restarted.request(stale_request)
    transcript.append({"request": stale_request, "response": stale_response})
    if not stale_response.get("message"):
        return fail(options.out, "The restarted REPL accepted a stale proof state")

    unpickle_request = {"unpickleProofStateFrom": str(pickle_path)}
    unpickle_response = restarted.request(unpickle_request)
    transcript.append({"request": unpickle_request, "response": unpickle_response})
    unpickled_state = unpickle_response.get("proofState")
    if type(unpickled_state) is not int:
        return fail(options.out, "The REPL unpickled no proof state", transcript=transcript)
    unpickled_tactic = {"tactic": "rfl", "proofState": unpickled_state}
    unpickled_response = restarted.request(unpickled_tactic)
    transcript.append({"request": unpickled_tactic, "response": unpickled_response})
    if tactic_outcome(unpickled_response) != "pass":
        return fail(options.out, "The unpickled state did not complete", transcript=transcript)
    restarted.close()

    accepted_source = materialize(template, proposal["steps"])
    accepted_path = LANE / "accepted.lean"
    if accepted_path.exists() and accepted_path.read_text() != accepted_source:
        return fail(options.out, "The generated candidate differs from the retained candidate")
    accepted_path.write_text(accepted_source)
    cold = run_lean(lean, accepted_path, manifest["budget"]["wall_ms"])
    if cold["outcome"] != "pass":
        return fail(options.out, "The cold replay did not pass", cold=cold)

    controls = {}
    control_repl = Repl(repl_binary, manifest["budget"]["wall_ms"], environment)
    control_command = {"cmd": f"theorem {manifest['theorem']}_c (n : Nat) : n + 0 = n := by sorry"}
    control_response = control_repl.request(control_command)
    control_state = control_response["sorries"][0]["proofState"]
    for name, tactic in [("sorry", "sorry"), ("wrong_tactic", "exact 0")]:
        response = control_repl.request({"tactic": tactic, "proofState": control_state})
        controls[name] = {"outcome": tactic_outcome(response)}
        if controls[name]["outcome"] == "pass":
            return fail(options.out, f"The {name} control passed")
    control_repl.close()

    for name, source, expected in [
        ("wrong_statement", template.replace("n + 0 = n", "n + 1 = n").replace("{{PROOF}}", "  rfl"), "fail"),
        ("extra_axiom", "axiom bad : False\n" + template.replace("{{PROOF}}", "  exact bad.elim"), "axioms"),
    ]:
        path = options.run_dir / f"control-{name}.lean"
        path.write_text(source)
        result = run_lean(lean, path, manifest["budget"]["wall_ms"])
        controls[name] = {"outcome": result["outcome"]}
        if result["outcome"] != expected:
            return fail(options.out, f"The {name} control reported {result['outcome']}")

    broken = Repl(repl_binary, manifest["budget"]["wall_ms"], environment)
    try:
        broken.process.stdin.write("not json\n\n")
        broken.process.stdin.flush()
        broken_response = broken.request({"tactic": "rfl", "proofState": 0})
        controls["malformed_json"] = {
            "outcome": "rejected" if broken_response.get("_transport") else "fail",
            "response": broken_response,
        }
    finally:
        broken.close()

    slow = options.run_dir / "slow-repl.sh"
    slow.write_text("#!/bin/sh\nsleep 2\n")
    slow.chmod(0o755)
    slow_repl = Repl(slow, 50)
    slow_response = slow_repl.request({"cmd": "theorem x : True := by trivial"})
    controls["timeout"] = {"outcome": slow_response.get("_transport")}
    slow_repl.close()
    if controls["timeout"]["outcome"] != "timeout":
        return fail(options.out, "The timeout control did not time out")

    receipt = {
        "schema": 1,
        "issue": 218,
        "outcome": "pass",
        "mode": "repl",
        "manifest_sha256": sha256(manifest_bytes),
        "repl": {
            "tag": manifest["repl"]["tag"],
            "revision": manifest["repl"]["revision"],
            "binary": str(repl_binary.relative_to(ROOT)),
            "sha256": sha256(repl_binary.read_bytes()),
        },
        "lean": {
            "path": str(lean.relative_to(ROOT)),
            "version": version.stdout.strip(),
            "sha256": sha256(lean.read_bytes()),
        },
        "challenge": {
            "path": manifest["challenge"],
            "sha256": sha256(challenge_path.read_bytes()),
            "theorem": manifest["theorem"],
            "statement": manifest["statement"],
        },
        "proposal": {
            "path": manifest["proposal"],
            "sha256": sha256(proposal_bytes),
            "steps": proposal["steps"],
        },
        "session": {
            "root_state": root_state,
            "accepted_state": accepted_state,
            "transcript": transcript,
        },
        "accepted": {
            "steps": proposal["steps"],
            "candidate": {
                "path": str(accepted_path.relative_to(LANE)),
                "sha256": sha256(accepted_path.read_bytes()),
            },
            "cold_replay": cold,
        },
        "branches": {
            "shared_state": root_state,
            "outcomes": branch_outcomes,
        },
        "pickle": {
            "path": str(pickle_path.relative_to(LANE)),
            "sha256": sha256(pickle_path.read_bytes()),
            "derived": True,
            "unpickled_state": unpickled_state,
            "replay_outcome": "pass",
        },
        "stale_state": "rejected",
        "controls": controls,
        "budget": manifest["budget"],
        "limits": manifest["limits"],
    }
    write_json(options.out, receipt)
    print(json.dumps({"outcome": "pass", "candidate": receipt["accepted"]["candidate"]["sha256"]}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
