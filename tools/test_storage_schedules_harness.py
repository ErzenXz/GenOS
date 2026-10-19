#!/usr/bin/env python3
"""Negative checks for the seeded storage evidence runner; no Rust or VM needed."""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest import mock

import test_storage_schedules as runner


class StorageScheduleHarnessTests(unittest.TestCase):
    def test_arguments_reject_out_of_range_and_malformed_values(self):
        for value in ("-1", str(1 << 64), "banana"):
            with self.subTest(seed=value), self.assertRaises(argparse.ArgumentTypeError):
                runner.seed_argument(value)
        for value in ("0", "4097", "-1", "0x10", "banana"):
            with self.subTest(cases=value), self.assertRaises(argparse.ArgumentTypeError):
                runner.cases_argument(value)
        self.assertEqual(runner.seed_argument("0xffffffffffffffff"), runner.U64_MAX)
        self.assertEqual(runner.cases_argument("4096"), 4096)

    def test_expected_names_wrap_seed_without_collision(self):
        names = runner.expected_files(runner.U64_MAX, 2)
        self.assertEqual(len(names), 16)
        self.assertIn("schedule-ffffffffffffffff.txt", names)
        self.assertIn("trace-0000000000000000.txt", names)
        self.assertEqual(len(runner.expected_files(runner.U64_MAX, 4096)), 32768)

    def campaign(self, behavior="success", seed=runner.U64_MAX, cases=2):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(temporary.name)
        for source in runner.SOURCES:
            path = root / source
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("source\n")
        calls = []

        def execute(command, **kwargs):
            calls.append((command, kwargs))
            kwargs["stdout"].write(f"command {len(calls)}\n")
            if behavior == "timeout" and len(calls) == 1:
                raise subprocess.TimeoutExpired(command, 180)
            if behavior == "rust-failure" and len(calls) == 1:
                raise subprocess.CalledProcessError(1, command)
            if len(calls) == 1:
                corpus = Path(kwargs["env"]["GENOS_STORAGE_CORPUS"])
                for name in runner.expected_files(seed, cases):
                    (corpus / name).write_text("retained\n")
                if behavior in ("missing-img", "missing-expected", "missing-txt"):
                    extension = behavior.removeprefix("missing-")
                    target = next(corpus.glob(f"*.{extension}"))
                    target.unlink()
                if behavior == "missing-trace":
                    next(corpus.glob("trace-*.txt")).unlink()
                if behavior == "missing-schedule":
                    next(corpus.glob("schedule-*.txt")).unlink()
                if behavior == "extra":
                    (corpus / "unexpected.img").write_text("extra\n")
                if behavior == "source-mutation":
                    (root / runner.SOURCES[0]).write_text("changed\n")
            if behavior == "checker-failure" and len(calls) == 2:
                raise subprocess.CalledProcessError(1, command)

        failure = None
        with mock.patch.object(runner.subprocess, "check_output", side_effect=["abc123\n", ""]), \
                mock.patch.object(runner.subprocess, "run", side_effect=execute):
            try:
                runner.run_campaign(root, seed, cases)
            except (ValueError, subprocess.SubprocessError) as error:
                failure = error
        manifest_path, = (root / "build/storage-schedule-evidence").glob("*/manifest.json")
        manifest = json.loads(manifest_path.read_text())
        for relative, digest in manifest["artifacts_sha256"].items():
            self.assertEqual(runner.hashes(manifest_path.parent, [relative])[relative], digest)
        return manifest, calls, failure

    def test_success_retains_replay_identity_and_exact_commands(self):
        manifest, calls, failure = self.campaign()
        self.assertIsNone(failure)
        self.assertEqual(manifest["status"], "passed")
        self.assertEqual(manifest["images"], 6)
        self.assertEqual(manifest["version"], 1)
        self.assertEqual(manifest["generator"], "splitmix64-v1")
        self.assertEqual(manifest["commit"], "abc123")
        self.assertFalse(manifest["dirty"])
        self.assertEqual(len(manifest["source_sha256"]), len(runner.SOURCES))
        self.assertEqual(len(calls), 2)
        self.assertEqual(calls[0][0][-3:], ["--", "--exact", "--nocapture"])
        self.assertIn(runner.FILTER, calls[0][0])
        self.assertEqual(calls[1][0][:3], ["cargo", "xtask", "check-storage-corpus"])
        self.assertEqual(manifest["environment"]["GENOS_STORAGE_SCHEDULE_SEED"], str(runner.U64_MAX))
        self.assertEqual(manifest["environment"]["GENOS_STORAGE_SCHEDULE_CASES"], "2")
        self.assertEqual(manifest["replay_command"][-4:], ["--seed", str(runner.U64_MAX), "--cases", "2"])
        for _, kwargs in calls:
            self.assertEqual(kwargs["timeout"], 180)
            self.assertTrue(kwargs["check"])

    def test_missing_extra_failed_timeout_and_source_changes_retain_failed_evidence(self):
        for behavior in ("missing-img", "missing-expected", "missing-txt", "missing-trace", "missing-schedule",
                         "extra", "rust-failure", "timeout", "checker-failure", "source-mutation"):
            with self.subTest(behavior=behavior):
                manifest, calls, failure = self.campaign(behavior)
                self.assertIsNotNone(failure)
                self.assertEqual(manifest["status"], "failed")
                self.assertIn("failure", manifest)
                self.assertIn("command-0.log", manifest["artifacts_sha256"])
                if behavior in ("checker-failure", "source-mutation"):
                    self.assertEqual(len(calls), 2)
                    self.assertIn("command-1.log", manifest["artifacts_sha256"])
                else:
                    self.assertEqual(len(calls), 1)


if __name__ == "__main__":
    unittest.main()
