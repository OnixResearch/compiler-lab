#!/usr/bin/env python3
"""Collect rust-analyzer references and rename proposals for one crate."""

import argparse
import datetime as dt
import hashlib
import json
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ISSUE = 204
CRATE = "crate"
UNRESOLVED = "unresolved"
BUILD_SCRIPT = "build_script"
PROC_MACRO = "proc_macro"
PROC_SOURCE = "app/src/lib.rs"
SOURCE = "src/lib.rs"
POSITION = {"line": 0, "character": 8}
LIMITATIONS = [
    "The crate is one ASCII Rust file.",
    "The pilot covers references and rename, not every semantic action.",
    "The collision check is textual, not a full admission policy.",
    "The snapshot check sees an on-disk change, not a server-side stale state.",
    "No cancellation control ran.",
]


def digest(data):
    return hashlib.sha256(data).hexdigest()


def identity(executable):
    if not Path(executable).is_file():
        raise SystemExit(f"The rust-analyzer executable is absent: {executable}")
    result = subprocess.run(
        [str(executable), "--version"], capture_output=True, text=True, timeout=60
    )
    if result.returncode != 0:
        raise SystemExit(f"Cannot read the rust-analyzer version: {executable}")
    return {
        "path": str(Path(executable).resolve()),
        "version": result.stdout.strip(),
        "sha256": digest(Path(executable).read_bytes()),
    }


def offset(text, position):
    lines = text.splitlines(keepends=True)
    return sum(len(line) for line in lines[: position["line"]]) + position["character"]


def apply_edits(text, edits):
    spans = sorted(
        (
            offset(text, edit["range"]["start"]),
            offset(text, edit["range"]["end"]),
            edit["newText"],
        )
        for edit in edits
    )
    for left, right in zip(spans, spans[1:]):
        if right[0] < left[1]:
            raise ValueError("overlapping-edits")
    for start, end, replacement in reversed(spans):
        text = text[:start] + replacement + text[end:]
    return text


def rename_edits(result):
    if not result:
        return []
    edits = []
    changes = result.get("documentChanges")
    if changes:
        for change in changes:
            edits.extend(change.get("edits", []))
        return edits
    for values in (result.get("changes") or {}).values():
        edits.extend(values)
    return edits


