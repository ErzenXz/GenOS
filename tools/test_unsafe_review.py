"""Negative, exhaustion and recovery checks for per-site review admission."""
import copy
import json
from pathlib import Path
import tempfile
import unittest

import check_unsafe
import check_unsafe_review as review


class UnsafeReviewTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        (self.root / "sample.rs").write_text("fn caller() {}\nfn f() { unsafe { core::hint::unreachable_unchecked() } }\n")
        (self.root / "proof.txt").write_text("review fixture only, not a kernel safety proof\n")
        (self.root / "records.json").write_text("[]")
        self.current = check_unsafe.build_inventory(self.root)
        self.manifest = {
            "schema_version": 1, "source_files": self.current["files"],
            "auxiliary_files": [],
            "scope": self.current["scope"], "record_files": ["records.json"],
        }
        self.records = [dict(
            path=s["path"], line=s["line"], column=s["column"], kind=s["kind"],
            sha256=s["construct_sha256"], evidence=["proof.txt"], disposition="reviewed",
            **{field: "Test fixture review contract" for field in review.TEXT_FIELDS},
        ) for s in self.current["sites"]]

    def validate(self):
        return review.validate(self.root, self.manifest, self.records, self.current)

    def test_complete_record_is_admitted(self):
        self.assertEqual(self.validate(), 1)

    def test_missing_duplicate_unknown_and_modified_sites_are_rejected(self):
        for mutation in ("missing", "duplicate", "unknown", "digest"):
            with self.subTest(mutation=mutation):
                records = copy.deepcopy(self.records)
                if mutation == "missing":
                    records.clear()
                elif mutation == "duplicate":
                    records.append(records[0])
                elif mutation == "unknown":
                    records[0]["line"] += 1
                else:
                    records[0]["sha256"] = "0" * 64
                with self.assertRaises(ValueError):
                    review.validate(self.root, self.manifest, records, self.current)

    def test_every_contract_dimension_and_evidence_is_required(self):
        for field in [*review.TEXT_FIELDS, "evidence", "disposition"]:
            with self.subTest(field=field):
                records = copy.deepcopy(self.records)
                records[0][field] = [] if field == "evidence" else " "
                with self.assertRaises(ValueError):
                    review.validate(self.root, self.manifest, records, self.current)

    def test_distant_safe_caller_changes_and_removed_files_require_review(self):
        for source in ("fn caller() { panic!() }", ""):
            (self.root / "sample.rs").write_text(source)
            with self.assertRaisesRegex(ValueError, "source/caller context changed"):
                review.validate(self.root, self.manifest, self.records,
                                check_unsafe.build_inventory(self.root))

    def test_evidence_cannot_escape_or_disappear(self):
        for name in ("../proof.txt", "/tmp/proof.txt", "missing.txt", "./proof.txt"):
            with self.subTest(name=name):
                self.records[0]["evidence"] = [name]
                with self.assertRaises(ValueError):
                    self.validate()
        (self.root / "link.txt").symlink_to(self.root / "proof.txt")
        self.records[0]["evidence"] = ["link.txt"]
        with self.assertRaises(ValueError):
            self.validate()

    def test_c_header_and_linker_context_cannot_drift_unnoticed(self):
        for name in ("ffi.c", "ffi.h", "kernel.ld"):
            with self.subTest(name=name):
                path = self.root / name
                path.write_text("/* reviewed fixture */")
                with self.assertRaisesRegex(ValueError, "C/header/linker context changed"):
                    self.validate()
                self.manifest["auxiliary_files"] = review.auxiliary_sources(self.root)
                self.assertEqual(self.validate(), 1)

    def test_auxiliary_capsule_exclusion_is_exact_and_does_not_hide_production_context(self):
        capsule = self.root / "docs/evidence/f72-continuation/framebuffer"
        capsule.mkdir(parents=True)
        (capsule / "historical.ld").write_text("/* historical replay */")
        self.assertEqual(review.auxiliary_sources(self.root), [])
        self.assertEqual(self.validate(), 1)
        for name in ("kernel/framebuffer/current.ld",
                     "docs/evidence/f72-continuation/framebuffer-extra/current.h"):
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("/* current context */")
            with self.assertRaisesRegex(ValueError, "C/header/linker context changed"):
                self.validate()
        self.assertEqual(len(review.auxiliary_sources(self.root)), 2)

    def test_failure_does_not_mutate_or_consume_review_then_valid_retry_succeeds(self):
        before = copy.deepcopy((self.manifest, self.records, self.current))
        for _ in range(32):
            with self.assertRaises(ValueError):
                review.validate(self.root, self.manifest, [], self.current)
        self.assertEqual((self.manifest, self.records, self.current), before)
        self.assertEqual(self.validate(), 1)

    def test_manifest_schema_scope_duplicate_files_and_record_schema_fail_closed(self):
        for mutation in ("schema", "scope", "duplicate", "record"):
            manifest, records = copy.deepcopy((self.manifest, self.records))
            if mutation == "schema":
                manifest["schema_version"] = True
            elif mutation == "scope":
                manifest["scope"] = {}
            elif mutation == "duplicate":
                manifest["record_files"] *= 2
            else:
                records[0]["unexpected"] = "field"
            with self.assertRaises(ValueError):
                review.validate(self.root, manifest, records, self.current)

    def test_loader_rejects_malformed_files_and_assembles_complete_manifest(self):
        path = self.root / "manifest.json"
        path.write_text(json.dumps(self.manifest))
        (self.root / "records.json").write_text("{}")
        with self.assertRaises(ValueError):
            review.check(self.root, path)
        (self.root / "records.json").write_text(json.dumps(self.records))
        self.assertEqual(review.check(self.root, path), 1)


if __name__ == "__main__":
    unittest.main()
