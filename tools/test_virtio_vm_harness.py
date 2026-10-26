"""Regression inputs for fail-closed device evidence acceptance."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from test_virtio_vm import NORMAL, check_markers, run_matrix


class EvidenceTests(unittest.TestCase):
    def test_exact_ordered_device_matrix(self):
        check_markers("boot\r\n" + "\r\n".join(NORMAL), NORMAL)

    def test_missing_forged_reordered_or_duplicate_marker_fails(self):
        for lines in [NORMAL[:-1], NORMAL + [NORMAL[-1]],
                      [NORMAL[1], NORMAL[0]] + NORMAL[2:],
                      NORMAL[:-1] + ["prefix " + NORMAL[-1]],
                      NORMAL[:-1] + [NORMAL[-1] + " suffix"]]:
            with self.assertRaises(RuntimeError):
                check_markers("\n".join(lines), NORMAL)


class MatrixAdmissionTests(unittest.TestCase):
    def exercise(self, *, source=None, environments=None, hashes=None, case_error=None):
        pinned = {"reference_environment_match": True, "reference_mismatches": [],
                  "reference_profile": "reference", "profile_sha256": "profile",
                  "firmware_sha256": "firmware", "qemu": "qemu", "rust": "rust"}
        with tempfile.TemporaryDirectory(prefix="genos-hvm-admission-") as temp:
            evidence = Path(temp) / "evidence"
            with patch("test_virtio_vm.require_clean_source", side_effect=source or ["head", "head"]), \
                    patch("test_virtio_vm.environment", side_effect=environments or [pinned, pinned]), \
                    patch("test_virtio_vm.load_profile", return_value={"profile": "reference"}), \
                    patch("test_virtio_vm.sha", side_effect=hashes or ["image", "image"]), \
                    patch("test_virtio_vm.run_case", side_effect=case_error) as case:
                try:
                    run_matrix(Path("firmware"), evidence)
                    failure = None
                except ValueError as error:
                    failure = str(error)
                record = json.loads((evidence / "source.json").read_text()) if evidence.exists() else None
                return failure, record, case.call_count

    def test_pinned_clean_unchanged_matrix_retains_success(self):
        failure, record, count = self.exercise()
        self.assertIsNone(failure)
        self.assertEqual(count, 5)
        self.assertEqual(record["status"], "passed")
        self.assertTrue(record["source_clean_after"])
        self.assertEqual(record["commit"], "head")

    def test_dirty_initial_source_never_runs_or_retains_success(self):
        failure, record, count = self.exercise(source=[ValueError("dirty source")])
        self.assertIn("dirty", failure)
        self.assertIsNone(record)
        self.assertEqual(count, 0)

    def test_each_pin_mismatch_denies_device_execution(self):
        for field in ("firmware_sha256", "qemu_version", "rust_release"):
            failure, record, count = self.exercise(environments=[{
                "reference_environment_match": False, "reference_mismatches": [field]}])
            self.assertIn(field, failure)
            self.assertEqual(record["status"], "failed")
            self.assertEqual(count, 0)

    def test_dirty_or_changed_commit_after_matrix_cannot_pass(self):
        for final in (ValueError("dirty source"), "different-head"):
            failure, record, count = self.exercise(source=["head", final])
            self.assertIsNotNone(failure)
            self.assertEqual(record["status"], "failed")
            self.assertNotIn("source_clean_after", record)
            self.assertEqual(count, 5)

    def test_replaced_image_environment_or_profile_cannot_pass(self):
        failure, record, _ = self.exercise(hashes=["image", "replacement"])
        self.assertIn("image changed", failure)
        self.assertEqual(record["status"], "failed")
        for key in ("qemu", "rust", "firmware_sha256", "profile_sha256", "reference_profile"):
            initial = {"reference_environment_match": True, "reference_mismatches": [], key: "first"}
            replacement = dict(initial, **{key: "replacement"})
            failure, record, _ = self.exercise(environments=[initial, replacement])
            self.assertIn("environment changed", failure)
            self.assertEqual(record["status"], "failed")

    def test_case_failure_retains_failure_and_stops_matrix(self):
        failure, record, count = self.exercise(case_error=ValueError("device trace failed"))
        self.assertIn("device trace failed", failure)
        self.assertEqual(record["status"], "failed")
        self.assertEqual(count, 1)


if __name__ == "__main__":
    unittest.main()
