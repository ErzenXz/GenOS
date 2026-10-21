"""Verify the retained SEC1/SEC2 capsule without generated images or build output."""
import hashlib
import json
import subprocess
from pathlib import Path

root = Path(__file__).resolve().parent
index = json.loads((root / 'index.json').read_text())
repository = root.parents[2]
tracked = set(subprocess.check_output(['git', 'ls-files', '-z', '--', str(root)], cwd=repository).decode().split('\0'))
for name in ['index.json', *index['files_sha256']]:
    assert str((root / name).relative_to(repository)) in tracked, f'untracked evidence: {name}'
for name, expected in index['files_sha256'].items():
    assert hashlib.sha256((root / name).read_bytes()).hexdigest() == expected, name
full = json.loads((root / 'full-result.json').read_text())
assert full['exit_code'] == 0 and full['source_clean_before'] and full['source_clean_after']
assert full['command'] == ['cargo', 'xtask', 'test']
fields = dict(line.split('=', 1) for line in (root / 'memory/manifest.txt').read_text().splitlines() if '=' in line)
assert fields['commit'] == full['source_commit']
assert fields['status'] == 'passed' and fields['working_tree_status'] == '""'
serial = (root / 'memory/serial.log').read_bytes()
assert hashlib.sha256(serial).hexdigest() == fields['serial_log_sha256']
markers = [
    b'SECURITY_SANDBOX_READY readonly=true handles=bounded heap=bounded reuse=true reclaimed=true',
    b'SECURITY_VFS_REVALIDATION_READY operations=6 revoked=denied reused=denied wake=true replay=denied reclaimed=true',
]
lines = serial.splitlines()
assert all(lines.count(marker) == 1 for marker in markers)
assert lines.index(markers[0]) < lines.index(markers[1])
assert b'ENTROPY_UNAVAILABLE secrets=unsupported' in lines
boots = json.loads((root / 'boot-manifests.json').read_text())
assert len(boots) == 13
assert all(row['status'] == 'passed' and row['commit'] == full['source_commit'] for row in boots.values())
harnesses = json.loads((root / 'harness-manifests.json').read_text())
assert len(harnesses) == 261 and all(row['status'] == 'passed' for row in harnesses.values())
variants = json.loads((root / 'entropy-variants/results.json').read_text())
assert len(variants) == 3 and {row['name'] for row in variants} == {'both', 'rdrand', 'rdseed'}
for row in variants:
    assert row['source_commit'] == full['source_commit'] and row['result'] == 'passed'
    raw = (root / 'entropy-variants' / row['name'] / 'serial.log').read_bytes()
    assert hashlib.sha256(raw).hexdigest() == row['serial_sha256']
    assert raw.splitlines().count(b'ENTROPY_READY source=cpu csprng=chacha20') == 1
    assert b'GENOS_READY' in raw.splitlines()
print(f"SEC1/SEC2 capsule verified: {len(index['files_sha256'])} file hashes, clean full suite, memory proofs, 3 emulated entropy variants")
print('Both roadmap items remain partial; no independent review or physical entropy qualification follows.')
