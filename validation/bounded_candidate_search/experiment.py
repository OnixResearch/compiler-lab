"""Trusted local driver. Only public_task() and submission replies go to a proposer.

Keep the comparison directory and its identity with the evaluator. Do not run
untrusted proposer code in this process or grant it access to the directory.
"""

from contextlib import contextmanager
import fcntl
import json
import os
from pathlib import Path

from . import evaluator as ev

LANES = ("fixed", "enumeration", "proposal")
ATOMS = (("const", 0), ("x",), ("y",), ("const", 1))
BINARY = tuple(op for op, arity, _ in ev.OPERATIONS if arity == 2)
ENUM_SIZE = len(ATOMS) + len(BINARY) * len(ATOMS) ** 2
MAX_ATTEMPTS = ENUM_SIZE + 1  # One common first choice and at most one visit per rank.
MAX_CASES = 128


class Refused(ValueError):
    """The operation did not meet the comparison contract."""


def _implementation():
    return {**ev.identities(), "search": ev.digest(Path(__file__).read_bytes())}


LOADED_IMPLEMENTATION = _implementation()


def _append(path, value):
    # Exclusive creation makes an interrupted write a refusal, not a free retry.
    with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o400), "wb") as output:
        output.write(ev.encode(value))
        output.flush()
        os.fsync(output.fileno())


def _read(path):
    return json.loads(path.read_bytes())


def _cases(rows):
    if (type(rows) not in (list, tuple) or not 1 <= len(rows) <= MAX_CASES
            or any(type(row) not in (list, tuple) or len(row) != 2
                   or not all(ev.word(v) for v in row) for row in rows)):
        raise Refused("invalid_split")
    pairs = set(map(tuple, rows))
    if len(pairs) != len(rows):
        raise Refused("invalid_split")
    return pairs


def private_cases(public, seed, count=32):
    """Derive a deterministic private split from a trusted 256-bit seed."""
    seen = _cases(public)
    if type(seed) is not bytes or len(seed) != 32 or type(count) is not int or not 1 <= count <= MAX_CASES:
        raise Refused("invalid_split")
    rows = []
    # A fixed derivation work cap also applies to rejected draws.
    for counter in range(2 * (len(seen) + count)):
        block = bytes.fromhex(ev.digest(b"bounded-search/private/v1\0" + seed + counter.to_bytes(4, "big")))
        pair = (int.from_bytes(block[:4], "big"), int.from_bytes(block[4:8], "big"))
        if pair not in seen:
            seen.add(pair)
            rows.append(pair)
            if len(rows) == count:
                return rows
    raise Refused("split_work_limit")


def _enumerated(index, seed):
    # Direct rank lookup charges one visit per emitted term, even for duplicates.
    rank = (index + seed) % ENUM_SIZE
    if rank < len(ATOMS):
        return ev.encode(ATOMS[rank])
    op, operands = divmod(rank - len(ATOMS), len(ATOMS) ** 2)
    left, right = divmod(operands, len(ATOMS))
    return ev.encode((BINARY[op], ATOMS[left], ATOMS[right]))


def _cost_outcome(first, final):
    if first["status"] != "passed" or final["status"] != "passed":
        return "ineligible"
    if first["cost"] == final["cost"]:
        return "tie"
    return "win" if final["cost"] < first["cost"] else "loss"


