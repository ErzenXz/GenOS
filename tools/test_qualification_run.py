import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock

from qualification_run import BOOTS, command, run_series, seal


class JournalTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.plan = ["one", "two"]
        self.step = Mock(return_value={"ok": True})

    def series(self, audit=False):
        return run_series(self.root, {"commit": "candidate"}, self.plan, self.step, audit)

    def test_resume_only_at_checked_boundaries(self):
        self.assertEqual(len(BOOTS), 1000)
        self.step.side_effect = [{}, KeyboardInterrupt(), {}]
        with self.assertRaises(KeyboardInterrupt):
            self.series()
        self.assertEqual(self.series(True)["status"], "incomplete")
        self.assertEqual(self.series()["status"], "passed")
        self.assertEqual([call.args[0] for call in self.step.call_args_list], ["one", "two", "two"])
        self.assertEqual(self.series(True)["interruptions"], ["two"])
        self.assertTrue((self.root / "interrupted-0").exists())
        with self.assertRaises(ValueError):
            run_series(self.root, {}, self.plan, self.step)
        (self.root / "0000-one/result.json").write_text("altered")
        with self.assertRaises(ValueError):
            self.series()

    def test_failure_is_sticky_and_short_forged_success_is_rejected(self):
        self.step.side_effect = ValueError("guest reset")
        with self.assertRaises(ValueError):
            self.series()
        self.assertEqual(self.series()["status"], "failed")
        self.step.assert_called_once()
        path = self.root / "index.json"
        data = json.loads(path.read_bytes())
        data["index"]["status"] = "passed"
        for checksum in [data["sha256"], seal(data["index"])]:
            data["sha256"] = checksum
            path.write_text(json.dumps(data))
            with self.assertRaises(ValueError):
                self.series(True)

    def test_bounded_interruptions_and_deadline_cleanup(self):
        self.step.side_effect = KeyboardInterrupt()
        for _ in range(4):
            with self.assertRaises(KeyboardInterrupt):
                self.series()
        with self.assertRaisesRegex(ValueError, "budget"):
            self.series()
        with self.assertRaises(subprocess.TimeoutExpired):
            command(self.root, [sys.executable, "-c", "import time; time.sleep(3)"], .05)
        self.assertEqual(command(self.root, [sys.executable, "-c", "print(1)"], 5)["deadline"], 5)
        self.assertEqual((self.root / "command.log").read_text(), "1\n")

    def test_comparison_uses_disjoint_trees_and_retains_mismatch(self):
        import io
        import tarfile
        from unittest.mock import patch
        from qualification_run import compare_builds
        archive = io.BytesIO()
        with tarfile.open(fileobj=archive, mode="w"):
            pass
        for different in [False, True]:
            roots = set()
            def build(folder, args, timeout, source, env):
                roots.add(source)
                name = "kernel" if args[-1].endswith("none") else "bootloader.efi"
                target = Path(env["CARGO_TARGET_DIR"]) / args[-1] / "release" / name
                target.parent.mkdir(parents=True)
                target.write_text(str(len(roots) if different else 0))
            with patch("qualification_run.require_clean_source", return_value="c"), \
                    patch("qualification_run.subprocess.check_output", side_effect=[archive.getvalue(), "rust"]), \
                    patch("qualification_run.command", side_effect=build):
                output = self.root / str(different)
                if different:
                    with self.assertRaises(ValueError):
                        compare_builds(output)
                else:
                    compare_builds(output)
                self.assertEqual(len(roots), 2)
                self.assertFalse(any(p.exists() for p in roots))
                report = json.loads((output / "comparison.json").read_bytes())
                self.assertEqual(len(report["mismatches"]), 2 if different else 0)

    def test_acceptance_order_and_short_evidence_rejection(self):
        from unittest.mock import patch
        from qualification_run import acceptance_step, PLANS, CHECKS, ROOT
        names = PLANS["acceptance"]
        self.assertEqual(len(names), len(set(names)))
        self.assertEqual(names[-1004:-4], BOOTS)
        self.assertEqual(names[-4:], ("pressure", "mixed24", "mixed72", "reproduce"))
        for key in ["suite", "storage_startup", "storage_faults", "storage_schedules",
                    "perf-network", "perf-console", "lifecycle", "faults",
                    "test-network", "test-recovery-transfer", "recovery_transfer-large"]:
            self.assertIn(key, names)
        # Both consume artifacts left by the check immediately before them.
        for producer, consumer in [("suite", "release_protection"), ("release_image", "guest_update")]:
            self.assertEqual(names.index(consumer), names.index(producer) + 1)
        for command_line in CHECKS.values():
            if command_line[1].endswith(".py"):
                self.assertTrue((ROOT / command_line[1]).is_file())
        with patch("qualification_run.command", return_value={}), \
                patch("audit_pressure.audit", return_value={"qualifies_24h": False}), \
                patch("audit_lifecycle_churn.audit", return_value={"faults": 2499}):
            for name in ("pressure", "faults", "unknown"):
                with self.assertRaises(ValueError):
                    acceptance_step(name, self.root, "commit")
