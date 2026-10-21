"""Retain repeated validation fault-workload measurements, never hardware claims.

Usage: python3 tools/perf_network.py --output /tmp/genos-network --samples 3
The existing test-network correctness budgets remain authoritative. Guest tick
throughput includes deliberate response loss/reordering, not bulk TCP capacity.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import resource
import shutil
import signal
import statistics
import subprocess
import time

COMMAND = ['cargo', 'xtask', 'test-network']
BUDGET_FIELDS = set(('bytes elapsed_ticks throughput_milli_bytes_per_tick max_ack_ticks '
                     'retransmissions reordered max_buffered max_stream_bytes congestion_events '
                     'cwnd_min cwnd_max irq_completions recovery_completions recovery_polls '
                     'frames notifications queue_capacity observed_tick').split())
MEMORY_FIELDS = {'stack_bytes', 'reserved_dma_bytes', 'active_streams', 'pending_syns', 'rx_batch_max', 'tx_outstanding_max'}
SAMPLE_FIELDS = set(('bytes elapsed retrans reorder max_stream congestion cwnd_min cwnd_max '
                     'ack irqs rx_irq tx_irq recovery polls frames notifications').split())


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def fields(text: str) -> dict[str, str]:
    result = {}
    for line in text.splitlines():
        key, sep, value = line.partition('=')
        if not sep or key in result:
            raise ValueError('malformed or duplicate manifest field')
        result[key] = value
    return result


def record(text: str, marker: str, expected: set[str] | None = None) -> dict[str, int]:
    lines = [line for line in text.splitlines() if line.startswith(marker + ' ')]
    if len(lines) != 1:
        raise ValueError(f'expected exactly one {marker}, found {len(lines)}')
    result = {}
    for token in lines[0].split()[1:]:
        key, sep, value = token.partition('=')
        if not sep or key in result or not value.isascii() or not value.isdecimal():
            raise ValueError(f'malformed {marker} field')
        result[key] = int(value)
    if not result or (expected is not None and result.keys() != expected):
        raise ValueError(f'unexpected {marker} fields')
    return result


def extract(directory: Path, commit: str, label: str) -> dict:
    manifest = fields((directory / 'manifest.txt').read_text())
    if (manifest.get('status') != 'passed' or manifest.get('commit') != commit
            or manifest.get('working_tree_status') != '""'
            or manifest.get('label') != label
            or manifest.get('reference_environment_match') != 'true'):
        raise ValueError('failed, dirty, wrong-source or nonreference validation evidence')
    for key in ('reference_profile', 'profile_sha256', 'firmware_sha256', 'rust', 'qemu',
                'image_sha256', 'data_image_initial_sha256', 'command'):
        if not manifest.get(key):
            raise ValueError(f'missing identity {key}')
    for key in ('profile_sha256', 'firmware_sha256', 'image_sha256', 'data_image_initial_sha256'):
        if len(manifest[key]) != 64 or any(c not in '0123456789abcdef' for c in manifest[key]):
            raise ValueError(f'invalid identity hash {key}')
    for filename in ('serial.log', 'qemu.log'):
        if sha256(directory / filename) != manifest.get(filename.replace('.', '_') + '_sha256'):
            raise ValueError(f'corrupt retained {filename}')
    result = {'manifest': manifest}
    if label == 'network':
        text = (directory / 'serial.log').read_text()
        budget = record(text, 'NETWORK_REGRESSION_BUDGET_OK', BUDGET_FIELDS)
        sample = record(text, 'NETWORK_REGRESSION_SAMPLE', SAMPLE_FIELDS)
        pairs = {'bytes': 'bytes', 'elapsed_ticks': 'elapsed', 'retransmissions': 'retrans',
                 'reordered': 'reorder', 'max_stream_bytes': 'max_stream',
                 'congestion_events': 'congestion', 'cwnd_min': 'cwnd_min',
                 'cwnd_max': 'cwnd_max', 'max_ack_ticks': 'ack', 'frames': 'frames',
                 'notifications': 'notifications', 'recovery_polls': 'polls',
                 'recovery_completions': 'recovery'}
        if any(budget[a] != sample[b] for a, b in pairs.items()):
            raise ValueError('regression budget/sample workload mismatch')
        if (budget['elapsed_ticks'] == 0 or budget['bytes'] == 0
                or budget['throughput_milli_bytes_per_tick'] != budget['bytes'] * 1000 // budget['elapsed_ticks']
                or budget['max_buffered'] > 256
                or budget['irq_completions'] != sample['rx_irq'] + sample['tx_irq'] or budget['queue_capacity'] != 8):
            raise ValueError('invalid throughput or bounded resource sample')
        result.update(budget=budget, sample=sample)
        memory = record(text, 'NETWORK_MEMORY_SAMPLE', MEMORY_FIELDS)
        if memory['stack_bytes'] == 0 or memory['reserved_dma_bytes'] == 0 or memory['active_streams'] > 4 or memory['pending_syns'] > 4 or not 1 <= memory['rx_batch_max'] <= 8 or memory['tx_outstanding_max'] != 1:
            raise ValueError('invalid memory or bounded queue sample')
        result['guest_memory'] = memory
    return result


def spread(samples: list[dict[str, int | float]]) -> dict:
    if not samples or any(row.keys() != samples[0].keys() for row in samples):
        raise ValueError('empty or inconsistent metric sample set')
    return {key: {'min': min(values), 'median': statistics.median(values),
                  'max': max(values), 'range': max(values) - min(values)}
            for key in samples[0] for values in [[row[key] for row in samples]]}


def source(root: Path) -> str:
    status = subprocess.check_output(['git', 'status', '--porcelain'], cwd=root, text=True)
    if status.strip():
        raise ValueError('measurement requires a clean committed source tree')
    return subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=root, text=True).strip()


def run_command(root: Path, log: Path, timeout: int) -> dict:
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    started = time.monotonic()
    with log.open('wb') as stream:
        child = subprocess.Popen(COMMAND, cwd=root, stdout=stream, stderr=subprocess.STDOUT,
                                 start_new_session=True)
        try:
            status = child.wait(timeout=timeout)
        except BaseException:
            # The runner owns this process group, including QEMU and host server.
            try:
                os.killpg(child.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            child.wait()
            raise
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    metrics = {'wall_seconds': time.monotonic() - started,
               'host_test_network_user_cpu_seconds': after.ru_utime - before.ru_utime,
               'host_test_network_system_cpu_seconds': after.ru_stime - before.ru_stime}
    if status:
        raise ValueError(f'test-network failed with exit {status}; see {log}')
    return metrics


def collect(root: Path, output: Path, count: int, timeout: int = 900) -> dict:
    if not 3 <= count <= 100 or not 1 <= timeout <= 3600:
        raise ValueError('require 3..100 samples and 1..3600 second deadline')
    commit = source(root)
    output.mkdir(parents=True, exist_ok=False)
    result = {'status': 'incomplete', 'commit': commit, 'command': COMMAND,
              'host': {'system': platform.platform(), 'machine': platform.machine()},
              'scope': 'validation network-test-faults, single-CPU x86_64 TCG, 512 MiB; not hardware timing',
              'cpu_scope': 'whole test-network child tree: builds, host server, both VM boots; not guest network CPU',
              'cache_policy': 'same checkout and build cache; rebuilt by test-network each sample; no cache eviction',
              'memory_scope': 'stack_bytes is NetworkStack static footprint; reserved_dma_bytes is permanent VirtIO DMA plus TX page, not RSS or all network memory; active_streams/pending_syns are occupancy at budget acceptance, not cleanup proof; rx_batch_max and tx_outstanding_max are observed admitted completed-RX and published-TX maxima; max_buffered is observed receive bytes; max_stream_bytes is transfer size, not memory; queue_capacity is configured descriptors, not observed occupancy',
              'remaining': ['guest network CPU attribution', 'guest total allocated memory and network dynamic allocation attribution',
                            'bulk sustained throughput and nonfaulted RTT'],
              'samples': []}
    try:
        for index in range(count):
            if source(root) != commit:
                raise ValueError('source changed during measurement')
            before = set((root / 'build/validation-evidence').glob('*/*/manifest.txt'))
            destination = output / f'sample-{index + 1:03d}'
            destination.mkdir()
            metrics = run_command(root, destination / 'test-network.log', timeout)
            after = set((root / 'build/validation-evidence').glob('*/*/manifest.txt'))
            entries = {}
            for label in ('network', 'network-without-http'):
                matches = [path.parent for path in after - before if path.parent.name == label]
                if len(matches) != 1:
                    raise ValueError(f'expected one fresh {label} manifest; found {len(matches)}')
                shutil.copytree(matches[0], destination / label)
                entries[label] = extract(destination / label, commit, label)
                if result['samples']:
                    previous = result['samples'][0][label]['manifest']
                    identity = ('reference_profile', 'profile_sha256', 'firmware_sha256',
                                'rust', 'qemu', 'image_sha256')
                    if any(entries[label]['manifest'][key] != previous[key] for key in identity):
                        raise ValueError(f'{label} image or environment changed between samples')
            if source(root) != commit:
                raise ValueError('source changed during test-network')
            result['samples'].append({'index': index + 1, 'metrics': metrics, **entries})
        result['spread'] = {key: spread([row['network'][key] for row in result['samples']])
                            for key in ('budget', 'sample')}
        result['spread']['host'] = spread([row['metrics'] for row in result['samples']])
        result['spread']['guest_memory'] = spread([row['network']['guest_memory'] for row in result['samples']])
        result['status'] = 'passed'
    except BaseException as error:
        result['status'] = 'failed'
        result['failure'] = str(error)
        raise
    finally:
        result['files_sha256'] = {str(path.relative_to(output)): sha256(path)
                                  for path in sorted(output.rglob('*')) if path.is_file()}
        (output / 'summary.json').write_text(json.dumps(result, indent=2) + '\n')
    return result


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--samples', type=int, default=3)
    parser.add_argument('--timeout', type=int, default=900)
    args = parser.parse_args()
    collect(Path(__file__).resolve().parents[1], args.output.resolve(), args.samples, args.timeout)


if __name__ == '__main__':
    main()
