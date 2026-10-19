#!/usr/bin/env python3
"""Qualify nonzero x87 metadata on an explicit TCG or KVM CPU backend."""
from __future__ import annotations

import argparse
import hashlib
import io
import json
from pathlib import Path
import subprocess
import tarfile
import tempfile
import time

import cpu_backend
from reference_vm import environment, load_profile, qemu_args
from test_exception_entry import firmware_path, require_clean_source

POLICY = 'CPU_XSTATE_READY mode=fxsave64 bytes=512 user=x87,mmx,sse,sse2 kernel=soft-float'
PAYLOAD = 'USER_XSTATE_OK processes=8 rounds=2 components=x87,mmx,xmm0-15,mxcsr syscalls=direct,yield faults=6 fresh=8 reclaimed=true'
PHASES = 'USER_XSTATE_PHASES_OK x87_min=2 mmx_min=2 pending_min=1 faults=x87-ud,mmx-ud,mf mxcsr_status=private'
CONTEXT = 'USER_CPU_CONTEXT_OK processes=8 selectors=ds,es,fs,gs bases=zero pending_mf=2 fresh=8 reclaimed=true'
METADATA = 'USER_XSTATE_METADATA_OK fields=fop,fip,fdp phases=x87,mmx fault=x87-ud reused=true reclaimed=true'
PREEMPTIONS = 'USER_XSTATE_PREEMPTIONS count='


def validate_log(log: str) -> None:
    lines = log.replace('\r', '').splitlines()
    if any(token in log for token in ('_FAILED', '_MISMATCH', 'KERNEL PANIC',
                                      'EXCEPTION_FATAL_HALT', 'USER_XSTATE_FAILURE_CLEANUP')):
        raise ValueError('metadata qualification reported failure')
    counters = [line for line in lines if line.startswith(PREEMPTIONS)]
    if len(counters) != 1:
        raise ValueError('missing or duplicate preemption evidence')
    value = counters[0][len(PREEMPTIONS):]
    if not value.isascii() or not value.isdigit() or not 30 <= int(value) <= (1 << 64) - 1:
        raise ValueError('invalid preemption count')
    required = [POLICY, 'USERMODE_READY', PAYLOAD, PHASES, counters[0], CONTEXT,
                METADATA, 'GENOS_READY']
    if any(lines.count(marker) != 1 for marker in required):
        raise ValueError('missing or duplicate metadata proof')
    positions = [lines.index(marker) for marker in required]
    if positions != sorted(positions):
        raise ValueError('metadata proof is out of order')


def boot(root: Path, evidence: Path, backend: str, timeout: int) -> None:
    profile = load_profile(root)
    serial = evidence / 'serial.log'
    transcript = []
    with tempfile.TemporaryDirectory(prefix='genos-xstate-qmp-') as temporary:
        channel = Path(temporary) / 'qmp.sock'
        args = qemu_args(root=root, backend=backend)
        args += ['-drive', f'if=pflash,format=raw,readonly=on,file={firmware_path()}',
                 '-drive', profile['boot_drive'] + ',file=build/genos.img',
                 '-net', 'none', '-display', 'none', '-monitor', 'none',
                 '-serial', f'file:{serial}', '-qmp', f'unix:{channel},server=on,wait=off',
                 '-no-reboot']
        (evidence / 'qemu-command.json').write_text(json.dumps(args, indent=2) + '\n')
        with (evidence / 'qemu.log').open('w') as output:
            process = subprocess.Popen(args, cwd=root, stdout=output, stderr=subprocess.STDOUT)
            try:
                deadline = time.monotonic() + timeout
                verified = False
                while time.monotonic() < deadline:
                    if process.poll() is not None:
                        raise RuntimeError(f'QEMU exited unexpectedly: {process.returncode}')
                    if not verified and channel.exists():
                        cpu_backend.verify_accelerator(backend, cpu_backend.qmp_command(
                            channel, {'execute': 'query-kvm'}, transcript))
                        verified = True
                    log = serial.read_text(errors='replace') if serial.exists() else ''
                    if any(token in log for token in ('USER_XSTATE_FAILED', 'KERNEL PANIC')):
                        raise ValueError('strict metadata probe failed; see serial.log')
                    if verified and 'GENOS_READY' in log.splitlines():
                        time.sleep(0.5)
                        if process.poll() is not None or not cpu_backend.qmp_command(
                                channel, {'execute': 'query-status'}, transcript)['running']:
                            raise RuntimeError('QEMU reset or stopped after apparent success')
                        validate_log(serial.read_text(errors='replace'))
                        return
                    time.sleep(0.05)
                raise TimeoutError(f'metadata qualification exceeded {timeout}s')
            finally:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
                (evidence / 'qmp.json').write_text(json.dumps(transcript, indent=2) + '\n')


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cpu-backend', choices=('tcg', 'kvm'), default='tcg')
    parser.add_argument('--timeout', type=int, default=120)
    options = parser.parse_args()
    if options.timeout <= 0:
        parser.error('positive timeout required')
    source = Path(__file__).resolve().parents[1]
    commit = require_clean_source(source)
    evidence = source / 'build/xstate-metadata-evidence' / str(time.time_ns())
    evidence.mkdir(parents=True, exist_ok=False)
    manifest = {'status': 'incomplete', 'commit': commit, 'source_clean': True,
                'cpu_backend': options.cpu_backend, 'kernel_features': 'validation-boot,xstate-metadata-test',
                'fixture': 'unmodified committed source; validation-only feature'}
    try:
        manifest['cpu_backend_preflight'] = cpu_backend.preflight(options.cpu_backend)
        manifest.update(environment(firmware_path(), source, backend=options.cpu_backend))
        archive = subprocess.run(['git', 'archive', '--format=tar', commit], cwd=source,
                                 stdout=subprocess.PIPE, check=True, timeout=30).stdout
        manifest['source_archive_sha256'] = hashlib.sha256(archive).hexdigest()
        with tempfile.TemporaryDirectory(prefix='genos-xstate-metadata-') as temporary:
            root = Path(temporary) / 'source'
            root.mkdir()
            with tarfile.open(fileobj=io.BytesIO(archive), mode='r:') as files:
                files.extractall(root, filter='data')
            with (evidence / 'build.log').open('w') as output:
                subprocess.run(['cargo', 'xtask', 'build-xstate-metadata'], cwd=root,
                               stdout=output, stderr=subprocess.STDOUT, check=True, timeout=600)
            manifest['image_sha256'] = hashlib.sha256((root / 'build/genos.img').read_bytes()).hexdigest()
            boot(root, evidence, options.cpu_backend, options.timeout)
            manifest['status'] = 'passed'
    except Exception as error:
        manifest.update(status='failed', failure=f'{type(error).__name__}: {error}')
        raise
    finally:
        for name in ('serial.log', 'qemu.log', 'build.log', 'qmp.json', 'qemu-command.json'):
            artifact = evidence / name
            if artifact.is_file():
                manifest[name + '_sha256'] = hashlib.sha256(artifact.read_bytes()).hexdigest()
        (evidence / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    print(f'XSTATE_METADATA_PROBE_OK evidence={evidence}')


if __name__ == '__main__':
    main()
