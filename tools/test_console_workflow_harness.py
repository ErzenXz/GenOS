"""Negative, quota and cleanup regressions for the bounded console workflow."""
from pathlib import Path
import tempfile
from unittest.mock import patch, Mock
import unittest

from test_console_workflow import WorkflowProof, boot, campaign, hex_lines, quotas, validate_remount_qmp

ROOT = Path(__file__).resolve().parents[1]


def transcript(phase):
    proof = WorkflowProof(phase, "WF_123")
    lines = []
    pid = 100
    children = {}
    restores = 0
    for _, replies in proof.steps:
        for line in replies:
            if line == "@restore":
                line = "PERSISTENT_STORAGE_RESTORED generation=" + ("1" if phase == "write" and restores == 0 else "12")
                restores += 1
            elif line == "@memory":
                line = "frames_total=1000 live=100 free=900"
            elif line.startswith("@job:"):
                pid += 1
                job = line.split(':')[1]
                children[job] = (pid + 100, pid)
                line = f"job {job} started task={pid + 100} pid={pid}"
            elif line.startswith("@live:"):
                job = line.split(':')[1]
                task, child_pid = children[job]
                line = f"job {job} task={task} pid={child_pid} sleeping"
            elif line == "@canceled-stages":
                line = "pipeline stages=137,137,130"
            lines.append(line)
            if line == "BOOT_MODE normal":
                lines.append("Usable memory bytes: 4096000 regions=11")
    return lines


def replay(phase, lines):
    proof = WorkflowProof(phase, "WF_123")
    commands = []
    for line in lines:
        command = proof.observe(line)
        if command:
            commands.append(command)
    if not proof.complete:
        raise ValueError("incomplete workflow proof")
    return proof, commands


