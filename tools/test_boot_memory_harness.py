from pathlib import Path
from contextlib import redirect_stdout
import io
import json
import tarfile
from types import SimpleNamespace
from unittest.mock import patch
import tempfile
import unittest

from test_boot_memory import CASES, LOADER_CASES, LOADER_ERRORS, loader_error_record, SUCCESS_CASES, completion_marker, main, patch_fixture, validate_log


class BootMemoryEvidenceTests(unittest.TestCase):
    def test_all_fixture_anchors_match_current_loader(self):
        source_root = Path(__file__).resolve().parents[1]
        sources = {name: (source_root / "bootloader/src" / name).read_text()
                   for name in ("main.rs", "firmware.rs", "pages.rs")}
        for case in CASES:
            with self.subTest(case=case), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                for name, source in sources.items():
                    path = root / "bootloader/src" / name
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_text(source)
                patch = patch_fixture(root, case)
                changed = [name for name, source in sources.items()
                           if (root / "bootloader/src" / name).read_text() != source]
                self.assertEqual(len(changed), 1)
                self.assertIn(f"a/bootloader/src/{changed[0]}", patch)
                self.assertIn(f"b/bootloader/src/{changed[0]}", patch)
                if case.startswith("allocation-"):
                    self.assertIn(f"= Some({case[-1]});", patch)
                if case.startswith("firmware-"):
                    self.assertIn("crate::serial_record", patch)
                    # Rust byte strings need escaped CR/LF, not doubled slashes.
                    self.assertNotIn("\\\\r", patch)
                    self.assertIn("\\r\\n", patch)
                if case in ("firmware-stale", "firmware-grow-stale", "firmware-stale-exhaustion"):
                    self.assertIn("(self.exit)(self.image, submitted)", patch)
                    self.assertIn("key.wrapping_sub(1)", patch)
                    self.assertIn("assert_eq!(status, Status::INVALID_PARAMETER)", patch)
                if case == "framebuffer-unmapped":
                    self.assertIn("base: 0x4000000000", patch)
                    self.assertIn("r.start >= 0x4000001000", patch)
                    self.assertIn("r.start.saturating_add(r.size) <= 0x4000000000", patch)

    @staticmethod
    def good_log(case):
        lines = []
        if case in ("firmware-grow", "firmware-grow-stale"):
            lines.append("BOOT_FIXTURE_MAP_GROWTH")
        if case == "firmware-capacity":
            lines.append("BOOT_FIXTURE_MAP_CAPACITY")
        if case == "firmware-stale-exhaustion":
            lines += ["BOOT_FIXTURE_MAP_REFRESHED", "BOOT_FIXTURE_STALE_REJECTED"] * 4
        elif case in SUCCESS_CASES:
            lines.append("BOOT_FIXTURE_MAP_REFRESHED")
            if case in ("firmware-stale", "firmware-grow-stale"):
                lines.append("BOOT_FIXTURE_STALE_REJECTED")
                if case == "firmware-grow-stale":
                    lines.append("BOOT_FIXTURE_MAP_REGROWTH")
                lines += ["BOOT_FIXTURE_MAP_REFRESHED", "BOOT_FIXTURE_EXIT_RETRIED"]
        if case in SUCCESS_CASES:
            lines += ["GenOS kernel entered", "BOOT_MEMORY_MAP_VALIDATED", "GENOS_READY"]
        elif case not in LOADER_CASES and not case.startswith(("allocation-", "firmware-")):
            lines.append("GenOS kernel entered")
        if case in LOADER_ERRORS:
            lines.append(loader_error_record(case))
        lines.append(completion_marker(case))
        return "\n".join(lines) + "\n"

    def test_exact_phase_and_completion(self):
        for case in CASES:
            log = self.good_log(case)
            validate_log(log, case)
            for forged in ("", log + log, "prefix " + log,
                           log + "BOOTLOADER_PANIC\n", log + "KERNEL PANIC\n",
                           log + "BOOT_ALLOCATION_REJECTED reclaimed=false\n",
                           log + "GENOS_READY\n", log + "BOOT_MEMORY_MAP_VALIDATED\n"):
                with self.subTest(case=case, log=forged), self.assertRaises(ValueError):
                    validate_log(forged, case)

    def test_firmware_witnesses_are_exact_and_precede_handoff(self):
        for case in CASES:
            if not case.startswith("firmware-"):
                continue
            log = self.good_log(case)
            for line in log.splitlines():
                if not line.startswith("BOOT_FIXTURE_"):
                    continue
                removed = log.replace(line + "\n", "", 1)
                for forged in (removed, log + line + "\n", removed + line + "\n"):
                    with self.subTest(case=case, log=forged), self.assertRaises(ValueError):
                        validate_log(forged, case)
        log = self.good_log("firmware-grow-stale")
        with self.assertRaises(ValueError):
            validate_log(log.replace("GENOS_READY\nNORMAL_SHELL_READY", "NORMAL_SHELL_READY\nGENOS_READY"),
                         "firmware-grow-stale")

    def test_other_phase_cannot_substitute(self):
        with self.assertRaises(ValueError):
            validate_log("BOOT_MEMORY_MAP_REJECTED\n", "count")
        with self.assertRaises(ValueError):
            validate_log("GenOS kernel entered\nBOOT_MEMORY_MAP_REJECTED\n", "loader-version")

    def test_loader_error_must_match_case_and_precede_rejection(self):
        for case in LOADER_ERRORS:
            record = loader_error_record(case)
            good = record + "\nBOOT_MEMORY_MAP_REJECTED\n"
            for bad in ["BOOT_MEMORY_MAP_REJECTED\n", good + record + "\n",
                        "BOOT_MEMORY_MAP_REJECTED\n" + record + "\n",
                        good.replace(LOADER_ERRORS[case], "Wrong"),
                        good.replace(case, "other"), good + "BOOT_MEMORY_FIXTURE_WRONG_ERROR\n",
                        good + "BOOT_MEMORY_FIXTURE_INPUT_REJECTED\n"]:
                with self.subTest(case=case), self.assertRaises(ValueError):
                    validate_log(bad, case)
        with self.assertRaises(ValueError):
            validate_log("GenOS kernel entered\nBOOT_INFO_REJECTED\n", "unknown")

    def test_each_fixture_keeps_real_exit_and_decoder_and_uses_no_post_exit_allocation(self):
        original = (Path(__file__).resolve().parents[1] / "bootloader/src/main.rs").read_text()
        for case in LOADER_ERRORS:
            with tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                path = root / "bootloader/src/main.rs"
                path.parent.mkdir(parents=True)
                path.write_text(original)
                patch = patch_fixture(root, case)
                changed = path.read_text()
                self.assertEqual(changed.count("match firmware::exit() {"), 1)
                self.assertEqual(changed.count("boot_memory::decode_uefi_map("), 1)
                self.assertIn(f"Some(&boot_memory::BootMemoryError::{LOADER_ERRORS[case]})", changed)
                self.assertIn(loader_error_record(case), changed)
                self.assertFalse(any(word in line for line in patch.splitlines() if line.startswith("+")
                                     for word in ["Vec", "allocate_pages", "boot::stall", "uefi::println"]))

    def test_loader_version_does_not_accept_a_different_case_error_tag(self):
        with self.assertRaises(ValueError):
            validate_log(loader_error_record("loader-empty") + "\nBOOT_MEMORY_MAP_REJECTED\n", "loader-version")

    def test_loader_group_retains_first_failure_and_still_attempts_every_later_case(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            firmware = root / "firmware.fd"
            firmware.write_bytes(b"firmware")
            archive = io.BytesIO()
            with tarfile.open(fileobj=archive, mode="w"):
                pass

            def command(args, **kwargs):
                if args[0] == "git":
                    return SimpleNamespace(stdout=archive.getvalue())
                image = Path(kwargs["cwd"]) / "build/genos.img"
                image.parent.mkdir(parents=True)
                image.write_bytes(b"image")
                return SimpleNamespace(returncode=0)

            def boot_case(source, evidence, case, timeout):
                (evidence / "serial.log").write_text(case)
                if case == LOADER_CASES[0]:
                    raise TimeoutError("retained first failure")

            with patch("test_boot_memory.__file__", str(root / "tools/test_boot_memory.py")), \
                 patch("sys.argv", ["test_boot_memory.py", "--loader-admission"]), \
                 patch("test_boot_memory.require_clean_source", return_value="abc"), \
                 patch("test_boot_memory.firmware_path", return_value=str(firmware)), \
                 patch("test_boot_memory.environment", return_value={}), \
                 patch("test_boot_memory.patch_fixture", return_value="fixture"), \
                 patch("test_boot_memory.subprocess.run", side_effect=command), \
                 patch("test_boot_memory.boot", side_effect=boot_case) as boot, \
                 redirect_stdout(io.StringIO()), self.assertRaises(RuntimeError):
                main()
            self.assertEqual([call.args[2] for call in boot.call_args_list], list(LOADER_CASES))
            manifests = list((root / "build/boot-memory-evidence").glob("*/*/manifest.json"))
            self.assertEqual(len(manifests), len(LOADER_CASES))
            results = {json.loads(path.read_text())["case"]: json.loads(path.read_text()) for path in manifests}
            self.assertEqual(results[LOADER_CASES[0]]["status"], "failed")
            self.assertIn("retained first failure", results[LOADER_CASES[0]]["failure"])
            self.assertTrue(all(results[case]["status"] == "passed" for case in LOADER_CASES[1:]))
            self.assertTrue(all("serial_sha256" in result for result in results.values()))


if __name__ == "__main__":
    unittest.main()
