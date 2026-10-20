#!/usr/bin/env python3
"""Qualify missing/mixed CPU features and disabled user instruction sets.

Actual QEMU CPU feature variants exercise the firmware-to-kernel path. Isolated
ISA fixtures retain production context/fault code and deliberately execute one
instruction in Ring3 on a CPU that advertises its hardware support.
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

from reference_vm import environment, load_profile, qemu_args
from test_exception_entry import (firmware_path, patch_fixture as exception_fixture,
                                  replace_once, require_clean_source, validate_log as exception_log)

MISSING = {'fpu': 'fpu', 'mmx': 'mmx', 'fxsr': 'fxsr', 'sse': 'sse', 'sse2': 'sse2', 'nx': 'nx'}
SAMPLES = {'fxsr': 1 << 24, 'sse': 1 << 25}
MIXED = {'base': (0, 0), 'smep': (1, 0), 'smap': (0, 1), 'both': (1, 1)}
# Source statements are confined to the preexisting deliberately faulting init
# instance. None changes production CPUID admission, trapping or cleanup policy.
ISA = {
    'avx': ('ud', 'core::arch::asm!(".byte 0xc5, 0xfc, 0x57, 0xc0", options(nostack));', '__cpuid(1).ecx & (1 << 28) != 0'),
    'xsave': ('ud', 'core::arch::asm!("xor eax, eax", "xor edx, edx", "xsave64 [{buffer}]", buffer = in(reg) core::ptr::addr_of!(PROCESS_DATA), out("eax") _, out("edx") _, options(nostack));', '__cpuid(1).ecx & (1 << 26) != 0'),
    'xgetbv': ('ud', 'core::arch::asm!("xor ecx, ecx", "xgetbv", out("eax") _, out("edx") _, out("ecx") _, options(nostack));', '__cpuid(1).ecx & (1 << 26) != 0'),
    'wrpkru': ('ud', 'core::arch::asm!("xor eax, eax", "xor ecx, ecx", "xor edx, edx", "wrpkru", out("eax") _, out("edx") _, out("ecx") _, options(nostack));', '__cpuid_count(7, 0).ecx & (1 << 3) != 0'),
    'wrfsbase': ('ud', 'core::arch::asm!("xor eax, eax", "wrfsbase rax", out("rax") _, options(nostack));', '__cpuid_count(7, 0).ebx & 1 != 0'),
    'wrgsbase': ('ud', 'core::arch::asm!("xor eax, eax", "wrgsbase rax", out("rax") _, options(nostack));', '__cpuid_count(7, 0).ebx & 1 != 0'),
    'debug-register': ('gp', 'core::arch::asm!("mov rax, dr0", out("rax") _, options(nostack));', 'true'),
    'rdmsr': ('gp', 'core::arch::asm!("mov ecx, 0xc0000100", "rdmsr", out("eax") _, out("edx") _, out("ecx") _, options(nostack));', '__cpuid(1).edx & (1 << 5) != 0'),
    'syscall': ('ud', 'core::arch::asm!("syscall", options(nostack));', '__cpuid(0x80000001).edx & (1 << 11) != 0'),
    'sysenter': ('gp', 'core::arch::asm!("sysenter", options(nostack));', '__cpuid(1).edx & (1 << 11) != 0'),
}
CASES = [*[f'missing-{name}' for name in MISSING], *[f'mixed-{name}' for name in MIXED],
         *[f'isa-{name}' for name in ISA], *[f'sample-{name}' for name in SAMPLES], 'aux-inherited']
FIRMWARE_CASES = [f'missing-{name}' for name in SAMPLES]
LANES = {'all': CASES,
         'kernel': [case for case in CASES if case not in FIRMWARE_CASES],
         'firmware-limit': FIRMWARE_CASES}
POLICY = 'CPU_XSTATE_READY mode=fxsave64 bytes=512 user=x87,mmx,sse,sse2 kernel=soft-float'
FAST_ENTRY = 'CPU_FAST_ENTRY_DISABLED syscall=off sysenter=off'
AUX = 'CPU_AUX_STATE_READY selectors=private fsbase=0 gsbase=0 kernelgsbase=0 debug=off ldt=off'
INHERITED = 'CPU_INHERITED_AUX_FIXTURE_READY bases=nonzero debug=enabled observed=1'


def cpu_variant(case: str, profile: dict[str, str], feature_profile: str | None = None) -> str:
    if feature_profile is not None:
        if case != 'missing-nx':
            raise ValueError('feature profile selection is only supported for missing-nx')
        smep, smap = MIXED[feature_profile]
        return f'qemu64-v1,smep={"on" if smep else "off"},smap={"on" if smap else "off"},nx=off'
    if case.startswith('sample-') or case == 'aux-inherited':
        return profile['cpu']
    if case.startswith('missing-'):
        return profile['cpu'] + ',' + MISSING[case[8:]] + '=off'
    if case.startswith('mixed-'):
        smep, smap = MIXED[case[6:]]
        return f'qemu64-v1,smep={"on" if smep else "off"},smap={"on" if smap else "off"}'
    if case.startswith('isa-'):
        # Intel defines SYSENTER in 64-bit mode; AMD instead raises #UD there.
        return 'max,vendor=GenuineIntel' if case == 'isa-sysenter' else 'max'
    raise ValueError('unknown CPU case')


def patch_fixture(root: Path, case: str) -> str:
    if case == 'aux-inherited':
        path = root / 'kernel/src/arch.rs'
        before = path.read_text()
        anchor = '    if !init_auxiliary_state() {'
        injected = '''    // SAFETY: isolated fixture poisons inherited state before the unchanged
    // production reset. IF is clear; no user code or FS/GS-relative Rust runs.
    unsafe {
        for msr in [0xc000_0100u32, 0xc000_0101, 0xc000_0102] {
            asm!("wrmsr", in("ecx") msr, in("eax") 0x12345000u32, in("edx") 0u32,
                options(nostack, preserves_flags));
            let (low, high): (u32, u32);
            asm!("rdmsr", in("ecx") msr, out("eax") low, out("edx") high,
                options(nostack, preserves_flags));
            assert!(low == 0x12345000 && high == 0);
        }
        asm!("mov dr0, {address}", "mov dr7, {control}",
            address = in(reg) crate::paging::USER_CODE, control = in(reg) 0x401u64,
            options(nostack, preserves_flags));
        let control: u64;
        asm!("mov {}, dr7", out(reg) control, options(nostack, preserves_flags));
        assert_eq!(control, 0x401);
    }
    crate::serial::println("CPU_INHERITED_AUX_FIXTURE_READY bases=nonzero debug=enabled observed=1");
'''
        after = replace_once(before, anchor, injected + anchor)
        path.write_text(after)
        return ''.join(difflib.unified_diff(before.splitlines(True), after.splitlines(True),
                       fromfile='a/kernel/src/arch.rs', tofile='b/kernel/src/arch.rs'))
    if case.startswith('sample-'):
        name = case[7:]
        mask = SAMPLES[name]
        path = root / 'kernel/src/arch.rs'
        before = path.read_text()
        anchor = '    if __cpuid(0).eax < 1 || !xstate::supported(__cpuid(1).edx) {'
        injected = (f'    let sample_actual = if __cpuid(0).eax >= 1 {{ __cpuid(1).edx }} else {{ 0 }};\n'
                    f'    if sample_actual & {mask} == 0 {{\n'
                    '        crate::serial::println("CPU_CPUID_SAMPLE_HARDWARE_MISSING");\n'
                    '        crate::arch::halt_loop();\n'
                    '    }\n'
                    f'    crate::serial::println("CPU_CPUID_SAMPLE_READY feature={name} actual=1 admitted_sample=0");\n'
                    f'    if __cpuid(0).eax < 1 || !xstate::supported(sample_actual & !{mask}) {{')
        after = replace_once(before, anchor, injected)
        path.write_text(after)
        return ''.join(difflib.unified_diff(before.splitlines(True), after.splitlines(True),
                       fromfile='a/kernel/src/arch.rs', tofile='b/kernel/src/arch.rs'))
    if not case.startswith('isa-'):
        return ''
    name = case[4:]
    fault, statement, feature = ISA[name]
    paths = ['kernel/src/main.rs', 'kernel/src/userspace.rs', 'userspace/init/src/main.rs']
    before = {name: (root / name).read_text() for name in paths}
    exception_fixture(root, 'user', fault)
    path = root / 'userspace/init/src/main.rs'
    old = ('core::arch::asm!("ud2", options(nostack));' if fault == 'ud'
           else 'core::arch::asm!("cli", options(nostack));')
    path.write_text(replace_once(path.read_text(), old, statement))
    path = root / 'kernel/src/main.rs'
    anchor = '    serial::println("IDT_READONLY_READY");'
    feature = feature.replace('__cpuid_count', 'core::arch::x86_64::__cpuid_count').replace('__cpuid(', 'core::arch::x86_64::__cpuid(')
    check = ('\n    {\n'
             f'      if !({feature}) {{ serial::println("CPU_ISA_HARDWARE_MISSING"); arch::halt_loop(); }}\n'
             f'      serial::println("CPU_ISA_FIXTURE_READY instruction={name} advertised=1"); }}\n')
    path.write_text(replace_once(path.read_text(), anchor, anchor + check))
    return ''.join(''.join(difflib.unified_diff(before[name].splitlines(True), (root / name).read_text().splitlines(True),
                   fromfile='a/' + name, tofile='b/' + name)) for name in paths)


def validate_log(log: str, case: str) -> None:
    lines = log.replace('\r', '').splitlines()
    if case == 'aux-inherited':
        required = [POLICY, 'IDT initialized', INHERITED, AUX, FAST_ENTRY,
                    'GENOS_READY', 'NORMAL_SHELL_READY']
        if any(lines.count(marker) != 1 for marker in required):
            raise ValueError('missing or duplicate inherited-state reset proof')
        positions = [lines.index(marker) for marker in required]
        if positions != sorted(positions) or any(
                '_FAILED' in line or 'EXCEPTION_FRAME' in line or 'KERNEL PANIC' in line for line in lines):
            raise ValueError('inherited CPU state was not reset before normal applications')
        return
    if case.startswith('isa-'):
        name = case[4:]
        fixture = f'CPU_ISA_FIXTURE_READY instruction={name} advertised=1'
        if lines.count(fixture) != 1 or lines.count(POLICY) != 1 or lines.index(POLICY) >= lines.index(fixture):
            raise ValueError('missing advertised-hardware proof before ISA instruction')
        if any('_FAILED' in line or 'HARDWARE_MISSING' in line or 'KERNEL PANIC' in line for line in lines):
            raise ValueError('ISA fixture reported failed qualification')
        exception_log(log, 'user', ISA[name][0])
        if name in {'syscall', 'sysenter'} and (
                lines.count(FAST_ENTRY) != 1 or lines.index(FAST_ENTRY) >= lines.index(fixture)):
            raise ValueError('disabled fast entry must precede the instruction')
        if lines.index(fixture) >= next(index for index, line in enumerate(lines) if line.startswith('EXCEPTION_FRAME')):
            raise ValueError('ISA hardware proof came after fault')
        return
    if case.startswith(('missing-', 'sample-')):
        sample = case.startswith('sample-')
        name = case[7:] if sample else case[8:]
        marker = ('CPU_PROTECTIONS_UNSUPPORTED required=nx' if name == 'nx'
                  else 'CPU_XSTATE_UNSUPPORTED required=x87,mmx,fxsr,sse,sse2')
        if lines.count(marker) != 1 or lines.count('BOOT_MEMORY_MAP_VALIDATED') != 1:
            raise ValueError('missing exact kernel CPU admission rejection')
        if lines.index('BOOT_MEMORY_MAP_VALIDATED') >= lines.index(marker):
            raise ValueError('CPU admission rejection was in the wrong phase')
        if sample:
            proof = f'CPU_CPUID_SAMPLE_READY feature={name} actual=1 admitted_sample=0'
            if (lines.count(proof) != 1
                    or not lines.index('BOOT_MEMORY_MAP_VALIDATED') < lines.index(proof) < lines.index(marker)
                    or any('CPU_CPUID_SAMPLE_HARDWARE_MISSING' in line for line in lines)):
                raise ValueError('missing real hardware and explicitly injected sample identity')
        forbidden = ['USERMODE_READY', 'GENOS_READY', 'NORMAL_SHELL_READY', 'EXCEPTION_FRAME', 'KERNEL PANIC']
        forbidden += (['KERNEL_IMAGE_PROTECTED', 'CPU_PROTECTIONS_READY',
                       'KERNEL_STACK_GUARDS_READY', 'IDT_READONLY_READY',
                       'USER_', 'CPU_MAPPING_', 'CPU_PROTECTION_PROBE_', 'KERNEL_EXCEPTION_PROBE_',
                       'CPU_SHARED_ACCESS_'] if name == 'nx'
                      else ['GDT/TSS initialized', POLICY])
        if any(any(token in line for token in forbidden) for line in lines):
            raise ValueError('unsupported CPU continued or faulted instead of rejection')
        return
    smep, smap = MIXED[case[6:]]
    required = [POLICY, f'CPU_PROTECTIONS_READY nx=1 wp=1 smep={smep} smap={smap}',
                'KERNEL_STACK_GUARDS_READY stacks=7 guards=14 bytes=4096',
                'NORMAL_SHELL_READY', 'GENOS_READY']
    # Normal shell becomes ready after GENOS_READY; require boot milestones in
    # order and the later operational shell marker without inventing its order.
    for marker in required:
        if lines.count(marker) != 1:
            raise ValueError(f'missing or duplicate mixed-feature readiness: {marker}')
    positions = [lines.index(marker) for marker in required[:3]]
    if positions != sorted(positions) or any('_FAILED' in line or 'EXCEPTION_FRAME' in line or 'KERNEL PANIC' in line for line in lines):
        raise ValueError('mixed feature configuration did not boot cleanly')


def boot(root: Path, evidence: Path, case: str, timeout: int,
         feature_profile: str | None = None) -> None:
    serial = evidence / 'serial.log'
    profile = load_profile(root)
    args = qemu_args(root=root)
    args[args.index('-cpu') + 1] = cpu_variant(case, profile, feature_profile)
    args += ['-drive', f'if=pflash,format=raw,readonly=on,file={firmware_path()}',
             '-drive', profile['boot_drive'] + ',file=build/genos.img', '-net', 'none',
             '-display', 'none', '-monitor', 'none', '-serial', f'file:{serial}', '-no-reboot']
    (evidence / 'qemu-command.json').write_text(json.dumps(args, indent=2) + '\n')
    marker = ('CPU_PROTECTIONS_UNSUPPORTED required=nx' if case == 'missing-nx' else
              'CPU_XSTATE_UNSUPPORTED' if case.startswith(('missing-', 'sample-')) else
              'USERMODE_READY' if case.startswith('isa-') else 'NORMAL_SHELL_READY')
    with (evidence / 'qemu.log').open('w') as output:
        process = subprocess.Popen(args, cwd=root, stdout=output, stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + timeout
            while time.monotonic() < deadline:
                log = serial.read_text(errors='replace') if serial.exists() else ''
                if process.poll() is not None:
                    raise RuntimeError(f'QEMU exited/reset unexpectedly: {process.returncode}')
                if marker in log:
                    time.sleep(.5)
                    if process.poll() is not None:
                        raise RuntimeError('QEMU exited/reset after apparent CPU result')
                    validate_log(serial.read_text(errors='replace'), case)
                    return
                time.sleep(.05)
            raise TimeoutError(f'no CPU result within {timeout}s')
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument('--case', choices=CASES)
    selection.add_argument('--lane', choices=LANES, default='all',
                           help='kernel: 21 admission/ISA/reset checks; firmware-limit: 2 real unsupported CPUs; all: collect all 23')
    parser.add_argument('--feature-profile', choices=[*MIXED, 'all'],
                        help='only with --case missing-nx: qualify exclusion in the selected SMEP/SMAP variants')
    parser.add_argument('--timeout', type=int, default=120)
    options = parser.parse_args()
    if sys.version_info < (3, 12) or options.timeout <= 0:
        parser.error('Python >=3.12 and positive timeout required')
    if options.feature_profile is not None and options.case != 'missing-nx':
        parser.error('--feature-profile requires --case missing-nx')
    source = Path(__file__).resolve().parents[1]
    commit = require_clean_source(source)
    archive = subprocess.run(['git', 'archive', '--format=tar', commit], cwd=source,
                             stdout=subprocess.PIPE, check=True, timeout=30).stdout
    run = source / 'build/cpu-feature-evidence' / str(time.time_ns())
    failed = []
    profiles = list(MIXED) if options.feature_profile == 'all' else [options.feature_profile]
    cases = [options.case] if options.case else LANES[options.lane]
    for case, feature_profile in ((case, profile) for case in cases for profile in profiles):
        identity = case + ('-' + feature_profile if feature_profile is not None else '')
        evidence = run / identity
        evidence.mkdir(parents=True, exist_ok=False)
        manifest = {'case': case, 'status': 'incomplete', 'commit': commit, 'source_clean': True,
                    'cpu_variant': cpu_variant(case, load_profile(source), feature_profile),
                    'scope': ('inherited FS/GS base and debug state fixture' if case == 'aux-inherited'
                              else 'injected CPUID sample after actual hardware query' if case.startswith('sample-')
                              else 'explicit CPU feature variant')}
        if feature_profile is not None:
            manifest.update(feature_profile=feature_profile, nx_required=True,
                            access_probes='excluded-before-page-protection-and-user-execution')
        try:
            manifest.update(environment(Path(firmware_path()), source))
            if feature_profile is not None:
                manifest.update(cpu_model=manifest['cpu_variant'],
                                execution_profile=f'{manifest["reference_profile"]}-missing-nx-{feature_profile}',
                                reference_environment_match=False)
                manifest['reference_mismatches'] = [*manifest['reference_mismatches'], 'cpu_variant']
            with tempfile.TemporaryDirectory(prefix='genos-cpu-feature-') as temporary:
                root = Path(temporary) / 'source'
                root.mkdir()
                with tarfile.open(fileobj=io.BytesIO(archive), mode='r:') as source_archive:
                    source_archive.extractall(root, filter='data')
                fixture = patch_fixture(root, case)
                (evidence / 'fixture.patch').write_text(fixture)
                manifest['fixture_sha256'] = hashlib.sha256(fixture.encode()).hexdigest()
                with (evidence / 'build.log').open('w') as output:
                    subprocess.run(['cargo', 'xtask', 'build-test' if case.startswith('isa-') else 'build'], cwd=root, stdout=output,
                                   stderr=subprocess.STDOUT, check=True, timeout=600)
                manifest['image_sha256'] = hashlib.sha256((root / 'build/genos.img').read_bytes()).hexdigest()
                if feature_profile is None:
                    boot(root, evidence, case, options.timeout)
                else:
                    boot(root, evidence, case, options.timeout, feature_profile)
                manifest['status'] = 'passed'
        except Exception as error:
            manifest.update(status='failed', failure=f'{type(error).__name__}: {error}')
            failed.append(identity)
        finally:
            serial = evidence / 'serial.log'
            if serial.exists():
                manifest['serial_sha256'] = hashlib.sha256(serial.read_bytes()).hexdigest()
            (evidence / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
        if manifest['status'] == 'passed':
            print(f'CPU_FEATURE_PROBE_OK case={identity} evidence={evidence}', flush=True)
        else:
            print(f'CPU_FEATURE_PROBE_FAILED case={identity} evidence={evidence} failure={manifest["failure"]}',
                  file=sys.stderr, flush=True)
    if failed:
        print('CPU_FEATURE_CAMPAIGN_FAILED cases=' + ','.join(failed), file=sys.stderr, flush=True)
        raise SystemExit(1)


if __name__ == '__main__':
    main()
