#!/usr/bin/env python3
"""Check compiled unsafe sites in the owned Rust modules.

CI runs this check on Linux x86-64 and macOS arm64. The native build checks
JIT and Unix process code. The second Clippy pass adds cfg(coverage) to check
the live LLVM reader. The instrumented test checks runtime linkage and access.
External macro expansions and text inside fixtures do not count as sites.
"""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
LINTS = (
    "clippy::undocumented_unsafe_blocks",
    "clippy::missing_safety_doc",
    "unsafe_op_in_unsafe_fn",
)
FLAGS = [arg for lint in LINTS for arg in ("--force-warn", lint)]
OWNED = {"src/engine.rs", "src/coverage_runtime.rs", "src/process.rs", "src/main.rs"}


def owned(filename):
    path = (ROOT / filename).resolve()
    if not path.is_relative_to(ROOT):
        return False
    name = path.relative_to(ROOT).as_posix()
    return name in OWNED or (name.startswith("src/engine/") and path.suffix == ".rs")


def messages(argv, env=None, *, raw=False):
    diagnostics = []
    stream = {"stderr" if raw else "stdout": subprocess.PIPE}
    with subprocess.Popen(argv, cwd=ROOT, env=env, text=True, **stream) as child:
        for line in child.stderr if raw else child.stdout:
            try:
                item = json.loads(line)
            except json.JSONDecodeError:
                sys.stderr.write(line)
                continue
            if item.get("reason") == "compiler-message":
                diagnostics.append(item["message"])
            elif item.get("$message_type") == "diagnostic":
                diagnostics.append(item)
    return child.returncode, diagnostics


def findings(diagnostics, includes):
    return [
        item
        for item in diagnostics
        if (item.get("code") or {}).get("code") in LINTS
        and any(span["is_primary"] and includes(span["file_name"]) for span in item["spans"])
    ]


def display(items):
    for item in items:
        rendered = item.get("rendered")
        sys.stderr.write(rendered or f"{item['message']}\n")


def self_test():
    fixture = '''
#![allow(clippy::undocumented_unsafe_blocks, clippy::missing_safety_doc)]
const _: &str = r#"pub unsafe fn fake() { unsafe {} }"#;

fn documented() -> u8 {
    let byte = 1;
    // SAFETY: The pointer refers to the initialized local byte.
    unsafe { *std::ptr::addr_of!(byte) }
}

/// # Safety
/// The caller must supply a pointer to a readable byte.
pub unsafe fn documented_api(ptr: *const u8) -> u8 {
    // SAFETY: The caller guarantees a readable byte for the duration of the call.
    unsafe { *ptr }
}

pub unsafe fn missing_contract() {}

#[cfg(coverage)]
fn missing_block() -> u8 {
    let byte = 1;
    unsafe { *std::ptr::addr_of!(byte) }
}
'''
    with tempfile.TemporaryDirectory(prefix="unsafe-boundaries-") as tmp:
        path = Path(tmp) / "control.rs"
        path.write_text(fixture)
        expected = {
            "clippy::missing_safety_doc": "pub unsafe fn missing_contract",
            "clippy::undocumented_unsafe_blocks": "unsafe { *std::ptr::addr_of!(byte) }",
        }
        status, diagnostics = messages(
            [
                "clippy-driver", "--crate-type=lib", "--edition=2024", "--emit=metadata",
                "--error-format=json", "--cfg=coverage", "--out-dir", tmp, *FLAGS, str(path),
            ],
            raw=True,
        )
        found = findings(diagnostics, lambda name: Path(name) == path)
        actual = {
            item["code"]["code"]: [span["line_start"] for span in item["spans"] if span["is_primary"]]
            for item in found
        }
        lines = fixture.splitlines()
        expected_lines = {
            lint: [max(n for n, line in enumerate(lines, 1) if text in line)]
            for lint, text in expected.items()
        }
        if status or actual != expected_lines or len(found) != len(expected):
            display(diagnostics)
            print(f"unsafe lint control: expected {expected_lines}, got {actual}", file=sys.stderr)
            return 1
    print("Unsafe lint control passed: missing rationale and caller obligations detected.")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true", help="run only the focused lint control")
    if parser.parse_args().self_test:
        return self_test()
    if self_test():
        return 1
    for coverage in (False, True):
        env = os.environ.copy()
        argv = ["cargo", "clippy", "--locked", "--all-targets", "--message-format=json"]
        if coverage:
            # Check the live reader without linking the LLVM profile runtime.
            flags = env.get("CARGO_ENCODED_RUSTFLAGS")
            if flags is None:
                flags = "\x1f".join(env.get("RUSTFLAGS", "").split())
            env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(filter(None, (flags, "--cfg=coverage")))
        status, diagnostics = messages([*argv, "--", *FLAGS], env=env)
        if status:
            display(item for item in diagnostics if item["level"] in ("error", "failure-note"))
            return status
        found = findings(diagnostics, owned)
        if found:
            display(found)
            return 1
        print(f"Unsafe boundary lint passed ({'cfg(coverage)' if coverage else 'default cfg'}).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
