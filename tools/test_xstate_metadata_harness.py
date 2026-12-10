"""Negative evidence regressions for the strict x87 metadata qualification."""
import unittest
import json
from pathlib import Path
import subprocess
import tempfile
from unittest.mock import MagicMock, patch

import test_xstate_metadata as probe


class MetadataEvidenceTests(unittest.TestCase):
    def setUp(self):
        self.records = [probe.POLICY, 'USERMODE_READY', probe.PAYLOAD, probe.PHASES,
                        probe.PREEMPTIONS + '30', probe.CONTEXT, probe.METADATA]
        self.good = '\n'.join(self.records)

    def test_complete_only_after_each_ordered_unique_record(self):
        probe.validate_log(self.good)
        for index, marker in enumerate(self.records):
            for bad in ('\n'.join(self.records[:index] + self.records[index + 1:]),
                        self.good + '\n' + marker, self.good.replace(marker, 'embedded ' + marker)):
                with self.subTest(marker=marker, bad=bad), self.assertRaises(ValueError):
                    probe.validate_log(bad)
        for index in range(len(self.records) - 1):
            swapped = self.records.copy()
            swapped[index:index + 2] = reversed(swapped[index:index + 2])
            with self.assertRaises(ValueError):
                probe.validate_log('\n'.join(swapped))

    def test_metadata_completion_precedes_unrelated_storage_and_runtime_startup(self):
        # The state fixture has already verified captures and reclamation.
        # Later VFS/runtime boot is outside this standalone CPU qualification.
        probe.validate_log(self.good)
        probe.validate_log(self.good + '\nGENOS_READY')
        with self.assertRaises(ValueError):
            probe.validate_log(self.good.replace(probe.METADATA, 'GENOS_READY'))

    def test_bad_budgets_failed_or_zero_only_evidence_are_rejected(self):
        for count in ('0', '26', '29', '30 suffix', '-1', str(1 << 64)):
            with self.subTest(count=count), self.assertRaises(ValueError):
                probe.validate_log(self.good.replace('count=30', 'count=' + count))
        for failure in ('USER_XSTATE_FAILED', 'USER_XSTATE_METADATA_MISMATCH offset=8 expected=32 observed=0',
                        'USER_XSTATE_FAILURE_CLEANUP frames_restored=1 active_restored=1',
                        'KERNEL PANIC', 'EXCEPTION_FATAL_HALT'):
            with self.subTest(failure=failure), self.assertRaises(ValueError):
                probe.validate_log(self.good + '\n' + failure)
        for field in ('fields=fop,fip,fdp', 'fault=x87-ud', 'reused=true', 'reclaimed=true'):
            with self.subTest(field=field), self.assertRaises(ValueError):
                probe.validate_log(self.good.replace(field, 'zero_only=true'))


class MetadataCleanupTests(unittest.TestCase):
    def test_boot_failure_always_stops_qemu_and_retains_qmp(self):
        for failure in ('timeout', 'accelerator', 'qmp', 'guest'):
            for force_kill in (False, True):
                with self.subTest(failure=failure, force_kill=force_kill), \
                        tempfile.TemporaryDirectory(prefix='genos-f12-cleanup-') as temporary:
                    root = Path(temporary)
                    (root / 'serial.log').write_text('USER_XSTATE_FAILED\n' if failure == 'guest' else '')
                    process = MagicMock()
                    process.poll.return_value = None
                    if force_kill:
                        process.wait.side_effect = [subprocess.TimeoutExpired('qemu', 5), None]
                    with patch.object(probe, 'load_profile', return_value={'boot_drive': 'test'}), \
                            patch.object(probe, 'qemu_args', return_value=[]), \
                            patch.object(probe, 'firmware_path', return_value=Path('firmware')), \
                            patch.object(probe.subprocess, 'Popen', return_value=process), \
                            patch.object(probe.time, 'monotonic', side_effect=[0, 2] if failure == 'timeout' else [0, 0]), \
                            patch.object(probe.Path, 'exists', return_value=True), \
                            patch.object(probe.cpu_backend, 'qmp_command',
                                         side_effect=RuntimeError('QMP budget exhausted') if failure == 'qmp' else None,
                                         return_value={'enabled': failure == 'accelerator', 'present': True}):
                        with self.assertRaises((TimeoutError, RuntimeError, ValueError)):
                            probe.boot(root, root, 'tcg', 1)
                    process.terminate.assert_called_once()
                    self.assertEqual(process.wait.call_count, 2 if force_kill else 1)
                    self.assertEqual(process.kill.call_count, int(force_kill))
                    self.assertEqual(json.loads((root / 'qmp.json').read_text()), [])
                    self.assertTrue((root / 'qemu-command.json').is_file())


if __name__ == '__main__':
    unittest.main()
