"""Negative evidence regressions for the strict x87 metadata qualification."""
import unittest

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


if __name__ == '__main__':
    unittest.main()
