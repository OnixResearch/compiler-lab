"""Fetch only the pinned upstream control sources. Do not fetch production proofs."""

import argparse
import concurrent.futures
import hashlib
import io
import json
from pathlib import Path
import tarfile
import urllib.request


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--pins", type=Path, default=Path(__file__).with_name("pins.json"))
    args = parser.parse_args()
    pins = json.loads(args.pins.read_text())
    args.out.mkdir(parents=True, exist_ok=False)
    base = "https://raw.githubusercontent.com/theorem-labs/oss-verify-proofs/" + pins["commit"] + "/"
    dependency = pins["python_dependency"]
    with urllib.request.urlopen(dependency["url"], timeout=60) as response:
        archive = response.read(dependency["bytes"] + 1)
    if len(archive) != dependency["bytes"] or hashlib.sha256(archive).hexdigest() != dependency["sha256"]:
        raise ValueError("The Python dependency hash differs")
    members = {}
    with tarfile.open(fileobj=io.BytesIO(archive), mode="r:gz") as package:
        for name, pin in pins["files"].items():
            if "member" in pin:
                member = package.getmember(pin["member"])
                if not member.isfile() or member.size != pin["bytes"]:
                    raise ValueError("The Python package member differs")
                with package.extractfile(member) as source:
                    members[name] = source.read(pin["bytes"] + 1)

    def fetch(entry):
        name, pin = entry
        relative = Path(name)
        if relative.is_absolute() or ".." in relative.parts:
            raise ValueError("The source path is not safe")
        if name in members:
            content = members[name]
        else:
            with urllib.request.urlopen(base + name, timeout=60) as response:
                content = response.read(pin["bytes"] + 1)
        if len(content) != pin["bytes"] or hashlib.sha256(content).hexdigest() != pin["sha256"]:
            raise ValueError("The source hash differs: " + name)
        path = args.out / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content)

    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        list(pool.map(fetch, pins["files"].items()))
    print("Pinned source files:", len(pins["files"]))


if __name__ == "__main__":
    main()
