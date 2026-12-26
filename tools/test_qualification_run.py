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
