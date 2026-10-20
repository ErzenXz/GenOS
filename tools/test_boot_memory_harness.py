from pathlib import Path
import tempfile
import unittest

from test_boot_memory import CASES, SUCCESS_CASES, completion_marker, patch_fixture, validate_log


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
        elif case != "loader-version" and not case.startswith(("allocation-", "firmware-")):
            lines.append("GenOS kernel entered")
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


if __name__ == "__main__":
    unittest.main()
