"""Index local campaign evidence in SQLite. The source files remain authoritative.

Ingest a final campaign.json or an explicit campaign-progress.json with its
adjacent campaign-cases.jsonl. Use the same operator-assigned run key for all
snapshots of one run. Final reports use exact byte identity. A repeat at a
new path does not change the original provenance. Use a new database and
reimport the same inputs to rebuild the index.
A final digest cannot belong to two run keys. A final report replaces a
checkpoint only when the requested count and all committed cases agree.

Optional final measurement receipts are JSON objects with schema 1 and a
campaign_sha256 field that binds the receipt to the exact final report bytes.
Supply only measured, reviewed data. The supported optional fields are:

    run_date: ISO 8601 date or timezone-qualified timestamp
    compiler: {tool, version, build}  # build is an executable or build identity
    target: target identity
    workload: workload identity
    coverage: [{metric, unit, scope, instrumentation, source_map,
                numerator, denominator}]
    duration: {unit, scope, host, profile, value}

All identities and units are nonempty strings. Missing fields and explicit
nulls mean not recorded. Give different build, workload, host, profile,
instrumentation or source-map identities to incompatible samples. A receipt
binds the operator's measurements to the report. It does not attest to their
origin. This index does not infer identity or time from a filename, version
label, timeout, filesystem timestamp or process sum.

Queries select final runs by default. Date filters exclude runs without a
recorded date. Percentages use all selected cases, including unknown cases.
An empty selection has a zero denominator and null percentages.

The query format has its own schema version. The default query omits local
paths. The database and query results still contain local evidence. Review
them before disclosure. This tool does not read links named in the evidence,
open retained bundles, or copy source, command output or diagnostic prose.
"""

from collections import Counter, defaultdict
from contextlib import closing
from dataclasses import dataclass
from datetime import datetime, timezone
import hashlib
import json
import math
import os
from pathlib import Path
import re
import sqlite3
import stat
from typing import Any

from campaign_report import Case, CampaignReportError, UNRESOLVED, parse_campaign_report


SCHEMA = 1
QUERY_SCHEMA = 1
APPLICATION_ID = 0x434C4849  # CLHI
FINAL = "campaign.json"
CHECKPOINT = "campaign-progress.json"
JOURNAL = "campaign-cases.jsonl"
COUNT_FIELDS = ("requested", "completed", "passed", "failed", "unverified")
CLASSES = ("passed", "failed", "unknown")
COMPILER_KEYS = ("tool", "version", "build")
COVERAGE_KEYS = ("metric", "unit", "scope", "instrumentation", "source_map")
DURATION_KEYS = ("unit", "scope", "host", "profile")

_TABLES = (
    """CREATE TABLE runs (
        run_key TEXT PRIMARY KEY NOT NULL,
        state TEXT NOT NULL CHECK (state IN ('partial', 'final')),
        input_schema INTEGER NOT NULL,
        source_path TEXT NOT NULL,
        source_sha256 TEXT NOT NULL,
        journal_path TEXT,
        journal_prefix_sha256 TEXT,
        receipt_path TEXT,
        receipt_sha256 TEXT,
        seed TEXT,
        size TEXT,
        lane TEXT,
        requested INTEGER NOT NULL,
        completed INTEGER NOT NULL CHECK (completed BETWEEN 0 AND requested),
        verdict TEXT,
        run_date TEXT,
        compiler_tool TEXT,
        compiler_version TEXT,
        compiler_build TEXT,
        target TEXT,
        workload TEXT,
        coverage TEXT,
        duration TEXT,
        CHECK ((state = 'final') = (verdict IS NOT NULL))
    )""",
    "CREATE UNIQUE INDEX final_digest ON runs (source_sha256) WHERE state = 'final'",
    "CREATE INDEX run_filters ON runs (state, lane, run_date)",
    "CREATE INDEX compiler_filters ON runs (compiler_tool, compiler_version, compiler_build)",
    """CREATE TABLE cases (
        run_key TEXT NOT NULL REFERENCES runs ON DELETE CASCADE,
        case_index INTEGER NOT NULL,
        evidence_sha256 TEXT NOT NULL,
        seed TEXT NOT NULL,
        expected TEXT NOT NULL,
        outcome TEXT NOT NULL,
        recorded_outcome TEXT NOT NULL,
        classification TEXT NOT NULL CHECK (classification IN ('passed', 'failed', 'unknown')),
        PRIMARY KEY (run_key, case_index)
    ) WITHOUT ROWID""",
    """CREATE TABLE observations (
        run_key TEXT NOT NULL,
        case_index INTEGER NOT NULL,
        ordinal INTEGER NOT NULL,
        backend TEXT NOT NULL,
        phase TEXT NOT NULL,
        outcome TEXT NOT NULL,
        words TEXT,
        PRIMARY KEY (run_key, case_index, ordinal),
        FOREIGN KEY (run_key, case_index) REFERENCES cases ON DELETE CASCADE
    ) WITHOUT ROWID""",
)


