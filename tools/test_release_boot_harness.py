"""Host checks for restoration evidence. Real extraction and boots need mtools/QEMU."""
from pathlib import Path
from subprocess import CompletedProcess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import release_boot as boot


class RestorationTests(unittest.TestCase):
    def setUp(self):
        # Keep simulated success markers out of the real test transcript.
        self.enterContext(patch("builtins.print"))
        temporary = TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        for name, path in boot.FILES.items():
            file = self.root / path
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_bytes(name.encode())
        self.mode = self.root / "build/image-mode.txt"
        self.mode.write_text("\n".join(boot.MODE))
        self.manifests = self.root / "build/validation-evidence"
        self.record("old")
        self.extract = self.enterContext(patch("subprocess.check_output",
                                               side_effect=lambda args, **kw: args[-2].encode()))
        self.baseline = boot.normal_payloads(self.root)

    def record(self, run, text="status=passed\nfailure=None"):
        path = self.manifests / run / "serial-memory/manifest.txt"
        path.parent.mkdir(parents=True)
        path.write_text(text)

    def test_success_and_specific_failed_setup_require_fresh_records(self):
        for inject in (True, False):
            def run(args, **kwargs):
                if inject:
                    self.assertEqual(kwargs["env"]["GENOS_OVMF_CODE"], str(self.root))
                    self.record("failure", f'status=failed\nfailure=Some("{boot.FAILURE}")')
                else:
                    self.record("pass")
                return CompletedProcess(args, int(inject), stdout=boot.RESTORED)

            with patch("subprocess.run", side_effect=run):
                boot.verify_restore(self.root, self.baseline, inject=inject)

    def test_missing_ambiguous_interrupted_or_unrelated_failure_cannot_pass(self):
        for index, texts in enumerate([[], ["", ""], ["status=incomplete"],
                                       ["status=failed\nfailure=Some(\"timeout\")"],
                                       ["status=passed\nfailure=None"]]):
            def run(args, **kwargs):
                for ordinal, text in enumerate(texts):
                    self.record(f"{index}-{ordinal}", text)
                return CompletedProcess(args, 1, stdout=boot.RESTORED)

            with self.subTest(texts=texts), patch("subprocess.run", side_effect=run):
                with self.assertRaises(ValueError):
                    boot.verify_restore(self.root, self.baseline, inject=True)

    def test_failed_restore_check_cannot_hide_behind_expected_firmware_refusal(self):
        def run(args, **kwargs):
            self.record("failed", f'status=failed\nfailure=Some("{boot.FAILURE}")')
            return CompletedProcess(args, 1, stdout="")

        with patch("subprocess.run", side_effect=run), self.assertRaises(ValueError):
            boot.verify_restore(self.root, self.baseline, inject=True)

    def test_rejects_wrong_mode_and_each_stale_embedded_file(self):
        for target in boot.FILES:
            self.extract.side_effect = lambda args, **kw: b"old" if args[-2] == target else args[-2].encode()
            with self.assertRaisesRegex(ValueError, "wrong image payload"):
                boot.normal_payloads(self.root)
        self.mode.write_text("Validation\n")
        with self.assertRaisesRegex(ValueError, "mode"):
            boot.normal_payloads(self.root)

    def test_matching_stale_disk_and_output_cannot_replace_the_normal_baseline(self):
        path = next(iter(boot.FILES.values()))
        (self.root / path).write_bytes(b"changed")
        self.extract.side_effect = lambda args, **kw: (self.root / boot.FILES[args[-2]]).read_bytes()
        with patch("subprocess.run", return_value=CompletedProcess([], 0, stdout="")):
            with self.assertRaisesRegex(ValueError, "payloads changed"):
                boot.verify_restore(self.root, self.baseline, inject=False)
