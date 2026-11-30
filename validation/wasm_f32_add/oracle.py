#!/usr/bin/env python3
"""Build the f32_add oracle from the verified SoftFloat 3e release."""

import argparse
import hashlib
import io
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import urllib.request
import zipfile

LANE = Path(__file__).resolve().parent
DEFAULT_ROOT = LANE.parents[1] / ".tools" / "wasm-f32-add"
URL = "https://www.jhauser.us/arithmetic/SoftFloat-3e.zip"
ARCHIVE_SHA256 = "21130ce885d35c1fe73fc1e1bf2244178167e05c6747cad5f450cc991714c746"
SPECIALIZATION = "8086-SSE"
PLATFORM = "build/Linux-x86_64-GCC"  # Little-endian integers and GCC-compatible intrinsics.
FLAGS = ["-std=c11", "-O2", "-DSOFTFLOAT_FAST_INT64", "-DINLINE_LEVEL=5",
         f"-I{PLATFORM}", f"-Isource/{SPECIALIZATION}", "-Isource/include"]
SOURCES = [f"source/{name}.c" for name in (
    "f32_add", "s_addMagsF32", "s_subMagsF32", "s_normRoundPackToF32", "s_roundPackToF32",
    "s_shiftRightJam32", "softfloat_state", f"{SPECIALIZATION}/s_propagateNaNF32UI",
    f"{SPECIALIZATION}/softfloat_raiseFlags",
)]
BINARY = "f32-add-oracle"


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def recipe():
    return {"release": "3e", "url": URL, "archive_sha256": ARCHIVE_SHA256,
            "specialization": SPECIALIZATION, "platform": PLATFORM, "flags": FLAGS,
            "sources": SOURCES, "rounding": "softfloat_round_near_even",
            "driver_sha256": digest(LANE / "driver.c")}


def load(root):
    """Refuse stale settings and binaries before an oracle call."""
    record = json.loads((root / "build.json").read_bytes())
    binary = (root / BINARY).resolve(strict=True)
    if record["recipe"] != recipe() or digest(binary) != record["executable_sha256"]:
        raise ValueError("SoftFloat settings or executable digest differ from the build record")
    return binary, record


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, help="Use a local release ZIP instead of the official download")
    parser.add_argument("--cc", default="cc")
    parser.add_argument("--out", type=Path, default=DEFAULT_ROOT)
    args = parser.parse_args()
    cc = shutil.which(args.cc)
    if not cc or sys.byteorder != "little":
        parser.exit(1, "This build needs a little-endian host and a GCC-compatible C compiler.\n")
    cc = str(Path(cc).absolute())  # Preserve cc driver symlink names.
    if args.archive:
        data = args.archive.read_bytes()
    else:
        with urllib.request.urlopen(URL, timeout=45) as response:
            data = response.read()
    if hashlib.sha256(data).hexdigest() != ARCHIVE_SHA256:
        parser.exit(1, "SoftFloat 3e archive digest mismatch.\n")
    root = args.out.resolve()
    root.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=root) as temp:
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            archive.extractall(temp)  # Only after verification of the entire release archive.
        source = Path(temp) / "SoftFloat-3e"
        shutil.copyfile(LANE / "driver.c", source / "driver.c")
        subprocess.run([cc, *FLAGS, "driver.c", *SOURCES, "-o", BINARY], cwd=source, timeout=120, check=True)
        version = subprocess.check_output([cc, "--version"], text=True, timeout=10).splitlines()[0]
        build = {"recipe": recipe(), "cc": {"version": version, "sha256": digest(cc)},
                 "executable_sha256": digest(source / BINARY)}
        (source / BINARY).replace(root / BINARY)
        (root / "build.json").write_text(json.dumps(build, indent=2) + "\n")
    print(f"SoftFloat 3e: {root / BINARY} sha256 {build['executable_sha256']}")


if __name__ == "__main__":
    main()
