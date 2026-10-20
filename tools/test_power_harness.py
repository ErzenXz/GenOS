"""Regressions for native guest power proof and retained monitor evidence."""
import copy
import io
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest import mock

from test_kernel_elf import CAPABILITIES_ID, START_ID
from test_power import CASES, DIRTY_COMMAND, DIRTY_ID, FLUSH_FAILURE, Proof, boot, dirty_unused_sector, validate_qmp

NONCE = "POWER_1234567890"


def transcript(case):
    proof = Proof(case, NONCE)
    return ["job 1 started task=257 pid=7" if line == "@child" else
            "job 1 task=257 pid=7 sleeping" if line == "@live-child" else line
            for _, records in proof.steps for line in records]


def replay(case, lines):
    proof = Proof(case, NONCE)
    commands = []
    for line in lines:
        command = proof.observe(line)
        if command:
            commands.append(command.decode().rstrip("\r"))
    if not proof.complete:
        raise ValueError("incomplete proof")
    return commands


def messages(case):
    records = [{"QMP": {"version": {}, "capabilities": []}},
               {"return": {}, "id": CAPABILITIES_ID}, {"event": "RESUME"},
               {"return": {}, "id": START_ID}]
    if case != "failed-flush":
        reboot = case == "reboot"
        records.append({"event": "RESET" if reboot else "SHUTDOWN",
                        "data": {"guest": True, "reason": "guest-reset" if reboot else "guest-shutdown"}})
    else:
        records.append({"return": "", "id": DIRTY_ID})
        records.append({"event": "BLOCK_IO_ERROR", "data": {"device": "genos-data", "nospace": False,
                        "operation": "write", "action": "report", "reason": "Input/output error"}})
    return records


