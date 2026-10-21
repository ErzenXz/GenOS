"""Reject stale, corrupted and mislabeled network performance evidence."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from perf_network import (BUDGET_FIELDS, SAMPLE_FIELDS, collect, extract, record,
                          run_command, sha256, spread)

COMMIT = 'a' * 40


def fixture(directory, label='network'):
    directory.mkdir(parents=True)
    budget = dict.fromkeys(BUDGET_FIELDS, 1)
    budget.update(bytes=1075, elapsed_ticks=154, throughput_milli_bytes_per_tick=6980,
                  queue_capacity=8, irq_completions=2)
    sample = dict.fromkeys(SAMPLE_FIELDS, 1)
    sample.update(bytes=1075, elapsed=154)
    text = '\n'.join(marker + ' ' + ' '.join(f'{k}={v}' for k, v in values.items())
                     for marker, values in [('NETWORK_MEMORY_SAMPLE', dict(stack_bytes=24, reserved_dma_bytes=4096, active_streams=0, pending_syns=0, rx_batch_max=2, tx_outstanding_max=1)),
                                            ('NETWORK_REGRESSION_BUDGET_OK', budget),
                                            ('NETWORK_REGRESSION_SAMPLE', sample)]) + '\n'
    (directory / 'serial.log').write_text(text)
    (directory / 'qemu.log').write_text('')
    manifest = dict(status='passed', commit=COMMIT, working_tree_status='""', label=label,
                    reference_environment_match='true', reference_profile='genos-q35-tcg-v4',
                    profile_sha256='b' * 64, firmware_sha256='c' * 64, image_sha256='d' * 64,
                    data_image_initial_sha256='e' * 64, rust='rustc test', qemu='QEMU test',
                    command='qemu test')
    manifest.update(serial_log_sha256=sha256(directory / 'serial.log'),
                    qemu_log_sha256=sha256(directory / 'qemu.log'))
    (directory / 'manifest.txt').write_text(''.join(f'{k}={v}\n' for k, v in manifest.items()))
    return manifest


class NetworkPerformanceTests(unittest.TestCase):
    def test_numeric_parser_rejects_duplicates_missing_malformed(self):
        for text in ('', 'X a=1\nX a=1\n', 'X a=1 a=2', 'X a=-1', 'X a=nan',
                     'X a=１', 'X a=1 garbage', 'X b=1'):
            with self.subTest(text=text), self.assertRaises(ValueError):
                record(text, 'X', {'a'})
        self.assertEqual(record('X a=0\n', 'X', {'a'}), {'a': 0})

    def test_spread_preserves_range_and_median(self):
        self.assertEqual(spread([{'a': 1}, {'a': 9}, {'a': 2}]),
                         {'a': {'min': 1, 'median': 2, 'max': 9, 'range': 8}})
        for rows in ([], [{'a': 1}, {'b': 2}]):
            with self.assertRaises(ValueError):
                spread(rows)

    def test_manifest_identity_and_corruption_rejected(self):
        for key, value in [('status', 'failed'), ('commit', 'b' * 40),
                           ('working_tree_status', '" M x"'), ('label', 'other'),
                           ('reference_environment_match', 'false'), ('image_sha256', 'short'),
                           ('serial_log_sha256', 'f' * 64), ('qemu_log_sha256', 'f' * 64),
                           ('command', '')]:
            with self.subTest(key=key), tempfile.TemporaryDirectory() as temporary:
                directory = Path(temporary) / 'network'
                manifest = fixture(directory)
                manifest[key] = value
                (directory / 'manifest.txt').write_text(''.join(f'{k}={v}\n' for k, v in manifest.items()))
                with self.assertRaises(ValueError):
                    extract(directory, COMMIT, 'network')

    def test_raw_sample_cross_checks_and_required_memory(self):
        for mutation in ('missing', 'duplicate', 'zero', 'active', 'mismatch', 'buffered', 'device_mismatch'):
            with self.subTest(mutation=mutation), tempfile.TemporaryDirectory() as temporary:
                directory = Path(temporary) / 'network'
                fixture(directory)
                self.assertEqual(extract(directory, COMMIT, 'network')['guest_memory']['stack_bytes'], 24)
                serial = directory / 'serial.log'
                text = serial.read_text()
                if mutation == 'missing':
                    text = '\n'.join(line for line in text.splitlines() if not line.startswith('NETWORK_MEMORY_SAMPLE '))
                elif mutation == 'duplicate':
                    text += 'NETWORK_MEMORY_SAMPLE stack_bytes=24 reserved_dma_bytes=4096 active_streams=0 pending_syns=0 rx_batch_max=2 tx_outstanding_max=1\n'
                elif mutation == 'zero':
                    text = text.replace('stack_bytes=24', 'stack_bytes=0')
                elif mutation == 'active':
                    text = text.replace('active_streams=0', 'active_streams=5')
                elif mutation == 'buffered':
                    text = text.replace('max_buffered=1', 'max_buffered=257')
                elif mutation == 'device_mismatch':
                    text = '\n'.join(line.replace('notifications=1', 'notifications=2') if line.startswith('NETWORK_REGRESSION_SAMPLE ') else line for line in text.splitlines())
                else:
                    text = text.replace('elapsed=154', 'elapsed=155')
                serial.write_text(text)
                fields_for_test(directory)
                with self.assertRaises(ValueError):
                    extract(directory, COMMIT, 'network')

    def test_collect_fresh_evidence_and_retains_both_boots(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            def run(root, log, timeout):
                log.write_text('raw runner output\n')
                index = len(list((root / 'build/validation-evidence').glob('*'))) + 1
                for label in ('network', 'network-without-http'):
                    fixture(root / f'build/validation-evidence/{index}/{label}', label)
                return {'wall_seconds': index, 'host_test_network_user_cpu_seconds': 1,
                        'host_test_network_system_cpu_seconds': 0}
            with patch('perf_network.source', return_value=COMMIT), patch('perf_network.run_command', run):
                result = collect(root, root / 'retained', 3)
            self.assertEqual(result['status'], 'passed')
            self.assertEqual(result['spread']['host']['wall_seconds']['median'], 2)
            self.assertEqual(len(result['samples']), 3)
            self.assertTrue((root / 'retained/sample-003/network-without-http/serial.log').exists())
            self.assertIn('sample-001/test-network.log', result['files_sha256'])

    def test_stale_or_duplicate_evidence_fails_and_retains_failure(self):
        for duplicate in (False, True):
            with self.subTest(duplicate=duplicate), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                fixture(root / 'build/validation-evidence/stale/network')
                def run(root, log, timeout):
                    log.write_text('failure evidence')
                    if duplicate:
                        for run_id in ('1', '2'):
                            fixture(root / f'build/validation-evidence/{run_id}/network')
                    return {}
                with patch('perf_network.source', return_value=COMMIT), patch('perf_network.run_command', run):
                    with self.assertRaisesRegex(ValueError, 'fresh network manifest'):
                        collect(root, root / 'retained', 3)
                result = json.loads((root / 'retained/summary.json').read_text())
                self.assertEqual(result['status'], 'failed')
                self.assertIn('sample-001/test-network.log', result['files_sha256'])

    def test_changing_boot_image_is_not_aggregated(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            calls = []
            def run(root, log, timeout):
                calls.append(1)
                log.write_text('raw output')
                for label in ('network', 'network-without-http'):
                    directory = root / f'build/validation-evidence/{len(calls)}/{label}'
                    fixture(directory, label)
                    if len(calls) == 2:
                        manifest_path = directory / 'manifest.txt'
                        manifest_path.write_text(manifest_path.read_text().replace('image_sha256=' + 'd' * 64,
                                                                                 'image_sha256=' + 'f' * 64))
                return {}
            with patch('perf_network.source', return_value=COMMIT), patch('perf_network.run_command', run):
                with self.assertRaisesRegex(ValueError, 'image or environment changed'):
                    collect(root, root / 'retained', 3)
            self.assertEqual(len(calls), 2)

    def test_exhaustion_existing_output_and_dirty_source(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for count in (0, 2, 101):
                with self.assertRaises(ValueError):
                    collect(root, root / 'out', count)
            with patch('perf_network.source', side_effect=ValueError('dirty')):
                with self.assertRaisesRegex(ValueError, 'dirty'):
                    collect(root, root / 'out', 3)
            self.assertFalse((root / 'out').exists())
            with patch('perf_network.source', return_value=COMMIT):
                with self.assertRaises(FileExistsError):
                    collect(root, root, 3)

    def test_timeout_kills_owned_process_group_and_reaps_child(self):
        with tempfile.TemporaryDirectory() as temporary:
            with patch('perf_network.subprocess.Popen') as popen, patch('perf_network.os.killpg') as kill:
                child = popen.return_value
                child.pid = 12345
                child.wait.side_effect = [subprocess.TimeoutExpired('test', 1), 0]
                with self.assertRaises(subprocess.TimeoutExpired):
                    run_command(Path(temporary), Path(temporary) / 'stdout.log', 1)
                kill.assert_called_once()
                self.assertEqual(child.wait.call_count, 2)


def fields_for_test(directory):
    from perf_network import fields
    manifest = fields((directory / 'manifest.txt').read_text())
    manifest['serial_log_sha256'] = sha256(directory / 'serial.log')
    (directory / 'manifest.txt').write_text(''.join(f'{k}={v}\n' for k, v in manifest.items()))
    return manifest


if __name__ == '__main__':
    unittest.main()
