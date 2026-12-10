"""Negative proofs for pending-PIT context transition schedules."""
from pathlib import Path
import tempfile
import unittest

from test_irq_context import RESULT, WINDOW, patch_fixture, validate_log


def good():
    lines = ['BOOT_MODE validation', 'BOOT_MEMORY_MAP_VALIDATED', 'IRQ_HARDWARE_ON', WINDOW]
    for enabled in (1, 0):
        for cycle in range(64):
            lines.append(f'IRQ_CONTEXT_CYCLE enabled={enabled} cycle={cycle} slices=2 windows=16 preemptions=1 delivered=3 reclaimed=1 unpublished=1 retired=1')
    return '\n'.join([*lines, RESULT, ''])


class IrqContextHarnessTests(unittest.TestCase):
    def test_complete(self):
        validate_log(good())

    def test_missing_duplicate_embedded_reordered_and_continued(self):
        for line in good().splitlines():
            for bad in (good().replace(line + '\n', ''), good() + line + '\n',
                        good().replace(line, 'embedded ' + line)):
                with self.subTest(line=line), self.assertRaises(ValueError):
                    validate_log(bad)
        for bad in ('\n'.join(reversed(good().splitlines())), good() + 'continued\n'):
            with self.assertRaises(ValueError):
                validate_log(bad)

    def test_all_windows_progress_ownership_retirement_and_if_required(self):
        for old, new in [('enabled=0', 'enabled=1'), ('cycle=2', 'cycle=1'),
                         ('slices=2', 'slices=0'), ('slices=2', 'slices=65'),
                         ('windows=16', 'windows=15'), ('preemptions=1', 'preemptions=0'),
                         ('delivered=3', 'delivered=1'), ('reclaimed=1', 'reclaimed=0'),
                         ('unpublished=1', 'unpublished=0'), ('retired=1', 'retired=0')]:
            with self.subTest(old=old), self.assertRaises(ValueError):
                validate_log(good().replace(old, new))
        for record in ['IRQ_CONTEXT_OTHER', 'EXCEPTION_TERMINAL', 'KERNEL PANIC',
                       'USER_FAULT', 'GENOS_READY', 'SCOPE_REJECTED', 'EXCEPTION_FATAL_HALT']:
            with self.assertRaises(ValueError):
                validate_log(good().replace(WINDOW, WINDOW + '\n' + record))

    def test_fixture_only_inserts_hooks_and_keeps_production_transition(self):
        source = Path(__file__).resolve().parents[1]
        names = ['kernel/src/main.rs', 'kernel/src/userspace.rs', 'kernel/src/paging.rs']
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for name in names:
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text((source / name).read_text())
            patch = patch_fixture(root)
            self.assertEqual({line[6:] for line in patch.splitlines() if line.startswith('+++ b/')}, set(names))
            userspace = (root / names[1]).read_text()
            for stage in (0, 1, 3, 4, 6, 7):
                self.assertEqual(userspace.count(f'irq_context_window({stage},'), 1)
            self.assertIn('stage == 2 || stage == 5', userspace)
            self.assertIn('assert!(pending, "PIT did not become pending")', userspace)
            self.assertIn('assert_eq!(actual, hardware)', userspace)
            self.assertIn('assert_eq!(paging::active_root(), metadata)', userspace)
            self.assertIn('assert!(arch::entry_retired())', userspace)
            removed = [line for line in patch.splitlines() if line.startswith('-') and not line.startswith('---')]
            self.assertEqual(removed, [])
            with self.assertRaises(ValueError):
                patch_fixture(root)


if __name__ == '__main__':
    unittest.main()
