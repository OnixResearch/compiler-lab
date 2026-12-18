"""Print the compiler-lab executable from a Cargo JSON build report."""

import json
import sys


def main():
    paths = [
        message["executable"]
        for message in map(json.loads, sys.stdin)
        if message["reason"] == "compiler-artifact"
        and message["target"]["name"] == "compiler-lab"
        and message["target"]["kind"] == ["bin"]
        and message.get("executable")
    ]
    if len(paths) != 1:
        sys.exit(f"Expected one compiler-lab executable from Cargo. Found {len(paths)}.")
    print(paths[0])


if __name__ == "__main__":
    main()
