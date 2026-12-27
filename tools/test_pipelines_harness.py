"""Fail-closed regression inputs for the real pipeline qualification harness."""
from pathlib import Path
import tempfile
from unittest.mock import Mock, patch
import unittest
from queue import Empty

from test_pipelines import DATA, FIXTURES, Proof, boot, drive_proof, snapshot_files
from test_scripting import disk_fixture

FAULT = "EXCEPTION_FRAME vector=6 cpl=3 error=0x0 rip=0x40001 cs=0x23 rflags=0x202 rsp=0x70000 ss=0x1b cr2=0x0"


def transcript(mode="normal"):
    proof = Proof(mode, "PIPE_TEST")
    lines, trace = [], False
    for _, replies in proof.steps:
        for line in replies:
            if line == "@shell":
                lines.append("CONSOLE_INTERRUPT_READY authenticated=true coalesced=true lifecycle=true reclaimed=true")
                lines.append("PIPELINE_SPAWN_READY atomic=true denied=true startup=true reclaimed=true")
                line, trace = "USER_SHELL_SPAWN pid=55 task=256 supervisor=0xc20000000000000f", True
            elif line == "GENOS_READY":
                trace = False
            elif trace:
                line = "USER_CONSOLE_WRITE pid=55 text=" + line
            elif line == "@memory":
                line = "frames_total=1000 live=100 free=900"
            elif line == "@overflow-stages":
                line = "pipeline stages=137,141,0"
            elif line == "@aborted-single-stages":
                line = "pipeline stages=137"
            elif line == "@canceled-stages":
                line = "pipeline stages=137,130,137"
            elif line == "@running-bytes":
                line = "".join(chr(97 + i % 26) for i in range(80))
            elif line == "@running-bytes-second":
                line = "".join(chr(97 + i % 26) for i in range(80, 160))
            elif line == "@running-canceled-waits":
                line = "pipeline canceled waits=2"
            elif line == "@running-canceled-stages":
                line = "pipeline stages=137,137,141"
            elif line == "@fault":
                line = FAULT
            lines.append(line)
    return lines


def replay(lines, mode="normal"):
    proof, commands = Proof(mode, "PIPE_TEST"), []
    for line in lines:
        command = proof.observe(line)
        if command:
            commands.append(command)
    if not proof.complete:
        raise ValueError("incomplete pipeline proof")
    return proof, commands