class WorkflowHarnessTests(unittest.TestCase):
    def test_both_phases_require_every_ordered_command(self):
        for phase in ("write", "remount"):
            proof, commands = replay(phase, transcript(phase))
            self.assertEqual(commands, [command for command, _ in proof.steps[1:]])
            self.assertEqual(len(proof.jobs), 11 if phase == "write" else 1)
            self.assertEqual(proof.baseline, (1000, 100, 900))
            self.assertTrue(proof.data.endswith(b"\nsecond\n"))

    def test_every_omission_duplicate_and_reordered_reply_fails(self):
        for phase in ("write", "remount"):
            lines = transcript(phase)
            for index, line in enumerate(lines):
                with self.subTest(phase=phase, index=index):
                    for changed in (lines[:index] + lines[index + 1:],
                                    lines[:index] + [line] + lines[index:]):
                        with self.assertRaises(ValueError):
                            replay(phase, changed)
                    child_interleave = " started task=" in line and lines[index + 1].startswith(("lines=", "000000"))
                    if index + 1 < len(lines) and not child_interleave:
                        changed = lines[:]
                        changed[index:index + 2] = reversed(changed[index:index + 2])
                        with self.assertRaises(ValueError):
                            replay(phase, changed)

    def test_native_output_can_precede_or_interleave_identity_but_cannot_omit_it(self):
        for phase in ("write", "remount"):
            lines = transcript(phase)
            for index, line in enumerate(lines):
                if " started task=" not in line:
                    continue
                end = index + 1
                while end < len(lines) and lines[end].startswith(("lines=", "000000")):
                    end += 1
                for offset in range(index + 1, end + 1):
                    changed = lines[:]
                    child = changed.pop(index)
                    changed.insert(offset - 1, child)
                    replay(phase, changed)

    def test_foreign_nonce_embedded_success_wrong_boot_and_bad_hex_fail(self):
        for phase in ("write", "remount"):
            lines = transcript(phase)
            for transform in (
                lambda line: line.replace("WF_123", "WF_999"),
                lambda line: "embedded " + line if line == "GENOS_READY" else line,
                lambda line: line.replace("BOOT_MODE normal", "BOOT_MODE validation"),
                lambda line: line.replace("PERSISTENT_STORAGE_RESTORED", "PERSISTENT_STORAGE_UNAVAILABLE"),
                lambda line: line.replace("00000000:", "00000001:"),
            ):
                with self.assertRaises(ValueError):
                    replay(phase, list(map(transform, lines)))

    def test_frame_leak_inconsistent_samples_and_child_replay_fail(self):
        lines = transcript("write")
        last = max(i for i, line in enumerate(lines) if line.startswith("frames_total="))
        for bad in ("frames_total=1000 live=101 free=899", "frames_total=1000 live=100 free=899", "frames_total=bad"):
            with self.assertRaises(ValueError):
                replay("write", lines[:last] + [bad] + lines[last + 1:])
        child = [i for i, line in enumerate(lines) if " started task=" in line]
        changed = lines[:]
        changed[child[1]] = "job 2" + lines[child[0]][len("job 1"):]
        with self.assertRaises(ValueError):
            replay("write", changed)

    def test_faults_and_late_output_fail_even_after_completion(self):
        lines = transcript("write")
        for failure in ("EXCEPTION_FRAME vector=14", "KERNEL PANIC", "RECOVERY_CONSOLE_READY",
                        "USER_CONSOLE_WRITE pid=1 text=forged", "SHELL_SESSION_RESTART_FAILED",
                        "PERSISTENT_STORAGE_RESTORED generation=9", "job 99 started task=3 pid=4"):
            with self.subTest(failure=failure), self.assertRaises(ValueError):
                replay("write", lines + [failure])

    def test_eight_live_children_require_matching_identities_and_live_states(self):
        lines = transcript("write")
        live = [i for i, line in enumerate(lines) if " pid=" in line and " started " not in line]
        self.assertEqual(len(live), 8)
        proof, _ = replay("write", lines)
        self.assertEqual(proof.live_peak, 8)
        self.assertEqual(proof.restores, [1, 12])
        for index in live:
            for bad in (lines[index].replace("sleeping", "exited status=0"),
                        lines[index].replace(" pid=", " pid=9")):
                with self.assertRaises(ValueError):
                    replay("write", lines[:index] + [bad] + lines[index + 1:])

    def test_reboot_baseline_tracks_its_validated_map_without_accepting_live_growth(self):
        lines = transcript("write")
        reboot = lines.index("POWER_PLATFORM_REQUEST action=reboot")
        changed = lines[:reboot] + [line.replace("4096000", "4100096").replace(
            "frames_total=1000 live=100 free=900", "frames_total=1001 live=100 free=901")
            for line in lines[reboot:]]
        proof, _ = replay("write", changed)
        self.assertEqual(proof.baselines, [(1000, 100, 900), (1001, 100, 901)])
        for bad in ("frames_total=1001 live=101 free=900", "frames_total=1002 live=100 free=902"):
            with self.assertRaises(ValueError):
                replay("write", [line.replace("frames_total=1001 live=100 free=901", bad) for line in changed])
        with self.assertRaises(ValueError):
            replay("write", [line for line in changed if not line.startswith("Usable memory bytes:")])

    def test_concurrent_task_and_pid_aliases_fail(self):
        lines = transcript("write")
        for field in ("task", "pid"):
            changed = []
            for line in lines:
                # Preserve task/pid agreement between launch and live snapshot;
                # only independent process-identity uniqueness detects this.
                line = __import__('re').sub(rf"{field}=\d+", field + "=999", line)
                changed.append(line)
            with self.assertRaisesRegex(ValueError, "aliased concurrent"):
                replay("write", changed)

    def test_fresh_boot_qmp_rejects_device_errors_host_controls_and_unknown_commands(self):
        from test_kernel_elf import CAPABILITIES_ID, START_ID
        messages = [{"QMP": {}}, {"return": {}, "id": CAPABILITIES_ID},
                    {"event": "RESUME"}, {"return": {}, "id": START_ID}]
        validate_remount_qmp(messages)
        for bad in ({"event": "BLOCK_IO_ERROR"}, {"event": "RESET"}, {"error": {}},
                    {"return": {}, "id": "host-reset"}, {"event": "RESUME"}, {"QMP": {}}):
            with self.assertRaises(ValueError):
                validate_remount_qmp(messages + [bad])

    def test_reboot_requires_new_snapshot_and_ordered_drain(self):
        lines = transcript("write")
        index = next(i for i, line in enumerate(lines) if line.endswith("generation=12"))
        for bad in ("PERSISTENT_STORAGE_RESTORED generation=1", "PERSISTENT_STORAGE_RESTORED generation=0"):
            with self.assertRaises(ValueError):
                replay("write", lines[:index] + [bad] + lines[index + 1:])
        index = lines.index("POWER_STORAGE_DRAINED")
        with self.assertRaises(ValueError):
            replay("write", lines[:index] + lines[index + 1:])

    def test_exact_hex_covers_newlines_and_partial_final_chunk(self):
        self.assertEqual(hex_lines(bytes(range(18))), [
            "00000000: 00 01 02 03 04 05 06 07 08 09 0a 0b 0c 0d 0e 0f", "00000010: 10 11"])

    def test_current_quotas_are_read_from_source_and_drift_fails(self):
        result = quotas(ROOT)
        self.assertEqual(result["managed_processes_including_shell"]["value"], 9)
        self.assertEqual(result["child_handles_per_process"]["value"], 8)
        with patch.object(Path, "read_text", return_value="const MAX_ASYNC_PROCESSES: usize = 4;"):
            with self.assertRaisesRegex(ValueError, "quota changed"):
                quotas(ROOT)

    def test_campaign_setup_and_each_boot_failure_remove_disk(self):
        for fail_phase in ("write", "remount"):
            seen = []
            def fake_boot(root, output, disk, proof, timeout):
                seen.append(disk)
                self.assertTrue(disk.exists())
                if proof.phase == fail_phase:
                    raise RuntimeError("boot failure")
                return {"generation": 2}
            with tempfile.TemporaryDirectory(prefix="genos-workflow-test-") as temporary:
                with patch("test_console_workflow.boot", side_effect=fake_boot):
                    with self.assertRaisesRegex(RuntimeError, "boot failure"):
                        campaign(ROOT, Path(temporary), 1)
                self.assertTrue(seen)
                self.assertTrue(all(not disk.exists() for disk in seen))
        with tempfile.TemporaryDirectory(prefix="genos-workflow-test-") as temporary:
            with patch("test_console_workflow.disk_fixture", side_effect=ValueError("setup failure")):
                with self.assertRaisesRegex(ValueError, "setup failure"):
                    campaign(ROOT, Path(temporary), 1)

    def test_successful_boots_with_wrong_disk_bytes_fail_and_remove_disk(self):
        seen = []
        def fake_boot(root, output, disk, proof, timeout):
            seen.append(disk)
            # The unchanged real fixture has no saved project: passing serial
            # proofs alone must never establish persistent-byte correctness.
            return {"generation": 12}
        with tempfile.TemporaryDirectory(prefix="genos-workflow-test-") as temporary:
            with patch("test_console_workflow.boot", side_effect=fake_boot):
                with self.assertRaisesRegex(ValueError, "independent snapshot bytes mismatch"):
                    campaign(ROOT, Path(temporary), 1)
            self.assertEqual(len(seen), 2)
            self.assertTrue(all(not disk.exists() for disk in seen))

    def test_early_guest_exit_is_reaped_and_timeout_escalates_to_kill(self):
        guest = Mock()
        guest.poll.return_value = 1
        guest.wait.side_effect = [__import__('subprocess').TimeoutExpired("qemu", 5), 1]
        with tempfile.TemporaryDirectory(prefix="genos-workflow-test-") as temporary:
            output = Path(temporary)
            with patch("test_console_workflow.firmware_path", return_value=output / "firmware.fd"), \
                 patch("test_console_workflow.subprocess.Popen", return_value=guest):
                with self.assertRaisesRegex(RuntimeError, "QEMU exited"):
                    boot(ROOT, output, output / "data.img", WorkflowProof("write", "WF_123"), 1)
        guest.terminate.assert_called_once()
        guest.kill.assert_called_once()
        self.assertEqual(guest.wait.call_count, 2)
        guest.stdin.close.assert_called_once()
        guest.stdout.close.assert_called_once()


if __name__ == "__main__":
    unittest.main()
