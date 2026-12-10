import tempfile
import subprocess
from pathlib import Path
import unittest

from test_storage_startup import PROOFS, STREAM_READY, SERVICES_READY, WRITE, FAIL_WRITE, checkout_archive, patch_fixture, validate_log


def fault_records(identities):
    lines = []
    for pid, vector, error, cr2 in identities:
        lines.append(f"EXCEPTION_FRAME vector={vector} cpl=3 error=0x{error:x} rip=0x400000001140 cs=0x33 rflags=0x10246 rsp=0x400000010000 ss=0x2b cr2=0x{cr2:x}")
        lines.append(f"USER_FAULT_TERMINATED pid={pid} vector={vector} error=0x{error:x} rip=0x400000001140 cr2=0x{cr2:x}")
    return lines


def valid_log():
    xstate = [(123, 6, 0, 0), (120, 6, 0, 0), (122, 16, 0, 0)]
    lines = [PROOFS[0], *fault_records([(1, 14, 6, 0x40000000b000)] + xstate * 2 + [(132, 6, 0, 0)] * 2)]
    for marker in PROOFS[1:]:
        if marker == STREAM_READY:
            lines.extend(fault_records([(141, 6, 0, 0)] * 2))
        elif marker == SERVICES_READY:
            lines.extend(fault_records([(pid, 6, 0, 0) for pid in (59, 61, 62, 63, 64)]))
        lines.append(marker)
    return "\n".join(lines) + "\n"


class StorageStartupHarnessTests(unittest.TestCase):
    def test_exact_ordered_proof(self):
        validate_log(valid_log())

    def test_missing_duplicate_embedded_and_reordered_proofs_fail(self):
        good = valid_log()
        for line in PROOFS:
            for bad in [good.replace(line + "\n", ""), good + line + "\n",
                        good.replace(line, "prefix " + line),
                        good.replace(line + "\n", "") + line + "\n"]:
                if bad != good:
                    with self.subTest(line=line, log=bad), self.assertRaises(ValueError):
                        validate_log(bad)

    def test_false_acknowledgment_and_faults_fail(self):
        good = valid_log()
        for forbidden in ["PERSISTENT_STORAGE_CREATED", "PERSISTENT_STORAGE_RESTORED",
                          "USER_STORAGE_FILE_COMMITTED", "USER_STORAGE_FILE_RESTORED",
                          "EXCEPTION_FRAME", "USER_FAULT_TERMINATED", "KERNEL PANIC",
                          "BOOTLOADER_PANIC", "RECOVERY_CONSOLE_READY", "HEADLESS_RUNTIME_FAILED",
                          "userspace lifecycle error"]:
            with self.subTest(forbidden=forbidden), self.assertRaises(ValueError):
                validate_log(good + forbidden + "\n")

    def test_only_exact_expected_cpu_probes_may_precede_storage_injection(self):
        good = valid_log()
        frame = next(line for line in good.splitlines() if line.startswith("EXCEPTION_FRAME"))
        for bad in [good.replace("cpl=3", "cpl=0", 1), good.replace("vector=14", "vector=13", 1),
                    good.replace("pid=1 ", "pid=2 ", 1), good.replace("rip=0x400000001140", "rip=0x1", 1),
                    good.replace("pid=132 ", "pid=133 ", 1), good.replace("vector=6 ", "vector=13 ", 1),
                    good.replace(frame + "\n", "", 1), good + frame + "\n",
                    good.replace(frame + "\n", "", 1) + frame + "\n"]:
            with self.subTest(log=bad), self.assertRaises(ValueError):
                validate_log(bad)

    def test_stream_and_service_faults_must_match_their_phase_and_pid(self):
        good = valid_log()
        pair = "\n".join(fault_records([(141, 6, 0, 0)])) + "\n"
        misplaced = good.replace(pair, "", 1).replace(STREAM_READY + "\n", STREAM_READY + "\n" + pair)
        for bad in (misplaced, good.replace("pid=141 ", "pid=140 ", 1),
                    good.replace("pid=61 ", "pid=60 ", 1), good + pair):
            with self.assertRaises(ValueError):
                validate_log(bad)

    def test_disposable_checkout_preserves_commit_identity_and_archived_content(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "original"
            source.mkdir()
            subprocess.run(["git", "init", "--quiet", str(source)], check=True)
            (source / "tracked.txt").write_text("committed source")
            subprocess.run(["git", "add", "tracked.txt"], cwd=source, check=True)
            subprocess.run(["git", "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                            "commit", "--quiet", "-m", "immutable fixture"], cwd=source, check=True)
            commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=source, text=True).strip()
            archive = subprocess.check_output(["git", "archive", "--format=tar", commit], cwd=source)
            (source / "tracked.txt").write_text("uncommitted change")
            (source / "untracked.txt").write_text("not part of evidence")
            root = Path(temporary) / "disposable"
            checkout_archive(source, root, commit, archive)
            self.assertEqual((root / "tracked.txt").read_text(), "committed source")
            self.assertFalse((root / "untracked.txt").exists())
            self.assertEqual(subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip(), commit)
            self.assertEqual(subprocess.check_output(["git", "status", "--porcelain"], cwd=root), b"")

    def test_fixture_changes_only_device_write_and_requires_exact_source(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            path = root / "kernel/src/storage.rs"
            path.parent.mkdir(parents=True)
            before = "// commit and quarantine unchanged\n" + WRITE + "\n// policy unchanged\n"
            path.write_text(before)
            patch = patch_fixture(root)
            self.assertEqual(path.read_text(), before.replace(WRITE, FAIL_WRITE))
            self.assertIn("a/kernel/src/storage.rs", patch)
            self.assertNotIn("userspace/", patch)
            with self.assertRaises(ValueError):
                patch_fixture(root)
            path.write_text(before + WRITE)
            with self.assertRaises(ValueError):
                patch_fixture(root)


if __name__ == "__main__":
    unittest.main()
