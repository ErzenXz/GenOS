"""Reject fabricated IRQ scope proofs and retain production fixture boundaries."""
from pathlib import Path
import tempfile
import unittest

from test_irq_guards import CASES, COPY_RESULT, HALTS, patch_fixture, validate_log

PREFIX = ["BOOT_MODE validation", "BOOT_MEMORY_MAP_VALIDATED",
          "EXCEPTION_NESTING_READY policy=halt terminal=double-fault ist_slots=5",
          "EXCEPTION_ENTRY_READY vectors=256 fatal_ist=dedicated", "IRQ_READY",
          "PHYSICAL_ALIAS_POLICY_READY identity=only user_alias=sealed direct=nx", "IRQ_HARDWARE_ON"]
WORKLOAD_RESULT = ("IRQ_GUARD_RESULT samples=384 max_cycles=5000 irqs=3"
                   " if_enabled=1 if_disabled=1 reclaimed=1 nested=1")

DELAYED_RESULT = ("IRQ_GUARD_DELAYED_RESULT phases=2 allocations=64 masked_spins=2000000"
                  " masked_irqs=0 irqs=3 if_enabled=1 if_disabled=1 reclaimed=1 nested=1"
                  " ownership=1 consistent=1")


def good(case):
    suffix = (["USER_ELF_LOADED pid=2 root=0x1000",
               "USER_FAULT_TERMINATED pid=2 vector=13 error=0x0 rip=0x400000 cr2=0x0",
               "USER_FRAMES_RECLAIMED pid=2 frames=8", COPY_RESULT]
              if case == "preempt-copy-failure" else
              [WORKLOAD_RESULT] if case == "workload" else
              [DELAYED_RESULT] if case == "delayed-allocation" else [HALTS[case]])
    return "\n".join([*PREFIX, f"IRQ_GUARD_WINDOW case={case}", *suffix, ""])


