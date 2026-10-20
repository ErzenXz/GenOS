"""Reject forged callback budget qualification and negative results."""
from pathlib import Path
import tempfile
import unittest
from test_irq_budget import CASES, HALTS, RESULT, patch_fixture, validate_log
from test_irq_guards_harness import good as guard_good


def good(case):
    if case == 'normal':
        return guard_good('workload') + 'IRQ_BUDGET_RESULT masked_limit=64000000 irq_limit=8000000 samples=3 max_cycles=140000 exceeded=0\n'
    return '\n'.join(['BOOT_MODE validation', 'BOOT_MEMORY_MAP_VALIDATED', 'IRQ_HARDWARE_ON',
                      'IRQ_GUARD_WINDOW case=workload', HALTS[case], ''])


class IrqBudgetHarnessTests(unittest.TestCase):
    def test_complete_and_negative(self):
        for case in CASES:
            validate_log(good(case), case)

    def test_missing_duplicate_embedded_reordered_resumed_rejected(self):
        for case in CASES:
            for line in good(case).splitlines():
                for bad in (good(case).replace(line + '\n', ''), good(case) + line + '\n',
                            good(case).replace(line, 'embedded ' + line)):
                    with self.subTest(case=case, line=line), self.assertRaises(ValueError):
                        validate_log(bad, case)
            with self.assertRaises(ValueError):
                validate_log('\n'.join(reversed(good(case).splitlines())), case)

    def test_caps_samples_and_negative_identity(self):
        for old, new in [('max_cycles=140000', 'max_cycles=8000001'), ('max_cycles=5000', 'max_cycles=64000001'),
                         ('samples=3', 'samples=2'), ('exceeded=0', 'exceeded=1'),
                         ('masked_limit=64000000', 'masked_limit=64000001')]:
            with self.subTest(old=old), self.assertRaises(ValueError):
                validate_log(good('normal').replace(old, new), 'normal')
        for case in HALTS:
            for bad in (good(case).replace('kind=masked', 'kind=irq') if case == 'exceeded-masked' else
                        good(case).replace('kind=irq', 'kind=masked'), good(case) + 'resumed\n',
                        good(case).replace(HALTS[case], 'CPU_LOCAL_ACCESS_REJECTED policy=halt\n' + HALTS[case]),
                        good(case).replace(HALTS[case], 'EXCEPTION_FATAL_HALT\n' + HALTS[case])):
                with self.assertRaises(ValueError):
                    validate_log(bad, case)

    def test_fixture_changes_only_main_and_preserves_production_instrument(self):
        source = Path(__file__).resolve().parents[1]
        for case in CASES:
            with tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                path = root / 'kernel/src/main.rs'
                path.parent.mkdir(parents=True)
                path.write_text((source / 'kernel/src/main.rs').read_text())
                patch = patch_fixture(root, case)
                self.assertEqual([line for line in patch.splitlines() if line.startswith('+++')], ['+++ b/kernel/src/main.rs'])
                self.assertIn('arch::configure_latency_budgets(', patch)
                self.assertIn('arch::irq_latency(true)', patch)
                with self.assertRaises(ValueError):
                    patch_fixture(root, case)


if __name__ == '__main__':
    unittest.main()
