#!/usr/bin/env python3
"""Replay the retained F4 hashes and production fixture validators without a VM."""
from pathlib import Path
import hashlib
import json
import sys

ROOT = Path(__file__).resolve().parent
# Installed beside index.json under docs/evidence/f4/.
sys.path.insert(0, str(ROOT.parents[2] / 'tools'))
from test_arch_table_access import validate_log as table_log
CASES = ("gdt-repeat", "tss-preclaimed", "if-enabled")
from test_cpu_paging import validate_qmp
from test_fault_containment import validate_log as fault_log
from retain_f5_evidence import validate_containment_qmp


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
    full = json.loads((root / index['full_suite_result']).read_text())
    require(full['status'] == 'passed' and full['exit_code'] == 0 and full['source_clean']
            and full['commit'] == index['source_commit'], 'full suite did not pass on clean named source')
    require(hashlib.sha256((root / index['full_suite_log']).read_bytes()).hexdigest()
            == full['log_sha256'], 'full suite log mismatch')
    targeted = json.loads((root / index['targeted']).read_text())
    require(len(targeted) == 16 and all(record['status'] == 0 for record in targeted),
            'targeted command failed or missing')
    found_tables, found_faults = set(), set()
    for path in sorted((root / 'system').rglob('manifest.json')):
        manifest = json.loads(path.read_text())
        case = manifest.get('case')
        tables = 'arch-table-access-evidence' in path.parts
        faults = 'fault-containment-evidence' in path.parts
        if not tables and not faults:
            continue
        require(manifest['status'] == 'passed' and manifest['source_clean']
                and manifest['commit'] == index['source_commit']
                and manifest['reference_environment_match'], f'wrong fixture/source/profile: {path}')
        serial = (path.parent / 'serial.log').read_text()
        qmp = json.loads((path.parent / 'qmp.json').read_text())
        if tables:
            require(case not in found_tables, 'duplicate table proof')
            table_log(serial, case)
            validate_qmp(qmp)
            found_tables.add(case)
        else:
            require(case not in found_faults, 'duplicate fault proof')
            fault_log(serial, case)
            validate_containment_qmp(qmp, case, serial)
            found_faults.add(case)
    require(found_tables == set(CASES), 'missing table fixture')
    require(found_faults == {'irq-pf', 'irq-nmi', 'irq-mce'}, 'missing nested fault fixture')
    print(f'F4 evidence replay passed: {len(index["files_sha256"])} artifacts, '
          f'{len(found_tables)} table refusals, {len(found_faults)} nested faults; '
          f'full suite on {index["source_commit"]}')


if __name__ == '__main__':
    replay(ROOT)
