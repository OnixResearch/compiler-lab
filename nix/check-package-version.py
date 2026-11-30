"""Check a release executable against the version in Cargo metadata."""

import argparse
import json
from pathlib import Path
import subprocess
import sys


MANIFEST = Path(__file__).resolve().parents[1] / "Cargo.toml"


def check(executable):
    metadata = subprocess.run(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1",
         "--manifest-path", str(MANIFEST)],
        cwd=MANIFEST.parent, check=True, capture_output=True, text=True, timeout=60,
    )
    package = next(
        (package for package in json.loads(metadata.stdout)["packages"]
         if Path(package["manifest_path"]).resolve() == MANIFEST),
        None,
    )
    if package is None:
        raise ValueError(f"Cargo metadata does not identify {MANIFEST}")
    expected = f"{package['name']} {package['version']}"
    result = subprocess.run(
        [str(executable), "--version"], check=True, capture_output=True, text=True, timeout=10,
    )
    actual = result.stdout.rstrip("\r\n")
    if actual != expected:
        raise ValueError(f"{executable}: expected {expected!r} from {MANIFEST}, got {actual!r}")
    print(f"{executable}: {expected}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    args = parser.parse_args()
    try:
        check(args.executable.absolute())
    except subprocess.CalledProcessError as error:
        print(f"{error.cmd[0]}: exit {error.returncode}: {error.stderr.strip()}", file=sys.stderr)
        return 1
    except (OSError, ValueError, subprocess.TimeoutExpired) as error:
        print(error, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
