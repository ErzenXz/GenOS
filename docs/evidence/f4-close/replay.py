#!/usr/bin/env python3
"""Replay retained F4 close-out proof, including negative fixture validators."""
from pathlib import Path
import hashlib
import json
import sys

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT.parents[2] / 'tools'))
from test_arch_table_access import CASES as TABLES, validate_log as table_log
from test_user_entry_retirement import CASES as RETIREMENT, validate_log as retirement_log
from test_cpu_paging import validate_qmp
from test_fault_containment import validate_log as fault_log
from retain_f5_evidence import validate_containment_qmp

TARGETS = {'targeted-copy', 'targeted-permanent', 'targeted-doc', 'targeted-xtask',
           'targeted-clippy-lib', 'targeted-clippy-normal', 'targeted-clippy-validation',
           'targeted-harness', 'targeted-dependencies', 'targeted-inventory',
           'targeted-docs', 'targeted-format'}
OWNER = 'PROCESS_OWNER_READY full=denied rights=denied stale=denied pending=revoked generations=preserved reclaimed=true'


def require(value, message):
    if not value:
        raise ValueError(message)


def replay(root):
    index = json.loads((root / 'index.json').read_text())
    for name, expected in index['files_sha256'].items():
        path = root / name
        require(not Path(name).is_absolute() and '..' not in Path(name).parts,
                'evidence path escapes retained directory')
        require(path.is_file() and not path.is_symlink(), f'missing/linked artifact: {name}')
        require(hashlib.sha256(path.read_bytes()).hexdigest() == expected, f'artifact changed: {name}')
    commit = index['source_commit']
    require(index['qualification'] == 'blocked', 'qualification must remain blocked')
    for label in TARGETS:
        record = json.loads((root / 'commands' / (label + '.json')).read_text())
        require(record['commit'] == commit and record['source_clean']
                and record['exit_code'] == 0 and record['status'] == 'passed',
                f'command did not pass on clean named source: {label}')
        require(hashlib.sha256((root / 'commands' / (label + '.txt')).read_bytes()).hexdigest()
                == record['log_sha256'], f'command log mismatch: {label}')
    require(len(index['full_runs']) == 5, 'missing failed full-run record')
    for label in index['full_runs']:
        record = json.loads((root / 'commands' / (label + '.json')).read_text())
        log = (root / 'commands' / (label + '.txt')).read_text()
        require(record['argv'] == ['cargo', 'xtask', 'test'] and record['source_clean']
                and record['commit'] == commit and record['status'] == 'failed'
                and record['exit_code'] == 1, 'wrong failed full-suite source/outcome')
        require(hashlib.sha256((root / 'commands' / (label + '.txt')).read_bytes()).hexdigest() == record['log_sha256'],
                'failed full-suite log mismatch')
        require(log.strip().splitlines()[-1].startswith('xtask: validation deadline expired after '),
                'full-suite failure was not the retained deadline')
    for label in ('baseline-serial', 'baseline-serial-2'):
        record = json.loads((root / 'commands' / (label + '.json')).read_text())
        require(record['source_clean'] and record['commit'] == '9c0bdae8d25a610621cd31ca924b125e1d61998d'
                and record['status'] == 'failed' and record['exit_code'] == 1,
                'missing failed clean baseline diagnostic')
    found = {'tables': set(), 'retirement': set(), 'faults': set()}
    for group, entries in index['campaigns'].items():
        for name in entries:
            path = root / name
            require(name in index['files_sha256'], 'unhashed fixture manifest')
            manifest = json.loads(path.read_text())
            case = manifest['case']
            require(case not in found[group], 'duplicate fixture case')
            require(manifest['status'] == 'passed' and manifest['source_clean']
                    and manifest['commit'] == commit and manifest['reference_environment_match'],
                    'fixture did not pass on clean named source/profile')
            serial = (path.parent / 'serial.log').read_text()
            qmp = json.loads((path.parent / 'qmp.json').read_text())
            if group == 'tables':
                table_log(serial, case)
                validate_qmp(qmp)
            elif group == 'retirement':
                retirement_log(serial, case)
                validate_qmp(qmp)
            elif group == 'faults':
                fault_log(serial, case)
                validate_containment_qmp(qmp, case, serial)
            else:
                raise ValueError('unknown fixture campaign')
            hashes = (manifest['files_sha256'] if group != 'faults' else
                      {name: manifest[name + '_sha256'] for name in
                       ('serial.log', 'qemu.log', 'build.log', 'qmp.json', 'qemu-command.json')})
            for artifact, expected in hashes.items():
                require(not Path(artifact).is_absolute() and '..' not in Path(artifact).parts,
                        'fixture artifact path escapes retained directory')
                file = path.parent / artifact
                require(hashlib.sha256(file.read_bytes()).hexdigest() == expected,
                        'fixture inner hash mismatch')
            found[group].add(case)
    require(found['tables'] == set(TABLES), 'missing table fixture')
    require(found['retirement'] == set(RETIREMENT), 'missing pointer retirement fixture')
    require(found['faults'] == {'irq-pf', 'irq-nmi', 'irq-mce'}, 'missing nested entry fixture')
    memory = (root / index['owner_serial']).read_text().replace('\r', '').splitlines()
    require(memory.count(OWNER) == 1, 'missing/duplicate direct process-owner proof')
    require('GENOS_READY' in memory and memory.index(OWNER) < memory.index('GENOS_READY'),
            'process-owner proof did not precede complete boot')
    print(f'F4 close-out replay passed: {len(index["files_sha256"])} artifacts; '
          f'8 table/stack refusals, 4 pointer-retirement refusals, 3 nested faults; '
          f'12 targeted commands on {commit}; full qualification BLOCKED (5 deadlines)')


if __name__ == '__main__':
    replay(ROOT)
