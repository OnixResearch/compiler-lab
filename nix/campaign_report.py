"""Load complete schema-1 compiler-lab campaign evidence.

Use ``load_campaign_report(path)`` with a campaign.json path. Use
``parse_campaign_report(data)`` with the same UTF-8 bytes used for a content
hash. Both return a CampaignReport or raise CampaignReportError. Neither
function opens a journal, a checkpoint, or a retained bundle.

``counts`` and ``outcome`` retain the producer's totals and verdict.
``cases`` is in report order. Each Case retains its ``recorded_outcome`` and
exposes its projected ``outcome``, ``category``, and cause observation index.
The projection gives failure precedence over unresolved observations, even
for a report from the older first-non-pass producer. Seeds and word vectors
are Python integers. ``raw`` fields retain JSON evidence and extensions.
"""

from dataclasses import dataclass
import json
import math
from pathlib import Path
import re
from typing import Any, Literal
from urllib.parse import quote, urlsplit


U64_MAX = (1 << 64) - 1
U32_MAX = (1 << 32) - 1
UNRESOLVED = frozenset({"unavailable", "unverified"})
COMPARISON_FAILURES = frozenset({"mismatch", "oracle_disagreement"})
ERRORS = frozenset({"compiler_failure", "execution_failure", "timeout", "storage_limit",
                    "invalid_output", "harness_error"})
OUTCOMES = UNRESOLVED | COMPARISON_FAILURES | ERRORS | {"pass"}
Category = Literal["pass", "failure", "skipped", "error"]
JsonObject = dict[str, Any]


class CampaignReportError(ValueError):
    """The input cannot supply complete, consistent campaign evidence."""


@dataclass(frozen=True)
class Location:
    uri: str
    line: int
    column: int | None


@dataclass(frozen=True)
class Observation:
    backend: str
    phase: str
    outcome: str
    values: tuple[int, ...] | None
    note: str
    location: Location | None
    raw: JsonObject


@dataclass(frozen=True)
class Case:
    index: int
    seed: int
    expected: tuple[int, ...]
    observations: tuple[Observation, ...]
    recorded_outcome: str
    outcome: str
    category: Category
    cause_index: int | None
    detail: str | None
    raw: JsonObject


@dataclass(frozen=True)
class Counts:
    requested: int
    completed: int
    passed: int
    failed: int
    unverified: int


@dataclass(frozen=True)
class CampaignReport:
    schema: int
    seed: int
    size: int
    lane: str
    counts: Counts
    outcome: str
    detail: str | None
    cases: tuple[Case, ...]
    raw: JsonObject


@dataclass(frozen=True)
class _Verdict:
    outcome: str
    cause_index: int | None

    @property
    def category(self) -> Category:
        if self.outcome == "pass":
            return "pass"
        if self.outcome in UNRESOLVED:
            return "skipped"
        if self.outcome in COMPARISON_FAILURES:
            return "failure"
        return "error"


def _require(condition: bool, message: str) -> None:
    if not condition:
        raise CampaignReportError(message)


def _object(value: Any, field: str) -> JsonObject:
    _require(isinstance(value, dict), f"{field} must be an object")
    return value


def _text(value: Any, field: str, *, nonempty: bool = False) -> str:
    _require(isinstance(value, str) and (not nonempty or bool(value)),
             f"{field} must be {'a nonempty' if nonempty else 'a'} string")
    return value


def _integer(value: Any, field: str, maximum: int = U64_MAX) -> int:
    _require(type(value) is int and 0 <= value <= maximum,
             f"{field} must be an unsigned integer no greater than {maximum}")
    return value


def _schema(obj: JsonObject, field: str) -> int:
    schema = obj.get("schema")
    _require(type(schema) is int and schema == 1, f"Unsupported {field} schema: {schema!r}")
    return schema


def _outcome(value: Any, field: str, *, legacy_case: bool = False) -> str:
    _require(isinstance(value, str)
             and (value in OUTCOMES or (legacy_case and value == "failure")),
             f"Unsupported {field} outcome: {value!r}")
    return value


def _words(value: Any, field: str) -> tuple[int, ...]:
    _require(isinstance(value, list), f"{field} must be a word array")
    return tuple(_integer(word, field) for word in value)


def _detail(obj: JsonObject, field: str) -> str | None:
    return _text(obj["detail"], f"{field}.detail") if "detail" in obj else None