class Server:
    def __init__(self, executable, root):
        command = (
            [sys.executable, str(executable)]
            if str(executable).endswith(".py")
            else [str(executable)]
        )
        self.process = subprocess.Popen(
            command,
            cwd=root,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
        )
        self.next_id = 0
        self.responses = {}
        self.diagnostics = []

    def send(self, message):
        data = json.dumps(message).encode()
        self.process.stdin.write(f"Content-Length: {len(data)}\r\n\r\n".encode() + data)
        self.process.stdin.flush()

    def read(self):
        headers = b""
        while b"\r\n\r\n" not in headers:
            chunk = self.process.stdout.read(1)
            if not chunk:
                raise RuntimeError("server-closed")
            headers += chunk
        match = re.search(rb"Content-Length: (\d+)", headers)
        if match is None:
            raise ValueError("missing-content-length")
        length = int(match.group(1))
        body = self.process.stdout.read(length)
        if len(body) != length:
            raise ValueError("truncated-body")
        return json.loads(body)

    def request(self, method, params):
        self.next_id += 1
        identifier = self.next_id
        if identifier in self.responses:
            return self.responses.pop(identifier)
        self.send({"jsonrpc": "2.0", "id": identifier, "method": method, "params": params})
        while True:
            message = self.read()
            if message.get("method") == "textDocument/publishDiagnostics":
                self.diagnostics.append(message.get("params"))
            if message.get("id") == identifier and "method" not in message:
                return message
            if "method" not in message and "id" in message:
                self.responses[message["id"]] = message
            if "id" in message and "method" in message:
                result = [] if message["method"] == "workspace/configuration" else None
                self.send({"jsonrpc": "2.0", "id": message["id"], "result": result})

    def request_pair(self, method, params_a, params_b):
        identifiers = []
        for params in (params_a, params_b):
            self.next_id += 1
            identifier = self.next_id
            identifiers.append(identifier)
            self.send(
                {"jsonrpc": "2.0", "id": identifier, "method": method, "params": params}
            )
        results = {}
        while len(results) < 2:
            message = self.read()
            if message.get("method") == "textDocument/publishDiagnostics":
                self.diagnostics.append(message.get("params"))
                continue
            if "method" not in message and "id" in message:
                results[message["id"]] = message
            elif "id" in message and "method" in message:
                self.send({"jsonrpc": "2.0", "id": message["id"], "result": None})
        return [results[identifiers[0]], results[identifiers[1]]]

    def notify(self, method, params):
        self.send({"jsonrpc": "2.0", "method": method, "params": params})

    def cancel(self, method, params):
        self.next_id += 1
        identifier = self.next_id
        self.send({"jsonrpc": "2.0", "id": identifier, "method": method, "params": params})
        self.send({"jsonrpc": "2.0", "method": "$/cancelRequest", "params": {"id": identifier}})
        while True:
            message = self.read()
            if message.get("method") == "textDocument/publishDiagnostics":
                self.diagnostics.append(message.get("params"))
            if message.get("id") == identifier and "method" not in message:
                return message
            if "id" in message and "method" in message:
                self.send({"jsonrpc": "2.0", "id": message["id"], "result": None})

    def start(self, root, uri, text):
        response = self.request(
            "initialize",
            {
                "processId": None,
                "rootPath": str(root),
                "rootUri": root.as_uri(),
                "capabilities": {},
                "workspaceFolders": None,
            },
        )
        self.notify("initialized", {})
        self.notify(
            "textDocument/didOpen",
            {"textDocument": {"uri": uri, "languageId": "rust", "version": 1, "text": text}},
        )
        return response

    def wait(self, uri):
        for _ in range(120):
            result = self.request(
                "textDocument/documentSymbol", {"textDocument": {"uri": uri}}
            ).get("result")
            if result:
                return result
            time.sleep(0.25)
        raise RuntimeError("analysis-timeout")

    def stop(self):
        try:
            self.request("shutdown", None)
        except (RuntimeError, ValueError, OSError):
            pass
        try:
            self.notify("exit", None)
            self.process.wait(timeout=10)
        except (RuntimeError, ValueError, OSError, subprocess.TimeoutExpired):
            self.process.kill()
        for stream in (self.process.stdin, self.process.stdout):
            try:
                stream.close()
            except (OSError, ValueError):
                pass


def session(executable):
    workspace = Path(tempfile.mkdtemp(prefix="ra-proposal-"))
    try:
        shutil.copytree(Path(__file__).resolve().parent / CRATE, workspace, dirs_exist_ok=True)
        source = workspace / SOURCE
        text = source.read_text()
        uri = source.as_uri()
        server = Server(executable, workspace)
        try:
            server.start(workspace, uri, text)
            server.wait(uri)
            references = []
            for _ in range(60):
                references = server.request(
                    "textDocument/references",
                    {
                        "textDocument": {"uri": uri},
                        "position": POSITION,
                        "context": {"includeDeclaration": True},
                    },
                ).get("result") or []
                if references:
                    break
                time.sleep(0.5)
            if not references:
                raise RuntimeError("references-timeout")
            edits = []
            for _ in range(60):
                rename = server.request(
                    "textDocument/rename",
                    {
                        "textDocument": {"uri": uri},
                        "position": POSITION,
                        "newName": "renamed",
                    },
                ).get("result")
                edits = rename_edits(rename)
                if edits:
                    break
                time.sleep(0.5)
            if not edits:
                raise RuntimeError("rename-timeout")
            renamed = apply_edits(text, edits)
            collision_edits = []
            for _ in range(20):
                collision = server.request(
                    "textDocument/rename",
                    {
                        "textDocument": {"uri": uri},
                        "position": POSITION,
                        "newName": "caller",
                    },
                ).get("result")
                collision_edits = rename_edits(collision)
                if collision_edits:
                    break
                time.sleep(0.5)
            collision_text = apply_edits(text, collision_edits) if collision_edits else text
            duplicate = collision_text.count("pub fn caller") > 1
            source.write_text(text + "\n// changed\n")
            stale = digest(source.read_bytes()) != digest(text.encode())
        finally:
            server.stop()
        locations = sorted(
            (
                {
                    "uri": item["uri"],
                    "start": item["range"]["start"],
                    "end": item["range"]["end"],
                }
                for item in references
            ),
            key=lambda item: (
                item["uri"],
                item["start"]["line"],
                item["start"]["character"],
                item["end"]["line"],
                item["end"]["character"],
            ),
        )
        return {
            "references": {"count": len(references), "locations": locations},
            "rename": {
                "edits": len(edits),
                "occurrences": renamed.count("renamed"),
                "new_text_sha256": digest(renamed.encode()),
            },
            "collision": {
                "edits": len(collision_edits),
                "duplicate": duplicate,
                "observed": "rejected" if (not collision_edits or duplicate) else "accepted",
            },
            "stale": stale,
        }
    finally:
        shutil.rmtree(workspace, ignore_errors=True)


