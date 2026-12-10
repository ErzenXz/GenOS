#!/usr/bin/env python3
"""Negative evidence for the session fault/allocation-failure QEMU harness."""
import shutil
from pathlib import Path
import tempfile
import unittest

from test_session_recovery import BOOT_EXCEPTIONS, CASES, SessionProof, patch_fixture

ROOT = Path(__file__).resolve().parents[1]
FRAME = ("EXCEPTION_FRAME vector=6 cpl=3 error=0x0 rip=0x400000001234 "
         "cs=0x33 rflags=0x202 rsp=0x40000000fff0 ss=0x2b cr2=0x0")
MEMORY = "frames_total=1000 live=100 free=900"


def transcript(case):
    proof = SessionProof(case, "TEST_NONCE")
    return [FRAME if line == "@fault" else MEMORY if line == "@memory" else line
            for _, replies in proof.steps for line in replies]


def replay(case, lines):
    proof = SessionProof(case, "TEST_NONCE")
    commands = []
    for line in lines:
        command = proof.observe(line)
        if command is not None:
            commands.append(command)
    if not proof.complete:
        raise ValueError("incomplete transcript")
    return proof, commands


class SessionRecoveryHarnessTests(unittest.TestCase):
    def test_both_ordered_transcripts_request_real_commands(self):
        for case in CASES:
            proof, commands = replay(case, transcript(case))
            self.assertEqual(proof.faults, 4 if case == "cpu-fault" else 0)
            self.assertEqual(commands, [(command + "\r").encode() for command, _ in proof.steps[1:]])
            self.assertIn(b"mount readonly\r", commands)
            self.assertIn(b"cat /TEST_NONCE\r", commands)

    def test_every_missing_response_refuses_completion(self):
        for case in CASES:
            lines = transcript(case)
            for index in range(len(lines)):
                with self.subTest(case=case, index=index), self.assertRaises(ValueError):
                    replay(case, lines[:index] + lines[index + 1:])

    def test_critical_duplicates_and_out_of_order_proofs_are_rejected(self):
        for case in CASES:
            lines = transcript(case)
            for index, line in enumerate(lines):
                if any(token in line for token in ("SHELL_SESSION_", "EXCEPTION_FRAME", "RECOVERY_CONSOLE_READY", "NORMAL_SHELL_READY")):
                    with self.subTest(case=case, line=line), self.assertRaises(ValueError):
                        replay(case, lines[:index] + [line] + lines[index:])
            with self.assertRaises(ValueError):
                replay(case, list(reversed(lines)))

    def test_fault_requires_ring3_ud2_and_valid_native_ranges(self):
        for old, new in (("vector=6", "vector=14"), ("cpl=3", "cpl=0"),
                         ("error=0x0", "error=0x1"), ("cs=0x33", "cs=0x8"),
                         ("rip=0x400000001234", "rip=0xffff800000001000"),
                         ("rsp=0x40000000fff0", "rsp=0x40000000a000")):
            lines = [line.replace(old, new) if line.startswith("EXCEPTION_FRAME") else line
                     for line in transcript("cpu-fault")]
            with self.subTest(new=new), self.assertRaises(ValueError):
                replay("cpu-fault", lines)

    def test_memory_reclamation_is_exact(self):
        lines = transcript("cpu-fault")
        indexes = [index for index, line in enumerate(lines) if line == MEMORY]
        self.assertEqual(len(indexes), 2)
        for replacement in ("frames_total=1000 live=101 free=899", "frames_total=1000 live=100 free=899", "frames_total=garbage"):
            changed = list(lines)
            changed[indexes[1]] = replacement
            with self.subTest(replacement=replacement), self.assertRaises(ValueError):
                replay("cpu-fault", changed)

    def test_embedded_forged_markers_do_not_satisfy_response(self):
        for case in CASES:
            for marker in ("RECOVERY_CONSOLE_READY", "NORMAL_SHELL_READY"):
                lines = ["forged " + line if line == marker else line for line in transcript(case)]
                with self.subTest(case=case, marker=marker), self.assertRaises(ValueError):
                    replay(case, lines)
            lines = [line.replace("TEST_NONCE", "OLD_NONCE") for line in transcript(case)]
            with self.assertRaises(ValueError):
                replay(case, lines)

    def test_fatal_or_validation_records_fail_even_after_completion(self):
        for case in CASES:
            for marker in ("KERNEL PANIC", "EXCEPTION_FATAL_HALT", "BOOT_MODE validation", "SHELL_SESSION_RESTART_FAILED policy=stop"):
                with self.subTest(case=case, marker=marker), self.assertRaises(ValueError):
                    replay(case, transcript(case) + [marker])

    def test_fixture_changes_only_instruction_or_existing_allocator_seam(self):
        for case in CASES:
            with tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                for name in ("userspace/shell/src/main.rs", "kernel/src/memory.rs", "kernel/src/userspace.rs"):
                    destination = root / name
                    destination.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(ROOT / name, destination)
                patch = patch_fixture(root, case)
                self.assertNotIn("runtime.rs", patch)
                self.assertNotIn("interrupts.rs", patch)
                self.assertNotIn("recovery_console.rs", patch)
                if case == "cpu-fault":
                    self.assertIn('asm!("ud2", options(noreturn))', patch)
                    self.assertNotIn("kernel/src/", patch)
                else:
                    self.assertIn("crate::memory::fail_after(Some(0));", patch)
                    self.assertIn("self.spawn_shell(task_id)", patch)
                    self.assertEqual((root / "kernel/src/memory.rs").read_text().count('#[cfg(feature = "memory-test-faults")]'), 3)
                with self.assertRaises(ValueError):
                    patch_fixture(root, case)

    def test_architecture_readiness_is_required_once_during_boot(self):
        for case in CASES:
            lines = transcript(case)
            for marker in BOOT_EXCEPTIONS:
                index = lines.index(marker)
                self.assertLess(index, lines.index("GENOS_READY"))
                for changed in (lines[:index] + [marker] + lines[index:],
                                lines[:index] + lines[index + 1:] + [marker],
                                lines[:index] + [marker + " forged"] + lines[index + 1:]):
                    with self.subTest(case=case, marker=marker), self.assertRaises(ValueError):
                        replay(case, changed)
            proof = SessionProof(case, "TEST_NONCE")
            for line in ("GenOS kernel entered", "BOOT_MODE normal", "BOOT_MEMORY_MAP_VALIDATED",
                         "CPU_MACHINE_CHECK_READY available=1 policy=halt", BOOT_EXCEPTIONS[0],
                         "IRQ_HARDWARE_ON", BOOT_EXCEPTIONS[1]):
                self.assertIsNone(proof.observe(line))

    def test_unknown_case_is_rejected_before_file_access(self):
        with self.assertRaises(ValueError):
            patch_fixture(Path("/missing"), "unknown")
        with self.assertRaises(ValueError):
            SessionProof("unknown", "TEST")


if __name__ == "__main__":
    unittest.main()
