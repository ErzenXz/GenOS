"""Run the documented offline recovery sequence against the real xtask CLI."""
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest

from test_recovery_transfer import disk_snapshot
from test_scripting import disk_fixture

ROOT = Path(__file__).resolve().parents[1]


class ReleaseCliTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        subprocess.run(["cargo", "build", "--locked", "--offline", "-p", "xtask"],
                       cwd=ROOT, check=True)
        cls.xtask = ROOT / os.environ.get("CARGO_TARGET_DIR", "target") / "debug/xtask"

    def setUp(self):
        (ROOT / "build").mkdir(exist_ok=True)
        temporary = TemporaryDirectory(dir=ROOT / "build")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.disk = self.root / "build/genos-data.img"
        self.disk.parent.mkdir()

    def invoke(self, *args, refused=None, env=None):
        result = subprocess.run([self.xtask, *args], cwd=self.root, env=env,
                                capture_output=True, text=True, timeout=30)
        self.assertEqual(result.returncode, int(refused is not None), result.stderr)
        if refused:
            self.assertIn(refused, result.stderr)
        return result.stderr

    def test_full_volume_recovery_and_failed_reselection_preserve_authority(self):
        body = bytes(range(256)) * 4096
        files = {"A": body, "DIR": None, "DIR/B": body[::-1]}
        original = disk_fixture(files)
        self.disk.write_bytes(original)
        self.invoke("inspect-data")
        self.invoke("backup-data", self.disk, "saved.img")
        self.invoke("manifest-data", "saved.img", "saved.manifest")
        self.invoke("verify-data-manifest", "saved.img", "saved.manifest")
        self.invoke("restore-data", "saved.img", "recovered.img")
        self.invoke("select-data", "saved.img", "recovered.img", "recovery.selection")
        selection = self.root / "recovery.selection"
        first = selection.read_bytes()
        candidate = (self.root / "recovered.img").read_bytes()
        self.assertEqual(candidate[450], 0x7e)
        self.assertEqual(disk_snapshot(candidate, 0), (1, {"/USER/" + k: v for k, v in files.items()}))

        # A different valid disk is more dangerous than malformed input here.
        (self.root / "other.img").write_bytes(disk_fixture({"A": b"other"}))
        self.invoke("restore-data", "other.img", "other-ro.img")
        self.invoke("select-data", "saved.img", "other-ro.img", selection,
                    refused="namespace differs")
        self.assertEqual(selection.read_bytes(), first)
        self.invoke("downgrade-gfs2", "saved.img", "small.img", refused="8192")
        self.assertFalse((self.root / "small.img").exists())
        self.invoke("restore-data", "other.img", "recovered.img", refused="already exists")
        self.assertEqual((self.root / "recovered.img").read_bytes(), candidate)
        self.assertEqual((self.root / "saved.img").read_bytes(), original)
        self.assertEqual(self.disk.read_bytes(), original)
        self.assertEqual(list(self.root.glob(".genos-*")), [])

    def test_temporary_name_exhaustion_does_not_clean_foreign_stages(self):
        self.disk.write_bytes(disk_fixture({"A": b"survivor"}))
        # exec preserves the shell PID used for all 16 intentional collisions.
        result = subprocess.run(["/bin/sh", "-ec", """
            i=0
            while [ "$i" -lt 16 ]; do
                printf retained > ".genos-transfer-$$-$i"
                i=$((i + 1))
            done
            exec "$1" backup-data build/genos-data.img saved.img
        """, "collision", self.xtask], cwd=self.root, capture_output=True, text=True, timeout=30)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("temporary-name budget exhausted", result.stderr)
        self.assertFalse((self.root / "saved.img").exists())
        self.invoke("backup-data", self.disk, "saved.img")
        self.assertEqual((self.root / "saved.img").read_bytes(), self.disk.read_bytes())
        self.assertEqual([p.read_text() for p in self.root.glob(".genos-transfer-*")],
                         ["retained"] * 16)

    def test_validation_and_restore_build_errors_are_both_reported(self):
        # Fail the first build in both branches. No image or VM can be created.
        cargo = self.root / "cargo"
        cargo.write_text('#!/bin/sh\necho "$@" >> calls\nexit 17\n')
        cargo.chmod(0o700)
        error = self.invoke("test-xstate-metadata", env=dict(os.environ, PATH=str(self.root)),
                            refused="Restoring the production image also failed")
        self.assertEqual(error.count("exit status: 17"), 2)
        self.assertEqual((self.root / "calls").read_text().splitlines(),
                         ["build -p bootloader --target x86_64-unknown-uefi"] * 2)
        self.assertEqual(list(self.disk.parent.iterdir()), [])
