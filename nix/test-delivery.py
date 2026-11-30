#!/usr/bin/env python3
"""Exercise delivery identity checks without a hosted runner or Docker."""

import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import tarfile
import tempfile
from types import SimpleNamespace
import unittest

ROOT = Path(__file__).resolve().parent
VERSION = "0.1.1"
REVISION = "a" * 40


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, ROOT / file)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


native = load("delivery_native", "delivery-native.py")
image = load("delivery_image", "delivery-image/verify.py")


class DeliveryTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.work = Path(tmp.name)

    def test_native_archive_requires_original_name_and_hash(self):
        target = "x86_64-unknown-linux-gnu"
        archive = self.work / native.archive_name(target, VERSION, REVISION)
        original = b"example archive bytes"
        archive.write_bytes(original)
        digest = native.sha256(archive)
        checksum = self.work / "SHA256SUMS"
        checksum.write_text(f"{digest}  {archive.name}\n")
        args = SimpleNamespace(input=self.work, target=target, version=VERSION,
                               revision=REVISION, expected_digest=digest)
        native.controls(args)
        self.assertEqual(archive.read_bytes(), original)
        self.assertEqual(checksum.read_text(), f"{digest}  {archive.name}\n")

    def test_oci_checks_manifest_and_layer_bytes(self):
        files = {}

        def blob(data, kind):
            digest = hashlib.sha256(data).hexdigest()
            files["blobs/sha256/" + digest] = data
            return {"digest": "sha256:" + digest, "size": len(data), "mediaType": kind}

        def encode(value):
            return json.dumps(value).encode()

        config = blob(encode({
            "os": "linux", "architecture": "amd64", "config": {"Labels": {
                "org.opencontainers.image.revision": REVISION,
                "org.opencontainers.image.version": VERSION,
            }},
        }), "application/vnd.oci.image.config.v1+json")
        layer = blob(b"original layer", "application/vnd.oci.image.layer.v1.tar")
        manifest = blob(encode({"schemaVersion": 2, "config": config, "layers": [layer]}), image.OCI_MANIFEST)
        files["index.json"] = encode({"schemaVersion": 2, "manifests": [manifest]})
        files["oci-layout"] = encode({"imageLayoutVersion": "1.0.0"})

        def archive(name):
            path = self.work / name
            with tarfile.open(path, "x:") as tar:
                for filename, data in files.items():
                    entry = tarfile.TarInfo(filename)
                    entry.size = len(data)
                    tar.addfile(entry, io.BytesIO(data))
            return path

        original = archive("original.oci.tar")
        args = SimpleNamespace(archive=original, revision=REVISION, version=VERSION, expected=manifest["digest"])
        identity = image.image_identity(original, REVISION, VERSION, args.expected)
        self.assertEqual(identity["config"], config["digest"])
        image.controls(args)
        files["blobs/sha256/" + layer["digest"][7:]] = b"modified layer"
        with self.assertRaisesRegex(ValueError, "wrong OCI blob digest"):
            image.image_identity(archive("different.oci.tar"), REVISION, VERSION, args.expected)
        self.assertEqual(image.image_identity(original, REVISION, VERSION, args.expected), identity)

    def test_doctor_version_only_is_not_a_fixture_pass(self):
        data = image.pins()
        lane = "javascript"
        probe = data["probes"][lane]
        version = data["node"]["version"]
        row = dict(lane=lane, fixture=probe["fixture"], path=probe["tool"], stage="verify",
                   outcome="pass", expected=42, actual=42, version=f"v{version}\n")
        report = dict(schema=1, mode="probe", lab_version=VERSION, lanes=[row])
        image.probe_report(report, lane, probe, version, VERSION)
        row.update(stage="version", actual=None)
        with self.assertRaisesRegex(ValueError, "wrong doctor fixture result"):
            image.probe_report(report, lane, probe, version, VERSION)

    @unittest.skipUnless(os.environ.get("DELIVERY_CLI"), "set DELIVERY_CLI to a local CLI for replay")
    def test_native_core_fixture(self):
        fixture = self.work / "core"
        fixture.mkdir()
        native.write_json(fixture / "case.json", native.CASE)
        native.write_json(fixture / "config.json", native.CONFIG)
        native.replay_fixture(Path(os.environ["DELIVERY_CLI"]).resolve(), fixture, self.work)


if __name__ == "__main__":
    unittest.main()
