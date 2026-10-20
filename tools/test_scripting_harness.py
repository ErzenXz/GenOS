"""Failure/omission tests for the ordered scripting acceptance proof."""
import struct
from pathlib import Path
import tempfile
from unittest.mock import patch
import unittest

from test_scripting import CASES, Proof, boot, disk_fixture, elf_layout, sources


def transcript(mode, case):
    proof = Proof(mode, case, "TEST_NONCE")
    lines = []
    trace = False
    for _, replies in proof.steps:
        for line in replies:
            if line == "@shell":
                line = "USER_SHELL_SPAWN pid=55 task=256 supervisor=0xc20000000000000f"
                trace = True
            elif line == "GENOS_READY":
                trace = False
            elif trace:
                line = "USER_CONSOLE_WRITE pid=55 text=" + line
            elif line == "@memory":
                line = "frames_total=1000 live=100 free=900"
            lines.append(line)
    return lines


def replay(mode, case, lines):
    proof = Proof(mode, case, "TEST_NONCE")
    commands = []
    for line in lines:
        command = proof.observe(line)
        if command:
            commands.append(command)
    if not proof.complete:
        raise ValueError("incomplete scripting proof")
    return proof, commands


class ScriptingHarnessTests(unittest.TestCase):
    def test_shell_layout_keeps_readonly_slot_permissions_and_all_budgets(self):
        def fixture(segments):
            data = bytearray(64 + 56 * len(segments))
            data[:7] = b"\x7fELF\x02\x01\x01"
            struct.pack_into("<H", data, 16, 2)
            struct.pack_into("<Q", data, 32, 64)
            struct.pack_into("<H", data, 56, len(segments))
            for index, (flags, address, size) in enumerate(segments):
                struct.pack_into("<IIQQQQQQ", data, 64 + 56 * index, 1, flags, 0, address, address, 0, size, 4096)
            return data
        base = 0x400000000000
        segments = [(4, base + 0x1000, 4096), (6, base + 0x2000, 4096), (5, base + 0x3000, 32768)]
        with tempfile.TemporaryDirectory(prefix="genos-shell-layout-") as temporary:
            path = Path(temporary) / "shell.elf"
            path.write_bytes(fixture(segments))
            self.assertEqual({key: value for key, value in elf_layout(path).items() if key != "sha256"}, {"ro": 4096, "rw": 4096, "rx": 32768})
            for index in range(3):
                flags, address, size = segments[index]
                for replacement in [(7, address, size), (flags, address + 4096, size), (flags, address, size + 1)]:
                    invalid = segments.copy()
                    invalid[index] = replacement
                    path.write_bytes(fixture(invalid))
                    with self.subTest(index=index, segment=replacement), self.assertRaises(ValueError):
                        elf_layout(path)
            path.write_bytes(fixture(segments + [(4, base, 1)]))
            with self.assertRaises(ValueError):
                elf_layout(path)

    def test_all_cases_require_ordered_commands_in_both_policies(self):
        for mode in ("normal", "validation"):
            for case in CASES:
                proof, commands = replay(mode, case, transcript(mode, case))
                self.assertEqual(commands, [(command + "\r").encode() for command, _ in proof.steps[1:]])

    def test_each_missing_response_and_foreign_nonce_denies_completion(self):
        for case in CASES:
            lines = transcript("normal", case)
            for index in range(len(lines)):
                with self.subTest(case=case, index=index), self.assertRaises(ValueError):
                    replay("normal", case, lines[:index] + lines[index + 1:])
            with self.assertRaises(ValueError):
                replay("normal", case, [line.replace("TEST_NONCE", "FOREIGN_NONCE") for line in lines])

    def test_duplicates_reordering_and_embedded_markers_are_not_proof(self):
        lines = transcript("normal", "session")
        for marker in ("GENOS_READY", "script status=0", "script line 65: script exceeds 64 lines"):
            index = lines.index(marker)
            with self.subTest(marker=marker), self.assertRaises(ValueError):
                replay("normal", "session", lines[:index] + [marker] + lines[index:])
            with self.assertRaises(ValueError):
                replay("normal", "session", ["embedded " + line if line == marker else line for line in lines])
        with self.assertRaises(ValueError):
            replay("normal", "session", list(reversed(lines)))

    def test_leak_fault_wrong_policy_and_effect_before_admission_fail(self):
        lines = transcript("normal", "session")
        index = max(i for i, line in enumerate(lines) if line.startswith("frames_total="))
        with self.assertRaises(ValueError):
            replay("normal", "session", lines[:index] + ["frames_total=1000 live=101 free=899"] + lines[index + 1:])
        for marker in ("MUST_NOT_EXECUTE", "EXCEPTION_FRAME vector=14", "BOOT_MODE validation", "USER_SHELL_INVALID", "RECOVERY_CONSOLE_READY"):
            with self.subTest(marker=marker), self.assertRaises(ValueError):
                replay("normal", "session", lines + [marker])

    def test_validation_startup_authenticates_the_actual_shell_and_rejects_its_faults(self):
        lines = transcript("validation", "startup")
        replay("validation", "startup", ["EXCEPTION_FRAME vector=14"] + lines)
        for change in (lambda line: line.replace("pid=55 text=", "pid=54 text="),
                       lambda line: line.replace("USER_CONSOLE_WRITE pid=55 text=", "embedded "),
                       lambda line: line.replace("USER_CONSOLE_WRITE pid=55 text=", "")):
            with self.assertRaises(ValueError):
                replay("validation", "startup", [change(line) for line in lines])
        index = next(i for i, line in enumerate(lines) if line.startswith("USER_SHELL_SPAWN")) + 1
        with self.assertRaises(ValueError):
            replay("validation", "startup", lines[:index] + ["EXCEPTION_FRAME vector=14"] + lines[index:])

    def test_vm_setup_failure_removes_the_disposable_disk(self):
        with tempfile.TemporaryDirectory(prefix="genos-script-setup-") as temporary:
            evidence = Path(temporary)
            with patch("test_scripting.qemu_args", side_effect=ValueError("setup failure")):
                with self.assertRaisesRegex(ValueError, "setup failure"):
                    boot(Path(__file__).resolve().parents[1], evidence, "normal", "session", 1)
            self.assertFalse((evidence / "data.img").exists())

    def test_fixtures_match_bounded_snapshot_contract(self):
        for case in CASES:
            files = sources(case, "TEST_NONCE")
            image = disk_fixture(files)
            self.assertEqual(len(image), 8 * 1024 * 1024)
            self.assertEqual(image[510:512], b"\x55\xaa")
            slot = bytearray(image[65 * 512:105 * 512])
            expected = struct.unpack_from("<I", slot, 20)[0]
            slot[20:24] = bytes(4)
            checksum = 0x811c9dc5
            for byte in slot:
                checksum = ((checksum ^ byte) * 0x01000193) & 0xffffffff
            self.assertEqual(checksum, expected)
        self.assertEqual(len(sources("session", "TEST_NONCE")["EXACT.SH"]), 512)


if __name__ == "__main__":
    unittest.main()