class HistoryError(ValueError):
    """The input or database cannot supply consistent campaign history."""


@dataclass(frozen=True)
class _Evidence:
    state: str
    schema: int
    source: Path
    digest: str
    requested: int
    cases: tuple[Case, ...]
    fingerprints: tuple[str, ...]
    seed: int | None
    size: int | None = None
    lane: str | None = None
    verdict: str | None = None
    journal: Path | None = None
    journal_digest: str | None = None


@dataclass(frozen=True)
class _Receipt:
    path: Path
    digest: str
    values: dict[str, Any]


def _require(condition, message):
    if not condition:
        raise HistoryError(message)


def _hash(data):
    return hashlib.sha256(data).hexdigest()


def _json(value):
    return json.dumps(value, ensure_ascii=True, allow_nan=False, separators=(",", ":"))


def _object(pairs):
    result = dict(pairs)
    _require(len(pairs) == len(result), "Duplicate JSON object key")
    return result


def _invalid_number(token):
    raise HistoryError(f"Non-finite JSON number: {token}")


def _finite_float(token):
    value = float(token)
    if not math.isfinite(value):
        _invalid_number(token)
    return value


def _measurement_float(token):
    value = _finite_float(token)
    _require(value != 0 or not any(c in "123456789" for c in re.split("[eE]", token)[0]),
             "JSON number underflows to zero")
    return value


def _read_json(data, label, *, parse_float=_finite_float):
    try:
        obj = json.loads(data.decode("utf-8"), object_pairs_hook=_object,
                         parse_constant=_invalid_number, parse_float=parse_float)
    except (ValueError, RecursionError) as error:
        raise HistoryError(f"Invalid {label}: {error}") from error
    _require(isinstance(obj, dict), f"{label} must be an object")
    return obj


class _Number(str):
    """A number token that must retain its spelling in a prefix fingerprint."""


def _lossless_json(data):
    # The report reader validates these bytes before this pass. The second
    # pass prevents binary64 rounding from hiding a change in an extension.
    return json.loads(data.decode("utf-8"), parse_int=_Number, parse_float=_Number)


def _canonical(value):
    if isinstance(value, _Number):
        return value
    if isinstance(value, list):
        return "[" + ",".join(map(_canonical, value)) + "]"
    if isinstance(value, dict):
        return "{" + ",".join(_json(key) + ":" + _canonical(value[key])
                              for key in sorted(value)) + "}"
    return _json(value)


def _fingerprint(value):
    return _hash(_canonical(value).encode("ascii"))


def _open_source(path):
    # Do not follow a leaf symlink or wait on a FIFO supplied as evidence.
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    try:
        _require(stat.S_ISREG(os.fstat(fd).st_mode), f"Expected a regular evidence file: {path}")
        return os.fdopen(fd, "rb")
    except BaseException:
        os.close(fd)
        raise


