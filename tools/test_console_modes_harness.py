#!/usr/bin/env python3
"""Negative evidence for native terminal mode restoration orchestration."""
import shutil
from pathlib import Path
import tempfile
import unittest

from test_console_modes import BANNER, ModeProof, RAW_BYTES, patch_fixture

ROOT = Path(__file__).resolve().parents[1]
MEMORY = "frames_total=1000 live=100 free=900"
FRAME = ("EXCEPTION_FRAME vector=6 cpl=3 error=0x0 rip=0x400000003234 "
         "cs=0x33 rflags=0x202 rsp=0x40000000fff0 ss=0x2b cr2=0x0")


def transcript():
    return [FRAME if line == "@fault" else MEMORY if line == "@memory" else line
            for _, replies in ModeProof("MODE_TEST").steps for line in replies]


def replay(lines):
    proof = ModeProof("MODE_TEST")
    commands = []
    for line in lines:
        command = proof.observe(line)
        if command is not None:
            commands.append(command)
    if not proof.complete:
        raise ValueError("incomplete console mode proof")
    return proof, commands


class ConsoleModesHarnessTests(unittest.TestCase):
    def test_ordered_transcript_requests_raw_bytes_and_all_three_retirements(self):
        proof, commands = replay(transcript())
        self.assertEqual(commands, [command for command, _ in proof.steps[1:]])
        self.assertEqual(proof.faults, 1)
        for byte in RAW_BYTES:
            self.assertIn(bytes((byte,)), commands)
        for cause in ("exit", "fault", "kill"):
            self.assertIn(("mode-" + cause + "\r").encode(), commands)
        self.assertEqual(commands.count(b"mem\r"), 5)

    def test_every_missing_response_refuses_completion(self):
        lines = transcript()
        for index in range(len(lines)):
            with self.subTest(index=index), self.assertRaises(ValueError):
                replay(lines[:index] + lines[index + 1:])

    def test_duplicate_and_unordered_responses_fail(self):
        lines = transcript()
        for index, line in enumerate(lines):
            with self.subTest(index=index), self.assertRaises(ValueError):
                replay(lines[:index] + [line] + lines[index:])
        with self.assertRaises(ValueError):
            replay(list(reversed(lines)))

    def test_exact_raw_values_reject_decoder_folding_or_cancel(self):
        for byte in RAW_BYTES:
            original = f"MODE_BYTE={byte}"
            for changed in (f"MODE_BYTE={byte + 1}", "^C", "MODE_BYTE=garbage", "forged " + original):
                lines = [changed if line == original else line for line in transcript()]
                with self.subTest(byte=byte, changed=changed), self.assertRaises(ValueError):
                    replay(lines)

    def test_noecho_command_and_raw_echo_are_rejected(self):
        lines = transcript()
        index = lines.index("genos> MODE_TEST_HIDDEN")
        for leaked in ("genos> echo MODE_TEST_HIDDEN", "/> echo MODE_TEST_HIDDEN", "echo MODE_TEST_HIDDEN",
                       "\x1b", "\x03", "\x00", "\ufffd"):
            with self.subTest(leaked=leaked), self.assertRaises(ValueError):
                replay(lines[:index] + [leaked] + lines[index:])

    def test_raw_framing_preserves_cr_and_rejects_extra_lf(self):
        proof = ModeProof("MODE_TEST")
        proof.step = 1
        self.assertEqual(proof.decode_line(b"\rMODE_BYTE=13\n"), "\rMODE_BYTE=13")
        self.assertEqual(proof.decode_line(b"MODE_BYTE=13\r\n"), "MODE_BYTE=13\r")
        for byte in (13, 10):
            lines = transcript()
            index = lines.index(f"MODE_BYTE={byte}")
            for leak in ("", "\r", "\rMODE_BYTE=13"):
                with self.subTest(byte=byte, leak=leak), self.assertRaises(ValueError):
                    replay(lines[:index] + [leak] + lines[index:])
        for raw in (b"\xff\n", b"\x80\n"):
            with self.assertRaises(UnicodeDecodeError):
                proof.decode_line(raw)

    def test_mode_get_requires_exact_default_after_each_retirement(self):
        lines = transcript()
        indexes = [index for index, line in enumerate(lines) if line == "MODE_GET=1"]
        self.assertEqual(len(indexes), 4)
        for index in indexes:
            changed = list(lines)
            changed[index] = "MODE_GET=2"
            with self.subTest(index=index), self.assertRaises(ValueError):
                replay(changed)

    def test_mode_owner_fault_requires_actual_ring3_ud2(self):
        for old, new in (("vector=6", "vector=14"), ("cpl=3", "cpl=0"), ("error=0x0", "error=0x1"),
                         ("cs=0x33", "cs=0x8"), ("ss=0x2b", "ss=0x10"),
                         ("rip=0x400000003234", "rip=0x400000002234"),
                         ("rsp=0x40000000fff0", "rsp=0x40000000a000")):
            lines = [line.replace(old, new) if line == FRAME else line for line in transcript()]
            with self.subTest(new=new), self.assertRaises(ValueError):
                replay(lines)

    def test_exact_resource_baseline_after_modes_and_each_replacement(self):
        lines = transcript()
        indexes = [index for index, line in enumerate(lines) if line == MEMORY]
        for index in indexes[1:]:
            for value in ("frames_total=1000 live=101 free=899", "frames_total=1000 live=100 free=899", "frames_total=bad"):
                changed = list(lines)
                changed[index] = value
                with self.subTest(index=index, value=value), self.assertRaises(ValueError):
                    replay(changed)

    def test_forged_nonce_marker_and_failures_after_completion_are_rejected(self):
        for old, replacement in (("MODE_TEST_RAW", "MODE_OLD_RAW"), ("MODE_RAW_READY", "forged MODE_RAW_READY"),
                                 ("SHELL_SESSION_RESTARTED", "forged SHELL_SESSION_RESTARTED")):
            with self.subTest(old=old), self.assertRaises(ValueError):
                replay([line.replace(old, replacement) for line in transcript()])
        for marker in ("KERNEL PANIC", "SHELL_SESSION_RESTART_FAILED policy=stop", "RECOVERY_CONSOLE_READY",
                       "MODE_GET=1", FRAME):
            with self.subTest(marker=marker), self.assertRaises(ValueError):
                replay(transcript() + [marker])

    def test_fixture_only_adds_user_calls_fault_and_actual_manager_kill(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for name in ("userspace/shell/src/main.rs", "kernel/src/userspace.rs"):
                destination = root / name
                destination.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(ROOT / name, destination)
            patch = patch_fixture(root)
            self.assertIn("runtime::console_mode(console, 1, 2)", patch)
            self.assertIn('asm!("ud2", options(noreturn))', patch)
            self.assertIn("return self.kill(task_id).map", patch)
            self.assertIn("update.console = console;", patch)
            for forbidden in ("terminal_mode =", "console_mode =", "complete_terminal(", "serial_keys", "linker.ld", "fail_after"):
                self.assertNotIn(forbidden, patch)
            with self.assertRaises(ValueError):
                patch_fixture(root)

    def test_invalid_nonce_is_rejected(self):
        for nonce in ("", "other", "MODE_bad\n", "MODE_A B"):
            with self.subTest(nonce=nonce), self.assertRaises(ValueError):
                ModeProof(nonce)


if __name__ == "__main__":
    unittest.main()
