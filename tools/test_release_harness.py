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
