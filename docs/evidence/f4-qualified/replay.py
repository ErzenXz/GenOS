#!/usr/bin/env python3
"""Replay the final F4 criterion capsule without a build or VM."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent


def require(value, message):
    if not value:
        raise ValueError(message)


def replay(here):
    index = json.loads((here / 'index.json').read_text())
    hashes = index['files_sha256']
    actual = {p.relative_to(here).as_posix() for p in here.rglob('*')
              if p.is_file() and p.name != 'index.json' and '__pycache__' not in p.parts}
    # Nested targeted index.json is itself evidence, not the capsule hash index.
    actual.update(p.relative_to(here).as_posix() for p in here.rglob('index.json') if p.parent != here)
    require(actual == set(hashes), 'missing/unindexed capsule artifact')
    for name, digest in hashes.items():
        relative = Path(name)
        require(not relative.is_absolute() and '..' not in relative.parts, 'nonlocal proof path')
        path = here / name
        require(path.is_file() and not path.is_symlink(), f'missing/linked proof: {name}')
        require(hashlib.sha256(path.read_bytes()).hexdigest() == digest, f'changed proof: {name}')
    require(index['kernel_tree'] == index['starting_kernel_tree'], 'kernel runtime tree changed')
    result = json.loads((here / 'result.json').read_text())
    commit = index['source_commit']
    require(result['source_commit'] == commit and result['source_clean_before']
            and result['source_clean_after'] and result['exit_code'] == 0
            and result['command'] == '~/.genos-codex/fulltest', 'not a clean passing full run')
    log = (here / 'full-test.txt').read_text()
    for fragment in (
        '[fulltest] lock acquired',
        'Kernel ownership records match 89 initialized static declarations',
        '742 passed; 0 failed', '136 passed; 0 failed',
        'physical allocation rollback passed at every process construction allocation',
        'all 188 CPU mapping-access cases passed across four feature profiles',
        'normal-debug boot passed:', 'release boot passed:', 'recovery boot passed:',
        'CONSOLE_WORKFLOW status=passed',
    ):
        require(fragment in log, f'missing full-gate proof: {fragment}')
    require(log.strip().splitlines()[-1].startswith('HVM matrix passed; evidence='), 'full suite did not reach its last workflow')
    require('19 passed; 0 failed' in (here / 'compile-fail.txt').read_text(), 'missing borrow-escape compile-fail proof')
    targeted = json.loads((here / 'targeted/index.json').read_text())
    require(targeted['source_commit'] == commit and targeted['source_clean'], 'wrong targeted source')
    require(len(targeted['commands']) == 13, 'missing targeted command')
    for record in targeted['commands']:
        path = here / 'targeted' / record['log']
        require(record['exit_code'] == 0 and hashlib.sha256(path.read_bytes()).hexdigest() == record['sha256'], 'targeted command failed/changed')
    serial = []
    phases = set()
    for path in (here / 'system/validation-evidence').glob('*/*/manifest.txt'):
        fields = dict(line.split('=', 1) for line in path.read_text().splitlines() if '=' in line)
        if fields.get('commit') != commit or fields.get('status') != 'passed':
            continue
        require(fields.get('working_tree_status') == '""', 'dirty VM source')
        phases.add(path.parent.name)
        serial.append((path.parent / 'serial.log').read_text())
    require({'serial-memory', 'serial-persistence-create', 'serial-input'} <= phases, 'missing current-source VM phase')
    all_serial = '\n'.join(serial)
    for marker in ('PROCESS_OWNER_READY full=denied rights=denied stale=denied pending=revoked generations=preserved reclaimed=true',
                   'USER_ROLLBACK_FULL_TABLE_OK', 'USER_ROLLBACK_LAUNCH_REFUSED_OK',
                   'USER_ROLLBACK_COPYOUT_OK', 'USER_ROLLBACK_CANCELLATION_OK'):
        require(marker in all_serial, f'missing owner/failure/cleanup VM proof: {marker}')
    for name in ('ab3b4f5', 'eec179c'):
        attempt = json.loads((here / 'attempts' / (name + '.json')).read_text())
        require(attempt['status'] == 'interrupted' and attempt['exit_code'] == 130, 'interrupted attempt promoted')
    return len(hashes)


if __name__ == '__main__':
    count = replay(HERE)
    print(f'F4 qualified capsule passed: {count} hashed artifacts; clean full gate, owner rollback, borrow escape and root admission.')