class PowerProofTests(unittest.TestCase):
    def test_all_cases_require_real_command_sequence(self):
        for case in CASES:
            commands = replay(case, transcript(case))
            self.assertEqual(commands, [command for command, _ in Proof(case, NONCE).steps if command])
            self.assertIn("run init hold", commands)
            self.assertIn("ps", commands)
            if case == "reboot":
                self.assertLess(commands.index("reboot"), commands.index("cat /USER/POWER.TXT"))
            elif case == "failed-flush":
                self.assertFalse(any(command.startswith("write ") for command in commands))
                self.assertIn("export /USER/POWER.TXT", commands)

    def test_each_record_omission_duplication_and_reordering_rejected(self):
        for case in CASES:
            lines = transcript(case)
            for index in range(len(lines)):
                for changed in (lines[:index] + lines[index + 1:], lines[:index] + [lines[index]] + lines[index:],
                                lines[:index] + ["forged " + lines[index]] + lines[index + 1:]):
                    with self.subTest(case=case, index=index), self.assertRaises(ValueError):
                        replay(case, changed)
            for index in range(len(lines) - 1):
                changed = lines[:]
                changed[index], changed[index + 1] = changed[index + 1], changed[index]
                with self.subTest(case=case, index=index), self.assertRaises(ValueError):
                    replay(case, changed)

    def test_wrong_owner_dead_child_wrong_policy_and_post_completion_faults_fail(self):
        for case in CASES:
            for bad in ("job 1 task=258 pid=7 sleeping", "job 1 task=257 pid=8 ready", "job 1 task=257 pid=7 exited status=0"):
                lines = transcript(case)
                lines[lines.index("job 1 task=257 pid=7 sleeping")] = bad
                with self.subTest(case=case, bad=bad), self.assertRaises(ValueError):
                    replay(case, lines)
            for extra in ("POWER_PLATFORM_REQUEST action=reboot", "BOOT_MODE validation", "RECOVERY_CONSOLE_READY",
                          "EXCEPTION_FRAME vector=6", "KERNEL PANIC", "POWER_STORAGE_QUARANTINED policy=recovery"):
                with self.subTest(case=case, extra=extra), self.assertRaises(ValueError):
                    replay(case, transcript(case) + [extra])
        with self.assertRaises(ValueError):
            Proof("other", NONCE)
        with self.assertRaises(ValueError):
            Proof("shutdown", "not a challenge")

    def test_native_qmp_events_require_guest_reason_and_exact_action(self):
        for case in CASES:
            validate_qmp(messages(case), case)
            if case == "failed-flush":
                for other in ("shutdown", "reboot"):
                    with self.assertRaises(ValueError):
                        validate_qmp(messages(other), case)
                continue
            for data in ({}, None, {"guest": 1, "reason": "guest-shutdown"},
                         {"guest": False, "reason": "guest-reset"},
                         {"guest": True, "reason": "host-qmp-system-reset"},
                         {"guest": True, "reason": "host-qmp-quit"}):
                records = messages(case)
                records[-1]["data"] = data
                with self.subTest(case=case, data=data), self.assertRaises(ValueError):
                    validate_qmp(records, case)
            records = messages(case)
            records[-1]["event"] = "SHUTDOWN" if case == "reboot" else "RESET"
            with self.assertRaises(ValueError):
                validate_qmp(records, case)

    def test_rtc_diagnostics_never_replace_guest_power_event(self):
        diagnostic = {"event": "RTC_CHANGE", "data": {"offset": -1, "qom-path": "/machine/device/rtc"}}
        for case in CASES:
            records = messages(case)
            validate_qmp(records[:4] + [diagnostic] + records[4:], case)
            if case != "failed-flush":
                with self.assertRaises(ValueError):
                    validate_qmp(records[:4] + [diagnostic], case)
            for data in ({}, {"offset": True, "qom-path": "/rtc"}, {"offset": 0, "qom-path": "/fake"}):
                with self.assertRaises(ValueError):
                    validate_qmp(records + [{"event": "RTC_CHANGE", "data": data}], case)

    def test_flush_device_error_requires_exact_device_action_and_single_failure(self):
        for key, value in (("device", "boot"), ("nospace", True), ("operation", "read"),
                           ("action", "stop"), ("reason", "different error")):
            records = messages("failed-flush")
            records[-1]["data"][key] = value
            with self.assertRaises(ValueError):
                validate_qmp(records, "failed-flush")
        error = messages("failed-flush")[-1]
        for case in ("shutdown", "reboot", "unavailable"):
            with self.assertRaises(ValueError):
                validate_qmp(messages(case) + [error], case)

    def test_qmp_omissions_duplicates_reordering_faults_and_ambiguous_records(self):
        for case in CASES:
            records = messages(case)
            for index in range(len(records)):
                for changed in (records[:index] + records[index + 1:], records + [records[index]]):
                    with self.subTest(case=case, index=index), self.assertRaises(ValueError):
                        validate_qmp(changed, case)
            for extra in ({}, [], {"error": {}}, {"event": "WATCHDOG"}, {"event": "GUEST_PANICKED"},
                          {"event": "STOP"}, {"event": "SHUTDOWN", "return": {}}, {"event": "FAKE"}):
                with self.subTest(case=case, extra=extra), self.assertRaises(ValueError):
                    validate_qmp(records + [extra], case)
            wrong = copy.deepcopy(records)
            wrong[1], wrong[3] = wrong[3], wrong[1]
            with self.assertRaises(ValueError):
                validate_qmp(wrong, case)
            wrong = copy.deepcopy(records)
            wrong[1]["return"] = {"unexpected": True}
            with self.assertRaises(ValueError):
                validate_qmp(wrong, case)
            if case != "failed-flush":
                wrong = records[:]
                wrong.insert(1, wrong.pop())
                with self.assertRaises(ValueError):
                    validate_qmp(wrong, case)
        # cont ack can legitimately land before or after RESUME.
        good = messages("reboot")
        good[2], good[3] = good[3], good[2]
        validate_qmp(good, "reboot")

    def test_failed_negotiation_stops_owned_process_and_removes_disk(self):
        for kill in (False, True):
            with self.subTest(kill=kill), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                process = mock.Mock()
                process.poll.return_value = None
                process.wait.side_effect = [subprocess.TimeoutExpired("qemu", 5), 0] if kill else None
                with (mock.patch("test_power.qemu_args", return_value=["qemu"]),
                      mock.patch("test_power.firmware_path", return_value="firmware"),
                      mock.patch("test_power.load_profile", return_value={"boot_drive": "raw"}),
                      mock.patch("test_power.subprocess.Popen", return_value=process),
                      mock.patch("test_power.connect_qmp", side_effect=TimeoutError("negotiation"))):
                    with self.assertRaises(TimeoutError):
                        boot(root, root, "unavailable", 1)
                process.terminate.assert_called_once()
                self.assertEqual(process.kill.call_count, int(kill))
                self.assertFalse((root / "data.img").exists())
                self.assertTrue((root / "qemu-command.json").is_file())
                self.assertTrue((root / "qmp.log").is_file())

    def test_unused_sector_preparation_requires_exact_acknowledgement(self):
        for reply in ({"return": "", "id": DIRTY_ID}, None, {"return": "error", "id": DIRTY_ID},
                      {"return": "", "id": "other"}, {"error": {}, "id": DIRTY_ID}):
            monitor = mock.Mock()
            monitor.sent = io.BytesIO()
            monitor.read.side_effect = [{"event": "RTC_CHANGE"}, reply]
            if reply == {"return": "", "id": DIRTY_ID}:
                dirty_unused_sector(monitor, 1e12)
            else:
                with self.assertRaises(ValueError):
                    dirty_unused_sector(monitor, 1e12)
            self.assertIn(DIRTY_COMMAND, monitor.sent.getvalue().decode().replace('\\"', '"'))

    def test_continuing_guest_requires_full_transcript_live_process_and_native_event(self):
        for case, mutation in (("reboot", None), ("failed-flush", None),
                               ("reboot", "host-reset"), ("failed-flush", "power-event"),
                               ("reboot", "serial-budget"), ("reboot", "missing-evidence")):
            with self.subTest(case=case, mutation=mutation), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                lines = transcript(case)
                if mutation == "missing-evidence":
                    lines.remove("POWER_NETWORK_STOPPED")
                wire = ("\n".join(lines) + "\n").encode()
                if mutation == "serial-budget":
                    wire = b"x" * 65537 + b"\n"
                process = mock.Mock()
                process.stdout = io.BytesIO(wire)
                process.stdin = io.BytesIO()
                process.poll.return_value = None
                process.wait.return_value = 0
                monitor = mock.Mock()
                monitor.messages = messages(case)
                monitor.read.side_effect = TimeoutError("no further monitor data")
                if mutation == "host-reset":
                    monitor.messages[-1]["data"]["guest"] = False
                elif mutation == "power-event":
                    monitor.messages = messages("shutdown")
                profile = {"boot_drive": "raw", "storage_controller": "controller", "storage_device": "device",
                           "network_backend": "backend", "network_device": "nic"}
                def prepare(_monitor, _deadline):
                    disk = root / "data.img"
                    disk.write_bytes(disk.read_bytes()[:-512] + bytes([0x5a]) * 512)
                with (mock.patch("test_power.qemu_args", return_value=["qemu"]),
                      mock.patch("test_power.firmware_path", return_value="firmware"),
                      mock.patch("test_power.load_profile", return_value=profile),
                      mock.patch("test_power.subprocess.Popen", return_value=process),
                      mock.patch("test_power.connect_qmp", return_value=mock.Mock()),
                      mock.patch("test_power.QmpMonitor", return_value=monitor),
                      mock.patch("test_power.dirty_unused_sector", side_effect=prepare),
                      mock.patch("test_power.time.time_ns", return_value=1234567890)):
                    if mutation is None:
                        result = boot(root, root, case, 2)
                        self.assertEqual(result["events"], [] if case == "failed-flush" else messages(case)[-1:])
                    else:
                        with self.assertRaises(ValueError):
                            boot(root, root, case, 2)
                process.terminate.assert_called_once()
                self.assertFalse((root / "data.img").exists())
                if case == "failed-flush":
                    self.assertEqual((root / "blkdebug.conf").read_text(), FLUSH_FAILURE)
                if mutation is None:
                    self.assertEqual((root / "serial.log").read_text(), wire.decode())
                    self.assertEqual(process.stdin.getvalue().decode().splitlines(),
                                     [command for command, _ in Proof(case, NONCE).steps if command])

    def test_failure_is_real_next_flush_device_injection(self):
        self.assertIn('event = "flush_to_disk"', FLUSH_FAILURE)
        self.assertIn('errno = "5"', FLUSH_FAILURE)
        self.assertIn('once = "on"', FLUSH_FAILURE)
        self.assertNotIn('set-state', FLUSH_FAILURE)


if __name__ == "__main__":
    unittest.main()
