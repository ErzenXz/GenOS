"""Historical manifest coverage and the four retained raw guard transcripts."""
from hashlib import sha256
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import release_protection as audit


class ProtectionAuditTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.directory = audit.ROOT / "docs/evidence/f4-unsafe"
        index = json.loads((cls.directory / "index.json").read_text())
        path = cls.directory / "protection-manifests.txt"
        if sha256(path.read_bytes()).hexdigest() != index["files_sha256"][path.name]:
            raise ValueError("historical matrix changed")
        cls.records = audit.read_matrix(path)
        cls.commit = index["source_commit"]

    def test_historical_matrix_and_retained_guard_serial(self):
        audit.check_matrix(self.records, self.commit)
        for item in self.records:
            if item["fault"] == "user-guard":
                audit.replay(item, self.directory / "guard" / item["feature_profile"] / "serial.log")

    def test_missing_duplicate_mixed_or_failed_evidence(self):
        for change in ({"status": "failed"}, {"failure": "interrupted"}, {"source_clean": 1},
                       {"commit": "a" * 40}, {"image_sha256": "b" * 64},
                       {"cpu_variant": "wrong"}, {"serial.log_sha256": "abc"},
                       {"reference_mismatches": []}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                audit.check_matrix([self.records[0] | change, *self.records[1:]], self.commit)
        for replacement in ([], self.records[:1]):
            with self.assertRaises(ValueError):
                audit.check_matrix(self.records[:-1] + replacement, self.commit)

    def test_over_budget_input_and_serial_substitution(self):
        with TemporaryDirectory() as directory:
            path = Path(directory) / "log"
            path.write_bytes(b"x" * (1 + (1 << 20)))
            with self.assertRaisesRegex(ValueError, "exceeds"):
                audit.read_matrix(path)
            item = self.records[0]
            with self.assertRaisesRegex(ValueError, "identity mismatch"):
                audit.replay(item, path)
            path.write_bytes(b"GENOS_READY\n")
            with self.assertRaisesRegex(ValueError, "exception frame"):
                audit.replay(item | {"serial.log_sha256": sha256(path.read_bytes()).hexdigest()}, path)
