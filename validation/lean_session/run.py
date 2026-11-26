#!/usr/bin/env python3
"""Run a bounded, cold-only Lean session over one frozen theorem.

Each state holds a tactic list. A step materializes the challenge and runs the
pinned Lean binary on the new source. Branches are immutable state copies, so a
failed branch cannot alter its sibling. The accepted source is replayed without
any session state.
"""

import argparse
import hashlib
import json
import shutil
import subprocess
import sys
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


class SessionError(Exception):
    pass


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
        raise SessionError("The materialized source does not hold exactly one theorem")
    return source


def load_proposal(path):
    proposal = json.loads(path.read_text())
    if proposal.get("schema") != 1:
        raise SessionError("The proposal schema is not 1")
    steps = proposal.get("steps")
    if not isinstance(steps, list) or not steps:
        raise SessionError("The proposal holds no steps")
    if not all(isinstance(step, str) and step.strip() for step in steps):
        raise SessionError("A proposal step is not a nonempty string")
    return proposal


class Session:
    def __init__(self, template, theorem, lean, budget):
        self.template = template
        self.theorem = theorem
        self.lean = lean
        self.budget = budget
        self.epoch = time.time_ns()
        self.states = {}
        self.next_id = 0
        self.closed = False
        self.transcript = []

    def _new_state(self, parent, steps):
        if len(self.states) >= self.budget["states"]:
            raise SessionError("The session state budget is exhausted")
        self.next_id += 1
        state_id = f"{self.epoch}:{self.next_id}"
        self.states[state_id] = {
            "parent": parent,
            "steps": list(steps),
            "result": None,
            "cancelled": False,
        }
        return state_id

    def _resolve(self, state_id):
        if self.closed:
            raise SessionError("The session is closed")
        if state_id not in self.states:
            raise SessionError("The state identity is stale or from another session")
        if self.states[state_id]["cancelled"]:
            raise SessionError("The state is cancelled")
        return self.states[state_id]

    def inspect(self, state_id):
        state = self._resolve(state_id)
        return {
            "parent": state["parent"],
            "steps": list(state["steps"]),
            "result": state["result"],
        }

    def backtrack(self, state_id):
        state = self._resolve(state_id)
        if state["parent"] is None:
            raise SessionError("The root state has no parent")
        return state["parent"]

    def cancel(self, state_id):
        state = self._resolve(state_id)
        state["cancelled"] = True

    def start(self):
        return self._new_state(None, [])

    def step(self, state_id, tactic):
        state = self._resolve(state_id)
        if len(state["steps"]) >= self.budget["steps"]:
            raise SessionError("The session step budget is exhausted")
        steps = state["steps"] + [tactic]
        source = materialize(self.template, steps)
        source_path = self.source_dir / f"{len(self.transcript):03}.lean"
        source_path.write_text(source)
        result = run_lean(self.lean, source_path, self.budget["wall_ms"])
        new_id = self._new_state(state_id, steps)
        self.states[new_id]["result"] = result
        self.transcript.append(
            {
                "state": new_id,
                "parent": state_id,
                "tactic": tactic,
                "outcome": result["outcome"],
                "elapsed_ms": result["elapsed_ms"],
                "axioms": result["axioms"],
            }
        )
        return new_id, result

    def branch(self, state_id):
        state = self._resolve(state_id)
        return self._new_state(state["parent"], state["steps"])

    def close(self):
        self.closed = True


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--manifest", type=Path, default=LANE / "manifest.json")
    parser.add_argument("--lean", type=Path)
    parser.add_argument("--run-dir", type=Path, default=LANE / "run")
    parser.add_argument("--out", type=Path, default=LANE / "receipt.json")
    parser.add_argument("--replay", type=Path)
    options = parser.parse_args()

    manifest_bytes = options.manifest.read_bytes()
    manifest = json.loads(manifest_bytes)
    if manifest.get("schema") != 1:
        return fail(options.out, "The Lean session manifest schema is not 1")
    lean = options.lean or ROOT / manifest["lean"]["path"]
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
    except (json.JSONDecodeError, SessionError) as error:
        return fail(options.out, f"The proposal is invalid: {error}")

    if options.run_dir.exists():
        shutil.rmtree(options.run_dir)
    options.run_dir.mkdir(parents=True)
    source_dir = options.run_dir / "states"
    source_dir.mkdir()

    session = Session(template, manifest["theorem"], lean, manifest["budget"])
    session.source_dir = source_dir
    root = session.start()
    state = root
    for tactic in proposal["steps"]:
        state, result = session.step(state, tactic)
        if result["outcome"] != "pass":
            return fail(
                options.out,
                "A proposal step did not pass",
                transcript=session.transcript,
                result=result,
            )
    accepted_source = materialize(template, session.states[state]["steps"])
    accepted_path = LANE / "accepted.lean"
    if accepted_path.exists() and accepted_path.read_text() != accepted_source:
        return fail(options.out, "The generated candidate differs from the retained candidate")
    accepted_path.write_text(accepted_source)
    cold = run_lean(lean, accepted_path, manifest["budget"]["wall_ms"])
    if cold["outcome"] != "pass":
        return fail(options.out, "The cold replay did not pass", cold=cold)

    branch = session.branch(root)
    failed_state, failed_result = session.step(branch, "exact 0")
    if failed_result["outcome"] == "pass":
        return fail(options.out, "The failed branch passed")
    sibling = run_lean(lean, accepted_path, manifest["budget"]["wall_ms"])
    if sibling["outcome"] != "pass":
        return fail(options.out, "The sibling branch changed", sibling=sibling)

    try:
        inspected = session.inspect(state)
        parent = session.backtrack(state)
    except SessionError as error:
        return fail(options.out, f"The inspect or backtrack operation failed: {error}")
    if parent != root:
        return fail(options.out, "The accepted state does not backtrack to the root")
    cancel_target = session.branch(root)
    session.cancel(cancel_target)
    try:
        session.step(cancel_target, "rfl")
        return fail(options.out, "A cancelled state accepted a step")
    except SessionError:
        pass
    try:
        session.backtrack(root)
        return fail(options.out, "The root state backtracked")
    except SessionError:
        pass
    operations = {
        "inspect": inspected,
        "backtrack": parent,
        "cancel": cancel_target,
        "cancelled_step": "rejected",
        "root_backtrack": "rejected",
    }

    old_root = root
    session.close()
    try:
        session.inspect(state)
        return fail(options.out, "A closed session accepted an inspect")
    except SessionError:
        pass
    try:
        session.step(old_root, "rfl")
        return fail(options.out, "A closed session accepted a state")
    except SessionError:
        pass
    operations["closed_inspect"] = "rejected"

    restarted = Session(template, manifest["theorem"], lean, manifest["budget"])
    restarted.source_dir = source_dir
    restarted.start()
    try:
        restarted.step(old_root, "rfl")
        return fail(options.out, "A restarted session accepted a stale state")
    except SessionError:
        pass

    controls = {}
    control_cases = {
        "sorry": (materialize(template, [], "  sorry"), "sorry"),
        "wrong_step": (materialize(template, [], "  exact 0"), "fail"),
        "wrong_statement": (
            template.replace("n + 0 = n", "n + 1 = n").replace("{{PROOF}}", "  rfl"),
            "fail",
        ),
        "extra_axiom": (
            "axiom bad : False\n"
            + template.replace("{{PROOF}}", "  exact bad.elim"),
            "axioms",
        ),
        "missing_theorem": (
            "theorem other (n : Nat) : n = n := by\n  rfl\n#check add_zero\n#print axioms add_zero\n",
            "fail",
        ),
    }
    for name, (source, expected) in control_cases.items():
        path = options.run_dir / f"control-{name}.lean"
        path.write_text(source)
        result = run_lean(lean, path, manifest["budget"]["wall_ms"])
        controls[name] = {
            "outcome": result["outcome"],
            "expected": expected,
            "elapsed_ms": result["elapsed_ms"],
        }
        if result["outcome"] != expected:
            return fail(
                options.out,
                f"The {name} control reported {result['outcome']}",
                controls=controls,
            )

    malformed = options.run_dir / "malformed-proposal.json"
    malformed.write_text('{"schema":1,"steps":[1]}')
    try:
        load_proposal(malformed)
        return fail(options.out, "The malformed proposal was accepted")
    except SessionError:
        controls["malformed_proposal"] = {"outcome": "rejected", "expected": "rejected"}

    slow = options.run_dir / "slow-lean.sh"
    slow.write_text("#!/bin/sh\nsleep 2\n")
    slow.chmod(0o755)
    slow_file = options.run_dir / "slow.lean"
    slow_file.write_text("theorem x : True := by trivial\n")
    timeout_result = run_lean(slow, slow_file, 50)
    controls["timeout"] = {
        "outcome": timeout_result["outcome"],
        "expected": "timeout",
    }
    if timeout_result["outcome"] != "timeout":
        return fail(options.out, "The timeout control did not time out")

    receipt = {
        "schema": 1,
        "issue": 218,
        "outcome": "pass",
        "mode": "session",
        "manifest_sha256": sha256(manifest_bytes),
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
            "epoch": session.epoch,
            "states": len(session.states),
            "transcript": session.transcript,
        },
        "accepted": {
            "state": state,
            "steps": session.states[state]["steps"],
            "candidate": {
                "path": str(accepted_path.relative_to(LANE)),
                "sha256": sha256(accepted_path.read_bytes()),
            },
            "cold_replay": cold,
        },
        "branches": {
            "branch": branch,
            "failed_state": failed_state,
            "failed_outcome": failed_result["outcome"],
            "sibling_outcome": sibling["outcome"],
            "stale_state": "rejected",
            "restarted_state": "rejected",
        },
        "operations": operations,
        "controls": controls,
        "budget": manifest["budget"],
        "limits": manifest["limits"],
    }
    write_json(options.out, receipt)
    print(json.dumps({"outcome": "pass", "candidate": receipt["accepted"]["candidate"]["sha256"]}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
