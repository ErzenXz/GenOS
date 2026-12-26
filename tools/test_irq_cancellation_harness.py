"""Reject forged PIT/cancellation proofs and protect production fixture boundaries."""
from pathlib import Path
import tempfile
import unittest

from test_irq_cancellation import AUTHORITY, UDP6, PHASE, RESULT, WINDOW, patch_fixture, validate_log


def good():
    return '\n'.join(['BOOT_MODE validation', 'BOOT_MEMORY_MAP_VALIDATED', 'IRQ_HARDWARE_ON', WINDOW,
                      'IRQ_CANCEL_CONTEXT enabled=1 pid=2 preemptions=1 kernel_root=0x1000 reclaimed=1 unpublished=1',
                      UDP6, AUTHORITY,
                      'IRQ_CANCEL_PHASE enabled=1 contexts=1 schedules=24 masked_irqs=0 delivered=24 root_retired=1 unpublished=1 reclaimed=1',
                      'IRQ_CANCEL_CONTEXT enabled=0 pid=2 preemptions=2 kernel_root=0x1000 reclaimed=1 unpublished=1',
                      UDP6, AUTHORITY,
                      'IRQ_CANCEL_PHASE enabled=0 contexts=1 schedules=24 masked_irqs=0 delivered=26 root_retired=1 unpublished=1 reclaimed=1',
                      RESULT, ''])


class IrqCancellationHarnessTests(unittest.TestCase):
    def test_complete_proof(self):
        validate_log(good())

    def test_missing_embedded_duplicate_and_reordered_records_fail(self):
        for line in good().splitlines():
            if line == AUTHORITY:
                continue
            for bad in (good().replace(line + '\n', ''), good() + line + '\n',
                        good().replace(line, 'embedded ' + line)):
                with self.subTest(line=line), self.assertRaises(ValueError):
                    validate_log(bad)
        with self.assertRaises(ValueError):
            validate_log('\n'.join(reversed(good().splitlines())))

    def test_progress_masking_identity_retirement_and_cleanup_are_mandatory(self):
        for old, new in [('enabled=0', 'enabled=1'), ('delivered=24', 'delivered=17'),
                         ('contexts=1', 'contexts=0'), ('preemptions=1', 'preemptions=0'),
                         ('kernel_root=0x1000', 'kernel_root=0x1001'), ('schedules=24', 'schedules=17'),
                         ('masked_irqs=0', 'masked_irqs=1'), ('root_retired=1', 'root_retired=0'),
                         ('unpublished=1', 'unpublished=0'), ('reclaimed=1', 'reclaimed=0'),
                         ('stale=denied', 'stale=accepted')]:
            with self.subTest(old=old), self.assertRaises(ValueError):
                validate_log(good().replace(old, new))
        for bad in (good().replace(UDP6 + '\n', '', 1), good().replace('delivered=24', 'delivered=23'),
                    good().replace('schedules=24', 'schedules=23'), good().replace(AUTHORITY + '\n', '', 1), good() + 'continued\n',
                    good().replace(WINDOW, WINDOW + '\nEXCEPTION_FRAME vector=13'),
                    good().replace(WINDOW, WINDOW + '\nOTHER_REJECTED'),
                    good().replace(WINDOW, WINDOW + '\nEXCEPTION_FATAL_HALT'),
                    good().replace(WINDOW, WINDOW + '\nIRQ_CANCEL_OTHER')):
            with self.assertRaises(ValueError):
                validate_log(bad)

    def test_fixture_preserves_production_guards_and_authority(self):
        source = Path(__file__).resolve().parents[1]
        names = ['kernel/src/main.rs', 'kernel/src/userspace.rs', 'kernel/src/socket_request_probe.rs']
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for name in names:
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text((source / name).read_text())
            patch = patch_fixture(root)
            self.assertEqual({line[6:] for line in patch.splitlines() if line.startswith('+++ b/')}, set(names))
            original = (source / names[2]).read_text()
            result = (root / names[2]).read_text()
            for protected in ['manager.kill(TASK).unwrap();', 'manager.complete_socket_close(index, handle);',
                              '.complete_socket_request(request, Some(b"owned echo"))',
                              'check(memory::allocated_frames() == frames && active_process_count() == active);']:
                self.assertEqual(result.count(protected), original.count(protected))
            self.assertEqual(result.count('            irq_cancel_delay();'), 2)
            self.assertIn('crate::interrupts::hardware_ticks() == before', result)
            self.assertIn('check(progress);', result)
            userspace = (root / names[1]).read_text()
            self.assertIn('run_slice(&mut process);', userspace)
            self.assertIn('assert!(process.preemptions > 0);', userspace)
            self.assertIn('assert!(reclaim_process(&mut process).is_ok());', userspace)
            with self.assertRaises(ValueError):
                patch_fixture(root)


if __name__ == '__main__':
    unittest.main()
