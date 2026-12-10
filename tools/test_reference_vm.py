"""Host-only tests for reference identity and shared probe arguments."""
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from reference_vm import environment, load_profile, mismatches, parse_profile, profile_path, qemu_args


class ReferenceProfileTests(unittest.TestCase):
    def test_each_profile_field_is_required_once(self):
        source = profile_path().read_text()
        for line in source.splitlines():
            if not line or line.startswith("#"):
                continue
            for modified in (source.replace(line + "\n", ""), source + line + "\n"):
                with self.subTest(line=line), self.assertRaises(ValueError):
                    parse_profile(modified)
        for suffix in ("unknown=1\n", "missing separator\n", "cpu=\n"):
            with self.assertRaises(ValueError):
                parse_profile(source + suffix)

    def test_both_network_families_must_be_explicitly_enabled_once(self):
        source = profile_path().read_text()
        for family in ("ipv4", "ipv6"):
            for changed in (source.replace(family + "=on,", ""),
                            source.replace(family + "=on", family + "=off"),
                            source.replace(family + "=on", family + "=on," + family + "=off")):
                with self.subTest(family=family), self.assertRaises(ValueError):
                    parse_profile(changed)

    def test_mismatched_tool_or_firmware_is_not_reference_evidence(self):
        profile = load_profile()
        rust = "rustc metadata\nrelease: " + profile["rust_release"]
        qemu = profile["qemu_version"] + "\nCopyright"
        digest = profile["firmware_sha256"]
        self.assertEqual(mismatches(profile, rust, qemu, digest), [])
        self.assertEqual(mismatches(profile, "unavailable", qemu, digest), ["rust_release"])
        self.assertEqual(mismatches(profile, rust, profile["qemu_version"] + "0\nCopyright", digest), ["qemu_version"])
        self.assertEqual(mismatches(profile, rust, qemu, "0" * 64), ["firmware_sha256"])

    def test_bsp_topology_is_the_only_profile_variant(self):
        single = qemu_args()
        quad = qemu_args(4)
        self.assertEqual(single[:-1], quad[:-1])
        self.assertEqual(quad[-1], "4,sockets=1,cores=4,threads=1")
        self.assertEqual(single[single.index("-machine") + 1], "pc-q35-8.2")
        self.assertEqual(single[single.index("-cpu") + 1], "qemu64-v1,smep=on,smap=on")
        with self.assertRaises(ValueError):
            qemu_args(2)

    def test_kvm_cpu_probe_is_explicit_and_has_no_software_fallback(self):
        normal = qemu_args()
        hardware = qemu_args(backend="kvm")
        self.assertEqual(hardware[hardware.index("-accel") + 1], "kvm")
        self.assertEqual(hardware[hardware.index("-cpu") + 1],
                         "qemu64-v1,smep=on,smap=on,svm=off,enforce")
        self.assertEqual(normal[normal.index("-accel") + 1], "tcg,thread=single")
        for option in ("-machine", "-m", "-boot", "-device", "-smp"):
            self.assertEqual(normal[normal.index(option) + 1], hardware[hardware.index(option) + 1])
        with self.assertRaises(ValueError):
            qemu_args(backend="auto")

    def test_kvm_evidence_never_claims_the_frozen_tcg_environment(self):
        with TemporaryDirectory() as temporary:
            firmware = Path(temporary) / "firmware.fd"
            firmware.write_bytes(b"fixture firmware")
            with patch("reference_vm.subprocess.run", return_value=SimpleNamespace(stdout="tool")), \
                    patch("reference_vm.mismatches", return_value=[]):
                evidence = environment(firmware, backend="kvm")
            self.assertFalse(evidence["reference_environment_match"])
            self.assertEqual(evidence["reference_mismatches"], ["cpu_backend"])
            self.assertEqual(evidence["execution_profile"], "genos-q35-kvm-cpu-v1")
            self.assertEqual(evidence["accelerator"], "kvm")


if __name__ == "__main__":
    unittest.main()