def _read_source(path):
    with _open_source(path) as stream:
        return stream.read()


def _report(data):
    try:
        return parse_campaign_report(data)
    except CampaignReportError as error:
        raise HistoryError(str(error)) from error


def _final(source):
    data = _read_source(source)
    report = _report(data)
    return _Evidence("final", report.schema, source, _hash(data), report.counts.requested,
                     report.cases, tuple(map(_fingerprint, _lossless_json(data)["results"])),
                     report.seed, report.size, report.lane, report.outcome)


def _unsigned(value, field, maximum):
    _require(type(value) is int and 0 <= value <= maximum, f"Invalid {field}: expected an unsigned integer")
    return value


def _classification(case):
    return {"pass": "passed", "skipped": "unknown"}.get(case.category, "failed")


def _partial(source):
    data = _read_source(source)
    checkpoint = _read_json(data, "checkpoint")
    _require(type(checkpoint.get("schema")) is int and checkpoint["schema"] == 1,
             "Unsupported checkpoint schema")
    _require(checkpoint.get("status") == "partial" and "outcome" not in checkpoint,
             "Expected a partial checkpoint without a campaign outcome")
    counts = {key: _unsigned(checkpoint.get(f"{key}_cases"), f"{key}_cases", (1 << 32) - 1)
              for key in COUNT_FIELDS}
    requested, completed = counts["requested"], counts["completed"]
    _require(requested > 0 and completed <= requested, "Invalid checkpoint case counts")
    _require(sum(counts[key] for key in COUNT_FIELDS[2:]) == completed,
             "Checkpoint counters do not sum to completed_cases")
    journal = source.with_name(JOURNAL)
    lines = []
    outcomes = []
    seed = None
    prefix_digest = hashlib.sha256()
    with _open_source(journal) as stream:
        for index in range(completed):
            line = stream.readline()
            _require(line.endswith(b"\n"), f"Journal is short at committed case {index}")
            prefix_digest.update(line)
            record = _read_json(line, f"committed journal case {index}")
            if index == 0:
                seed = record.get("seed")
            _require(isinstance(record.get("outcome"), str), f"Missing outcome at committed case {index}")
            outcomes.append(record["outcome"])
            lines.append(line)
    cases = ()
    if completed:
        # The checkpoint omits configuration and a campaign verdict. Frame
        # the prefix for the public final parser without storing this header.
        outcome = next((o for o in outcomes if o not in UNRESOLVED and o != "pass"), None)
        if outcome is None:
            outcome = next((o for o in outcomes if o in UNRESOLVED), "pass")
        envelope = {f"{key}_cases": count for key, count in counts.items()}
        envelope.update(schema=1, config={"schema": 1, "lane": "checkpoint"},
                        seed=seed, size=0, requested_cases=completed, outcome=outcome)
        framed = _json(envelope).encode("ascii")[:-1] + b',"results":[' + b",".join(lines) + b"]}"
        cases = _report(framed).cases
        # Checkpoints have no historical producer contract. Their counts
        # and verdicts must agree with the current case projection.
        actual = Counter(map(_classification, cases))
        _require(all(case.outcome == case.recorded_outcome and case.outcome != "failure" for case in cases)
                 and (actual["passed"], actual["failed"], actual["unknown"]) ==
                 (counts["passed"], counts["failed"], counts["unverified"]),
                 "Checkpoint counters or verdicts conflict with the committed prefix")
    return _Evidence("partial", 1, source, _hash(data), requested, cases,
                     tuple(_fingerprint(_lossless_json(line)) for line in lines), seed,
                     journal=journal, journal_digest=prefix_digest.hexdigest())


def _label(value, field):
    _require(isinstance(value, str) and value == value.strip() and bool(value)
             and all(c.isprintable() for c in value), f"Invalid {field}: expected nonempty printable text")
    return value


