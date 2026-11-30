"""Measure a symbol extent in a retained x86-64 relocatable object."""

import hashlib
import json
import subprocess


def _require(condition, detail):
    if not condition:
        raise ValueError(detail)


def _uint(value):
    _require(type(value) is int and 0 <= value < 1 << 64, "invalid unsigned integer")
    return value


def _name(field):
    name = field["Name"]
    _require(isinstance(name, str), "invalid name")
    return name


def _list(value):
    _require(isinstance(value, list), "expected a list")
    return value


def _table(section, width, rows):
    _require(_uint(section["EntrySize"]) == width and
             _uint(section["Size"]) == width * len(rows), "incomplete table")


def _relocations(groups, sections, symtab, symbols, target, start, end):
    expected = {i for i, sec in enumerate(sections) if sec["Type"]["Value"] in (4, 9)}
    records = []
    for group in _list(groups):
        i = _uint(group["SectionIndex"])
        _require(i in expected, "duplicate or unsupported relocation section")
        expected.remove(i)
        sec = sections[i]
        dest = _uint(sec["Info"])
        _require(0 < dest < len(sections) and _uint(sec["Link"]) == symtab,
                 "invalid relocation section links")
        rela = sec["Type"]["Value"] == 4
        rows = _list(group["Relocs"])
        _table(sec, 24 if rela else 16, rows)
        for row in rows:
            rel = row["Relocation"]
            offset = _uint(rel["Offset"])
            symbol_index = _uint(rel["Symbol"]["Value"])
            symbol = _name(rel["Symbol"])
            kind = _name(rel["Type"])
            _require(symbol_index < len(symbols) and offset < sections[dest]["Size"],
                     "invalid relocation index or offset")
            _require(rela == ("Addend" in rel), "invalid relocation addend field")
            if rela:
                addend = rel["Addend"]
                _require(type(addend) is int and -(1 << 63) <= addend < 1 << 64,
                         "invalid relocation addend")
            if dest == target and start <= offset < end:
                record = {"offset": offset, "type": kind, "symbol": symbol,
                          "symbol_index": symbol_index}
                if rela:
                    record["addend"] = addend
                records.append(record)
    _require(not expected, "incomplete relocation inspection")
    return records


def _extent(data, doc, entry):
    header = doc["ElfHeader"]
    ident = header["Ident"]
    _require(header["Type"] == "Relocatable (0x1)" and
             _uint(header["Machine"]["Value"]) == 62 and
             _uint(ident["Class"]["Value"]) == 2 and
             _uint(ident["DataEncoding"]["Value"]) == 1,
             "expected a little-endian ELF64 x86-64 relocatable object")

    sections = [row["Section"] for row in _list(doc["Sections"])]
    _require(header["SectionHeaderCount"] == str(len(sections)), "incomplete section table")
    symtabs = []
    for i, sec in enumerate(sections):
        _require(_uint(sec["Index"]) == i, "invalid section index")
        kind = _uint(sec["Type"]["Value"])
        size = _uint(sec["Size"])
        offset = _uint(sec["Offset"])
        if kind not in (0, 8):  # SHT_NULL and SHT_NOBITS do not describe file data.
            _require(offset + size <= len(data), "section outside object")
        if kind == 2:
            symtabs.append(i)
        _require(kind != 11, "dynamic symbol table not supported")
    _require(len(symtabs) == 1, "expected one symbol table")
    symbols = [row["Symbol"] for row in _list(doc["Symbols"])]
    _table(sections[symtabs[0]], 24, symbols)
    matches = [sym for sym in symbols if _name(sym["Name"]) == entry]
    _require(len(matches) == 1, "entry absent or ambiguous")
    sym = matches[0]
    target = _uint(sym["Section"]["Value"])
    _require(_uint(sym["Type"]["Value"]) == 2 and 0 < target < min(len(sections), 0xff00),
             "entry is not a defined function")
    sec = sections[target]
    flags = _uint(sec["Flags"]["Value"])
    _require(sec["Type"]["Value"] == 1 and flags & 4 and not flags & 0x800,
             "expected an uncompressed executable PROGBITS section")
    start, size = _uint(sym["Value"]), _uint(sym["Size"])
    end = start + size
    _require(size > 0 and end <= sec["Size"], "invalid function extent")
    base = sec["Offset"]
    code = memoryview(data)[base + start:base + end]
    return {
        "section": {"index": target, "name": _name(sec["Name"]), "bytes": sec["Size"],
                    "file_offset": base},
        "function": {"offset": start, "bytes": size, "sha256": hashlib.sha256(code).hexdigest()},
        "relocations": _relocations(doc["Relocations"], sections, symtabs[0], symbols,
                                    target, start, end),
    }


def measure_object(path, entry, readobj, timeout):
    # r[impl function_bytes.bound_extent]
    result = {"entry": entry, "status": "unavailable"}
    try:
        data = path.read_bytes()
        result.update(object_bytes=len(data), object_sha256=hashlib.sha256(data).hexdigest())
        _require(data.startswith(b"\x7fELF"), "expected an ELF object")
        _require(readobj is not None, "llvm-readobj unavailable")
        done = subprocess.run([readobj, "--elf-output-style=JSON", "--file-header", "--sections",
                               "--symbols", "--relocations", "--expand-relocs", "-"],
                              input=data, capture_output=True, timeout=timeout)
        _require(not done.returncode and not done.stderr.strip(),
                 done.stderr.decode(errors="replace").strip()[:500] or "llvm-readobj failed")
        docs = _list(json.loads(done.stdout))
        _require(len(docs) == 1, "expected one inspected object")
        result.update(_extent(data, docs[0], entry), status="measured")
    except (OSError, subprocess.TimeoutExpired, ValueError, KeyError, TypeError) as exc:
        result["detail"] = str(exc)
    return result