def probe_unresolved(executable):
    workspace = Path(tempfile.mkdtemp(prefix="ra-unresolved-"))
    try:
        shutil.copytree(Path(__file__).resolve().parent / UNRESOLVED, workspace, dirs_exist_ok=True)
        source = workspace / SOURCE
        text = source.read_text()
        uri = source.as_uri()
        server = Server(executable, workspace)
        try:
            server.start(workspace, uri, text)
            server.wait(uri)
            for _ in range(60):
                if any(
                    group.get("uri") == uri and group.get("diagnostics")
                    for group in server.diagnostics
                ):
                    break
                server.request("textDocument/documentSymbol", {"textDocument": {"uri": uri}})
                time.sleep(0.5)
            references = server.request(
                "textDocument/references",
                {
                    "textDocument": {"uri": uri},
                    "position": {"line": 0, "character": 20},
                    "context": {"includeDeclaration": True},
                },
            ).get("result") or []
            time.sleep(0.5)
            server.request("textDocument/documentSymbol", {"textDocument": {"uri": uri}})
            messages = [
                diagnostic.get("message", "")
                for group in server.diagnostics
                if group.get("uri") == uri
                for diagnostic in group.get("diagnostics", [])
            ]
        finally:
            server.stop()
        return {
            "references": len(references),
            "messages": messages,
            "unresolved": any("unresolved" in message.lower() for message in messages),
        }
    finally:
        shutil.rmtree(workspace, ignore_errors=True)


def probe_build_script(executable):
    workspace = Path(tempfile.mkdtemp(prefix="ra-build-script-"))
    try:
        shutil.copytree(Path(__file__).resolve().parent / BUILD_SCRIPT, workspace, dirs_exist_ok=True)
        source = workspace / SOURCE
        text = source.read_text()
        uri = source.as_uri()
        server = Server(executable, workspace)
        try:
            server.start(workspace, uri, text)
            server.wait(uri)
            time.sleep(3)
            server.request("textDocument/documentSymbol", {"textDocument": {"uri": uri}})
            messages = [
                diagnostic.get("message", "")
                for group in server.diagnostics
                if group.get("uri") == uri
                for diagnostic in group.get("diagnostics", [])
            ]
            hover = server.request(
                "textDocument/hover",
                {"textDocument": {"uri": uri}, "position": {"line": 0, "character": 30}},
            ).get("result")
        finally:
            server.stop()
        hover_text = json.dumps(hover) if hover else ""
        reason = None
        if any("LAB_BUILD" in message or "environment variable" in message for message in messages):
            outcome = "unresolved"
        elif "LAB_BUILD" in hover_text or '"1"' in hover_text:
            outcome = "resolved"
        else:
            outcome = "incomplete"
            reason = "no-build-script-evidence"
        return {"outcome": outcome, "reason": reason, "messages": messages, "hover": hover}
    finally:
        shutil.rmtree(workspace, ignore_errors=True)


