"""Synthetic serial and lifecycle challenges for the single-boot workload."""
from pathlib import Path
import unittest
from unittest.mock import patch

from console_soak import SoakProof, run_console


def feed(proof, replace=lambda line: line):
    memory = 0
    for command, replies in proof.steps.copy():
        if command:
            proof.observe("genos> " + command.decode().strip())
        for line in replies.copy():
            if line.startswith("@job:"):
                job = int(line.split(":")[1])
                line = f"job {job} started task={job+20} pid={job}"
            elif line.startswith("@live:"):
                job = int(line.split(":")[1])
                line = f"job {job} task={job+20} pid={job} ready"
            elif line == "@memory":
                line = "frames_total=1000 live=100 free=900"
            elif line == "@restore":
                line = "PERSISTENT_STORAGE_RESTORED generation=1"
            elif line == "@grants":
                line = "grants_live=100 capacity=8192 kernel=80 user=20"
            elif line == "@counters":
                memory += 1
                count = memory + len(proof.samples)*2
                line = f"allocations={100+count} releases={count}"
            proof.observe(replace(line))
            if line == "BOOT_MODE normal":
                proof.observe("Usable memory bytes: 4096000 regions=11")


class SoakTests(unittest.TestCase):
    def test_warmup_is_excluded_and_short_batch_cannot_finish(self):
        now = [0]
        proof = SoakProof("WF_12", 86400, lambda: now[0])
        for t in [100, 86499, 86500]:
            now[0] = t
            feed(proof)
            self.assertEqual(proof.complete, t == 86500)
        self.assertEqual(proof.live_peak, 8)
        self.assertEqual(proof.samples[-1]["elapsed"], 86400)

    def test_fast_batches_are_paced_and_wake_is_not_completion(self):
        sleeps = []
        proof = SoakProof("WF_12", 259200, lambda: 0, sleeps.append)
        feed(proof)
        self.assertEqual(sleeps, [15])
        self.assertFalse(proof.complete)

    def test_reset_leak_wrong_identity_missing_pause_and_short_file_fail(self):
        for old, new in [("kernel=80 user=20", "kernel=81 user=19"),
                         ("live=100 free=900", "live=101 free=899"),
                         ("releases=3", "releases=2"), ("paused job 9", "paused job 8"),
                         ("pid=10 ready", "pid=9 ready"), ("1048576 B", "8192 B"),
                         ("pipeline status=0", "BOOT_MODE normal"), ("status=137", "status=1")]:
            proof = SoakProof("WF_12", 86400, sleep=lambda _: None)
            feed(proof)
            with self.subTest(old=old), self.assertRaises(ValueError):
                feed(proof, lambda line: line.replace(old, new))

    def test_batch_limit_and_disk_cleanup_on_short_or_interrupted_boot(self):
        with patch("console_soak.MAX_BATCHES", 1), self.assertRaisesRegex(ValueError, "budget"):
            feed(SoakProof("WF_1", 86400, sleep=lambda _: None))
        for error in [KeyboardInterrupt(), {}]:
            with patch("console_soak.boot", side_effect=[error]) as vm:
                with self.assertRaises((ValueError, KeyboardInterrupt)):
                    run_console(Path(), Path(), 0)
                self.assertFalse(vm.call_args.args[2].exists())