class PipelineHarnessTests(unittest.TestCase):
    def test_both_policies_require_every_command_and_ctrl_c(self):
        for mode in Proof.MODES:
            proof, commands = replay(transcript(mode), mode)
            self.assertEqual(commands, [command for command, _ in proof.steps[1:]])
            self.assertIn(b"\x03", commands)

    def test_normal_policy_boots_split_foreground_and_job_control(self):
        _, foreground = replay(transcript())
        _, jobs = replay(transcript("jobs"), "jobs")
        self.assertFalse([c for c in foreground if c.startswith(b"bg ")])
        self.assertEqual(sum(c.startswith(b"bg ") for c in jobs), 7)
        self.assertIn(b"bg gen | slow > /TMP/A\r", jobs)
        self.assertIn("BOOT_MODE normal", transcript("jobs"))

    def test_delegation_requires_both_literal_reads_and_preserves_the_other_group(self):
        _, commands = replay(transcript("jobs"), "jobs")
        self.assertIn(b"fg 1\r", commands)
        self.assertIn(b"pause %1\r", commands)
        self.assertIn(b"waitfor %5 1000\r", commands)
        for mode, expected, wrong in [
            ("normal", "pipeline stages=27,27", "pipeline stages=27,0"),
            ("jobs", "running pipeline 2", "finished pipeline 2"),
            ("jobs", "paused pipeline 6", "running pipeline 6"),
            ("normal", "pipeline stages=134,0", "pipeline stages=0,0"),
        ]:
            lines = transcript(mode)
            self.assertIn(expected, lines)
            with self.assertRaises(ValueError):
                replay([wrong if line == expected else line for line in lines], mode)

    def test_every_omitted_response_is_rejected(self):
        for mode in Proof.MODES:
            lines = transcript(mode)
            for index in range(len(lines)):
                with self.subTest(mode=mode, index=index), self.assertRaises(ValueError):
                    replay(lines[:index] + lines[index + 1:], mode)

    def test_duplicate_reordered_embedded_and_foreign_evidence_fails(self):
        lines = transcript()
        for index, line in enumerate(lines):
            with self.subTest(index=index), self.assertRaises(ValueError):
                replay(lines[:index] + [line] + lines[index:])
        for transform in (lambda line: "embedded " + line, lambda line: line.replace("PIPE_TEST", "PIPE_OTHER")):
            with self.assertRaises(ValueError):
                replay([transform(line) for line in lines])
        with self.assertRaises(ValueError):
            replay(list(reversed(lines)))

    def test_leaks_wrong_status_and_unexpected_faults_fail(self):
        lines = transcript()
        index = max(i for i, line in enumerate(lines) if line.startswith("frames_total="))
        with self.assertRaises(ValueError):
            replay(lines[:index] + ["frames_total=1000 live=101 free=899"] + lines[index + 1:])
        for extra in (FAULT, "EXCEPTION_FATAL", "KERNEL PANIC", "BOOT_MODE validation", "pipeline status=0"):
            with self.subTest(extra=extra), self.assertRaises(ValueError):
                replay(lines + [extra])
        for replacement in ("pipeline stages=0,0,0", "EXCEPTION_FRAME vector=14 cpl=3", FAULT.replace("cpl=3", "cpl=0")):
            with self.assertRaises(ValueError):
                replay([replacement if line == FAULT else line for line in lines])

    def test_validation_admits_only_actual_shell_startup_trace(self):
        lines = transcript("validation")
        replay(["EXCEPTION_FRAME vector=14"] + lines, "validation")
        for replacement in ("", "USER_CONSOLE_WRITE pid=54 text="):
            with self.assertRaises(ValueError):
                replay([line.replace("USER_CONSOLE_WRITE pid=55 text=", replacement) for line in lines], "validation")

    def test_running_cancellation_requires_killed_member_without_success_or_fixture_only_statuses(self):
        lines = transcript()
        for replacement in ("pipeline stages=0,137,141", "pipeline stages=141,141,141", "pipeline stages=130,130,130", "pipeline stages=137,137,7"):
            with self.subTest(replacement=replacement), self.assertRaises(ValueError):
                replay([replacement if line == "pipeline stages=137,137,141" else line for line in lines])
        # The pre-existing scheduler-blocked cancellation still forbids 141.
        with self.assertRaises(ValueError):
            replay(["pipeline stages=137,137,141" if line == "pipeline stages=137,130,137" else line for line in lines])

    def drive_timed_transcript(self, lines, *, final_at=89.8, tail=()):
        # Deterministic queue/clock seam: the whole actual Proof is replayed,
        # with its last response close to the unchanged 90-second deadline.
        clock = [0.0]
        events = [(0.0, line) for line in lines[:-1]] + [(final_at, lines[-1])]
        events.extend(tail)

        class TimedQueue:
            def get(self, timeout):
                if events and events[0][0] <= clock[0] + timeout:
                    clock[0], line = events.pop(0)
                    return line
                clock[0] += timeout
                raise Empty

        process = Mock()
        process.poll.return_value = None
        proof = Proof("normal", "PIPE_TEST")
        with patch("test_pipelines.time.monotonic", side_effect=lambda: clock[0]):
            drive_proof(process, TimedQueue(), proof, 0.0, 90)
        return proof, clock[0]

    def test_proof_before_deadline_keeps_full_trailing_observation(self):
        proof, stopped = self.drive_timed_transcript(transcript())
        self.assertTrue(proof.complete)
        self.assertAlmostEqual(stopped, 90.3)

    def test_missing_or_late_final_proof_still_fails_at_original_deadline(self):
        for final_at in (90.0, 90.01, 91.0):
            with self.subTest(final_at=final_at), self.assertRaises(TimeoutError):
                self.drive_timed_transcript(transcript(), final_at=final_at)
        with self.assertRaises(TimeoutError):
            self.drive_timed_transcript(transcript()[:-1])

    def test_trailing_failures_after_proof_deadline_are_still_rejected(self):
        for line in ("KERNEL PANIC", "pipeline status=0", transcript()[-1], None):
            with self.subTest(line=line), self.assertRaises((ValueError, RuntimeError)):
                self.drive_timed_transcript(transcript(), tail=[(90.1, line)])

    def test_continuously_queued_blank_output_cannot_defeat_the_drain_budget(self):
        process = Mock()
        process.poll.return_value = None
        proof = Mock(complete=True)
        proof.observe.return_value = None
        queue = Mock()
        queue.get.side_effect = [""] * 17 + [AssertionError("budget did not stop output")]
        with patch("test_pipelines.time.monotonic", return_value=0.0), \
                patch("test_pipelines.SERIAL_BYTE_BUDGET", 16):
            with self.assertRaisesRegex(ValueError, "serial byte budget exceeded"):
                drive_proof(process, queue, proof, 0.0, 90)
        self.assertEqual(queue.get.call_count, 17)

    def test_disposable_disk_cleanup_on_setup_failure(self):
        with tempfile.TemporaryDirectory(prefix="genos-pipeline-test-") as temporary:
            evidence = Path(temporary)
            with patch("test_pipelines.qemu_args", side_effect=ValueError("setup failure")):
                with self.assertRaisesRegex(ValueError, "setup failure"):
                    boot(Path(__file__).resolve().parents[1], evidence, "normal", 1)
            self.assertFalse((evidence / "data.img").exists())

    def test_snapshot_bytes_and_checksum_failure(self):
        image = disk_fixture(FIXTURES)
        generation, files = snapshot_files(image)
        self.assertEqual(generation, 1)
        self.assertEqual(files["/USER/IN"], DATA)
        self.assertEqual(len(DATA), 512)
        self.assertEqual(files["/USER/FULL"], FIXTURES["FULL"])
        damaged = bytearray(image)
        damaged[145 * 512 + 20] ^= 1
        with self.assertRaisesRegex(ValueError, "no valid"):
            snapshot_files(damaged)
        self.assertGreater(len(FIXTURES["APP"]), len(FIXTURES["HALF"]))
        broken = bytearray(image)
        broken[65 * 512 + 90] ^= 1
        with self.assertRaisesRegex(ValueError, "no valid"):
            snapshot_files(broken)
        newer = disk_fixture({"OUT": b"new"})
        slot = bytearray(newer[65 * 512:105 * 512])
        # Generation2 with independent fixture/checksum recomputation.
        slot[8:16] = (2).to_bytes(8, "little")
        slot[20:24] = bytes(4)
        checksum = 0x811c9dc5
        for byte in slot:
            checksum = ((checksum ^ byte) * 0x01000193) & 0xffffffff
        slot[20:24] = checksum.to_bytes(4, "little")
        two = bytearray(image)
        two[105 * 512:145 * 512] = slot
        self.assertEqual(snapshot_files(two), (2, {"/USER/OUT": b"new"}))


if __name__ == "__main__":
    unittest.main()