class Experiment:
    """One comparison with equal caps and one final seal across all lanes."""

    def __init__(self, root, identity):
        self.root = Path(root)
        self.identity = identity

    @classmethod
    def freeze(cls, root, *, task, first, public, private, private_seed=None,
               attempts, feedback, enumeration_seed=0):
        if type(task) is not str or task not in dict(ev.TASKS) or type(first) is not bytes:
            raise Refused("invalid_task")
        ev.compile_term(first)
        if _cases(public) & _cases(private):
            raise Refused("overlapping_split")
        if private_seed is not None and private_cases(public, private_seed, len(private)) != list(map(tuple, private)):
            raise Refused("invalid_split_seed")
        if (any(type(n) is not int for n in (attempts, feedback, enumeration_seed))
                or not 1 <= attempts <= MAX_ATTEMPTS or not 0 <= feedback <= attempts
                or not 0 <= enumeration_seed < 2 ** 64):
            raise Refused("invalid_budget")
        if _implementation() != LOADED_IMPLEMENTATION:
            raise Refused("evaluator_drift")
        split = {"cases": private, "seed": None if private_seed is None else private_seed.hex()}
        contract = {
            "schema": 1, "task": task, "first": first.hex(), "public": public,
            "private_sha256": ev.digest(ev.encode(split)), "implementation": LOADED_IMPLEMENTATION,
            "limits": {"attempts": attempts, "feedback": feedback},
            "enumeration_seed": enumeration_seed,
        }
        trial = cls(root, ev.digest(ev.encode(contract)))
        trial.root.mkdir(mode=0o700)
        _append(trial.root / ".lock", {})
        with trial._lock():
            _append(trial.root / "contract.json", contract)
            _append(trial.root / "private.json", split)
            for lane in LANES:
                (trial.root / lane).mkdir(mode=0o700)
                trial._attempt(contract, lane, [], first)
        return trial

    @contextmanager
    def _lock(self):
        with (self.root / ".lock").open("rb") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            yield

    def _assert_open(self):
        if (self.root / "seal.json").exists():
            raise Refused("already_sealed")

    def _verify(self, component, expected, observed, stage):
        if expected == observed:
            return
        if stage != "replay":
            record = {"stage": stage, "component": component, "expected": expected, "observed": observed}
            path = self.root / f"refusal-{ev.digest(ev.encode(record))}.json"
            if not path.exists():
                _append(path, record)
        raise Refused("contract_drift")

    def _contract(self, stage):
        raw = (self.root / "contract.json").read_bytes()
        self._verify("contract", self.identity, ev.digest(raw), stage)
        contract = json.loads(raw)
        live = _implementation()
        for component, expected in contract["implementation"].items():
            self._verify(component, expected, live[component], stage)
            self._verify(f"loaded_{component}", expected, LOADED_IMPLEMENTATION[component], stage)
        return contract

    def public_task(self):
        with self._lock():
            self._assert_open()
            contract = self._contract("public")
            task = contract["task"]
            return {
                "grammar": ev.grammar(), "goal": dict(ev.TASKS)[task],
                "cases": [{"input": [x, y], "expected": ev.expected(task, x, y)}
                          for x, y in contract["public"]],
                "limits": {key: contract["limits"][key] for key in ("attempts", "feedback")},
            }

    def _history(self, lane):
        directory = self.root / lane
        attempts = sorted(directory.glob("attempt-*.json"))
        feedback = sorted(directory.glob("feedback-*.json"))
        if len(attempts) != len(feedback):
            raise Refused("incomplete_attempt")
        return [(_read(a), _read(f)) for a, f in zip(attempts, feedback)]

    def _judge(self, contract, previous, record):
        response = {"attempt": record["attempt"], "feedback_charged": record["feedback_charged"]}
        if not record["feedback_charged"]:
            return {**response, "status": "not_checked"}
        raw = bytes.fromhex(record["bytes"])
        try:
            code, cost, term_id = ev.compile_term(raw)
        except ev.InvalidTerm as exc:
            return {**response, "status": "invalid", "reason": str(exc)}
        if any(term_id == feedback.get("term_sha256") for _, feedback in previous):
            return {**response, "status": "duplicate", "term_sha256": term_id}
        failures, witness = ev.check(contract["task"], code, contract["public"], disclose_witness=True)
        response.update(status="failed" if failures else "passed", cost=cost, term_sha256=term_id)
        if witness is not None:
            response["counterexample"] = witness
        return response

    def _attempt(self, contract, lane, history, raw):
        if len(history) >= contract["limits"]["attempts"]:
            raise Refused("attempt_budget")
        have_feedback = sum(record["feedback_charged"] for record, _ in history) < contract["limits"]["feedback"]
        ordinal = len(history) + 1
        # Keep bounded evidence for an oversized submission, not arbitrary input bytes.
        captured = raw[:ev.MAX_BYTES + 1]
        record = {
            "attempt": ordinal, "feedback_charged": have_feedback, "bytes": captured.hex(),
            "byte_count": len(raw), "sha256": None if len(raw) > ev.MAX_BYTES else ev.digest(raw),
            "origin": "first" if ordinal == 1 else lane,
        }
        directory = self.root / lane
        _append(directory / f"attempt-{ordinal:04}.json", record)
        response = self._judge(contract, history, record)
        _append(directory / f"feedback-{ordinal:04}.json", response)
        # Return only fields applicable to this public attempt. The ledger stays private.
        return response

    def submit(self, raw):
        """Charge one proposal attempt. No caller-supplied evaluator fields are accepted."""
        if type(raw) is not bytes:
            raise TypeError("A proposal must be bytes")
        with self._lock():
            self._assert_open()
            contract = self._contract("proposal")
            return self._attempt(contract, "proposal", self._history("proposal"), raw)

    def enumerate_next(self):
        with self._lock():
            self._assert_open()
            contract = self._contract("enumeration")
            history = self._history("enumeration")
            if len(history) >= contract["limits"]["attempts"]:
                raise Refused("attempt_budget")
            raw = _enumerated(len(history) - 1, contract["enumeration_seed"])
            return self._attempt(contract, "enumeration", history, raw)

    def _selection(self, contract):
        selections = {}
        for lane in LANES:
            history = self._history(lane)
            if not history or history[0][0]["bytes"] != contract["first"]:
                raise Refused("missing_first")
            candidates = [(record, reply) for record, reply in history if reply["status"] == "passed"]
            final = min(candidates, key=lambda item: (item[1]["cost"], item[0]["attempt"])) if candidates else history[0]
            selections[lane] = {
                "first": history[0][0], "final": final[0], "history_sha256": ev.digest(ev.encode(history)),
                "used": {"attempts": len(history), "feedback": sum(r["feedback_charged"] for r, _ in history),
                         "enumeration": len(history) - 1 if lane == "enumeration" else 0},
            }
        return {"contract_sha256": self.identity, "lanes": selections}

    def _score(self, contract, seal, stage):
        # No path can read the private split before a seal exists.
        raw = (self.root / "private.json").read_bytes()
        self._verify("private_split", contract["private_sha256"], ev.digest(raw), stage)
        cases = json.loads(raw)["cases"]

        def score(record):
            code, cost, term_id = ev.compile_term(bytes.fromhex(record["bytes"]))
            failures, _ = ev.check(contract["task"], code, cases)
            return {"attempt": record["attempt"], "term_sha256": term_id, "cost": cost,
                    "status": "failed" if failures else "passed", "checked": len(cases), "failures": failures}

        lanes = {}
        for lane, selection in seal["lanes"].items():
            first = score(selection["first"])
            final = first.copy() if selection["first"] == selection["final"] else score(selection["final"])
            lanes[lane] = {"first": first, "final": final, "used": selection["used"],
                           "cost_outcome": _cost_outcome(first, final)}
        return {"contract_sha256": self.identity, "seal_sha256": ev.digest(ev.encode(seal)),
                "limits": contract["limits"], "lanes": lanes}

    def finalize(self):
        """Seal all lanes and return the private report to the trusted operator only."""
        with self._lock():
            self._assert_open()
            contract = self._contract("final")
            seal = self._selection(contract)
            _append(self.root / "seal.json", seal)
            report = self._score(contract, seal, "final")
            _append(self.root / "report.json", report)
            return report

    def replay(self):
        """Verify a completed comparison without opening search or invoking a proposer."""
        with self._lock():
            if not (self.root / "report.json").is_file():
                raise Refused("no_final_report")
            contract = self._contract("replay")
            seal = _read(self.root / "seal.json")
            if seal != self._selection(contract):
                raise Refused("seal_mismatch")
            report = self._score(contract, seal, "replay")
            if report != _read(self.root / "report.json"):
                raise Refused("report_mismatch")
            return report