def _date(value, field):
    message = f"Invalid {field}: expected an ISO 8601 date or timezone-qualified timestamp"
    _require(isinstance(value, str) and re.fullmatch(
        r"[0-9]{4}-[0-9]{2}-[0-9]{2}(?:T[0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]{1,6})?"
        r"(?:Z|[+-](?:[01][0-9]|2[0-3]):[0-5][0-9]))?",
        value), message)
    try:
        date = datetime.fromisoformat(value.replace("Z", "+00:00"))
        return (date.replace(tzinfo=timezone.utc) if date.tzinfo is None else
                date.astimezone(timezone.utc)).isoformat(timespec="microseconds").replace("+00:00", "Z")
    except (ValueError, OverflowError) as error:
        raise HistoryError(message) from error


def _fields(value, keys, field, extra=()):
    _require(isinstance(value, dict) and value.keys() == set(keys) | set(extra),
             f"Invalid {field}: expected fields {', '.join((*keys, *extra))}")
    return {key: _label(value[key], f"{field}.{key}") for key in keys}


def _receipt(path, report_digest):
    data = _read_source(path)
    obj = _read_json(data, "measurement receipt", parse_float=_measurement_float)
    _require(type(obj.get("schema")) is int and obj["schema"] == 1,
             "Unsupported measurement receipt schema")
    _require(obj.get("campaign_sha256") == report_digest,
             "Measurement receipt campaign_sha256 does not match the final report")
    known = {"run_date", "compiler", "target", "workload", "coverage", "duration"}
    _require(obj.keys() <= known | {"schema", "campaign_sha256"}, "Unknown measurement receipt fields")
    values = {key: None for key in sorted(known)}
    if obj.get("run_date") is not None:
        values["run_date"] = _date(obj["run_date"], "run_date")
    for key in ("target", "workload"):
        if obj.get(key) is not None:
            values[key] = _label(obj[key], key)
    if obj.get("compiler") is not None:
        values["compiler"] = _fields(obj["compiler"], COMPILER_KEYS, "compiler")
    if obj.get("coverage") is not None:
        _require(isinstance(obj["coverage"], list), "coverage must be an array")
        coverage = []
        identities = set()
        for item in obj["coverage"]:
            sample = _fields(item, COVERAGE_KEYS, "coverage", ("numerator", "denominator"))
            for key in ("numerator", "denominator"):
                sample[key] = _unsigned(item[key], f"coverage.{key}", (1 << 64) - 1)
            _require(sample["numerator"] <= sample["denominator"], "Coverage exceeds its denominator")
            identity = tuple(sample[key] for key in COVERAGE_KEYS)
            _require(identity not in identities, "Duplicate coverage measurement identity")
            identities.add(identity)
            coverage.append(sample)
        values["coverage"] = sorted(coverage, key=lambda sample: tuple(sample[key] for key in COVERAGE_KEYS)) or None
    if obj.get("duration") is not None:
        item = obj["duration"]
        sample = _fields(item, DURATION_KEYS, "duration", ("value",))
        value = item["value"]
        _require(type(value) in (int, float) and 0 <= value <= (1 << 64) - 1,
                 "Invalid duration.value: expected a finite nonnegative number")
        sample["value"] = value
        values["duration"] = sample
    return _Receipt(path, _hash(data), values)


def _absolute(path):
    # Resolve the parent directories, not the leaf evidence file.
    path = Path(path)
    return path.parent.resolve() / path.name


def _check_destination(db, sources):
    for name in (db, *(db.with_name(db.name + suffix) for suffix in ("-wal", "-shm", "-journal"))):
        for source in sources:
            if source is None:
                continue
            _require(name != source and not (name.exists() and source.exists() and name.samefile(source)),
                     "A database file would overlap source evidence")


