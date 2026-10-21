from pathlib import Path
import tempfile
import unittest

from test_user_entry_retirement import CASES, HALT, PROOFS, clear_instruction, patch_fixture, validate_log, window


def valid_log(case):
    return '\n'.join(PROOFS + [window(case)] + [
        f'USER_ELF_LOADED pid={pid} root=0x{pid * 4096:x}' for pid in [1, 2, 3]
    ] + ['ADDRESS_SPACES_READY count=3', 'USER_CONTEXT_OK', HALT]) + '\n'


class UserEntryRetirementHarnessTests(unittest.TestCase):
    def test_exact_refusals_after_real_construction_pass(self):
        for case in CASES:
            validate_log(valid_log(case), case)
            # Timer preemption can return before the first syscall marker.
            validate_log(valid_log(case).replace('USER_CONTEXT_OK\n', ''), case)
            validate_log(valid_log(case).replace('\n', '\r\n'), case)

    def test_missing_duplicate_embedded_and_reordered_records_fail(self):
        for case in CASES:
            good = valid_log(case)
            for line in good.splitlines():
                if line == 'USER_CONTEXT_OK':
                    continue
                bad_logs = [good.replace(line + '\n', ''), good + line + '\n',
                            good.replace(line, 'forged ' + line),
                            good.replace(line + '\n', '') + line + '\n']
                for bad in bad_logs:
                    if bad != good:
                        with self.subTest(case=case, line=line, log=bad), self.assertRaises(ValueError):
                            validate_log(bad, case)

    def test_wrong_refusal_fault_and_continuation_fail(self):
        for case in CASES:
            good = valid_log(case)
            for token in ['EXCEPTION_FRAME', 'EXCEPTION_TERMINAL', 'EXCEPTION_FATAL_HALT',
                          'USER_FAULT', 'KERNEL PANIC', 'BOOTLOADER_PANIC', '_FAILED',
                          'USERMODE_READY', 'USER_SHELL_READY', 'GENOS_READY',
                          'USER_CONTEXT_RESUME_OK', 'OTHER_REJECTED']:
                with self.subTest(case=case, token=token), self.assertRaises(ValueError):
                    validate_log(token + '\n' + good, case)
            for bad in [good + 'unexpected continuation\n',
                        good.replace(HALT, HALT.replace('policy=halt', 'policy=return')),
                        good.replace(window(case), window(CASES[(CASES.index(case) + 1) % len(CASES)]))]:
                with self.subTest(case=case, log=bad), self.assertRaises(ValueError):
                    validate_log(bad, case)

    def test_roots_must_be_distinct_nonzero_aligned_and_bounded(self):
        for case in CASES:
            for root in ['0', '1000', '2001', '10000000000000', 'xyz']:
                bad = valid_log(case).replace('pid=2 root=0x2000', f'pid=2 root=0x{root}')
                with self.subTest(case=case, root=root), self.assertRaises(ValueError):
                    validate_log(bad, case)

    def test_fixture_changes_only_one_clear_and_main_arming(self):
        source = Path(__file__).resolve().parents[1]
        for case in CASES:
            with tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                paths = ['kernel/src/main.rs', 'kernel/src/userspace_entry.rs']
                original = {}
                for name in paths:
                    destination = root / name
                    destination.parent.mkdir(parents=True, exist_ok=True)
                    original[name] = (source / name).read_text()
                    destination.write_text(original[name])
                patch = patch_fixture(root, case)
                after = {name: (root / name).read_text() for name in paths}
                expected_entry = original[paths[1]].replace(clear_instruction(case),
                    f'    // fixture omitted clear: genos_user_{case}')
                self.assertEqual(after[paths[1]], expected_entry)
                self.assertEqual(after[paths[0]], original[paths[0]].replace(
                    '        userspace::run_probe(init_program.data);',
                    f'        serial::println("{window(case)}");\n'
                    '        userspace::run_probe(init_program.data);'))
                for other in CASES:
                    self.assertEqual(after[paths[1]].count(clear_instruction(other)), int(other != case))
                self.assertIn(window(case), patch)
                with self.assertRaises(ValueError):
                    patch_fixture(root, case)
                self.assertEqual(after, {name: (root / name).read_text() for name in paths})

    def test_anchor_failure_and_unknown_case_never_partially_write(self):
        source = Path(__file__).resolve().parents[1]
        paths = ['kernel/src/main.rs', 'kernel/src/userspace_entry.rs']
        for missing in paths:
            with tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                original = {}
                for name in paths:
                    destination = root / name
                    destination.parent.mkdir(parents=True, exist_ok=True)
                    original[name] = 'missing anchor' if name == missing else (source / name).read_text()
                    destination.write_text(original[name])
                for case in CASES + ['unknown']:
                    with self.assertRaises(ValueError):
                        patch_fixture(root, case)
                    self.assertEqual(original, {name: (root / name).read_text() for name in paths})
        with self.assertRaises(ValueError):
            validate_log('', 'unknown')


if __name__ == '__main__':
    unittest.main()