class IrqGuardsHarnessTests(unittest.TestCase):
    def test_complete_refusals_workload_and_copy_cleanup_pass(self):
        for case in CASES:
            with self.subTest(case=case):
                validate_log(good(case), case)

    def test_missing_duplicate_embedded_reordered_or_continued_proofs_fail(self):
        for case in CASES:
            log = good(case)
            proofs = [*PREFIX, f"IRQ_GUARD_WINDOW case={case}", log.splitlines()[-1]]
            for line in proofs:
                for bad in (log.replace(line + "\n", ""), log + line + "\n",
                            log.replace(line, "embedded " + line)):
                    with self.subTest(case=case, proof=line), self.assertRaises(ValueError):
                        validate_log(bad, case)
            for bad in ("\n".join(reversed(log.splitlines())), log + "continued\n",
                        log.replace(PREFIX[0], "SWAP").replace(PREFIX[1], PREFIX[0]).replace("SWAP", PREFIX[1])):
                with self.subTest(case=case), self.assertRaises(ValueError):
                    validate_log(bad, case)

    def test_workload_requires_exact_samples_progress_positive_cycles_and_every_flag(self):
        for old, new in [("samples=384", "samples=383"), ("samples=384", "samples=385"),
                         ("max_cycles=5000", "max_cycles=0"), ("irqs=3", "irqs=2"),
                         ("if_enabled=1", "if_enabled=0"), ("if_disabled=1", "if_disabled=0"),
                         ("reclaimed=1", "reclaimed=0"), ("nested=1", "nested=0")]:
            with self.subTest(old=old), self.assertRaises(ValueError):
                validate_log(good("workload").replace(old, new), "workload")

    def test_delayed_allocation_requires_exact_work_masking_progress_and_ownership(self):
        for old, new in [("phases=2", "phases=1"), ("allocations=64", "allocations=63"),
                         ("allocations=64", "allocations=65"),
                         ("masked_spins=2000000", "masked_spins=1999999"),
                         ("masked_irqs=0", "masked_irqs=1"), (" irqs=3", " irqs=2"),
                         (" irqs=3", " irqs=0"),
                         *[(flag + "=1", flag + "=0") for flag in
                           ("if_enabled", "if_disabled", "reclaimed", "nested", "ownership", "consistent")]]:
            with self.subTest(old=old, new=new), self.assertRaises(ValueError):
                validate_log(good("delayed-allocation").replace(old, new), "delayed-allocation")
        for progress in (4, 20):
            validate_log(good("delayed-allocation").replace(" irqs=3", f" irqs={progress}"),
                         "delayed-allocation")

    def test_faults_wrong_case_and_extra_refusals_never_pass(self):
        for case in CASES:
            for token in ("IRQ_GUARD_FAILED", "EXCEPTION_FRAME", "EXCEPTION_TERMINAL", "EXCEPTION_OTHER",
                          "OTHER_REJECTED", "USER_FAULT_OTHER",
                          "KERNEL PANIC", "BOOTLOADER_PANIC", "GENOS_READY", "USERMODE_READY"):
                with self.subTest(case=case, token=token), self.assertRaises(ValueError):
                    validate_log(token + "\n" + good(case), case)
            with self.assertRaises(ValueError):
                validate_log(good(case).replace(f"case={case}", "case=unknown"), case)
        for case in HALTS:
            for bad in ("NETWORK_ACCESS_REJECTED policy=halt\n" + good(case),
                        good(case).replace(HALTS[case], "EXECUTION_CONTEXT_REJECTED policy=halt")):
                with self.assertRaises(ValueError):
                    validate_log(bad, case)

    def test_copy_denial_requires_actual_fault_and_all_cleanup_flags(self):
        log = good("preempt-copy-failure")
        fault = "USER_FAULT_TERMINATED pid=2 vector=13 error=0x0 rip=0x400000 cr2=0x0"
        for bad in (log.replace("USER_FAULT_TERMINATED", "FORGED_FAULT"),
                    log.replace("vector=13", "vector=14"),
                    log.replace("pid=2 vector=13", "pid=3 vector=13"),
                    fault + "\n" + log.replace(fault + "\n", "")):
            with self.assertRaises(ValueError):
                validate_log(bad, "preempt-copy-failure")
        for flag in ("denied", "faulted", "reclaimed", "if_restored"):
            with self.subTest(flag=flag), self.assertRaises(ValueError):
                validate_log(log.replace(flag + "=1", flag + "=0"), "preempt-copy-failure")

    def test_fixture_preserves_production_guards_and_rejects_reinstall(self):
        source = Path(__file__).resolve().parents[1]
        names = ["main.rs", "interrupts.rs", "storage.rs", "userspace.rs",
                 "arch.rs", "execution_state.rs", "network.rs", "memory.rs"]
        for case in CASES:
            with self.subTest(case=case), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                (root / "kernel/src").mkdir(parents=True)
                originals = {}
                for name in names:
                    originals[name] = (source / "kernel/src" / name).read_text()
                    (root / "kernel/src" / name).write_text(originals[name])
                fixture = patch_fixture(root, case)
                self.assertIn(f"IRQ_GUARD_WINDOW case={case}", fixture)
                for name in ("arch.rs", "execution_state.rs", "network.rs", "memory.rs"):
                    self.assertEqual((root / "kernel/src" / name).read_text(), originals[name])
                irq = (root / "kernel/src/interrupts.rs").read_text()
                if case.startswith("irq-"):
                    self.assertIn("arch::with_irq_context(|| {\n        TICKS.fetch_add(1, Ordering::Relaxed);\n"
                                  "        if IRQ_GUARD_ARMED.swap(false, Ordering::AcqRel)", irq)
                    self.assertIn("let preempted = userspace::timer_preempt(frame);", irq)
                    self.assertIn("unsafe { pic_eoi(0) };", irq)
                    self.assertIn("arm_irq_guard_probe", fixture)
                elif case == "rank-inversion":
                    self.assertTrue(irq.startswith(originals["interrupts.rs"]))
                    self.assertIn("with_clock(|_| { let _ = crate::network::config(); });", irq)
                else:
                    self.assertEqual(irq, originals["interrupts.rs"])
                if case == "delayed-allocation":
                    main = (root / "kernel/src/main.rs").read_text()
                    self.assertIn("for (phase, caller_enabled) in [true, false]", main)
                    self.assertIn("for _ in 0..32", main)
                    self.assertIn("for _ in 0..1_000_000 { core::hint::spin_loop(); }", main)
                    self.assertIn("masked_irqs += interrupts::hardware_ticks().saturating_sub(before)", main)
                    self.assertIn("memory::find_grant(memory::Owner::KERNEL", main)
                    self.assertIn("memory::is_live(grant)", main)
                    self.assertIn("grant.address(), memory::Kind::Buffer).is_none()", main)
                    self.assertNotIn("memory::Kind::Buffer) == Some(grant)", main)
                    self.assertIn("memory::owner_frames(memory::Owner::KERNEL) == owner_baseline", main)
                    self.assertIn("memory::report().is_ok_and", main)
                    self.assertEqual((root / "kernel/src/userspace.rs").read_text(), originals["userspace.rs"])
                    self.assertEqual((root / "kernel/src/storage.rs").read_text(), originals["storage.rs"])
                if case == "preempt-copy-failure":
                    user = (root / "kernel/src/userspace.rs").read_text()
                    self.assertIn("u64::MAX, // Fixture:", user)
                    self.assertIn("if !paging::copy_to_user(", user)
                    self.assertIn("reclaim_process(&mut process)", user)
                    self.assertIn("process.preemptions > 0", user)
                    self.assertNotIn("paging.rs", fixture)
                with self.assertRaises(ValueError):
                    patch_fixture(root, case)

    def test_unknown_cases_are_rejected(self):
        with self.assertRaises(ValueError):
            validate_log(good("workload"), "unknown")
        with tempfile.TemporaryDirectory() as temporary, self.assertRaises(ValueError):
            patch_fixture(Path(temporary), "unknown")


if __name__ == "__main__":
    unittest.main()