def _connect(path, *, writable):
    if writable:
        # Restrict new indexes to their owner. Existing databases retain their permissions.
        try:
            fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        except FileExistsError:
            _require(stat.S_ISREG(path.lstat().st_mode), "Expected a regular history database")
        else:
            os.close(fd)
    mode = "rw" if writable else "ro"
    db = sqlite3.connect(f"{path.as_uri()}?mode={mode}", uri=True, isolation_level=None)
    db.row_factory = sqlite3.Row
    db.execute("PRAGMA foreign_keys = ON")
    return db


def _check_schema(db, *, initialize=False):
    version = db.execute("PRAGMA user_version").fetchone()[0]
    app = db.execute("PRAGMA application_id").fetchone()[0]
    if initialize and version == app == 0 and not db.execute("SELECT 1 FROM sqlite_master LIMIT 1").fetchone():
        for statement in _TABLES:
            db.execute(statement)
        db.execute(f"PRAGMA application_id = {APPLICATION_ID}")
        db.execute(f"PRAGMA user_version = {SCHEMA}")
    else:
        _require(app == APPLICATION_ID, "Not a campaign history database")
        _require(version == SCHEMA, f"Unsupported campaign history database schema: {version}")


def _result(run_key, action, evidence):
    return {"schema": QUERY_SCHEMA, "run_key": run_key, "action": action, "state": evidence.state,
            "source_sha256": evidence.digest, "completed_cases": len(evidence.cases)}


def _unchanged(row):
    return {"schema": QUERY_SCHEMA, "run_key": row["run_key"], "action": "unchanged", "state": row["state"],
            "source_sha256": row["source_sha256"], "completed_cases": row["completed"]}


def _words(values):
    # Decimal strings preserve unsigned words beyond SQLite and JSON consumer integer limits.
    return None if values is None else _json([str(value) for value in values])


def _insert_cases(db, run_key, evidence, offset):
    cases = evidence.cases[offset:]
    db.executemany("INSERT INTO cases VALUES (?, ?, ?, ?, ?, ?, ?, ?)", (
        (run_key, case.index, evidence.fingerprints[case.index], str(case.seed), _words(case.expected),
         case.outcome, case.recorded_outcome, _classification(case)) for case in cases))
    db.executemany("INSERT INTO observations VALUES (?, ?, ?, ?, ?, ?, ?)", (
        (run_key, case.index, ordinal, obs.backend, obs.phase, obs.outcome, _words(obs.values))
        for case in cases for ordinal, obs in enumerate(case.observations)))


def _ingest(db, key, evidence, receipt):
    previous = db.execute("SELECT * FROM runs WHERE run_key = ?", (key,)).fetchone()
    completed = len(evidence.cases)
    offset = 0
    if evidence.state == "final":
        match = db.execute("SELECT run_key FROM runs WHERE state = 'final' AND source_sha256 = ?",
                           (evidence.digest,)).fetchone()
        _require(match is None or match["run_key"] == key,
                 "Final report digest is already bound to a different run key")
    if previous is not None:
        prior = previous["completed"]
        if previous["state"] == evidence.state == "final":
            _require(previous["source_sha256"] == evidence.digest, "Conflicting final report for this run key")
            _require(receipt is None or previous["receipt_sha256"] == receipt.digest,
                     "Conflicting measurement receipt for this final report. Rebuild to change the receipt")
            return _unchanged(previous)
        _require(previous["requested"] == evidence.requested, "Conflicting requested_cases for this run key")
        shared = min(prior, completed)
        expected = tuple(row[0] for row in db.execute(
            "SELECT evidence_sha256 FROM cases WHERE run_key = ? AND case_index < ? ORDER BY case_index",
            (key, shared)))
        _require(expected == evidence.fingerprints[:shared], "Conflicting committed case prefix for this run key")
        if previous["state"] == "final":
            return _unchanged(previous)
        _require(completed >= prior, "Stale checkpoint: completed_cases decreased")
        if evidence.state == "partial" and completed == prior:
            return _unchanged(previous)
        offset = prior

    meta = {} if receipt is None else receipt.values
    compiler = meta.get("compiler") or {}
    columns = dict(
        state=evidence.state, input_schema=evidence.schema, source_path=str(evidence.source),
        source_sha256=evidence.digest, journal_path=str(evidence.journal) if evidence.journal else None,
        journal_prefix_sha256=evidence.journal_digest, receipt_path=str(receipt.path) if receipt else None,
        receipt_sha256=receipt.digest if receipt else None, seed=str(evidence.seed) if evidence.seed is not None else None,
        size=str(evidence.size) if evidence.size is not None else None, lane=evidence.lane,
        requested=evidence.requested, completed=completed, verdict=evidence.verdict,
        run_date=meta.get("run_date"), compiler_tool=compiler.get("tool"), compiler_version=compiler.get("version"),
        compiler_build=compiler.get("build"), target=meta.get("target"), workload=meta.get("workload"),
        coverage=_json(meta["coverage"]) if meta.get("coverage") is not None else None,
        duration=_json(meta["duration"]) if meta.get("duration") is not None else None,
    )
    if previous is None:
        db.execute(f"INSERT INTO runs (run_key, {', '.join(columns)}) VALUES ({', '.join(['?'] * (len(columns) + 1))})",
                   (key, *columns.values()))
        action = "inserted"
    else:
        db.execute(f"UPDATE runs SET {', '.join(f'{column} = ?' for column in columns)} WHERE run_key = ?",
                   (*columns.values(), key))
        action = "finalized" if evidence.state == "final" else "advanced"
    _insert_cases(db, key, evidence, offset)
    return _result(key, action, evidence)


