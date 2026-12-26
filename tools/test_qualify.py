"""Negative and resource-baseline tests for the separate F6.6 pressure lane."""
from pathlib import Path
import tempfile
import unittest

from qualify import patch_fixture, validate_log


def valid_log():
    lines = ['BOOT_MODE validation', 'MEMORY_PRESSURE_READY owner_limit=64 isolated=true reclaimed=true',
             'PROCESS_GENERATION_STRESS_READY', 'PRESSURE_BASELINE live=9 free=100 nodes=12 cache=8 dirty=0 active=0',
             'PRESSURE_READY']
    for round in range(1, 3):
        lines += [f'PRESSURE_BEGIN round={round}', 'PRESSURE_MEMORY quota=64 rejected=2 reclaimed=true',
                  'USER_STREAMS_READY partial=true copy_atomic=true waits=true canceled=true peers=true exhausted=true reclaimed=true',
                  f'PERSISTENT_COMMIT_OK generation={2*round+1} slot=0',
                  f'PERSISTENT_COMMIT_OK generation={2*round+2} slot=1',
                  f'PRESSURE_ROUND round={round} live=9 free=100 nodes=12 allocations={round*200} releases={round*200} active=0 cache=8 dirty=0 consistent=yes if=restored']
    return '\n'.join(lines + ['PRESSURE_COMPLETE rounds=2 active=0 cache=8 dirty=0']) + '\n'


class QualificationTests(unittest.TestCase):
    def test_exact_baseline_and_work_pass(self):
        self.assertEqual(validate_log(valid_log())['rounds'], 2)

    def test_large_readback_required_between_both_commits(self):
        marker = 'PRESSURE_FILE bytes=1048576 verified=true overflow=denied'
        log = valid_log().replace('slot=0\n', 'slot=0\n' + marker + '\n')
        self.assertEqual(validate_log(log, large=True)['rounds'], 2)
        for bad in [valid_log(), log.replace(marker, marker + '\n' + marker),
                    log.replace('1048576', '8192'), log.replace('denied', 'allowed'),
                    log.replace('generation=4', 'generation=3')]:
            with self.assertRaises(ValueError):
                validate_log(bad, large=True)

    def test_missing_duplicate_embedded_and_reordered_proofs_fail(self):
        good = valid_log()
        for line in good.splitlines():
            for bad in [good.replace(line+'\n', '', 1), good+line+'\n',
                        good.replace(line, 'prefix '+line, 1), good.replace(line+'\n', '', 1)+line+'\n']:
                if bad != good:
                    with self.subTest(line=line), self.assertRaises(ValueError):
                        validate_log(bad)

    def test_leaks_missing_work_and_scope_corruption_fail(self):
        good = valid_log()
        for before, after in [('live=9 free=100 nodes=12 allocations', 'live=10 free=100 nodes=12 allocations'),
                              ('free=100 nodes=12 allocations', 'free=99 nodes=12 allocations'),
                              ('nodes=12 allocations', 'nodes=13 allocations'),
                              ('allocations=200', 'allocations=199'), ('releases=200', 'releases=199'),
                              ('active=0 cache=8', 'active=1 cache=8'), ('cache=8 dirty=0 consistent', 'cache=9 dirty=0 consistent'),
                              ('dirty=0 consistent', 'dirty=1 consistent'), ('consistent=yes', 'consistent=no'),
                              ('if=restored', 'if=clear'), ('PERSISTENT_COMMIT_OK generation=3 slot=0', 'PERSISTENT_COMMIT_OK forged'),
                              ('generation=4 slot=1', 'generation=3 slot=0'), ('generation=4 slot=1', 'generation=5 slot=1'), ('rejected=2', 'rejected=0'), ('round=2', 'round=1'),
                              ('rounds=2', 'rounds=1'), ('exhausted=true', 'exhausted=false')]:
            with self.subTest(change=(before, after)), self.assertRaises(ValueError):
                validate_log(good.replace(before, after, 1))
        for token in ['KERNEL PANIC', 'BOOTLOADER_PANIC', 'OTHER_FAILED', 'GENOS_READY', 'EXCEPTION_FATAL_HALT', 'EXCEPTION_TERMINAL']:
            with self.assertRaises(ValueError): validate_log(good + token + '\n')

    def test_truncated_round_and_setup_order_fail(self):
        good = valid_log()
        with self.assertRaises(ValueError):
            validate_log(good.split('PRESSURE_BEGIN round=1')[0] + 'PRESSURE_BEGIN round=1\n')
        swapped = good.replace('BOOT_MODE validation\n', '').replace('PRESSURE_READY\n', 'PRESSURE_READY\nBOOT_MODE validation\n')
        with self.assertRaises(ValueError): validate_log(swapped)

    def test_fixture_is_additive_and_rejects_double_application(self):
        source = Path(__file__).resolve().parents[1]
        names = ['kernel/src/main.rs', 'kernel/src/storage.rs']
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            originals = {}
            for name in names:
                originals[name] = (source/name).read_text()
                path = root/name; path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(originals[name])
            patch = patch_fixture(root)
            self.assertTrue((root/names[1]).read_text().startswith(originals[names[1]]))
            main = (root/names[0]).read_text().split('\nfn run_pressure_qualification')[0]
            main = main.replace('let (_, mut persistent_fs) =', 'let (_, persistent_fs) =').replace(
                '\n        run_pressure_qualification(&mut vfs, &mut persistent_fs);', '')
            self.assertEqual(main, originals[names[0]])
            self.assertNotIn('unsafe', patch)
            before = [(root/name).read_text() for name in names]
            with self.assertRaises(ValueError): patch_fixture(root)
            self.assertEqual(before, [(root/name).read_text() for name in names])


if __name__ == '__main__': unittest.main()
