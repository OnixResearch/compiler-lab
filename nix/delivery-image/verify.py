#!/usr/bin/env python3
"""Verify pinned inputs, a single-platform OCI archive, and doctor reports."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tarfile
import urllib.request

ROOT = Path(__file__).resolve().parent
OCI_INDEX = "application/vnd.oci.image.index.v1+json"
OCI_MANIFEST = "application/vnd.oci.image.manifest.v1+json"
ACCEPT = ", ".join((OCI_INDEX, OCI_MANIFEST, "application/vnd.docker.distribution.manifest.list.v2+json",
                    "application/vnd.docker.distribution.manifest.v2+json"))


def need(condition, message):
    if not condition:
        raise ValueError(message)


def sha256(file):
    h = hashlib.sha256()
    for buf in iter(lambda: file.read(1 << 20), b""):
        h.update(buf)
    return "sha256:" + h.hexdigest()


def pins():
    return json.loads((ROOT / "pins.json").read_text())


def get_json(url, headers=None, digest=None):
    with urllib.request.urlopen(urllib.request.Request(url, headers=headers or {}), timeout=30) as r:
        raw = r.read()
    if digest is not None:
        need("sha256:" + hashlib.sha256(raw).hexdigest() == digest, f"wrong registry digest: {url}")
    return json.loads(raw)


def verify_pins(_args):
    data = pins()
    need(data["platform"] == "linux/amd64", "wrong input platform")
    recipe = re.findall(r"^FROM (\S+)", (ROOT / "Dockerfile").read_text(), re.M)
    refs = []
    for name in ("node", "gcc"):
        pin = data[name]
        refs.append(f"docker.io/library/{name}:{pin['tag']}@{pin['manifest']}")
        token = get_json(f"https://auth.docker.io/token?service=registry.docker.io&scope=repository:library/{name}:pull")
        headers = {"Authorization": "Bearer " + token["token"], "Accept": ACCEPT}
        registry = f"https://registry-1.docker.io/v2/library/{name}"
        index = get_json(registry + "/manifests/" + pin["index"], headers, pin["index"])
        amd64 = [m["digest"] for m in index["manifests"] if m.get("platform", {}).get("os") == "linux"
                 and m["platform"]["architecture"] == "amd64"]
        need(amd64 == [pin["manifest"]], f"wrong registry platform manifest: {name}")
        manifest = get_json(registry + "/manifests/" + pin["manifest"], headers, pin["manifest"])
        need(manifest["config"]["digest"] == pin["config"], f"wrong registry config: {name}")
        config = get_json(registry + "/blobs/" + pin["config"], headers, pin["config"])
        need((config["os"], config["architecture"]) == ("linux", "amd64"), f"wrong registry platform: {name}")
        need(f"{name.upper()}_VERSION={pin['version']}" in config["config"]["Env"], f"wrong version pin: {name}")
        print(f"{name} {pin['version']} linux/amd64 {pin['manifest']}")
    need(recipe == refs, "Dockerfile input pins do not match pins.json")


def image_identity(path, revision, version, expected=None):
    need(path.is_file(), f"missing OCI archive: {path}")
    with tarfile.open(path, "r:") as tar:
        def member(name):
            entry = tar.getmember(name)
            need(entry.isfile(), f"wrong OCI file type: {name}")
            return entry

        def read_json(name):
            with tar.extractfile(member(name)) as f:
                return json.load(f)

        def blob(descriptor, parse=False):
            digest = descriptor["digest"]
            need(re.fullmatch(r"sha256:[a-f0-9]{64}", digest), f"wrong blob digest format: {digest}")
            entry = member("blobs/sha256/" + digest.split(":", 1)[1])
            need(entry.size == descriptor["size"], f"wrong OCI blob size: {digest}")
            with tar.extractfile(entry) as f:
                need(sha256(f) == digest, f"wrong OCI blob digest: {digest}")
            return read_json(entry.name) if parse else None

        names = tar.getnames()
        need(len(names) == len(set(names)), "duplicate OCI members")
        need(read_json("oci-layout") == {"imageLayoutVersion": "1.0.0"}, "wrong OCI layout")
        index = read_json("index.json")
        need(index["schemaVersion"] == 2 and len(index["manifests"]) == 1, "expected a single OCI image")
        descriptor = index["manifests"][0]
        digest = descriptor["digest"]
        need(expected is None or digest == expected, f"wrong OCI manifest digest: {digest}")
        need(descriptor["mediaType"] == OCI_MANIFEST, "wrong OCI manifest type")
        manifest = blob(descriptor, parse=True)
        need(manifest["schemaVersion"] == 2 and manifest["layers"], "wrong OCI manifest schema")
        config = blob(manifest["config"], parse=True)
        need((config["os"], config["architecture"]) == ("linux", "amd64"), "wrong OCI platform")
        labels = config["config"]["Labels"]
        need(labels["org.opencontainers.image.revision"] == revision, "wrong OCI revision")
        need(labels["org.opencontainers.image.version"] == version, "wrong OCI version")
        for layer in manifest["layers"]:
            blob(layer)
        return {"manifest": digest, "config": manifest["config"]["digest"], "archive": path.name,
                "platform": "linux/amd64", "revision": revision, "version": version}


def inspect(args):
    receipt = image_identity(args.archive, args.revision, args.version, args.expected)
    with args.archive.open("rb") as f:
        receipt["archive_sha256"] = sha256(f)
    need(args.archive_sha is None or receipt["archive_sha256"] == args.archive_sha, "wrong OCI archive SHA-256")
    print(json.dumps(receipt, sort_keys=True))


def controls(args):
    need(re.fullmatch(r"sha256:[a-f0-9]{64}", args.expected or ""), "controls need the accepted digest")
    wrong = "sha256:" + ("0" if args.expected[7] != "0" else "1") + args.expected[8:]
    for path, expected, detail in (
        (args.archive.with_name(args.archive.name + ".absent"), args.expected, "missing OCI archive"),
        (args.archive, wrong, "wrong OCI manifest digest"),
    ):
        try:
            image_identity(path, args.revision, args.version, expected)
        except ValueError as error:
            need(detail in str(error), f"wrong refusal: {error}")
            print(f"Accepted refusal: {error}")
        else:
            raise ValueError(f"missing refusal: {detail}")


def probe_report(report, lane, probe, tool_version, lab_version):
    need(report["schema"] == 1 and report["mode"] == "probe" and report["lab_version"] == lab_version
         and len(report["lanes"]) == 1, f"wrong doctor report identity: {lane}")
    row = report["lanes"][0]
    need(row["lane"] == lane and row["fixture"] == probe["fixture"] and row["path"] == probe["tool"]
         and row["outcome"] == "pass" and row["stage"] == "verify" and row["expected"] == 42
         and row["actual"] == 42, f"wrong doctor fixture result: {lane}: {row}")
    version = (row["version"] or "").splitlines()
    exact = (version == ["v" + tool_version] if lane == "javascript" else
             bool(version and re.search(r"(?<![\d.])" + re.escape(tool_version) + r"(?![\d.])", version[0])))
    need(exact, f"wrong doctor tool version: {lane}: {version}")


def run_probes(args):
    data = pins()
    expected_fixture = {"c": "fixture.c", "cpp": "fixture.cpp", "javascript": "fixture.js"}
    need({lane: probe["fixture"] for lane, probe in data["probes"].items()} == expected_fixture,
         "wrong image probe set")
    base = ["docker", "run", "--rm", "--pull=never", "--platform=linux/amd64", "--network=none",
            "--read-only", "--tmpfs", "/tmp:rw,exec,nosuid,nodev,mode=1777,size=64m", "--cap-drop=ALL",
            "--security-opt=no-new-privileges", "--user=65532:65532"]
    args.output.mkdir()

    def run(name, options, command):
        with (args.output / name).open("w") as out:
            subprocess.run([*base, *options, args.image, *command], stdout=out, check=True, timeout=60)
        return (args.output / name).read_text()

    version = run("version.txt", [], ["--version"])
    need(version.strip() == f"compiler-lab {args.version}", f"wrong CLI version: {version}")
    run("tool-closure.txt", ["--entrypoint=/opt/compiler-lab/check-tools.sh"],
        [data["gcc"]["version"], data["node"]["version"]])
    for lane, probe in data["probes"].items():
        text = run(f"{lane}.json", [], ["doctor", "--probe", lane, "--format", "json", probe["option"], probe["tool"]])
        probe_report(json.loads(text), lane, probe, data[probe["source"]]["version"], args.version)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(required=True)
    commands.add_parser("pins").set_defaults(run=verify_pins)
    for name, operation in (("inspect", inspect), ("controls", controls)):
        subparser = commands.add_parser(name)
        subparser.add_argument("--archive", type=Path, required=True)
        subparser.add_argument("--revision", required=True)
        subparser.add_argument("--version", required=True)
        subparser.add_argument("--expected")
        subparser.add_argument("--archive-sha")
        subparser.set_defaults(run=operation)
    probes = commands.add_parser("probes")
    probes.add_argument("--image", required=True)
    probes.add_argument("--version", required=True)
    probes.add_argument("--output", type=Path, required=True)
    probes.set_defaults(run=run_probes)
    args = parser.parse_args()
    try:
        args.run(args)
    except (KeyError, ValueError, OSError, subprocess.SubprocessError, tarfile.TarError) as error:
        parser.exit(1, f"OCI delivery: {error}\n")


if __name__ == "__main__":
    main()