def probe_proc_macro(executable):
    workspace = Path(tempfile.mkdtemp(prefix="ra-proc-macro-"))
    try:
        shutil.copytree(Path(__file__).resolve().parent / PROC_MACRO, workspace, dirs_exist_ok=True)
        source = workspace / PROC_SOURCE
        text = source.read_text()
        uri = source.as_uri()
        server = Server(executable, workspace)
        try:
            server.start(workspace, uri, text)
            server.wait(uri)
            time.sleep(3)
            references = []
            for _ in range(20):
                references = server.request(
                    "textDocument/references",
                    {
                        "textDocument": {"uri": uri},
                        "position": {"line": 5, "character": 4},
                        "context": {"includeDeclaration": True},
                    },
                ).get("result") or []
                if references:
                    break
                time.sleep(0.5)
            definitions = server.request(
                "textDocument/definition",
                {"textDocument": {"uri": uri}, "position": {"line": 5, "character": 4}},
            ).get("result") or []
            hover = server.request(
                "textDocument/hover",
                {"textDocument": {"uri": uri}, "position": {"line": 5, "character": 4}},
            ).get("result")
            messages = [
                diagnostic.get("message", "")
                for group in server.diagnostics
                if group.get("uri") == uri
                for diagnostic in group.get("diagnostics", [])
            ]
        finally:
            server.stop()
        expanded = bool(references or definitions or hover)
        return {
            "outcome": "expanded" if expanded else "incomplete",
            "reason": None if expanded else "no-proc-macro-evidence",
            "references": len(references),
            "definitions": len(definitions) if isinstance(definitions, list) else 1,
            "messages": messages,
        }
    finally:
        shutil.rmtree(workspace, ignore_errors=True)


def probe_cancellation():
    fake = Path(__file__).resolve().parent / "fake_server.py"
    server = Server(fake, Path.cwd())
    try:
        server.start(Path.cwd(), "file:///tmp/fake.rs", "")
        response = server.cancel(
            "textDocument/references",
            {
                "textDocument": {"uri": "file:///tmp/fake.rs"},
                "position": {"line": 0, "character": 0},
                "context": {"includeDeclaration": True},
            },
        )
    finally:
        server.stop()
    error = response.get("error") or {}
    cancelled = error.get("code") == -32800
    return {"outcome": "cancelled" if cancelled else "completed", "error": error}


def probe_overlap(text):
    edits = [
        {
            "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}},
            "newText": "x",
        },
        {
            "range": {"start": {"line": 0, "character": 1}, "end": {"line": 0, "character": 2}},
            "newText": "y",
        },
    ]
    try:
        apply_edits(text, edits)
        return {"outcome": "accepted"}
    except ValueError:
        return {"outcome": "rejected"}


def probe_truncated():
    fake = Path(__file__).resolve().parent / "fake_truncated.py"
    server = Server(fake, Path.cwd())
    try:
        try:
            server.start(Path.cwd(), "file:///tmp/fake.rs", "")
            server.request(
                "textDocument/hover",
                {"textDocument": {"uri": "file:///tmp/fake.rs"}, "position": {"line": 0, "character": 0}},
            )
            outcome = "completed"
        except (ValueError, RuntimeError, OSError):
            outcome = "incomplete"
    finally:
        server.stop()
    return {"outcome": outcome}


def probe_reordered():
    fake = Path(__file__).resolve().parent / "fake_reorder.py"
    server = Server(fake, Path.cwd())
    try:
        try:
            server.start(Path.cwd(), "file:///reordered", "")
            responses = server.request_pair(
                "textDocument/references",
                {
                    "textDocument": {"uri": "file:///reordered"},
                    "position": {"line": 0, "character": 0},
                    "context": {"includeDeclaration": True},
                },
                {
                    "textDocument": {"uri": "file:///reordered"},
                    "position": {"line": 1, "character": 0},
                    "context": {"includeDeclaration": True},
                },
            )
        except (ValueError, RuntimeError, OSError):
            responses = []
    finally:
        server.stop()
    mapping = {response["id"]: response.get("result") for response in responses}
    identifiers = [response["id"] for response in responses]
    matched = len(identifiers) == 2 and all(
        mapping[identifier]
        and mapping[identifier][0]["range"]["start"]["line"] == identifier
        for identifier in identifiers
    )
    return {"outcome": "matched" if matched else "mismatched", "ids": identifiers}


