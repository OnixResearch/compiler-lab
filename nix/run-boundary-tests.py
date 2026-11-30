"""Run this checkout's boundary suite. A filter that selects no tests must not pass."""

from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def main():
    args = sys.argv[1:]
    command = ["cargo", "test", "--locked", "--test", "source_languages", "--", "--ignored", *args]
    last = b""
    with subprocess.Popen(command, cwd=ROOT, stdout=subprocess.PIPE) as cargo:
        for line in cargo.stdout:
            sys.stdout.buffer.write(line)
            sys.stdout.buffer.flush()
            if line.strip():
                last = line.strip()
        status = cargo.wait()
    if status:
        return status if status > 0 else 128 - status

    # The pinned libtest prints the final count in both pretty and terse mode.
    last = re.sub(rb"\x1b\[[0-9;]*m", b"", last)
    if re.match(rb"^test result: ok\. [1-9][0-9]* passed; 0 failed;", last):
        return 0
    if not last.startswith(b"test result:") and any(arg in ("--list", "--help", "-h") for arg in args):
        return 0
    print("No passing boundary test in the harness result. Use --list to check the filter.", file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main())