def _location(value: Any) -> Location | None:
    # The optional location is explicit evidence. Invalid coordinates do not
    # justify a partial location or a replacement from a diagnostic string.
    if not isinstance(value, dict):
        return None
    uri = value.get("uri")
    if "path" in value and "uri" not in value:
        path = value["path"]
        if not isinstance(path, str) or not path.strip() or any(ord(c) < 32 for c in path):
            return None
        try:
            uri = quote(path, safe="/")
        except UnicodeError:
            return None
    elif "path" in value:
        return None
    line, column = value.get("start_line"), value.get("start_column")
    if (type(line) is not int or not 1 <= line <= U32_MAX
            or ("start_column" in value and
                (type(column) is not int or not 1 <= column <= U32_MAX))):
        return None
    if (not isinstance(uri, str) or not uri or
            not re.fullmatch(r"[A-Za-z0-9._~:/?\[\]@!$&'()*+,;=%-]+", uri) or
            re.search(r"%(?![0-9A-Fa-f]{2})", uri)):
        return None
    try:
        parts = urlsplit(uri)
    except ValueError:
        return None
    if not parts.path or (not parts.scheme and ":" in parts.path.split("/", 1)[0]):
        return None
    return Location(uri, line, column)


def _observation(value: Any, field: str) -> Observation:
    obj = _object(value, field)
    outcome = _outcome(obj.get("outcome"), field)
    values = obj.get("values")
    for key in ("process", "compile_process", "rust_run"):
        if obj.get(key) is not None:
            _object(obj[key], f"{field}.{key}")
    return Observation(
        _text(obj.get("backend"), f"{field}.backend", nonempty=True),
        _text(obj.get("phase"), f"{field}.phase", nonempty=True), outcome,
        _words(values, f"{field}.values") if values is not None else None,
        _text(obj.get("note"), f"{field}.note"), _location(obj.get("location")), obj,
    )


def _case(value: Any, index: int, seed: int) -> tuple[Case, _Verdict, _Verdict]:
    field = f"results[{index}]"
    obj = _object(value, field)
    _schema(obj, field)
    _require(_integer(obj.get("seed"), f"{field}.seed") == ((seed + index) & U64_MAX),
             f"{field}.seed conflicts with the campaign seed and case order")
    expected = _words(obj.get("expected"), f"{field}.expected")
    _require(bool(expected), f"{field}.expected must not be empty")
    recorded = _outcome(obj.get("outcome"), field, legacy_case=True)
    _require(type(obj.get("passed")) is bool and obj["passed"] == (recorded == "pass"),
             f"{field}.passed conflicts with its outcome")
    compilation = _object(obj.get("compilations", {}), f"{field}.compilations")
    items = obj.get("observations")
    _require(isinstance(items, list), f"{field}.observations must be an array")
    observations = tuple(_observation(item, f"{field}.observations[{i}]")
                         for i, item in enumerate(items))
    first_fail = first_nonpass = None
    has_values = False
    checks_passed = True
    for i, item in enumerate(observations):
        if item.outcome == "pass":
            if item.values is not None:
                _require(item.values == expected, f"{field}.observations[{i}] pass conflicts with its words")
                has_values = True
            if item.backend.startswith("clif-checked-"):
                record = _object(compilation.get(item.backend, {}), f"{field}.compilations.{item.backend}")
                checks_passed &= (record.get("profile") == "checked" and all(
                    record.get(key) == "pass"
                    for key in ("ir_verification", "allocation_checking", "compilation")))
            continue
        if first_nonpass is None:
            first_nonpass = i
        if item.outcome not in UNRESOLVED and first_fail is None:
            first_fail = i

    if first_nonpass is None:
        if has_values and checks_passed:
            current = legacy = _Verdict("pass", None)
        else:
            current = _Verdict("unverified", None)
            legacy = _Verdict("failure", None)
    else:
        cause = first_fail if first_fail is not None else first_nonpass
        current = _Verdict(observations[cause].outcome, cause)
        legacy = _Verdict(observations[first_nonpass].outcome, first_nonpass)
    _require(recorded in (current.outcome, legacy.outcome),
             f"{field}.outcome conflicts with its observations")
    projected = legacy if recorded == "failure" else current
    return Case(index, obj["seed"], expected, observations, recorded, projected.outcome,
                projected.category, projected.cause_index, _detail(obj, field), obj), current, legacy


