"""Negative tests for F6.2 retained campaign admission."""
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from audit_coverage_fuzz import audit, digest, retain, validate
from test_coverage_fuzz_harness import GOOD


class CoverageAuditTests(unittest.TestCase):
    def setUp(self):
        self.output = GOOD.replace("100", "10000").encode()
        self.corpus = {"udp-valid.bin": b"seed".hex(), "discovery": b"new".hex()}
        self.artifacts = {
            "source.tar": b"source",
            "genos-coverage-fuzz": b"executable",
            "runtime/libFuzzer.a": b"runtime",
            "build.log": b"build",
        }
        self.manifest = {
            "target": "udp", "status": "pass", "source_dirty": False,
            "runs": 10000, "seed": 47454, "coverage": 8, "features": 9,
            "new_units_added": 5,
            "initial_corpus_sha256": {"udp-valid.bin": digest(b"seed")},
            "files_sha256": {"run.log": digest(self.output),
                             "corpus/udp-valid.bin": digest(b"seed"),
                             "corpus/discovery": digest(b"new"),
                             **{name: digest(data) for name, data in self.artifacts.items()}},
            "source_archive_sha256": digest(b"source"),
            "executable_sha256": digest(b"executable"),
            "runtime_archive_sha256": digest(b"runtime"),
            "command": ["fuzzer", "corpus", "-runs=10000", "-seed=47454",
                        "-max_len=65536", "-print_final_stats=1"],
        }

    def test_completed_campaign_is_admitted(self):
        validate(self.manifest, self.output, self.corpus)

    def test_missing_required_original_artifacts_are_refused(self):
        for name in (*self.artifacts, "run.log"):
            files = dict(self.manifest["files_sha256"])
            del files[name]
            with self.subTest(name=name), self.assertRaises(ValueError):
                validate({**self.manifest, "files_sha256": files},
                         self.output, self.corpus)

    def test_missing_or_inconsistent_artifact_identity_fields_are_refused(self):
        for field in ("source_archive_sha256", "executable_sha256",
                      "runtime_archive_sha256"):
            for missing in (False, True):
                manifest = dict(self.manifest)
                if missing:
                    del manifest[field]
                else:
                    manifest[field] = digest(b"other")
                with self.subTest(field=field, missing=missing), self.assertRaises(ValueError):
                    validate(manifest, self.output, self.corpus)

    def test_duplicate_conflicting_and_bare_budget_options_are_refused(self):
        for flag in ("-runs=10000", "-runs=1", "-runs",
                     "-seed=1", "-seed", "-max_len=999999", "-max_len",
                     "-print_final_stats=0", "-print_final_stats"):
            command = self.manifest["command"] + [flag]
            with self.subTest(flag=flag), self.assertRaises(ValueError):
                validate({**self.manifest, "command": command},
                         self.output, self.corpus)

    def test_incomplete_dirty_under_budget_or_wrong_seed_is_refused(self):
        for key, value in (("status", "incomplete"), ("source_dirty", True),
                           ("runs", 9999), ("seed", 0), ("target", "all"),
                           ("coverage", 7), ("new_units_added", 0)):
            with self.subTest(key=key), self.assertRaises((ValueError, RuntimeError)):
                validate({**self.manifest, key: value}, self.output, self.corpus)

    def test_altered_missing_extra_and_oversize_corpus_are_refused(self):
        for corpus in ({}, {**self.corpus, "discovery": "00"},
                       {**self.corpus, "extra": "00"},
                       {**self.corpus, "discovery": "00" * 65537},
                       {**self.corpus, "../escape": "00"}):
            with self.subTest(keys=list(corpus)), self.assertRaises(ValueError):
                validate(self.manifest, self.output, corpus)

    def test_missing_seed_crash_and_changed_budget_are_refused(self):
        for key, value in (("initial_corpus_sha256", {}),
                           ("initial_corpus_sha256", {"udp-valid.bin": "wrong"}),
                           ("files_sha256", {**self.manifest["files_sha256"], "artifacts/crash": "hash"}),
                           ("command", self.manifest["command"] + ["-runs=10000"])):
            with self.subTest(key=key), self.assertRaises(ValueError):
                validate({**self.manifest, key: value}, self.output, self.corpus)

    def test_modified_or_partial_log_is_refused(self):
        for output in (self.output + b"changed", self.output.split(b"DONE")[0]):
            with self.assertRaises((ValueError, RuntimeError)):
                validate(self.manifest, output, self.corpus)

    def test_missing_or_duplicate_target_cannot_publish_index(self):
        with TemporaryDirectory() as temporary:
            root = Path(temporary)
            original = root / "original"
            (original / "corpus").mkdir(parents=True)
            (original / "manifest.json").write_text(json.dumps({**self.manifest, "source_revision": "source"}))
            (original / "run.log").write_bytes(self.output)
            for name, data in self.artifacts.items():
                destination = original / name
                destination.parent.mkdir(parents=True, exist_ok=True)
                destination.write_bytes(data)
            for name, encoded in self.corpus.items():
                (original / "corpus" / name).write_bytes(bytes.fromhex(encoded))
            for paths in ([original], [original, original]):
                with self.assertRaises(ValueError):
                    retain(paths, root / "retained")
                self.assertFalse((root / "retained").exists())
            # A complete valid run can still be checked after a refused publish.
            validate(self.manifest, self.output, self.corpus)

    def test_incomplete_index_refused_before_git_lookup(self):
        with TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "index.json").write_text(json.dumps({"schema_version": 1, "targets": {}}))
            with self.assertRaises(ValueError):
                audit(root)


if __name__ == "__main__":
    unittest.main()