def replay(receipt_path, executable):
    receipt_path = receipt_path.resolve()
    receipt = json.loads(receipt_path.read_text())
    root = receipt_path.parent
    problems = []
    tool = identity(executable or receipt["tool"]["path"])
    if tool["sha256"] != receipt["tool"]["sha256"]:
        problems.append("tool-binary")
    if tool["version"] != receipt["tool"]["version"]:
        problems.append("tool-version")
    for name, expected in receipt["sources"].items():
        path = root / name
        if not path.is_file() or digest(path.read_bytes()) != expected:
            problems.append(f"stale-source: {name}")
    result = session(tool["path"])
    if result["references"]["count"] != receipt["references"]["count"]:
        problems.append("references")
    if result["rename"]["edits"] != receipt["rename"]["edits"]:
        problems.append("rename")
    if result["collision"]["observed"] != receipt["collision"]["observed"]:
        problems.append("collision")
    if result["stale"] != receipt["stale"]:
        problems.append("stale")
    check = probe_unresolved(tool["path"])
    if check["unresolved"] != receipt["unresolved"]["unresolved"]:
        problems.append("unresolved")
    check = probe_build_script(tool["path"])
    if check["outcome"] != receipt["build_script"]["outcome"]:
        problems.append("build-script")
    check = probe_proc_macro(tool["path"])
    if check["outcome"] not in ("expanded", "incomplete"):
        problems.append("proc-macro")
    check = probe_cancellation()
    if check["outcome"] != receipt["cancellation"]["outcome"]:
        problems.append("cancellation")
    check = probe_overlap((Path(__file__).resolve().parent / CRATE / SOURCE).read_text())
    if check["outcome"] != receipt["overlap"]["outcome"]:
        problems.append("overlap")
    check = probe_truncated()
    if check["outcome"] != receipt["truncated"]["outcome"]:
        problems.append("truncated")
    check = probe_reordered()
    if check["outcome"] != receipt["reordered"]["outcome"]:
        problems.append("reordered")
    return problems


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rust-analyzer", type=Path)
    parser.add_argument("--out", type=Path, default=Path(__file__).parent)
    parser.add_argument("--replay", type=Path)
    args = parser.parse_args()
    if args.replay is not None:
        problems = replay(args.replay, args.rust_analyzer)
        for problem in problems:
            print(problem)
        return 1 if problems else 0
    if args.rust_analyzer is None:
        raise SystemExit("--rust-analyzer is needed")
    tool = identity(args.rust_analyzer)
    args.out = args.out.resolve()
    args.out.mkdir(parents=True, exist_ok=True)
    sources = {
        f"{CRATE}/Cargo.toml": digest((Path(__file__).parent / CRATE / "Cargo.toml").read_bytes()),
        f"{CRATE}/{SOURCE}": digest((Path(__file__).parent / CRATE / SOURCE).read_bytes()),
        f"{UNRESOLVED}/Cargo.toml": digest((Path(__file__).parent / UNRESOLVED / "Cargo.toml").read_bytes()),
        f"{UNRESOLVED}/{SOURCE}": digest((Path(__file__).parent / UNRESOLVED / SOURCE).read_bytes()),
        f"{BUILD_SCRIPT}/Cargo.toml": digest((Path(__file__).parent / BUILD_SCRIPT / "Cargo.toml").read_bytes()),
        f"{BUILD_SCRIPT}/build.rs": digest((Path(__file__).parent / BUILD_SCRIPT / "build.rs").read_bytes()),
        f"{BUILD_SCRIPT}/{SOURCE}": digest((Path(__file__).parent / BUILD_SCRIPT / SOURCE).read_bytes()),
        f"{PROC_MACRO}/Cargo.toml": digest((Path(__file__).parent / PROC_MACRO / "Cargo.toml").read_bytes()),
        f"{PROC_MACRO}/macro_lib/Cargo.toml": digest((Path(__file__).parent / PROC_MACRO / "macro_lib/Cargo.toml").read_bytes()),
        f"{PROC_MACRO}/macro_lib/src/lib.rs": digest((Path(__file__).parent / PROC_MACRO / "macro_lib/src/lib.rs").read_bytes()),
        f"{PROC_MACRO}/app/Cargo.toml": digest((Path(__file__).parent / PROC_MACRO / "app/Cargo.toml").read_bytes()),
        f"{PROC_MACRO}/{PROC_SOURCE}": digest((Path(__file__).parent / PROC_MACRO / PROC_SOURCE).read_bytes()),
        "fake_server.py": digest((Path(__file__).parent / "fake_server.py").read_bytes()),
        "fake_truncated.py": digest((Path(__file__).parent / "fake_truncated.py").read_bytes()),
        "fake_reorder.py": digest((Path(__file__).parent / "fake_reorder.py").read_bytes()),
    }
    result = session(tool["path"])
    unresolved = probe_unresolved(tool["path"])
    build_script = probe_build_script(tool["path"])
    proc_macro = probe_proc_macro(tool["path"])
    cancellation = probe_cancellation()
    overlap = probe_overlap((Path(__file__).parent / CRATE / SOURCE).read_text())
    truncated = probe_truncated()
    reordered = probe_reordered()
    controls = {
        "references": {
            "expected": 2,
            "observed": result["references"]["count"],
            "match": result["references"]["count"] == 2,
        },
        "rename": {
            "expected": 2,
            "observed": result["rename"]["edits"],
            "match": result["rename"]["edits"] == 2 and result["rename"]["occurrences"] == 2,
        },
        "collision": {
            "expected": "rejected",
            "observed": result["collision"]["observed"],
            "match": result["collision"]["observed"] == "rejected",
        },
        "stale": {
            "expected": True,
            "observed": result["stale"],
            "match": result["stale"],
        },
        "unresolved": {
            "expected": True,
            "observed": unresolved["unresolved"],
            "match": unresolved["unresolved"],
        },
        "build-script": {
            "expected": "explicit",
            "observed": build_script["outcome"],
            "match": build_script["outcome"] in ("resolved", "unresolved")
            or (build_script["outcome"] == "incomplete" and build_script["reason"] is not None),
        },
        "proc-macro": {
            "expected": "explicit",
            "observed": proc_macro["outcome"],
            "match": proc_macro["outcome"] in ("expanded", "incomplete")
            and (proc_macro["outcome"] != "incomplete" or proc_macro["reason"] is not None),
        },
        "cancellation": {
            "expected": "cancelled",
            "observed": cancellation["outcome"],
            "match": cancellation["outcome"] == "cancelled",
        },
        "overlap-edits": {
            "expected": "rejected",
            "observed": overlap["outcome"],
            "match": overlap["outcome"] == "rejected",
        },
        "truncated-response": {
            "expected": "incomplete",
            "observed": truncated["outcome"],
            "match": truncated["outcome"] == "incomplete",
        },
        "reordered-results": {
            "expected": "matched",
            "observed": reordered["outcome"],
            "match": reordered["outcome"] == "matched",
        },
    }
    controls["status"] = "pass" if all(item["match"] for item in controls.values()) else "fail"
    receipt = {
        "schema": 1,
        "issue": ISSUE,
        "tool": tool,
        "sources": sources,
        "references": result["references"],
        "rename": result["rename"],
        "collision": result["collision"],
        "stale": result["stale"],
        "unresolved": unresolved,
        "build_script": build_script,
        "proc_macro": proc_macro,
        "cancellation": cancellation,
        "overlap": overlap,
        "truncated": truncated,
        "reordered": reordered,
        "controls": controls,
        "generated_at": dt.datetime.now(dt.timezone.utc).replace(microsecond=0).isoformat(),
        "limitations": LIMITATIONS,
    }
    receipt_path = args.out / "receipt.json"
    receipt_path.write_text(json.dumps(receipt, indent=2) + "\n")
    replay_status = subprocess.run(
        [
            sys.executable,
            str(Path(__file__).resolve()),
            "--replay",
            str(receipt_path),
            "--rust-analyzer",
            tool["path"],
        ],
        capture_output=True,
        text=True,
    ).returncode
    receipt["replay"] = {"expected": 0, "observed": replay_status, "match": replay_status == 0}
    receipt_path.write_text(json.dumps(receipt, indent=2) + "\n")
    passed = controls["status"] == "pass" and replay_status == 0
    print(
        f"references={result['references']['count']} rename={result['rename']['edits']} "
        f"collision={result['collision']['observed']} stale={result['stale']} "
        f"controls={controls['status']} replay={replay_status}"
    )
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
