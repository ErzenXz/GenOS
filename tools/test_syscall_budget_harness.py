"""Reject forged syscall samples, cleanup results and refusal evidence."""
from pathlib import Path
import tempfile
import unittest
from test_irq_guards_harness import good as guard_good
from test_syscall_budget import CASES, HALT, LIMIT, patch_fixture, validate_log


def good(case):
    if case == "exceeded":
        return guard_good("heap-coordinator").replace(
            "IRQ_GUARD_HEAP_RESULT phases=2 operations=8 if_enabled=1 if_disabled=1 operation_if=1 exited=1 reclaimed=1",
            "USER_ELF_LOADED pid=2 root=0x1000\n" + HALT)
    return guard_good("heap-coordinator") + (
        f"SYSCALL_BUDGET_RESULT limit={0 if case == 'observe' else LIMIT} samples=10 "
        "max_cycles=10000 exceeded=0 reset=1\n")


class SyscallBudgetHarnessTests(unittest.TestCase):
    def test_complete_observation_enforcement_and_negative(self):
        for case in CASES:
            validate_log(good(case), case)

    def test_missing_duplicate_embedded_reordered_or_resumed_proof(self):
        for case in CASES:
            log = good(case)
            for line in log.splitlines():
                for bad in (log.replace(line + "\n", ""), log + line + "\n",
                            log.replace(line, "embedded " + line)):
                    with self.subTest(case=case, line=line), self.assertRaises(ValueError):
                        validate_log(bad, case)
            for bad in ("\n".join(reversed(log.splitlines())), log + "resumed\n"):
                with self.assertRaises(ValueError):
                    validate_log(bad, case)

    def test_caps_samples_cleanup_and_faults(self):
        for old, new in (("samples=10", "samples=0"), ("samples=10", "samples=11"),
                         ("max_cycles=10000", "max_cycles=0"),
                         ("max_cycles=10000", f"max_cycles={LIMIT + 1}"),
                         ("exceeded=0", "exceeded=1"), ("reset=1", "reset=0"),
                         ("reclaimed=1", "reclaimed=0"), ("exited=1", "exited=0"),
                         (f"limit={LIMIT}", "limit=0"), ("operation_if=1", "operation_if=0")):
            with self.subTest(old=old), self.assertRaises(ValueError):
                validate_log(good("normal").replace(old, new), "normal")
        for case in CASES:
            for fault in ("CPU_LOCAL_ACCESS_REJECTED policy=halt", "EXCEPTION_FATAL_HALT",
                          "USER_FAULT_TERMINATED pid=2", "KERNEL PANIC", "IRQ_GUARD_FAILED"):
                with self.subTest(case=case, fault=fault), self.assertRaises(ValueError):
                    validate_log(good(case).replace("IRQ_HARDWARE_ON", "IRQ_HARDWARE_ON\n" + fault), case)
        with self.assertRaises(ValueError):
            validate_log(good("exceeded").replace("kind=syscall", "kind=irq"), "exceeded")

    def test_exceeded_requires_exact_process_load_and_no_lifecycle_continuation(self):
        log = good("exceeded")
        for bad in (log.replace("root=0x1000", "root=0xgarbage"),
                    log.replace(HALT, "USER_ELF_LOADED pid=3 root=0x2000\n" + HALT),
                    log.replace(HALT, "USER_FRAMES_RECLAIMED pid=2 frames=8\n" + HALT),
                    log.replace(HALT, "USER_EXIT pid=2 code=0\n" + HALT)):
            with self.subTest(log=bad), self.assertRaises(ValueError):
                validate_log(bad, "exceeded")

    def test_archive_patch_keeps_production_sampler_and_rejects_repatch(self):
        source = Path(__file__).resolve().parents[1]
        for case in CASES:
            with tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                for name in ("kernel/src/main.rs", "kernel/src/userspace.rs", "userspace/init/src/main.rs"):
                    path = root / name
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_text((source / name).read_text())
                patch = patch_fixture(root, case)
                self.assertIn("arch::configure_syscall_budget(", patch)
                self.assertIn("arch::syscall_latency(true)", patch)
                self.assertNotIn("with_syscall_sample", patch)
                self.assertNotIn("+++ b/kernel/src/arch.rs", patch)
                with self.assertRaises(ValueError):
                    patch_fixture(root, case)


if __name__ == "__main__":
    unittest.main()
