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
    manifest = dict(run_id=directory.parent.name, status='passed', commit=COMMIT, working_tree_status='""', label=label,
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

    def test_single_campaign_retains_numeric_order_and_one_host_cpu_record(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            calls = []
            def run(root, log, timeout, count):
                calls.append(count)
                log.write_text('raw runner output\n')
                for run_id in (100, 9, 20):
                    fixture(root / f'build/validation-evidence/{run_id}/network')
                fixture(root / 'build/validation-evidence/101/network-without-http', 'network-without-http')
                return {'exit_code': 0, 'wall_seconds': 3, 'host_campaign_user_cpu_seconds': 1,
                        'host_campaign_system_cpu_seconds': 0}
            with patch('perf_network.source', return_value=COMMIT), patch('perf_network.run_command', run):
                result = collect(root, root / 'retained', 3)
            self.assertEqual(calls, [3])
            self.assertEqual(result['command'], ['cargo', 'xtask', 'bench-network', '3'])
            self.assertEqual(result['status'], 'passed')
            self.assertNotIn('host', result['spread'])
            self.assertEqual(result['host_campaign']['wall_seconds'], 3)
            self.assertTrue(all('metrics' not in row for row in result['samples']))
            self.assertEqual([row['network']['manifest']['run_id'] for row in result['samples']], ['9', '20', '100'])
            self.assertTrue((root / 'retained/without-http/serial.log').exists())
            self.assertIn('bench-network.log', result['files_sha256'])

    def test_wrong_count_stale_identity_and_corruption_rejected_with_raw_evidence(self):
        for mutation in ('stale', 'too_few', 'extra', 'image', 'environment', 'dirty', 'hash',
                         'run_id', 'nonnumeric', 'no_http_missing', 'no_http_extra', 'no_http_environment'):
            with self.subTest(mutation=mutation), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                fixture(root / 'build/validation-evidence/1/network')
                def run(root, log, timeout, count):
                    log.write_text('raw output')
                    if mutation == 'stale':
                        return {'exit_code': 0}
                    run_ids = [9, 20] if mutation == 'too_few' else [9, 20, 100]
                    if mutation == 'extra':
                        run_ids.append(200)
                    for run_id in run_ids:
                        fixture(root / f'build/validation-evidence/{run_id}/network')
                    if mutation == 'nonnumeric':
                        fixture(root / 'build/validation-evidence/invalid/network')
                    if mutation != 'no_http_missing':
                        fixture(root / 'build/validation-evidence/201/network-without-http', 'network-without-http')
                    if mutation == 'no_http_extra':
                        fixture(root / 'build/validation-evidence/202/network-without-http', 'network-without-http')
                    target = root / 'build/validation-evidence/20/network/manifest.txt'
                    replacements = {'image': ('image_sha256=' + 'd' * 64, 'image_sha256=' + 'f' * 64),
                                    'environment': ('qemu=QEMU test', 'qemu=QEMU other'),
                                    'dirty': ('working_tree_status=""', 'working_tree_status=" M x"'),
                                    'hash': ('serial_log_sha256=', 'serial_log_sha256=invalid'),
                                    'run_id': ('run_id=20', 'run_id=21')}
                    if mutation in replacements:
                        target.write_text(target.read_text().replace(*replacements[mutation]))
                    if mutation == 'no_http_environment':
                        target = root / 'build/validation-evidence/201/network-without-http/manifest.txt'
                        target.write_text(target.read_text().replace('qemu=QEMU test', 'qemu=QEMU other'))
                    return {'exit_code': 0}
                with patch('perf_network.source', return_value=COMMIT), patch('perf_network.run_command', run):
                    with self.assertRaises(ValueError):
                        collect(root, root / 'retained', 3)
                result = json.loads((root / 'retained/summary.json').read_text())
                self.assertEqual(result['status'], 'failed')
                self.assertIn('bench-network.log', result['files_sha256'])
                self.assertEqual(len(result['manifests_before']), 1)
                if mutation != 'stale':
                    self.assertIn('sample-001/network/serial.log', result['files_sha256'])

    def test_failed_or_timed_out_campaign_still_retains_partial_manifests(self):
        for timeout in (False, True):
            with self.subTest(timeout=timeout), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                def run(root, log, deadline, count):
                    log.write_text('runner failure')
                    directory = root / 'build/validation-evidence/123/network'
                    fixture(directory)
                    manifest = directory / 'manifest.txt'
                    manifest.write_text(manifest.read_text().replace('status=passed', 'status=failed'))
                    if timeout:
                        raise subprocess.TimeoutExpired('bench-network', deadline)
                    return {'exit_code': 1, 'wall_seconds': 4}
                with patch('perf_network.source', return_value=COMMIT), patch('perf_network.run_command', run):
                    with self.assertRaises((ValueError, subprocess.TimeoutExpired)):
                        collect(root, root / 'retained', 3)
                result = json.loads((root / 'retained/summary.json').read_text())
                self.assertEqual(result['status'], 'failed')
                self.assertIn('sample-001/network/manifest.txt', result['files_sha256'])
                self.assertIn('sample-001/network/serial.log', result['files_sha256'])
                self.assertNotIn('spread', result)

    def test_source_changes_during_campaign_are_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            with patch('perf_network.source', side_effect=[COMMIT, 'b' * 40]), patch('perf_network.run_command', return_value={'exit_code': 0}):
                with self.assertRaisesRegex(ValueError, 'source changed'):
                    collect(root, root / 'retained', 3)

    def test_evidence_copy_failure_does_not_claim_passing_campaign(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            def run(root, log, deadline, count):
                log.write_text('runner output')
                fixture(root / 'build/validation-evidence/123/network')
                return {'exit_code': 0}
            with patch('perf_network.source', return_value=COMMIT), patch('perf_network.run_command', run), patch('perf_network.shutil.copytree', side_effect=OSError('disk full')):
                with self.assertRaisesRegex(ValueError, 'failed to retain'):
                    collect(root, root / 'retained', 3)
            result = json.loads((root / 'retained/summary.json').read_text())
            self.assertEqual(result['status'], 'failed')
            self.assertEqual(result['retained_runs'][0]['copy_error'], 'disk full')
            self.assertIn('bench-network.log', result['files_sha256'])

    def test_exhaustion_existing_output_and_dirty_source(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for count in (0, 2, 101):
                with self.assertRaises(ValueError):
                    collect(root, root / 'out', count)
            for deadline in (0, -1, 14401):
                with self.assertRaises(ValueError):
                    collect(root, root / 'out', 3, deadline)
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
                    run_command(Path(temporary), Path(temporary) / 'stdout.log', 1, 3)
                self.assertEqual(popen.call_args.args[0], ['cargo', 'xtask', 'bench-network', '3'])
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