def ingest(database, source, *, run_key, partial=False, measurements=None):
    """Admit one immutable final report or one committed checkpoint snapshot."""
    run_key = _label(run_key, "run key")
    source = _absolute(source)
    _require(source.name == (CHECKPOINT if partial else FINAL),
             f"Expected {CHECKPOINT if partial else FINAL} for the selected ingest mode")
    _require(not partial or measurements is None, "Measurement receipts require a final report")
    database = _absolute(database)
    evidence = _partial(source) if partial else _final(source)
    receipt = None if measurements is None else _receipt(_absolute(measurements), evidence.digest)
    reserved = tuple(source.with_name(name) for name in (FINAL, CHECKPOINT, JOURNAL,
                                                        "campaign.json.tmp", "campaign-progress.json.tmp"))
    _check_destination(database, (*reserved, receipt.path if receipt else None))
    with closing(_connect(database, writable=True)) as db, db:
        db.execute("BEGIN IMMEDIATE")
        _check_schema(db, initialize=True)
        return _ingest(db, run_key, evidence, receipt)


def _rates(counts):
    denominator = sum(counts.values())
    return {**{key: counts[key] for key in CLASSES}, "denominator": denominator,
            "percentages": {key: (100 * counts[key] / denominator if denominator else None) for key in CLASSES}}


def _provenance(row, local_paths):
    sources = {"report" if row["state"] == "final" else "checkpoint":
               {"sha256": row["source_sha256"]}}
    main = next(iter(sources.values()))
    if local_paths:
        main["path"] = row["source_path"]
    for name, column, path in (("journal_prefix", "journal_prefix_sha256", "journal_path"),
                               ("measurements", "receipt_sha256", "receipt_path")):
        if row[column] is not None:
            sources[name] = {"sha256": row[column]}
            if local_paths:
                sources[name]["path"] = row[path]
    return sources


def _run(row, counts, reasons, local_paths):
    compiler = None if row["compiler_build"] is None else {key: row[f"compiler_{key}"] for key in COMPILER_KEYS}
    coverage = json.loads(row["coverage"]) if row["coverage"] is not None else None
    duration = json.loads(row["duration"]) if row["duration"] is not None else None
    item = {key: row[key] for key in ("run_key", "state", "input_schema", "seed", "size", "lane", "verdict",
                                     "requested", "completed", "run_date", "target", "workload")}
    item.update(coverage=coverage, duration=duration, compiler=compiler, rates=_rates(counts),
                unknown_reasons=dict(reasons), provenance=_provenance(row, local_paths))
    item["null_reasons"] = {name: "not_recorded" for name in (
        "seed", "size", "lane", "run_date", "compiler", "target", "workload", "coverage", "duration")
        if item[name] is None}
    if item["verdict"] is None:
        item["null_reasons"]["verdict"] = "partial_run"
    return item


