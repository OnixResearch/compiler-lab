"""Check model words and HotSpot method records as separate evidence."""

from itertools import zip_longest
import re
from xml.etree import ElementTree

METHOD = "Case generated (JJ)J"
WORD = re.compile(rb"0|[1-9][0-9]{0,19}")
U64_MAX = (1 << 64) - 1


def compare_words(stdout, expected):
    """Compare whole decimal lines in order. Never discard a diagnostic line."""
    # r[impl hotspot_method.shared_class]
    lines = stdout.splitlines()
    matched = 0
    first = None
    for row, (line, word) in enumerate(zip_longest(lines, expected)):
        if line is None:
            reason, value = "missing-word", None
        elif not WORD.fullmatch(line) or int(line) > U64_MAX:
            reason, value = "invalid-word", line[:80].decode("ascii", "backslashreplace")
        else:
            value = int(line)
            if value == word:
                matched += 1
                continue
            reason = "extra-word" if word is None else "wrong-word"
        if first is None:
            first = {"row": row, "reason": reason, "expected": word, "observed": value}
    return {"status": "match" if first is None else "mismatch", "expected_words": len(expected),
            "output_lines": len(lines), "matched_words": matched, "first_difference": first}


def compilation(path, pid):
    """Read the runtime event stream, not the compiler task plans."""
    # r[impl hotspot_method.installation]
    try:
        root = ElementTree.parse(path).getroot()
    except FileNotFoundError:
        return {"status": "unavailable", "detail": "No compilation log"}
    except (ElementTree.ParseError, OSError) as error:
        return {"status": "unverified", "detail": str(error)}
    if root.tag != "hotspot_log" or not pid or root.get("process") != str(pid):
        return {"status": "unverified", "detail": "The log does not identify this JVM process"}
    streams = root.findall("tty")
    if (len(streams) != 1 or streams[0].find("tty_done") is None
            or not len(root) or root[-1].tag != "hotspot_log_done"):
        return {"status": "unverified", "detail": "Incomplete HotSpot log"}

    entries = {}
    for event in streams[0]:
        attrs = event.attrib
        if attrs.get("compile_kind", "normal") != "normal" or "osr_bci" in attrs:
            continue
        cid = attrs.get("compile_id", "")
        if event.tag == "nmethod" and attrs.get("method") == METHOD and attrs.get("compiler") == "c2":
            if not re.fullmatch(r"[1-9][0-9]*", cid) or cid in entries:
                return {"status": "unverified", "detail": "No unique compile ID for the target installation"}
            entries[cid] = {"method": METHOD, "compiler": "c2", "entry_kind": "normal", "compile_id": cid,
                            "stamp": attrs.get("stamp"), "events": []}
        elif (event.tag in {"uncommon_trap", "make_not_entrant"} and cid in entries
              and attrs.get("compiler", "c2") == "c2"):
            entries[cid]["events"].append({"kind": event.tag, **attrs})
    return {"status": "installed" if entries else "not-recorded", "process": pid,
            "vm": (root.findtext("vm_version/name") or "").strip(),
            "release": (root.findtext("vm_version/release") or "").strip(), "installations": list(entries.values())}
