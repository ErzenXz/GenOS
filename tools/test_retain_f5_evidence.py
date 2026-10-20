"""Regression tests for lost/truncated/falsified F5 evidence retention."""
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from retain_f5_evidence import inspect, retain, verify
from test_cpu_paging import STATUS_ID
from test_kernel_elf import CAPABILITIES_ID, START_ID
from test_irq_guards_harness import good


class RetainedF5Tests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.source = self.root / "source"
        self.source.mkdir()
        qmp = [{"QMP": {}}, {"return": {}, "id": CAPABILITIES_ID},
               {"event": "RESUME"}, {"return": {}, "id": START_ID},
               {"return": {"status": "running", "running": True}, "id": STATUS_ID}]
        files = {"serial.log": good("irq-network"), "build.log": "compiled\n",
                 "qemu.log": "", "qmp.json": json.dumps(qmp), "qemu-command.json": "[]\n",
                 "fixture.patch": "fixture\n"}
        for name, content in files.items():
            (self.source / name).write_text(content)
        self.manifest = {"status": "passed", "source_clean": True,
                         "reference_profile": "genos-q35-tcg-v4",
                         "image_sha256": "b" * 64, "firmware_sha256": "c" * 64,
                         "profile_sha256": "d" * 64,
                         "reference_environment_match": True, "commit": "a" * 40,
                         "case": "irq-network", "files_sha256": {
                             name: hashlib.sha256(content.encode()).hexdigest()
                             for name, content in files.items()}}
        self.manifest["fixture_sha256"] = self.manifest["files_sha256"]["fixture.patch"]
        self.write_manifest()

    def write_manifest(self):
        (self.source / "manifest.json").write_text(json.dumps(self.manifest))

    def test_retention_survives_source_removal_and_refuses_replacement(self):
        destination = self.root / "retained"
        retain(self.source, destination, "guards")
        target = destination / "guards/irq-network"
        self.assertEqual(inspect(target, "guards")[0], "irq-network")
        for path in self.source.iterdir():
            path.unlink()
        self.source.rmdir()
        self.assertEqual(inspect(target, "guards")[0], "irq-network")
        with self.assertRaises(ValueError):
            retain(target, destination, "guards")

    def test_failed_dirty_wrong_profile_and_case_are_not_qualification(self):
        for key, value in [("status", "failed"), ("status", "incomplete"),
                           ("source_clean", False), ("reference_environment_match", False),
                           ("commit", "main"), ("case", "not-a-case")]:
            old = self.manifest[key]
            self.manifest[key] = value
            self.write_manifest()
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                inspect(self.source, "guards")
            self.manifest[key] = old

    def test_missing_or_truncated_raw_file_cannot_repeat_previous_availability_error(self):
        for name in ["serial.log", "build.log", "qemu.log", "qmp.json", "fixture.patch"]:
            path = self.source / name
            saved = path.read_bytes()
            path.unlink()
            with self.subTest(name=name), self.assertRaises(ValueError):
                inspect(self.source, "guards")
            path.write_bytes(saved + b"changed")
            with self.assertRaises(ValueError):
                inspect(self.source, "guards")
            path.write_bytes(saved)

    def test_omitted_hash_path_traversal_symlink_and_size_budget_fail(self):
        hashes = self.manifest["files_sha256"]
        saved = dict(hashes)
        del hashes["serial.log"]
        self.write_manifest()
        with self.assertRaises(ValueError):
            inspect(self.source, "guards")
        hashes.update(saved)
        hashes["../outside"] = "0" * 64
        self.write_manifest()
        with self.assertRaises(ValueError):
            inspect(self.source, "guards")
        del hashes["../outside"]
        self.write_manifest()
        serial = self.source / "serial.log"
        serial.rename(self.root / "outside")
        serial.symlink_to(self.root / "outside")
        with self.assertRaises(ValueError):
            inspect(self.source, "guards")
        serial.unlink()
        (self.root / "outside").rename(serial)
        with patch("retain_f5_evidence.MAX_FILE_BYTES", 1), self.assertRaises(ValueError):
            inspect(self.source, "guards")

    def test_matching_hash_does_not_make_fabricated_serial_proof_pass(self):
        path = self.source / "serial.log"
        path.write_text(good("irq-network") + "continued\n")
        self.manifest["files_sha256"]["serial.log"] = hashlib.sha256(path.read_bytes()).hexdigest()
        self.write_manifest()
        with self.assertRaises(ValueError):
            inspect(self.source, "guards")

    def test_failed_copy_removes_partial_destination(self):
        destination = self.root / "retained"
        with patch("retain_f5_evidence.shutil.copyfile", side_effect=OSError("disk full")):
            with self.assertRaises(OSError):
                retain(self.source, destination, "guards")
        self.assertFalse((destination / "guards/irq-network").exists())
        retain(self.source, destination, "guards")
        with self.assertRaises(ValueError):
            verify(destination)


if __name__ == "__main__":
    unittest.main()
