"""Retain emulated instruction-path evidence; not physical entropy qualification.

Run from a clean GenOS worktree after image construction. Pass a destination
outside the source tree. The saved QEMU boot image is snapshot-backed; each
variant receives a private disposable data disk. No guest shutdown is claimed.
"""
import hashlib
import json
import platform
import shlex
import shutil
import subprocess
import sys
import time
from pathlib import Path


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    destination = Path(sys.argv[1]).resolve()
    destination.mkdir(parents=True, exist_ok=True)
    source = subprocess.check_output(['git', 'rev-parse', 'HEAD'], text=True).strip()
    assert not subprocess.check_output(['git', 'status', '--porcelain'])
    image = Path('build/genos.img').resolve()
    image_hash = sha(image)
    manifests = sorted(Path('build/validation-evidence').glob('*/serial-memory/manifest.txt'))
    manifest = next(p for p in reversed(manifests) if f'commit={source}\n' in p.read_text())
    fields = dict(line.split('=', 1) for line in manifest.read_text().splitlines() if '=' in line)
    base = shlex.split(fields['command'])
    cpu_at = base.index('-cpu') + 1
    assert base[cpu_at] == 'qemu64-v1,smep=on,smap=on'
    data = Path('build/genos-data-test.img')
    results = []
    for name, flags in [('both', 'rdrand=on,rdseed=on'),
                        ('rdrand', 'rdrand=on,rdseed=off'),
                        ('rdseed', 'rdrand=off,rdseed=on')]:
        directory = destination / name
        directory.mkdir()
        disk = directory / 'data.img'
        shutil.copyfile(data, disk)
        command = [arg.replace('file=build/genos-data-test.img', f'file={disk}')
                   for arg in base]
        command[cpu_at] += ',' + flags
        start = time.monotonic()
        success = False
        with (directory / 'serial.log').open('wb') as serial, (directory / 'qemu.log').open('wb') as error:
            child = subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=serial, stderr=error)
            try:
                while time.monotonic() - start < 60:
                    log = (directory / 'serial.log').read_bytes()
                    if b'GENOS_READY\n' in log:
                        success = log.count(b'ENTROPY_READY source=cpu csprng=chacha20\n') == 1
                        success &= b'ENTROPY_UNAVAILABLE' not in log and b'KERNEL_PANIC' not in log
                        break
                    if child.poll() is not None:
                        break
                    time.sleep(0.05)
            finally:
                if child.poll() is None:
                    child.terminate()
                try:
                    child.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()
        record = {'name': name, 'source_commit': source, 'source_clean': True,
                  'profile': 'genos-q35-tcg-v4-entropy-' + name,
                  'reference_profile_match': False, 'variant_flags': flags,
                  'command': command, 'boot_image_sha256': image_hash,
                  'data_image_initial_sha256': sha(data),
                  'firmware_sha256': fields['firmware_sha256'],
                  'host': platform.platform(), 'machine': platform.machine(),
                  'qemu': subprocess.check_output([base[0], '--version'], text=True),
                  'budget_seconds': 60, 'elapsed_seconds': round(time.monotonic() - start, 3),
                  'result': 'passed' if success else 'failed',
                  'stop': 'supervising host terminated QEMU; no guest shutdown claim',
                  'serial_sha256': sha(directory / 'serial.log'),
                  'qemu_log_sha256': sha(directory / 'qemu.log')}
        (directory / 'result.json').write_text(json.dumps(record, indent=2) + '\n')
        disk.unlink()
        results.append(record)
        print(name, record['result'], flush=True)
    assert sha(image) == image_hash, 'snapshot-backed boot source changed'
    assert not subprocess.check_output(['git', 'status', '--porcelain'])
    (destination / 'results.json').write_text(json.dumps(results, indent=2) + '\n')
    return 0 if all(r['result'] == 'passed' for r in results) else 1


if __name__ == '__main__':
    sys.exit(main())
