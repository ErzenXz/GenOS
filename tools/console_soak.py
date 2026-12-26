"""Run repeatable batches through the existing release console/QMP transport."""
from __future__ import annotations

import re
import tempfile
import time
from pathlib import Path

from test_console_workflow import WorkflowProof, boot, digest, disk_fixture, snapshot_files

BIG = bytes(range(256)) * 4096
MAX_BATCHES = 20000


class SoakProof(WorkflowProof):
    def __init__(self, nonce, seconds, clock=time.monotonic, sleep=time.sleep):
        super().__init__("remount", nonce)
        self.steps = self.steps[:1]
        self.seconds, self.clock = seconds, clock
        self.sleep = sleep
        self.started = self.last_batch = clock()
        self.ready = self.warmed = None
        self.samples = []
        self.grants = self.counters = None
        self.serial_limit = 256 << 20 if seconds else 1 << 20
        self.add("echo " + nonce, nonce)
        self.memory()
        self.batch()

    def add(self, command, *replies):
        self.steps.append(((command + "\r").encode(), list(replies)))

    def memory(self):
        self.add("mem", "@memory", "@counters", "allocation_failures=0", "invalid_releases=0",
                 "preparation_failures=0", "consistent=yes", "@grants",
                 "grant_denials=0 grant_exhaustion=0", "owner_limit=64 quota_denials=0")

    def batch(self):
        n = len(self.samples)
        if n >= MAX_BATCHES:
            raise ValueError("batch budget exhausted")
        if self.seconds:
            if n:
                self.add("rm /USER/CLONE", "path removed")
            self.add("stat /USER/BIG", "/USER/BIG file 1048576 B")
            self.add("cp /USER/BIG /USER/CLONE", "file tool saved")
            self.add("stat /USER/CLONE", "/USER/CLONE file 1048576 B")
            self.add("cp /USER/BIG /USER/OVER", "file tool failed; unchanged or storage quarantined")
        value = f"{self.nonce}_{n}"
        self.add("write /TMP/IN " + value, "file written")
        self.add("touch /TMP/OUT", "file touched")
        self.add("cat < /TMP/IN | cat > /TMP/OUT", "pipeline stages=0,0", "pipeline status=0")
        self.add("cat /TMP/OUT", value)
        jobs = range(8*n + 1, 8*n + 9)
        for job in jobs:
            self.add("run init hold", f"@job:{job}", "hello from INIT.ELF in ring 3")
        self.add("ps", *(f"@live:{job}" for job in jobs))
        self.add("run init hold", "job table full")
        self.add("pause all", *(f"paused job {job}" for job in jobs))
        self.add(f"waitfor {jobs.start} 2", "job still running")
        self.add("resume all", *(f"resumed job {job}" for job in jobs))
        self.add("stop all", *(f"reaped job {job} killed status=137" for job in jobs))
        self.add("ps", "no jobs")
        self.memory()
        fence = f"WF_END_{n}"
        self.add("echo " + fence, fence)
        self.reserved = {r for _, replies in self.steps for r in replies if not r.startswith("@")}

    def observe(self, line):
        replies = [] if self.complete else self.steps[self.step][1]
        expected = replies[self.reply] if self.reply < len(replies) else None
        if line.startswith(("allocations=", "grants_live=")):
            if expected == "@counters":
                match = re.fullmatch(r"allocations=(\d+) releases=(\d+)", line)
                if not match:
                    raise ValueError("missing allocator counters")
                allocated, released = map(int, match.groups())
                if allocated - released != self.baseline[1] or (
                        self.counters and allocated <= self.counters[0]):
                    raise ValueError("unbalanced allocations or missing work")
                self.counters = allocated, released
            elif expected == "@grants":
                match = re.fullmatch(r"grants_live=(\d+) capacity=8192 kernel=(\d+) user=(\d+)", line)
                if not match:
                    raise ValueError("missing grant counts")
                sample = tuple(map(int, match.groups()))
                if sample[0] != self.baseline[1] or sum(sample[1:]) != sample[0] or self.grants not in (None, sample):
                    raise ValueError("grant leak")
                self.grants = sample
            else:
                raise ValueError("unexpected resource record")
            self.steps[self.step][1][self.reply] = line
        command = super().observe(line)
        if line == self.nonce:
            self.ready = self.clock() - self.started
        if self.complete and line.startswith("WF_END_"):
            now = self.clock()
            if self.warmed is None:
                self.warmed = now
            self.samples.append({"elapsed": now - self.warmed, "allocations": self.counters[0],
                                 "releases": self.counters[1], "frames": self.baseline, "grants": self.grants})
            if now - self.warmed < self.seconds:
                # Cap serial volume even on fast hosts. Completion is only
                # considered after all replies from the following batch.
                pause = self.last_batch + 15 - now
                if pause > 0:
                    self.sleep(pause)
                self.last_batch = self.clock()
                self.steps.clear()
                self.jobs.clear()
                self.children.clear()
                self.step = 0
                self.batch()
                return self.steps[0][0]
        return command


def run_console(root: Path, output: Path, seconds: int, image="build/genos.img"):
    with tempfile.TemporaryDirectory() as temporary:
        disk = Path(temporary) / "data.img"
        disk.write_bytes(disk_fixture({"BIG": BIG} if seconds else {"SEED": b"seed"}))
        proof = SoakProof("WF_" + str(time.time_ns()), seconds)
        proof.image = image
        result = boot(root, output, disk, proof, seconds + 600 if seconds else 120)
        if (not proof.complete or proof.live_peak != 8 or proof.restores != [1]
                or not proof.samples or proof.samples[-1]["elapsed"] < seconds):
            raise ValueError("incomplete console run")
        generation, files = snapshot_files(disk.read_bytes())
        if seconds and (generation != 2 * len(proof.samples)
                        or files != {"/USER/BIG": BIG, "/USER/CLONE": BIG}):
            raise ValueError("wrong committed generation or large file bytes")
        return result | {"nonce": proof.nonce, "boot_input_seconds": proof.ready,
                         "samples": proof.samples, "disk_sha256": digest(disk),
                         "committed_generation": generation}
