"""Host-only drift checks. Never build or start a VM."""
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import check_release as release


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        temporary = TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        paths = {"tools/reference-vm.conf", "tools/test_console_workflow.py",
                 "rust-toolchain.toml", "docs/CONSOLE_RELEASE.md", *release.FIELDS}
        paths.update(item["source"] for item in release.quotas(release.ROOT).values())
        for path in paths:
            dest = self.root / path
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes((release.ROOT / path).read_bytes())

    def test_checked_in_profile(self):
        release.check_profile(self.root)

    def test_drift_is_rejected_without_rewriting_inputs(self):
        for path, old, new in [
            ("tools/reference-vm.conf", "memory=512M", "memory=256M"),
            ("tools/test_console_workflow.py", '"-net", "none"', '"-net", "user"'),
            ("crates/abi/src/lib.rs", "USER_ABI_VERSION: u64 = 19", "USER_ABI_VERSION: u64 = 20"),
            ("kernel/src/vfs.rs", "MAX_NODES: usize = 32", "MAX_NODES: usize = 33"),
            ("kernel/src/session_volume.rs", "BLOCKS: usize = 512", "BLOCKS: usize = 1"),
            ("docs/CONSOLE_RELEASE.md", "<!-- release table -->", ""),
            ("docs/CONSOLE_RELEASE.md", "LARGE_VERSION", "UNKNOWN"),
        ]:
            with self.subTest(path=path):
                file = self.root / path
                original = file.read_text()
                altered = original.replace(old, new)
                self.assertNotEqual(original, altered)
                file.write_text(altered)
                with self.assertRaises(ValueError):
                    release.check_profile(self.root)
                self.assertEqual(file.read_text(), altered)
                file.write_text(original)


class InventoryTests(unittest.TestCase):
    def setUp(self):
        from release_inventory import OUTPUT

        temporary = TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        paths = {"Cargo.toml", OUTPUT}
        for line in (release.ROOT / OUTPUT).read_text().splitlines():
            if line.startswith("# "):
                paths.add(line.split()[1])
            elif "Cargo.toml" in line:
                paths.add(line.split("\t")[2])
        for path in paths:
            dest = self.root / path
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes((release.ROOT / path).read_bytes())
        self.output = self.root / OUTPUT

    def test_rebuild_matches_and_detects_graph_only_drift(self):
        release.check_inventory(self.root)
        original = self.output.read_bytes()
        self.output.unlink()
        release.write_inventory(self.root)
        self.assertEqual(self.output.read_bytes(), original)
        lock = self.root / "Cargo.lock"
        lock.write_text(lock.read_text().replace('dependencies = [', 'dependencies = ["extra",', 1))
        with self.assertRaisesRegex(ValueError, "stale"):
            release.check_inventory(self.root)
        self.assertEqual(self.output.read_bytes(), original)

    def test_refuses_tampered_output_and_auxiliary_inputs(self):
        for path in (self.output, self.root / "tools/parser-stress/Cargo.lock",
                     self.root / "kernel/Cargo.toml", self.root / "kernel/growth/lfs.c"):
            with self.subTest(path=path):
                original = path.read_bytes()
                path.write_bytes(original + b"\n")
                with self.assertRaises(ValueError):
                    release.check_inventory(self.root)
                path.write_bytes(original)

    def test_invalid_or_duplicate_origin_preserves_inventory(self):
        lock = self.root / "Cargo.lock"
        original = lock.read_text()
        previous = self.output.read_bytes()
        for altered in (original.replace("registry+", "git+", 1),
                        original.replace('checksum = "', 'checksum = "z', 1),
                        original + "[[package]]" + original.split("[[package]]")[1],
                        "version = 4\npackage = []"):
            lock.write_text(altered)
            with self.assertRaises(ValueError):
                release.write_inventory(self.root)
            self.assertEqual(self.output.read_bytes(), previous)

    def test_interrupted_or_full_publication_cleans_stage_and_permits_retry(self):
        from unittest.mock import patch

        previous = self.output.read_bytes()
        for error in (KeyboardInterrupt(), OSError(28, "no space")):
            with patch.object(Path, "replace", side_effect=error):
                with self.assertRaises(type(error)):
                    release.write_inventory(self.root)
            self.assertEqual(list(self.output.parent.iterdir()), [self.output])
            self.assertEqual(self.output.read_bytes(), previous)
        release.write_inventory(self.root)
        release.check_inventory(self.root)