def _matches(cases: tuple[Case, ...], verdicts: tuple[_Verdict, ...], counts: Counts,
             outcome: str, *, legacy: bool) -> bool:
    if any(case.recorded_outcome != verdict.outcome for case, verdict in zip(cases, verdicts)):
        return False
    passed = sum(v.category == "pass" for v in verdicts)
    unverified = sum(v.category == "skipped" for v in verdicts)
    if (passed, counts.completed - passed - unverified, unverified) != (
            counts.passed, counts.failed, counts.unverified):
        return False
    if legacy:
        # The older campaign outcome ignored case-only failures.
        expected = next((v.outcome for v in verdicts if v.cause_index is not None), "pass")
    else:
        expected = next((v.outcome for v in verdicts if v.category in ("failure", "error")), None)
        if expected is None:
            expected = next((v.outcome for v in verdicts if v.category == "skipped"), "pass")
    return outcome == expected


def _validate_groups(obj: JsonObject) -> None:
    for name in ("failure_groups", "failure_subgroups"):
        for key, members in _object(obj.get(name, {}), name).items():
            _require(isinstance(members, list) and all(isinstance(member, str) for member in members),
                     f"{name}.{key} must be an array of bundle names")
    for key, entry in _object(obj.get("failure_signatures", {}), "failure_signatures").items():
        field = f"failure_signatures.{key}"
        signature = _object(entry, field)
        if signature.get("witness") is not None:
            witness = _object(signature["witness"], f"{field}.witness")
            for name in ("input", "expected_window", "actual_window"):
                if witness.get(name) is not None:
                    _words(witness[name], f"{field}.witness.{name}")


def _unique_object(pairs: list[tuple[str, Any]]) -> JsonObject:
    obj = dict(pairs)
    if len(obj) != len(pairs):
        raise CampaignReportError("Duplicate JSON object key")
    return obj


def _invalid_number(value: str) -> Any:
    raise CampaignReportError(f"Non-finite JSON number: {value}")


def _finite_float(value: str) -> float:
    result = float(value)
    return result if math.isfinite(result) else _invalid_number(value)


def parse_campaign_report(data: bytes) -> CampaignReport:
    """Validate final report bytes without access to the original directory."""
    try:
        obj = _object(json.loads(data.decode("utf-8"), object_pairs_hook=_unique_object,
                                 parse_constant=_invalid_number, parse_float=_finite_float), "campaign")
    except (ValueError, RecursionError) as error:
        raise CampaignReportError(f"Invalid campaign JSON: {error}") from error
    schema = _schema(obj, "campaign")
    _require("status" not in obj, "A checkpoint is not a final campaign report")
    config = _object(obj.get("config"), "config")
    _schema(config, "campaign configuration")
    lane = _text(config.get("lane"), "config.lane", nonempty=True)
    seed = _integer(obj.get("seed"), "seed")
    size = _integer(obj.get("size"), "size")
    counts = Counts(*(_integer(obj.get(f"{key}_cases"), f"{key}_cases", U32_MAX)
                      for key in ("requested", "completed", "passed", "failed", "unverified")))
    _require(0 < counts.requested == counts.completed, "The campaign is incomplete")
    _require(counts.passed + counts.failed + counts.unverified == counts.completed,
             "Campaign counters do not sum to completed_cases")
    results = obj.get("results")
    _require(isinstance(results, list) and len(results) == counts.completed,
             "The result count conflicts with completed_cases")
    outcome = _outcome(obj.get("outcome"), "campaign")
    cases, current, legacy = zip(*(_case(item, index, seed) for index, item in enumerate(results)))
    _require(_matches(cases, current, counts, outcome, legacy=False)
             or _matches(cases, legacy, counts, outcome, legacy=True),
             "Campaign outcome, case verdicts, or counters conflict with the recorded evidence")
    _validate_groups(obj)
    return CampaignReport(schema, seed, size, lane, counts, outcome, _detail(obj, "campaign"), cases, obj)


def load_campaign_report(path: str | Path) -> CampaignReport:
    """Read and validate a file named campaign.json."""
    path = Path(path)
    _require(path.name == "campaign.json", "Use the final campaign.json, not a checkpoint or journal")
    try:
        _require(path.is_file(), "No final campaign.json at this path")
        return parse_campaign_report(path.read_bytes())
    except (OSError, CampaignReportError) as error:
        raise CampaignReportError(f"{path}: {error}") from error
