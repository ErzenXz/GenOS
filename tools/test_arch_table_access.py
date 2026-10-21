#!/usr/bin/env python3
"""Exercise production table/stack claim and IF refusal in archived VM fixtures.

Only call sites and a deliberate prior claim change. Table storage, claim checks,
packed writes, descriptor installation and CPU entry remain production code.
"""
from __future__ import annotations

import argparse
import difflib
import hashlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import time

from reference_vm import environment
from test_cpu_paging import boot
from test_exception_entry import firmware_path, replace_once, require_clean_source

HALTS = {
    'gdt-repeat': 'ARCH_TABLE_STORAGE_REJECTED reason=gdt policy=halt',
    'tss-preclaimed': 'ARCH_TABLE_STORAGE_REJECTED reason=tss policy=halt',
    'if-enabled': 'ARCH_TABLE_STORAGE_REJECTED reason=irq policy=halt',
    'idt-repeat': 'ARCH_TABLE_STORAGE_REJECTED reason=idt policy=halt',
    'idt-if-enabled': 'ARCH_TABLE_STORAGE_REJECTED reason=irq policy=halt',
    'stack-preclaimed': 'ARCH_TABLE_STORAGE_REJECTED reason=stack policy=halt',
    'stack-repeat': 'ARCH_TABLE_STORAGE_REJECTED reason=stack policy=halt',
    'stack-if-enabled': 'ARCH_TABLE_STORAGE_REJECTED reason=irq policy=halt',
}
CASES = list(HALTS)
EARLY = {'tss-preclaimed', 'stack-preclaimed'}
IRQ_ENABLED = {'if-enabled', 'idt-if-enabled', 'stack-if-enabled'}
LATE = IRQ_ENABLED | {'idt-repeat'}
TABLE_PROOFS = ['GDT/TSS initialized', 'IDT initialized',
                'EXCEPTION_NESTING_READY policy=halt terminal=double-fault ist_slots=5']
RETURNED = 'ARCH_TABLE_ACCESS_RETURNED'


def window(case: str) -> str:
    return f'ARCH_TABLE_ACCESS_WINDOW case={case} if={"set" if case in IRQ_ENABLED else "clear"}'


def patch_fixture(root: Path, case: str) -> str:
    if case not in CASES:
        raise ValueError('unknown architecture table access case')
    names = ['kernel/src/main.rs', 'kernel/src/arch.rs']
    before = {name: (root / name).read_text() for name in names}
    if any('ARCH_TABLE_ACCESS_WINDOW' in text or 'run_arch_table_access_probe' in text
           for text in before.values()):
        raise ValueError('architecture table fixture already installed')
    after = before.copy()
    main, arch = names
    expected_if = 'true' if case in IRQ_ENABLED else 'false'
    armed = (f'    assert_eq!(interrupts_enabled(), {expected_if});\n'
             f'    crate::serial::println("{window(case)}");\n')
    returned = f'    crate::serial::println("{RETURNED}");\n    halt_loop();\n'
    if case in EARLY:
        # Consume one backing claim. Production initialization must refuse
        # before any auxiliary stack clearing, packed writes or LGDT/LTR.
        anchor = '        init_gdt();'
        prior = ('TSS.try_claim().expect("fresh TSS")' if case == 'tss-preclaimed'
                 else 'DEBUG_STACK.try_claim().expect("fresh debug stack")')
        injected = (armed + f'    let _fixture_claim = {prior};\n'
                    + anchor + '\n' + returned)
        after[arch] = replace_once(after[arch], anchor, injected)
    else:
        anchor = '    interrupts::enable();' if case in LATE else '    arch::init();'
        after[main] = replace_once(after[main], anchor,
                                  anchor + '\n    arch::run_arch_table_access_probe();')
        # The earlier production initialization remains intact. On repeat the
        # claim must refuse before touching tables already owned by the CPU.
        if case == 'idt-repeat':
            armed = '    disable_interrupts();\n' + armed
        call = ('init_idt();' if case.startswith('idt-') else
                'claim_auxiliary_stacks();' if case.startswith('stack-') else 'init_gdt();')
        after[arch] += ('\npub fn run_arch_table_access_probe() {\n' + armed
                        + (f'    {call}\n' if case.startswith('stack-') else f'    unsafe {{ {call} }}\n') + returned + '}\n')
    # Prepare every replacement before writing, so an anchor failure cannot
    # leave a partly installed fixture.
    for name in names:
        (root / name).write_text(after[name])
    return ''.join(''.join(difflib.unified_diff(
        before[name].splitlines(True), after[name].splitlines(True),
        fromfile='a/' + name, tofile='b/' + name)) for name in names)


def validate_log(log: str, case: str) -> None:
    if case not in CASES:
        raise ValueError('unknown architecture table access case')
    lines = log.replace('\r', '').splitlines()
    proofs = ['BOOT_MODE validation', 'BOOT_MEMORY_MAP_VALIDATED']
    if case not in EARLY:
        proofs += TABLE_PROOFS
    if case in LATE:
        proofs += ['RECOVERY_BOUNDARY_OK', 'IDT_READONLY_READY', 'IRQ_HARDWARE_ON']
    tail = [window(case), HALTS[case]]
    proofs += tail
    if any(lines.count(proof) != 1 for proof in proofs):
        raise ValueError('missing, embedded or duplicate architecture table proof')
    positions = [lines.index(proof) for proof in proofs]
    if positions != sorted(positions) or lines[lines.index(tail[0]):] != tail:
        raise ValueError('table phases reordered or unexpected continuation')
    if [line for line in lines if '_REJECTED' in line] != [HALTS[case]]:
        raise ValueError('wrong or extra table refusal')
    if case in EARLY and any(proof in lines for proof in TABLE_PROOFS):
        raise ValueError('preclaimed backing reached table publication')
    if case not in LATE and 'IRQ_HARDWARE_ON' in lines:
        raise ValueError('early table fixture enabled interrupts')
    if any(token in log for token in ['EXCEPTION_FRAME', 'EXCEPTION_TERMINAL',
            'EXCEPTION_FATAL_HALT', 'USER_FAULT', 'KERNEL PANIC', 'BOOTLOADER_PANIC',
            '_FAILED', RETURNED, 'USERMODE_READY', 'GENOS_READY']):
        raise ValueError('table fixture faulted or continued')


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
    campaign = source / 'build/arch-table-access-evidence' / str(time.time_ns())
    failures = []
    for case in [options.case] if options.case else CASES:
        evidence = campaign / case
        evidence.mkdir(parents=True, exist_ok=False)
        manifest = {'status': 'incomplete', 'case': case, 'commit': commit, 'source_clean': True,
                    'archive_sha256': hashlib.sha256(archive).hexdigest(),
                    'scope': 'production CPU table claim/IF refusal before table mutation; real VM execution'}
        try:
            manifest.update(environment(Path(firmware_path()), source))
            with tempfile.TemporaryDirectory(prefix='genos-arch-table-access-') as temporary:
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
                boot(root, evidence, options.timeout, halt_marker=HALTS[case],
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
        print(f'ARCH_TABLE_ACCESS_{"OK" if manifest["status"] == "passed" else "FAILED"} case={case} evidence={evidence}', flush=True)
    if failures:
        raise SystemExit(1)


if __name__ == '__main__':
    main()
