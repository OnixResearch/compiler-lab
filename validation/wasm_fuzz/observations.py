"""Compare one export call. Never treat process failure as an integer."""

import re
import subprocess
from pathlib import Path

LANE = Path(__file__).resolve().parent
ROOT = LANE.parent.parent
TYPED_F = LANE / "fixtures" / "typed-f.wat"
FUEL = 10_000
CALLS = (("f", [3, 5], 32), ("f", [0, 0], 32), ("g", [7], 64))
ENGINES = ("cranelift", "winch", "wasmi")


def text(data):
    return (data or b"").decode("utf-8", errors="replace")


def run(command, timeout, stdin=None):
    try:
        result = subprocess.run(
            command, cwd=ROOT, input=stdin, capture_output=True, timeout=timeout, check=False
        )
        return {"exit": result.returncode, "stdout": text(result.stdout), "stderr": text(result.stderr)}
    except subprocess.TimeoutExpired as error:
        return {"exit": None, "error": "timeout", "stdout": text(error.stdout), "stderr": text(error.stderr)}
    except OSError as error:
        return {"exit": None, "error": "unavailable", "stdout": "", "stderr": str(error)}


def observe(process, engine, export, bits):
    """Keep the process record separate from the typed result."""
    status = process["exit"]
    if status is None:
        return {"kind": process["error"]}
    if status == 0:
        lines = process["stdout"].splitlines()
        if engine == "wasmi" and len(lines) == 2 and re.fullmatch(
            r"fuel consumed: [0-9]+, fuel remaining: [0-9]+", lines[0]
        ):
            lines = lines[1:]
        if len(lines) == 1 and re.fullmatch(r"-?[0-9]{1,20}", lines[0]):
            value = int(lines[0])
            if -(1 << (bits - 1)) <= value < (1 << bits):
                return {"kind": "word", "value": value % (1 << bits)}
        return {"kind": "invalid-result"}
    if status > 0:
        lines = process["stderr"].rstrip().splitlines()
        cause = lines[-1].strip() if lines else ""
        if engine == "wasmi":
            if cause == "Error: failed to instantiate and start the Wasm module: all fuel consumed by WebAssembly":
                return {"kind": "fuel"}
            prefix = f"Error: failed during execution of {export}: "
            cause = cause[len(prefix):] if cause.startswith(prefix) else ""
        else:
            match = re.fullmatch(r"(?:[0-9]+: )?wasm trap: (.+)", cause)
            cause = match[1] if match else ""
        if cause == "all fuel consumed by WebAssembly":
            return {"kind": "fuel"}
        if cause == "wasm `unreachable` instruction executed":
            return {"kind": "trap", "trap": "unreachable"}
    return {"kind": "engine-error"}


def invoke(tools, engine, module, call, fuel, timeout, typed=False):
    export, args, bits = call
    if engine == "wasmi":
        command = [tools[engine], "--fuel", str(fuel)]
    else:
        command = [tools["wasmtime"], "run", "-C", f"compiler={engine}", "-W", f"fuel={fuel}"]
        if typed:
            command.extend(["--preload", f"candidate={module}"])
            module = TYPED_F
    process = run([*command, "--invoke", export, str(module), *map(str, args)], timeout)
    return {**process, **observe(process, engine, export, bits)}


def verdict(results):
    comparable = set()
    limited = False
    for result in results:
        kind = result["kind"]
        if kind == "word":
            comparable.add((kind, result["value"]))
        elif kind == "trap":
            comparable.add((kind, result["trap"]))
        elif kind == "fuel":
            limited = True
        else:
            return "error"
    if len(comparable) > 1:
        return "mismatch"
    if limited:
        return "inconclusive-fuel"
    return "matched-" + comparable.pop()[0]


def call_row(tools, module, call, timeout, fuel=FUEL):
    results = {engine: invoke(tools, engine, module, call, fuel, timeout) for engine in ENGINES}
    export, args, bits = call
    return {"export": export, "args": args, "bits": bits, "engines": results, "verdict": verdict(results.values())}


def fault_words(reference, candidate):
    if reference["kind"] != "word" or candidate["kind"] != "word":
        return None
    if reference["value"] != candidate["value"]:
        return None  # A real disagreement is not evidence for the planted fault.
    return {"cranelift": reference["value"], "winch": candidate["value"],
            "altered_winch": (candidate["value"] + 1) % (1 << 32)}


def fault_probe(tools, module, timeout):
    # Link the candidate to a typed import. A float that prints as 3 is not an i32.
    results = {engine: invoke(tools, engine, module, CALLS[0], FUEL, timeout, typed=True)
               for engine in ("cranelift", "winch")}
    return {"engines": results, "words": fault_words(results["cranelift"], results["winch"])}
