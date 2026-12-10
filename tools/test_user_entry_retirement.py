#!/usr/bin/env python3
"""Reject each independently unretired assembly pointer after real Ring 3 return.

Fixtures omit exactly one pointer clear and arm the existing production probe.
The trampoline, ContextSlot owner, retirement checker and fatal reporter remain
production code. Evidence uses archived clean source and live paused-start QMP.
"""
from __future__ import annotations

import argparse
import difflib
import hashlib
import io
import json
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile
import time

from reference_vm import environment
from test_cpu_paging import boot
from test_exception_entry import firmware_path, replace_once, require_clean_source

CASES = ['return_rsp', 'return_rip', 'xstate', 'segments']
HALT = 'USER_ENTRY_RETIREMENT_REJECTED policy=halt'
PROOFS = ['BOOT_MODE validation', 'BOOT_MEMORY_MAP_VALIDATED',
          'GDT/TSS initialized', 'IDT initialized',
          'EXCEPTION_NESTING_READY policy=halt terminal=double-fault ist_slots=5',
          'RECOVERY_BOUNDARY_OK', 'IDT_READONLY_READY', 'IRQ_HARDWARE_ON']
LOADED = re.compile(r'USER_ELF_LOADED pid=([123]) root=0x([0-9a-f]+)')


def window(case: str) -> str:
    return f'USER_ENTRY_RETIREMENT_ARMED case={case}'


def clear_instruction(case: str) -> str:
    field = case if case.startswith('return_') else f'return_{case}'
    return f'    mov qword ptr [rip + {{cpu_arch}} + {{{field}}}], 0'


def patch_fixture(root: Path, case: str) -> str:
    if case not in CASES:
        raise ValueError('unknown user entry retirement case')
    names = ['kernel/src/main.rs', 'kernel/src/userspace_entry.rs']
    before = {name: (root / name).read_text() for name in names}
    if any('USER_ENTRY_RETIREMENT_ARMED' in text or 'fixture omitted clear' in text
           for text in before.values()):
        raise ValueError('entry retirement fixture already installed')
    after = before.copy()
    main, entry = names
    anchor = '        userspace::run_probe(init_program.data);'
    after[main] = replace_once(after[main], anchor,
        f'        serial::println("{window(case)}");\n' + anchor)
    after[entry] = replace_once(after[entry], clear_instruction(case),
        f'    // fixture omitted clear: genos_user_{case}')
    # Validate every anchor before writing either file.
    for name in names:
        (root / name).write_text(after[name])
    return ''.join(''.join(difflib.unified_diff(
        before[name].splitlines(True), after[name].splitlines(True),
        fromfile='a/' + name, tofile='b/' + name)) for name in names)


def validate_log(log: str, case: str) -> None:
    if case not in CASES:
        raise ValueError('unknown user entry retirement case')
    lines = log.replace('\r', '').splitlines()
    proofs = PROOFS + [window(case), 'ADDRESS_SPACES_READY count=3', HALT]
    if any(lines.count(proof) != 1 for proof in proofs):
        raise ValueError('missing, embedded or duplicate entry retirement proof')
    positions = [lines.index(proof) for proof in proofs]
    if positions != sorted(positions):
        raise ValueError('reordered entry retirement proof')
    if sum('USER_ENTRY_RETIREMENT_ARMED' in line for line in lines) != 1:
        raise ValueError('extra or malformed fixture arming record')
    if [line for line in lines if '_REJECTED' in line] != [HALT]:
        raise ValueError('wrong, extra or malformed retirement refusal')
    loads = [(index, LOADED.fullmatch(line)) for index, line in enumerate(lines)
             if 'USER_ELF_LOADED' in line]
    if len(loads) != 3 or any(match is None for _, match in loads):
        raise ValueError('missing, duplicate or malformed real ELF construction')
    pids = [match.group(1) for _, match in loads]
    roots = [int(match.group(2), 16) for _, match in loads]
    if (pids != ['1', '2', '3'] or len(set(roots)) != 3
            or any(root == 0 or root & ~0x000ffffffffff000 for root in roots)
            or not lines.index(window(case)) < loads[0][0]
            or not loads[-1][0] < lines.index('ADDRESS_SPACES_READY count=3')):
        raise ValueError('construction did not precede dispatch with distinct live roots')
    if lines[-1] != HALT:
        raise ValueError('retirement refusal continued execution')
    for token in ['EXCEPTION_FRAME', 'EXCEPTION_TERMINAL', 'EXCEPTION_FATAL_HALT',
                  'USER_FAULT', 'KERNEL PANIC', 'BOOTLOADER_PANIC', '_FAILED',
                  'USERMODE_READY', 'USER_SHELL_READY', 'GENOS_READY',
                  'USER_CONTEXT_RESUME_OK']:
        if token in log:
            raise ValueError(f'entry retirement fixture faulted or continued: {token}')


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--case', choices=CASES)
    parser.add_argument('--timeout', type=int, default=60)
    options = parser.parse_args()
    if sys.version_info < (3, 12) or options.timeout <= 0:
        parser.error('Python >=3.12 and positive timeout required')
    source = Path(__file__).resolve().parents[1]
    commit = require_clean_source(source)
    archive = subprocess.check_output(['git', 'archive', '--format=tar', commit], cwd=source, timeout=30)
    campaign = source / 'build/user-entry-retirement-evidence' / str(time.time_ns())
    failures = []
    for case in [options.case] if options.case else CASES:
        evidence = campaign / case
        evidence.mkdir(parents=True, exist_ok=False)
        manifest = {'status': 'incomplete', 'case': case, 'commit': commit, 'source_clean': True,
                    'archive_sha256': hashlib.sha256(archive).hexdigest(),
                    'scope': 'production retirement refusal after a real Ring 3 return; one omitted pointer clear'}
        try:
            manifest.update(environment(Path(firmware_path()), source))
            with tempfile.TemporaryDirectory(prefix='genos-user-entry-retirement-') as temporary:
                root = Path(temporary) / 'source'
                root.mkdir()
                with tarfile.open(fileobj=io.BytesIO(archive), mode='r:') as tree:
                    tree.extractall(root, filter='data')
                patch = patch_fixture(root, case)
                (evidence / 'fixture.patch').write_text(patch)
                manifest['fixture_sha256'] = hashlib.sha256(patch.encode()).hexdigest()
                with (evidence / 'build.log').open('w') as output:
                    subprocess.run(['cargo', 'xtask', 'build-test'], cwd=root, stdout=output,
                                   stderr=subprocess.STDOUT, check=True, timeout=600)
                manifest['image_sha256'] = hashlib.sha256((root / 'build/genos.img').read_bytes()).hexdigest()
                boot(root, evidence, options.timeout, halt_marker=HALT,
                     validate_serial=lambda log: validate_log(log, case))
                manifest['status'] = 'passed'
        except BaseException as error:
            manifest.update(status='failed', failure=f'{type(error).__name__}: {error}')
            failures.append(case)
            if isinstance(error, (KeyboardInterrupt, SystemExit)):
                raise
        finally:
            manifest['files_sha256'] = {str(path.relative_to(evidence)): hashlib.sha256(path.read_bytes()).hexdigest()
                                        for path in sorted(evidence.rglob('*')) if path.is_file()}
            (evidence / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
        print(f'USER_ENTRY_RETIREMENT_{"OK" if manifest["status"] == "passed" else "FAILED"} case={case} evidence={evidence}', flush=True)
    if failures:
        raise SystemExit(1)


if __name__ == '__main__':
    main()
