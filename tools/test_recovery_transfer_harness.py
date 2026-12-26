"""Reject incomplete/forged serial snapshots and exercise transfer cleanup."""
import io
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch
from types import SimpleNamespace

from test_recovery_transfer import Capture, SIZE, Serial, boot, decode_snapshot, disk_snapshot, failed_repair
from test_scripting import disk_fixture


def snapshot():
    return disk_fixture({"PROOF.BIN": b"exact\0\xff"})[65 * 512:105 * 512]


def records(data):
    return [f"RECOVERY_BACKUP_BEGIN bytes={SIZE}"] + ["hex=" + data[i:i + 32].hex() for i in range(0, len(data), 32)] + ["RECOVERY_BACKUP_END"]


def capture(lines):
    proof = Capture()
    for line in lines:
        proof.observe(line)
    if not proof.done:
        raise ValueError("incomplete capture")
    return bytes(proof.data)


class RecoveryTransferHarnessTests(unittest.TestCase):
    def test_complete_capture_retains_exact_binary_and_generation(self):
        data = snapshot()
        self.assertEqual(capture(records(data)), data)
        self.assertEqual(decode_snapshot(data), (1, {"/USER/PROOF.BIN": b"exact\0\xff"}))

    def test_every_omitted_duplicated_or_substituted_record_fails(self):
        lines = records(snapshot())
        # The padded all-zero chunks can repeat legitimately. Duplicating one
        # still must fail exact total size; changing order of identical zero
        # chunks has no observable semantic effect.
        for index in range(len(lines)):
            for altered in (lines[:index] + lines[index + 1:], lines[:index] + [lines[index]] + lines[index:], lines[:index] + ["forged"] + lines[index + 1:]):
                with self.subTest(index=index), self.assertRaises(ValueError):
                    capture(altered)

    def test_wrong_header_hex_bounds_order_checksum_and_trailing_data_fail(self):
        lines = records(snapshot())
        for bad in ("RECOVERY_BACKUP_BEGIN bytes=20479", "RECOVERY_BACKUP_BEGIN bytes=20481", "embedded " + lines[0]):
            with self.assertRaises(ValueError):
                capture([bad] + lines[1:])
        for bad in ("hex=00", "hex=" + "00" * 33, "hex=" + "GG" * 32, "hex=" + "FF" * 32):
            with self.assertRaises(ValueError):
                capture(lines[:1] + [bad] + lines[2:])
        for altered in (list(reversed(lines)), lines + [lines[-1]], lines + [lines[1]], lines[:1] + [lines[2], lines[1]] + lines[3:]):
            with self.assertRaises(ValueError):
                capture(altered)
        damaged = bytearray(snapshot())
        damaged[-1] ^= 1
        with self.assertRaisesRegex(ValueError, "checksum"):
            capture(records(damaged))

    def test_decoder_rejects_structurally_invalid_checksummed_inputs(self):
        for offset, replacement in ((6, b"\0"), (7, b"\0"), (16, struct.pack("<I", SIZE + 1)), (64, b"\xff"), (65, b"\x03"), (68, b"/EVIL/PROOF.BIN")):
            data = bytearray(snapshot())
            data[offset:offset + len(replacement)] = replacement
            data[20:24] = bytes(4)
            checksum = 0x811c9dc5
            for byte in data:
                checksum = ((checksum ^ byte) * 0x01000193) & 0xffffffff
            struct.pack_into("<I", data, 20, checksum)
            with self.subTest(offset=offset), self.assertRaises(ValueError):
                decode_snapshot(data)
        for length in (0, 63, SIZE - 1, SIZE + 1):
            with self.assertRaises(ValueError):
                decode_snapshot((snapshot() + b"x")[:length])

    def test_large_exact_capture_last_short_chunk_and_ordered_upload(self):
        binary = bytes(range(256)) * 32 + b"x"
        raw = disk_fixture({"D": None, "d/B": binary, "E": b""})
        data = raw[65 * 512:105 * 512] + binary
        lines = records(data)
        lines[0] = f"RECOVERY_BACKUP_BEGIN bytes={len(data)}"
        self.assertEqual(capture(lines), data)
        self.assertEqual(disk_snapshot(raw, 0), (1, {"/USER/D": None, "/USER/d/B": binary, "/USER/E": b""}))
        guest = Serial.__new__(Serial)
        calls = []
        guest.command = lambda cmd, reply: calls.append((cmd, reply))
        guest.upload(data)
        self.assertEqual(calls[1], ("restore begin 28673", "recovery upload ready bytes=28673"))
        self.assertEqual(calls[-1], ("data 28672 78", "recovery upload bytes=28673"))
        for altered in (lines[:-2] + lines[-1:], lines[:-2] + ["hex=00", lines[-1]],
                        ["RECOVERY_BACKUP_BEGIN bytes=2117633"] + lines[1:]):
            with self.assertRaises(ValueError):
                capture(altered)
        calls.clear()
        for bad in (data[:-1], data + b"x", data[:-1] + b"y", data + bytes(2 << 20)):
            with self.assertRaises(ValueError):
                guest.upload(bad)
        self.assertFalse(calls)

    def test_full_v4_quotas_and_corrupt_last_page(self):
        body = bytes(range(256)) * 4096
        raw = disk_fixture({"A": body, "B": body[::-1]})
        self.assertEqual(disk_snapshot(raw, 0), (1, {"/USER/A": body, "/USER/B": body[::-1]}))
        data = bytearray(raw[65 * 512:105 * 512] + body + body[::-1])
        data[-1] ^= 1
        with self.assertRaisesRegex(ValueError, "page checksum"):
            decode_snapshot(data)
        struct.pack_into("<II", data, 3072, len(body) + 1, len(body) - 1)
        data[20:24] = bytes(4)
        digest = 0x811c9dc5
        for byte in data[:SIZE]:
            digest = ((digest ^ byte) * 0x01000193) & 0xffffffff
        struct.pack_into("<I", data, 20, digest)
        with self.assertRaisesRegex(ValueError, "entry bounds"):
            decode_snapshot(data)

    def test_vm_setup_error_removes_disposable_source(self):
        with tempfile.TemporaryDirectory(prefix="genos-recovery-transfer-") as temporary:
            evidence = Path(temporary)
            with patch("test_recovery_transfer.qemu_args", side_effect=ValueError("setup failure")):
                with self.assertRaisesRegex(ValueError, "setup failure"):
                    boot(Path(__file__).resolve().parents[1], evidence, "roundtrip", 1)
            self.assertFalse((evidence / "data.img").exists())

    def test_failed_repair_requires_failure_export_quarantine_retry_and_matching_remount(self):
        payload = b"exact\0\xff"
        lines = [
            "recovery> authorize repair", "recovery authorization=repair once",
            "recovery> repair", "recovery write failed outcome=unknown; prior view retained",
            "recovery> export /USER/PROOF.BIN", "RECOVERY_EXPORT_BEGIN bytes=7", "hex=657861637400ff", "RECOVERY_EXPORT_END",
            "recovery> status", "recovery view=mounted-ram access=readonly", "commit=unknown", "view=retained-ram", "recovery=remount",
            "recovery> help", "recovery: help status ls cat /PATH export /PATH",
            "recovery> repair", "recovery command rejected; type help",
            "recovery> authorize repair", "recovery authorization=repair once",
            "recovery> repair", "RECOVERY_REPAIR_OK generation=3",
            "recovery> mount readonly", "RECOVERY_MOUNT_READONLY_OK generation=3",
            "recovery> export /USER/PROOF.BIN", "RECOVERY_EXPORT_BEGIN bytes=7", "hex=657861637400ff", "RECOVERY_EXPORT_END",
        ]
        def replay(records):
            guest = Serial.__new__(Serial)
            guest.process = SimpleNamespace(stdin=io.BytesIO())
            pending = iter(records)
            def line():
                try:
                    return next(pending)
                except StopIteration:
                    raise ValueError("incomplete repair proof") from None
            guest.line = line
            return failed_repair(guest, payload, 1)
        self.assertEqual(replay(lines), 3)
        for index in range(len(lines)):
            with self.subTest(omitted=index), self.assertRaises(ValueError):
                replay(lines[:index] + lines[index + 1:])
        for old, new in (("commit=unknown", "commit=ok"),
                         ("view=retained-ram", "view=last-acknowledged"),
                         ("RECOVERY_MOUNT_READONLY_OK generation=3", "RECOVERY_MOUNT_READONLY_OK generation=2"),
                         ("RECOVERY_REPAIR_OK generation=3", "RECOVERY_REPAIR_OK generation=1"),
                         ("hex=657861637400ff", "hex=667861637400ff")):
            with self.subTest(replaced=old), self.assertRaises(ValueError):
                replay([new if line == old else line for line in lines])

    def test_boot_requires_ordered_boundary_and_four_session_retirements(self):
        lines = ["BOOT_MODE normal", "RECOVERY_BOUNDARY_OK", "PERSISTENT_STORAGE_RESTORED generation=1", "GenOS shell - type help to list commands.", "NORMAL_SHELL_READY"]
        for index in range(4):
            lines.extend(["genos> exit 1", "SHELL_SESSION_RESTARTED" if index < 3 else "SHELL_SESSION_RESTART_EXHAUSTED limit=3"])
            if index < 3:
                lines.append("GenOS shell - type help to list commands.")
        lines.append("RECOVERY_CONSOLE_READY")
        def replay(records):
            guest = Serial.__new__(Serial)
            guest.process = SimpleNamespace(stdin=io.BytesIO())
            pending = iter(records + ["sentinel"])
            guest.line = lambda: next(pending)
            guest.enter()
            guest.expect("sentinel")
        replay(lines)
        for index in range(len(lines)):
            for mutated in (lines[:index] + lines[index + 1:], lines[:index] + [lines[index]] + lines[index:]):
                with self.subTest(index=index), self.assertRaises((ValueError, StopIteration)):
                    replay(mutated)

    def test_generation_requires_exact_bounded_nonzero_record(self):
        for value in ("0", "-1", "18446744073709551616", "02", "2 extra"):
            serial = Serial.__new__(Serial)
            serial.line = lambda value=value: "RECOVERY_RESTORE_OK generation=" + value
            with self.subTest(value=value), self.assertRaises(ValueError):
                serial.generation("RECOVERY_RESTORE_OK")
        serial = Serial.__new__(Serial)
        serial.line = lambda: "RECOVERY_RESTORE_OK generation=2"
        self.assertEqual(serial.generation("RECOVERY_RESTORE_OK"), 2)


if __name__ == "__main__":
    unittest.main()
