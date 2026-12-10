from pathlib import Path
import tempfile
import unittest

from test_arch_table_access import CASES, HALTS, EARLY, IRQ_ENABLED, LATE, TABLE_PROOFS, RETURNED, patch_fixture, validate_log, window


def valid_log(case):
    lines = ['BOOT_MODE validation', 'BOOT_MEMORY_MAP_VALIDATED']
    if case not in EARLY:
        lines += TABLE_PROOFS
    if case in LATE:
        lines += ['RECOVERY_BOUNDARY_OK', 'IDT_READONLY_READY', 'IRQ_HARDWARE_ON']
    return '\n'.join(lines + [window(case), HALTS[case]]) + '\n'


class ArchTableAccessHarnessTests(unittest.TestCase):
    def test_exact_claim_and_if_refusals_pass(self):
        for case in CASES:
            validate_log(valid_log(case), case)

    def test_missing_duplicate_embedded_and_reordered_proofs_fail(self):
        for case in CASES:
            good = valid_log(case)
            for line in good.splitlines():
                for bad in [good.replace(line + '\n', ''), good + line + '\n',
                            good.replace(line, 'forged ' + line),
                            good.replace(line + '\n', '') + line + '\n']:
                    if bad != good:
                        with self.subTest(case=case, log=bad), self.assertRaises(ValueError):
                            validate_log(bad, case)

    def test_wrong_refusal_fault_and_continuation_fail(self):
        for case in CASES:
            good = valid_log(case)
            variants = [good.replace(HALTS[case], HALTS[other]) for other in CASES if HALTS[other] != HALTS[case]]
            variants += [good + 'unexpected continuation\n']
            variants += [token + '\n' + good for token in [
                'EXCEPTION_FRAME', 'EXCEPTION_TERMINAL', 'EXCEPTION_FATAL_HALT', 'USER_FAULT',
                'KERNEL PANIC', 'BOOTLOADER_PANIC', RETURNED, 'ARCH_OTHER_REJECTED',
                'ARCH_TABLE_FAILED', 'USERMODE_READY', 'GENOS_READY']]
            if case in EARLY:
                variants += [proof + '\n' + good for proof in TABLE_PROOFS]
            if case not in LATE:
                variants.append('IRQ_HARDWARE_ON\n' + good)
            for bad in variants:
                with self.subTest(case=case, log=bad), self.assertRaises(ValueError):
                    validate_log(bad, case)

    def test_fixtures_preserve_production_storage_and_checks(self):
        source = Path(__file__).resolve().parents[1]
        for case in CASES:
            with tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                for name in ['main.rs', 'arch.rs']:
                    destination = root / 'kernel/src' / name
                    destination.parent.mkdir(parents=True, exist_ok=True)
                    destination.write_text((source / 'kernel/src' / name).read_text())
                original = (root / 'kernel/src/arch.rs').read_text()
                patch = patch_fixture(root, case)
                updated = (root / 'kernel/src/arch.rs').read_text()
                # The complete implementation, including all admission and
                # writes, must remain a verbatim substring in each fixture.
                implementation = original[original.index('unsafe fn init_gdt()'):original.index('fn tss_descriptor(')]
                self.assertIn(implementation, updated)
                self.assertIn('gdt: PermanentDma<[u64; 7]>', updated)
                self.assertIn('tss: PermanentDma<TaskStateSegment>', updated)
                self.assertIn('idt: PermanentDma<Idt>', updated)
                self.assertIn('pub(crate) struct Architecture', updated)
                for stack in ['boot', 'interrupt', 'privilege', 'double_fault', 'nmi', 'machine_check', 'debug']:
                    self.assertIn(f'{stack}_stack: PermanentDma<GuardedStack<', updated)
                    self.assertIn(f'crate::cpu::BSP_ARCH.{stack}_stack', updated)
                self.assertIn('stack = sym crate::cpu::BSP_ARCH', updated)
                self.assertIn('PermanentDma::<GuardedStack<BOOT_STACK_SIZE>>::payload_offset()', updated)
                for begin, end in [('unsafe fn init_idt()', '/// Consume auxiliary-stack'),
                                   ('fn claim_auxiliary_stacks()', '/// Initialize CPU-visible')]:
                    self.assertIn(original[original.index(begin):original.index(end)], updated)
                main = (root / 'kernel/src/main.rs').read_text()
                if case in EARLY:
                    claim = ('TSS.try_claim().expect("fresh TSS")' if case == 'tss-preclaimed'
                             else 'DEBUG_STACK.try_claim().expect("fresh debug stack")')
                    self.assertIn(claim, updated)
                    self.assertLess(updated.index(claim),
                                    updated.index('        init_gdt();'))
                else:
                    anchor = '    interrupts::enable();' if case in LATE else '    arch::init();'
                    self.assertIn(anchor + '\n    arch::run_arch_table_access_probe();', main)
                self.assertIn(window(case), patch)
                snapshot = [(root / 'kernel/src' / name).read_text() for name in ['main.rs', 'arch.rs']]
                with self.assertRaises(ValueError):
                    patch_fixture(root, case)
                self.assertEqual(snapshot, [(root / 'kernel/src' / name).read_text()
                                            for name in ['main.rs', 'arch.rs']])

    def test_anchor_failure_and_unknown_case_leave_fixture_unchanged(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / 'kernel/src').mkdir(parents=True)
            for name in ['main.rs', 'arch.rs']:
                (root / 'kernel/src' / name).write_text('missing anchor')
            for case in [*CASES, 'unknown']:
                with self.assertRaises(ValueError):
                    patch_fixture(root, case)
                for name in ['main.rs', 'arch.rs']:
                    self.assertEqual((root / 'kernel/src' / name).read_text(), 'missing anchor')
        with self.assertRaises(ValueError):
            validate_log('', 'unknown')


if __name__ == '__main__':
    unittest.main()
