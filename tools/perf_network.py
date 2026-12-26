"""Retain repeated validation fault-workload measurements, never hardware claims.

Usage: python3 tools/perf_network.py --output /tmp/genos-network --samples 3
One bench-network campaign builds the fault image once and reuses it.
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

COMMAND = ['cargo', 'xtask', 'bench-network']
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


def run_command(root: Path, log: Path, timeout: int, count: int) -> dict:
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    started = time.monotonic()
    with log.open('wb') as stream:
        child = subprocess.Popen([*COMMAND, str(count)], cwd=root, stdout=stream, stderr=subprocess.STDOUT,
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
               'host_campaign_user_cpu_seconds': after.ru_utime - before.ru_utime,
               'host_campaign_system_cpu_seconds': after.ru_stime - before.ru_stime}
    return {'exit_code': status, **metrics}


def retain_fresh(output: Path, fresh: set[Path]) -> list[dict]:
    """Copy every new manifest directory even when the command or audit failed."""
    retained = []
    indices = {}
    def order(path):
        run_id = path.parent.parent.name
        return (0, int(run_id), str(path)) if run_id.isascii() and run_id.isdecimal() else (1, 0, str(path))
    for path in sorted(fresh, key=order):
        label = path.parent.name
        indices[label] = indices.get(label, 0) + 1
        index = indices[label]
        if label == 'network':
            destination = output / f'sample-{index:03d}' / 'network'
        elif label == 'network-without-http':
            destination = output / ('without-http' if index == 1 else f'without-http-{index:03d}')
        else:
            destination = output / 'other-evidence' / path.parent.parent.name / label
        entry = {'original_manifest': str(path), 'directory': str(destination.relative_to(output)),
                 'run_id': path.parent.parent.name, 'label': label}
        try:
            shutil.copytree(path.parent, destination)
        except OSError as error:
            entry['copy_error'] = str(error)
        retained.append(entry)
    return retained


def collect(root: Path, output: Path, count: int, timeout: int = 900) -> dict:
    if not 3 <= count <= 100 or not 1 <= timeout <= 14400:
        raise ValueError('require 3..100 samples and 1..14400 second campaign deadline')
    commit = source(root)
    output.mkdir(parents=True, exist_ok=False)
    result = {'status': 'incomplete', 'commit': commit, 'command': [*COMMAND, str(count)],
              'host': {'system': platform.platform(), 'machine': platform.machine()},
              'scope': 'validation network-test-faults, single-CPU x86_64 TCG, 512 MiB; not hardware timing',
              'cpu_scope': 'one whole bench-network child tree: builds, host servers, all fault boots, host-fixture readiness waits, one no-HTTP boot and production restore; not per-boot or guest network CPU',
              'cache_policy': 'one network image build, fresh seeded data disk each fault boot, same checkout and host caches; no cache eviction',
              'memory_scope': 'stack_bytes is NetworkStack static footprint; reserved_dma_bytes is VirtIO claim plus seven pinned DMA pages, not RSS or all network memory; active_streams/pending_syns are occupancy at budget acceptance, not cleanup proof; rx_batch_max and tx_outstanding_max are observed admitted completed-RX and published-TX maxima; max_buffered is observed receive bytes; max_stream_bytes is transfer size, not memory; queue_capacity is configured descriptors, not observed occupancy',
              'remaining': ['guest network CPU attribution', 'guest total allocated memory and network dynamic allocation attribution',
                            'bulk sustained throughput and nonfaulted RTT'],
              'requested_samples': count, 'campaign_timeout_seconds': timeout, 'samples': []}
    evidence = root / 'build/validation-evidence'
    before = set(evidence.glob('*/*/manifest.txt'))
    result['manifests_before'] = sorted(str(path) for path in before)
    try:
        try:
            result['host_campaign'] = run_command(root, output / 'bench-network.log', timeout, count)
        finally:
            after = set(evidence.glob('*/*/manifest.txt'))
            result['manifests_after'] = sorted(str(path) for path in after)
            result['retained_runs'] = retain_fresh(output, after - before)
        if result['host_campaign']['exit_code']:
            raise ValueError(f"bench-network failed with exit {result['host_campaign']['exit_code']}; see bench-network.log")
        if source(root) != commit:
            raise ValueError('source changed during bench-network')
        entries = result['retained_runs']
        if any('copy_error' in row for row in entries):
            raise ValueError('failed to retain campaign evidence')
        if any(not row['run_id'].isascii() or not row['run_id'].isdecimal() for row in entries):
            raise ValueError('nonnumeric validation run identity')
        networks = [row for row in entries if row['label'] == 'network']
        normal = [row for row in entries if row['label'] == 'network-without-http']
        if len(networks) != count or len(normal) != 1 or len(entries) != count + 1:
            raise ValueError(f'expected {count} fresh network manifests and one no-HTTP manifest; found {len(networks)} and {len(normal)}')
        identity = ('reference_profile', 'profile_sha256', 'firmware_sha256',
                    'rust', 'qemu', 'image_sha256', 'data_image_initial_sha256')
        for index, row in enumerate(networks, 1):
            sample = extract(output / row['directory'], commit, 'network')
            if sample['manifest'].get('run_id') != row['run_id']:
                raise ValueError('manifest run_id does not match retained directory')
            if result['samples']:
                previous = result['samples'][0]['network']['manifest']
                if any(sample['manifest'][key] != previous[key] for key in identity):
                    raise ValueError('network image or environment changed between samples')
            result['samples'].append({'index': index, 'network': sample})
        result['without_http'] = extract(output / normal[0]['directory'], commit, 'network-without-http')
        if result['without_http']['manifest'].get('run_id') != normal[0]['run_id']:
            raise ValueError('no-HTTP manifest run_id does not match retained directory')
        # The no-fault image differs intentionally, but host/profile identity must match.
        for key in identity[:-2]:
            if result['without_http']['manifest'][key] != result['samples'][0]['network']['manifest'][key]:
                raise ValueError('no-HTTP environment differs from fault campaign')
        result['spread'] = {key: spread([row['network'][key] for row in result['samples']])
                            for key in ('budget', 'sample', 'guest_memory')}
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