def _series(runs):
    coverage = defaultdict(list)
    duration = defaultdict(list)
    for run in runs:
        missing = [key for key in ("run_date", "compiler", "lane", "target", "workload") if run[key] is None]
        run["series_exclusion_reasons"] = [f"missing_{key}" for key in missing]
        if missing or (run["coverage"] is None and run["duration"] is None):
            continue
        common = {key: run[key] for key in ("compiler", "lane", "target", "workload")}
        point = {key: run[key] for key in ("run_key", "run_date")}
        point["provenance"] = run["provenance"]["measurements"]
        for sample in run["coverage"] or ():
            identity = {**common, **{key: sample[key] for key in COVERAGE_KEYS}}
            coverage[_json(identity)].append({**point, "numerator": sample["numerator"],
                                              "denominator": sample["denominator"], "unit": sample["unit"]})
        if (sample := run["duration"]) is not None:
            identity = {**common, **{key: sample[key] for key in DURATION_KEYS}}
            duration[_json(identity)].append({**point, "value": sample["value"], "unit": sample["unit"]})
    return {name: [{"identity": json.loads(key), "points": series[key]} for key in sorted(series)]
            for name, series in (("coverage", coverage), ("duration", duration))}


def query(database, *, state="final", since=None, until=None, lane=None, compiler_tool=None,
          compiler_version=None, compiler_build=None, local_paths=False):
    """Query a read-only snapshot. Since is inclusive and until is exclusive."""
    _require(state in ("final", "partial", "all"), "Invalid run state")
    since = _date(since, "since") if since is not None else None
    until = _date(until, "until") if until is not None else None
    _require(since is None or until is None or since <= until, "since must not follow until")
    filters = dict(state=state, since=since, until=until, lane=lane, compiler_tool=compiler_tool,
                   compiler_version=compiler_version, compiler_build=compiler_build)
    conditions, parameters = [], []
    for column, value, op in (("state", state if state != "all" else None, "="),
                              ("run_date", since, ">="), ("run_date", until, "<"), ("lane", lane, "="),
                              ("compiler_tool", compiler_tool, "="), ("compiler_version", compiler_version, "="),
                              ("compiler_build", compiler_build, "=")):
        if value is not None:
            conditions.append(f"runs.{column} {op} ?")
            parameters.append(value)
    where = " WHERE " + " AND ".join(conditions) if conditions else ""
    with closing(_connect(_absolute(database), writable=False)) as db, db:
        db.execute("BEGIN")
        _check_schema(db)
        totals = defaultdict(Counter)
        reasons = defaultdict(Counter)
        for key, classification, outcome, count in db.execute(
            "SELECT runs.run_key, classification, outcome, COUNT(*) FROM runs JOIN cases USING (run_key)"
            + where + " GROUP BY runs.run_key, classification, outcome ORDER BY outcome", parameters
        ):
            totals[key][classification] += count
            if classification == "unknown":
                reasons[key][outcome] += count
        rows = db.execute("SELECT * FROM runs" + where + " ORDER BY run_date IS NULL, run_date, run_key", parameters)
        runs = [_run(row, totals[row["run_key"]], reasons[row["run_key"]], local_paths) for row in rows]
    sums, unknowns = Counter(), Counter()
    for key in totals:
        sums.update(totals[key])
        unknowns.update(reasons[key])
    return {"schema": QUERY_SCHEMA, "filters": filters, "rates": _rates(sums), "runs": runs,
            "unknown_reasons": dict(sorted(unknowns.items())), "series": _series(runs)}
