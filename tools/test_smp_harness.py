"""Host regressions for exact AP parking evidence and timeout fixture isolation."""
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from reference_vm import qemu_args
from test_smp import CASES, SUPPRESS, expected_smp, patch_fixture, smp_args, validate_log


def valid_log(case):
    return "GenOS kernel entered\nEXCEPTION_NESTING_READY policy=halt terminal=double-fault ist_slots=5\n" + "\n".join(expected_smp(case)) + "\n"


class SmpEvidenceTests(unittest.TestCase):
    def test_all_expected_outcomes(self):
        for case in CASES:
            validate_log(valid_log(case), case)

    def test_every_required_line_and_exactly_one_occurrence(self):
        for case in CASES:
            log = valid_log(case)
            for line in ["GenOS kernel entered", *expected_smp(case)]:
                for changed in (log.replace(line + "\n", ""), log + line + "\n"):
                    with self.subTest(case=case, line=line), self.assertRaises(ValueError):
                        validate_log(changed, case)

    def test_order_and_identity_must_match(self):
        for case in ("dual", "quad"):
            log = valid_log(case)
            changed_logs = ["\n".join(reversed(log.splitlines())),
                            log.replace("apic_id=1", "apic_id=9"),
                            log.replace("slot=0", "slot=1"),
                            log.replace("root=isolated", "root=shared"),
                            log.replace("if=0", "if=1"),
                            log.replace("stack=private", "stack=shared"),
                            log.replace("tables=private", "tables=shared"),
                            log.replace("active_runtime_cpus=1", "active_runtime_cpus=2")]
            for changed in changed_logs:
                with self.subTest(case=case), self.assertRaises(ValueError):
                    validate_log(changed, case)

    def test_false_success_and_rejected_continuation_fail(self):
        for case in CASES:
            for extra in ("KERNEL PANIC", "EXCEPTION_FRAME vector=14", "CPU Reset",
                          "NORMAL_SHELL_READY", "GENOS_READY", "USERMODE_READY",
                          "SMP_AP_REPORTED slot=9 apic_id=9", "SMP_PARK_REJECTED reason=wrong"):
                with self.subTest(case=case, extra=extra), self.assertRaises(ValueError):
                    validate_log(valid_log(case) + extra + "\n", case)
        for case in ("capacity", "timeout"):
            with self.assertRaises(ValueError):
                validate_log(valid_log(case) + expected_smp("dual")[-1] + "\n", case)
        with self.assertRaises(ValueError):
            validate_log(valid_log("capacity"), "timeout")
        with self.assertRaises(ValueError):
            validate_log(valid_log("dual"), "quad")

    def test_timeout_fixture_only_suppresses_report(self):
        with TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "kernel/src").mkdir(parents=True)
            path = root / "kernel/src/smp.rs"
            path.write_text(SUPPRESS + "\nfn untouched() {}\n")
            for case in ("dual", "quad", "capacity"):
                self.assertEqual(patch_fixture(root, case), "")
                self.assertIn(SUPPRESS, path.read_text())
            patch = patch_fixture(root, "timeout")
            self.assertIn("const SUPPRESS_REPORT: bool = true;", path.read_text())
            self.assertIn("fn untouched() {}", path.read_text())
            self.assertIn("-" + SUPPRESS, patch)
            with self.assertRaises(ValueError):
                patch_fixture(root, "timeout")

    def test_smp_topologies_preserve_default_helper(self):
        root = Path(__file__).resolve().parents[1]
        baseline = qemu_args(4, root=root)
        for case, count in (("dual", 2), ("quad", 4), ("capacity", 8), ("timeout", 2)):
            args = smp_args(root, case)
            self.assertEqual(args[:-1], baseline[:-1])
            self.assertEqual(args[-1], f"{count},sockets=1,cores={count},threads=1")
        with self.assertRaises(ValueError):
            qemu_args(2, root=root)


if __name__ == "__main__":
    unittest.main()
