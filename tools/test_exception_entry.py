#!/usr/bin/env python3
"""Run real CPU exception probes in a disposable, auditable source fixture.

The fixture changes only the deliberate probe instruction and its expected
result. Production exception dispatch and process cleanup are never patched.
Run from a full checkout with the repository's normal build dependencies.
"""
from __future__ import annotations

import argparse
from copy import deepcopy
import difflib
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import tarfile
import time

import cpu_backend
from reference_vm import environment, load_profile, qemu_args

VECTORS = {"de": 0, "ud": 6, "gp": 13, "pf": 14, "mf": 16, "xm": 19}
FEATURE_PROFILES = {"base": (0, 0), "smep": (1, 0), "smap": (0, 1), "both": (1, 1)}
USER_PROTECTIONS = {"nx-data", "nx-stack", "nx-heap", "heap-unmapped", "user-text-write", "user-guard"}
PROTECTIONS = USER_PROTECTIONS | {"wp", "kernel-text", "smep", "smap", "failed-protect"}
ALIAS_PROTECTIONS = {"alias-rx", "alias-ro", "direct-nx"}
STACK_NAMES = ("boot", "irq", "privilege", "double-fault", "nmi", "machine-check", "debug")
MAPPING_PROTECTIONS = {f"guard-{name}-{side}" for name in STACK_NAMES for side in ("lower", "upper")}
MAPPING_PROTECTIONS |= {f"stack-{name}-nx" for name in STACK_NAMES}
MAPPING_PROTECTIONS |= {"idt-nx", "rodata-write", "rodata-nx", "data-nx", "bss-nx", "bootinfo-nx",
                        "initrd-nx", "loader-nx", "acpi-nx", "reserved-nx", "apic-nx", "huge-nx"}
SHARED_ACCESS = "shared-access"
SHARED_PROOF = "CPU_SHARED_ACCESS_READY readonly=true authority=denied exhausted=denied quota=denied allocation_points=3 revoked=true cpu=remapped reclaimed=true"
PROTECTIONS |= ALIAS_PROTECTIONS | MAPPING_PROTECTIONS | {SHARED_ACCESS}
VECTORS.update({fault: 14 for fault in PROTECTIONS})
FRAME = re.compile(
    r"^EXCEPTION_FRAME vector=(\d+) cpl=(\d+)"
    r" error=0x([0-9a-fA-F]+) rip=0x([0-9a-fA-F]+)"
    r" cs=0x([0-9a-fA-F]+) rflags=0x([0-9a-fA-F]+)"
    r" rsp=0x([0-9a-fA-F]+) ss=0x([0-9a-fA-F]+)"
    r" cr2=0x([0-9a-fA-F]+)$", re.MULTILINE,
)
GUARD_WRITE = "core::arch::asm!(\"mov qword ptr [{address}], {value}\", address = in(reg) runtime::STACK_GUARD, value = in(reg) token, options(nostack, preserves_flags));"
USER_READY = ("USER_RECLAIM_OK", "USER_PREEMPT_OK", "USER_FAULT_ISOLATED",
              "USER_ISOLATION_OK", "USERMODE_READY")


def replace_once(text: str, old: str, new: str) -> str:
    if text.count(old) != 1:
        raise ValueError(f"fixture anchor must occur exactly once: {old!r}")
    return text.replace(old, new, 1)


def instruction(fault: str, mode: str) -> str:
    if fault == SHARED_ACCESS:
        return ('assert!(paging::run_shared_mapping_probe()); '
                f'serial::println("{SHARED_PROOF}");')
    if fault in MAPPING_PROTECTIONS:
        return mapping_instruction(fault)
    if fault in ALIAS_PROTECTIONS:
        access = ('core::arch::asm!("call {target}", target = in(reg) frame.address(), clobber_abi("C"));'
                  if fault == "direct-nx" else 'core::ptr::write_volatile(frame.address() as *mut u8, 0);')
        return ('let space = paging::create_user_address_space().expect("probe root"); '
                'let other = paging::create_user_address_space().expect("foreign root"); '
                'let frame = paging::allocate_zeroed_frame(space).expect("probe frame"); '
                'core::ptr::write_bytes(frame.address() as *mut u8, 0xc3, 4096); '
                'assert_eq!(core::ptr::read_volatile(frame.address() as *const u8), 0xc3); '
                'let before = memory::allocated_frames(); '
                'assert_eq!(paging::map_user_page(space, paging::USER_CODE, frame, true, true), Err(paging::PagingError::InvalidAddress)); '
                'assert_eq!(paging::map_user_page(other, paging::USER_CODE, frame, true, false), Err(paging::PagingError::InvalidAddress)); '
                'assert_eq!(memory::allocated_frames(), before); '
                'assert_eq!(core::ptr::read_volatile(frame.address() as *const u8), 0xc3); '
                'paging::destroy_user_address_space(other).expect("foreign root cleanup"); '
                'serial::println("CPU_ALIAS_DENIALS_READY wx=true foreign=true unchanged=true"); '
                f'paging::map_user_page(space, paging::USER_CODE, frame, {str(fault == "direct-nx").lower()}, {str(fault == "alias-rx").lower()}).expect("probe map"); '
                + target_marker('frame.address()') + access)
    if fault in {"nx-heap", "heap-unmapped"}:
        prepare = ('let heap = runtime::heap_map(1); if heap != 0x400000010000 { return 253; } '
                   'core::ptr::write_volatile(heap as *mut u8, 0xc3); '
                   'if core::ptr::read_volatile(heap as *const u8) != 0xc3 { return 253; } ')
        if fault == "heap-unmapped":
            return prepare + ('if runtime::heap_unmap(heap, 1) != 0 { return 253; } '
                              'if runtime::heap_map(1) != heap { return 253; } '
                              'if core::ptr::read_volatile(heap as *const u8) != 0 { return 253; } '
                              'core::ptr::write_volatile(heap as *mut u8, 0x5a); '
                              'if core::ptr::read_volatile(heap as *const u8) != 0x5a { return 253; } '
                              'if runtime::heap_unmap(heap, 1) != 0 { return 253; } '
                              'core::ptr::write_volatile(heap as *mut u8, 0x5a);')
        return prepare + 'core::arch::asm!("call {target}", target = in(reg) heap, clobber_abi("C"));'
    if fault == "user-text-write":
        return 'core::ptr::write_volatile(0x400000001000 as *mut u8, 0);'
    if fault == "user-guard":
        return GUARD_WRITE
    if fault == "failed-protect":
        return ('let target = arch::init as *const () as u64; '
                'let before = memory::allocated_frames(); '
                'assert_eq!(paging::protect_kernel_page(target & !4095, true, true), Err(paging::PagingError::InvalidAddress)); '
                'assert_eq!(paging::protect_kernel_page(target & !4095, true, false), Err(paging::PagingError::InvalidAddress)); '
                'assert_eq!(memory::allocated_frames(), before); '
                'serial::println("CPU_PROTECTION_CHANGE_DENIED unchanged=true"); '
                + target_marker('target') + 'core::ptr::write_volatile(target as *mut u8, 0);')
    if fault == "nx-data":
        return 'core::arch::asm!("call {target}", target = in(reg) core::ptr::addr_of!(PROCESS_DATA), clobber_abi("C"));'
    if fault == "nx-stack":
        return 'core::arch::asm!("call {target}", target = in(reg) (runtime::STACK_GUARD + 0x1000), clobber_abi("C"));'
    if fault == "wp":
        return (target_marker('arch::idt_address()') + 'core::ptr::write_volatile(arch::idt_address() as *mut u64, 0);')
    if fault == "kernel-text":
        return (target_marker('arch::init as *const () as u64') + 'core::ptr::write_volatile(arch::init as *const () as *mut u8, 0);')
    if fault in {"smep", "smap"}:
        access = ('core::arch::asm!("call {target}", target = in(reg) paging::USER_CODE, clobber_abi("C"));'
                  if fault == "smep" else
                  'core::arch::asm!("mov rax, [{target}]", target = in(reg) paging::USER_CODE, out("rax") _, options(nostack));')
        return ('let space = paging::create_user_address_space().expect("probe root"); '
                'let frame = paging::allocate_zeroed_frame(space).expect("probe frame"); '
                'core::ptr::write_bytes(frame.address() as *mut u8, 0xc3, 4096); '
                'paging::map_user_page(space, paging::USER_CODE, frame, false, true).expect("probe map"); '
                'paging::activate(space); ' + target_marker('paging::USER_CODE') + access)
    if fault == "de":
        return ('core::arch::asm!("xor eax, eax", "xor edx, edx", "div rax", '
                'out("rax") _, out("rdx") _, options(nostack));')
    if fault == "ud":
        # Do not mark noreturn: the probe's failure sentinel must remain compiled.
        return 'core::arch::asm!("ud2", options(nostack));'
    if fault == "gp":
        if mode == "user":
            return 'core::arch::asm!("cli", options(nostack));'
        return ('core::arch::asm!("mov ax, 0x38", "mov ds, ax", '
                'out("rax") _, options(nostack));')
    if fault == "mf":
        return ('let control = 0x037eu16; '
                'core::arch::asm!("fninit", "fldcw [{control}]", "fldz", "fldz", '
                '"fdivp st(1), st(0)", "fwait", control = in(reg) &control, options(nostack));')
    if fault == "xm":
        return ('let control = 0x1f00u32; '
                'core::arch::asm!("ldmxcsr [{control}]", "xorps xmm0, xmm0", '
                '"divss xmm0, xmm0", control = in(reg) &control, options(nostack));')
    if mode == "user":
        return GUARD_WRITE
    return ('core::arch::asm!("mov rax, 0x00007ffffffff000", "mov [rax], rax", '
            'out("rax") _, options(nostack));')


def mapping_instruction(fault: str) -> str:
    """Select a production mapping; never manufacture the permission being tested."""
    setup = ""
    if fault.startswith("guard-"):
        name, side = fault[6:].rsplit("-", 1)
        index = STACK_NAMES.index(name)
        expression = "region.lower_guard" if side == "lower" else "region.top"
        setup = f"let region = arch::stack_regions()[{index}].1; let target = {expression}; "
        bounds = "(target, target + 4096)"
    elif fault.startswith("stack-"):
        index = STACK_NAMES.index(fault[6:-3])
        setup = f"let region = arch::stack_regions()[{index}].1; let target = region.usable_start; "
        bounds = "(region.usable_start, region.top)"
    elif fault in {"rodata-write", "rodata-nx"}:
        setup = ('unsafe extern "C" { static __kernel_rodata_start: u8; static __kernel_rodata_end: u8; } '
                 'let target = core::ptr::addr_of!(__kernel_rodata_start) as u64; ')
        bounds = "(target, core::ptr::addr_of!(__kernel_rodata_end) as u64)"
    elif fault in {"data-nx", "bss-nx"}:
        # Separate initialized and zero-initialized mutable objects exercise the
        # linker's data and BSS families without touching a live kernel object.
        initial = "0xc3" if fault == "data-nx" else "0"
        setup = (f"static mut CPU_MAPPING_BYTE: u8 = {initial}; "
                 'let target = core::ptr::addr_of_mut!(CPU_MAPPING_BYTE) as u64; '
                 'core::ptr::write_volatile(target as *mut u8, 0xc3); '
                 'assert_eq!(core::ptr::read_volatile(target as *const u8), 0xc3); ')
        bounds = "(target, target + 1)"
    elif fault == "idt-nx":
        setup = "let target = arch::idt_address(); "
        bounds = "(target, target + 4096)"
    elif fault == "bootinfo-nx":
        setup = "let target = core::ptr::from_ref(boot_info) as u64; "
        bounds = "(target, target + core::mem::size_of::<BootInfo>() as u64)"
    elif fault == "initrd-nx":
        setup = "let target = boot_info.initrd.base; "
        bounds = "(target, target + boot_info.initrd.size)"
    elif fault in {"loader-nx", "acpi-nx", "reserved-nx"}:
        kind = {"loader-nx": "Bootloader", "acpi-nx": "Acpi", "reserved-nx": "Reserved"}[fault]
        setup = ('let regions = genos_abi::boot_memory::validate_map(&boot_info.memory_map).expect("probe map"); '
                 f'let region = regions.iter().find(|r| r.kind == genos_abi::MemoryRegionKind::{kind} '
                 '&& r.start >= 4096 && r.size >= 4096 '
                 + ('&& (r.start < kernel_start || r.start >= kernel_end) '
                    '&& cpu_probe_leaf(r.start).is_some_and(|(_, flags)| flags & (1u64 << 63 | 4) == 1u64 << 63)' if fault == "loader-nx" else
                    '&& cpu_probe_leaf(r.start).is_some()')
                 + ').expect("mapped family"); '
                 'let target = region.start; ')
        bounds = "(region.start, region.start + region.size)"
    elif fault == "apic-nx":
        setup = "let target = 0xfee00000u64; "
        bounds = "(target, target + 4096)"
    elif fault == "huge-nx":
        setup = 'let target = cpu_probe_huge(paging::active_root(), 4, 0).expect("inherited huge leaf"); '
        bounds = "(target, target + cpu_probe_leaf(target).unwrap().0)"
    else:
        raise ValueError("unknown mapping family")
    access = ('core::ptr::write_volatile(target as *mut u8, 0);' if fault.startswith("guard-") or fault == "rodata-write"
              else 'core::arch::asm!("call {target}", target = in(reg) target, clobber_abi("C"));')
    return setup + f'cpu_probe_region("{fault}", target, {bounds}); ' + target_marker("target") + access


MAPPING_HELPERS = r'''// Fixture-only inspection observes the production tree without changing it.
unsafe fn cpu_probe_leaf(address: u64) -> Option<(u64, u64)> {
    let mut table = paging::active_root();
    let mut writable = true;
    let mut user = true;
    let mut nx = false;
    for (level, shift) in [(4, 39), (3, 30), (2, 21), (1, 12)] {
        let entry = core::ptr::read_volatile((table as *const u64).add(((address >> shift) & 511) as usize));
        if entry & 1 == 0 { return None; }
        writable &= entry & 2 != 0;
        user &= entry & 4 != 0;
        nx |= entry & (1 << 63) != 0;
        if level == 1 || entry & 128 != 0 {
            assert!(level <= 3);
            let bytes = 1u64 << shift;
            assert_eq!((entry & 0x000ffffffffff000 & !(bytes - 1)) | (address & (bytes - 1)), address);
            return Some((bytes, 1 | if writable { 2 } else { 0 } | if user { 4 } else { 0 } | if nx { 1 << 63 } else { 0 }));
        }
        table = entry & 0x000ffffffffff000;
    }
    None
}
unsafe fn cpu_probe_huge(table: u64, level: u32, base: u64) -> Option<u64> {
    for slot in 0..512 {
        let entry = core::ptr::read_volatile((table as *const u64).add(slot));
        if entry & 1 == 0 { continue; }
        let address = base | ((slot as u64) << (12 + 9 * (level - 1)));
        if (level == 2 || level == 3) && entry & 128 != 0 && address != 0 {
            if cpu_probe_leaf(address).is_some_and(|(_, flags)| flags & (1 << 63 | 4) == 1 << 63) { return Some(address); }
        } else if level > 1 && entry & 128 == 0 {
            if let Some(found) = cpu_probe_huge(entry & 0x000ffffffffff000, level - 1, address) { return Some(found); }
        }
    }
    None
}
unsafe fn cpu_probe_region(family: &str, target: u64, bounds: (u64, u64)) {
    assert!(bounds.0 <= target && target < bounds.1);
    let (bytes, flags) = cpu_probe_leaf(target).unwrap_or((0, 0));
    let mut table = paging::active_root();
    for (level, shift) in [(4, 39), (3, 30), (2, 21), (1, 12)] {
        let slot = (target >> shift) & 511;
        let entry = core::ptr::read_volatile((table as *const u64).add(slot as usize));
        serial::print("CPU_MAPPING_WALK");
        for (label, value) in [(" level=0x", level), (" table=0x", table), (" slot=0x", slot), (" entry=0x", entry)] {
            serial::print(label); serial::print_hex(value);
        }
        serial::println("");
        if entry & 1 == 0 || level == 1 || entry & 128 != 0 { break; }
        table = entry & 0x000ffffffffff000;
    }
    serial::print("CPU_MAPPING_REGION family="); serial::print(family);
    for (label, value) in [(" start=0x", bounds.0), (" end=0x", bounds.1), (" page_bytes=0x", bytes), (" flags=0x", flags)] {
        serial::print(label); serial::print_hex(value);
    }
    serial::println("");
}
'''

def target_marker(expression: str) -> str:
    return ('serial::print("CPU_PROTECTION_PROBE_TARGET address=0x"); '
            f'serial::print_hex({expression}); serial::println(""); ')


def patch_fixture(root: Path, mode: str, fault: str) -> str:
    vector = VECTORS[fault]
    # Keep this fixture scoped to exactly one deliberate exception. The aggregate
    # validation suite independently requires the XSTATE stress probe, whose
    # two later faults would otherwise race this harness's settling interval.
    changes: dict[str, list[tuple[str, str]]] = {
        "kernel/src/userspace.rs": [("if !xstate_probe::run() {", "if false /* isolated exception fixture */ {")]
    }
    if mode == "user" and fault != "pf":
        changes["userspace/init/src/main.rs"] = [(GUARD_WRITE, instruction(fault, mode))]
        changes["kernel/src/userspace.rs"] += [
            ("const FAULT_EXIT_CODE: u8 = 128 + 14;", f"const FAULT_EXIT_CODE: u8 = 128 + {vector};"),
            ("faulting.fault_vector == 14", f"faulting.fault_vector == {vector}"),
            ("faulting.fault_error == 0x6", f"faulting.fault_error == {0x15 if fault.startswith('nx-') else 6 if fault in {'heap-unmapped', 'user-guard'} else 7 if fault == 'user-text-write' else 0}"),
            ("faulting.fault_address == paging::USER_STACK_GUARD",
             "faulting.fault_address == " + ({"nx-data": "paging::USER_DATA", "nx-stack": "paging::USER_STACK_BOTTOM", "nx-heap": "kernel::user_heap::BASE", "heap-unmapped": "kernel::user_heap::BASE", "user-text-write": "paging::USER_CODE", "user-guard": "paging::USER_STACK_GUARD"}.get(fault, "0"))),
        ]
    if mode == "user" and fault in {"nx-heap", "heap-unmapped"}:
        # The faulting process has the minimal launch profile, which denies heap
        # calls. Grant it the profile its two healthy peers already use.
        changes["kernel/src/userspace.rs"].append((
            "let faulting = require_process(build_process(1, TOKEN_FAULT, elf_bytes));",
            "let mut faulting = require_process(build_process(1, TOKEN_FAULT, elf_bytes));\n"
            "    faulting.profile = kernel::sandbox::Profile::Output;"))
        # Heap syscalls resume through the real coordinator. Keep healthy peers
        # spinning for eight actual timer preemptions so the original strict
        # fault-first/zero-yield/16-preemption/48-switch checks remain unchanged.
        # The additional syscall sequence uses size optimization, as the shell
        # already does. Preserve init's one-page linker budget and layout.
        changes["Cargo.toml"] = [("[profile.userspace.package.genos-shell]",
                                  '[profile.userspace.package.genos-init]\nopt-level = "z"\n\n'
                                  "[profile.userspace.package.genos-shell]")]
        changes["userspace/init/src/main.rs"].append((
            "while unsafe { read_volatile(addr_of!(PROCESS_DATA.header.preemptions)) } == 0 {",
            "while unsafe { read_volatile(addr_of!(PROCESS_DATA.header.preemptions)) } < "
            "if matches!(token >> TOKEN_MODE_SHIFT, 1 | 2) { 8 } else { 1 } {"))
    if mode == "kernel":
        anchor = '    // The modern VirtIO network path uses MSI-X for normal RX/TX completion.' if fault in PROTECTIONS else "    interrupts::init();"
        probe = ((anchor + '\n' if fault not in PROTECTIONS else '') +
                 '    serial::println("KERNEL_EXCEPTION_PROBE_ARMED");\n'
                 '    // SAFETY: isolated validation fixture deliberately faults the CPU.\n'
                 f'    unsafe {{ {instruction(fault, mode)} }}\n' +
                 ('    serial::println("CPU_SHARED_ACCESS_COMPLETE");\n' if fault == SHARED_ACCESS else
                  '    serial::println("KERNEL_EXCEPTION_PROBE_RETURNED");\n') +
                 '    arch::halt_loop();\n' + (anchor if fault in PROTECTIONS else ''))
        changes["kernel/src/main.rs"] = [(anchor, probe)]
    patches = []
    for relative, replacements in changes.items():
        path = root / relative
        before = path.read_text()
        after = before
        for old, new in replacements:
            after = replace_once(after, old, new)
        if relative == "kernel/src/main.rs" and fault in MAPPING_PROTECTIONS:
            after += "\n" + MAPPING_HELPERS
        path.write_text(after)
        patches.extend(difflib.unified_diff(before.splitlines(True), after.splitlines(True),
                                           fromfile=f"a/{relative}", tofile=f"b/{relative}"))
    return "".join(patches)


def cpu_variant(feature_profile: str) -> str:
    smep, smap = FEATURE_PROFILES[feature_profile]
    return f'qemu64-v1,smep={"on" if smep else "off"},smap={"on" if smap else "off"}'


def apply_cpu_variant(manifest: dict, feature_profile: str) -> None:
    actual_cpu = cpu_variant(feature_profile)
    if actual_cpu != manifest["cpu_model"]:
        manifest["reference_mismatches"].append("cpu_variant")
        manifest["reference_environment_match"] = False
        manifest["execution_profile"] = f"{manifest['reference_profile']}-protection-{feature_profile}"
    manifest["cpu_model"] = actual_cpu


def protection_cases(feature_profile: str) -> list[tuple[str, str]]:
    smep, smap = FEATURE_PROFILES[feature_profile]
    return [("user" if fault in USER_PROTECTIONS else "kernel", fault)
            for fault in sorted(PROTECTIONS)
            if (fault != "smep" or smep) and (fault != "smap" or smap)]


def validate_log(log: str, mode: str, fault: str, feature_profile: str = "both") -> None:
    log = log.replace("\r", "")
    if fault == SHARED_ACCESS:
        validate_shared_log(log, mode, feature_profile)
        return
    frames = FRAME.findall(log)
    if len(frames) != 1:
        raise ValueError(f"expected exactly one complete exception frame, found {len(frames)}")
    vector, cpl = map(int, frames[0][:2])
    error, rip, cs, flags, rsp, ss, cr2 = (int(value, 16) for value in frames[0][2:])
    expected_cpl = 3 if mode == "user" else 0
    if (vector, cpl) != (VECTORS[fault], expected_cpl):
        raise ValueError(f"wrong fault identity: vector={vector}, cpl={cpl}")
    if cs & 3 != expected_cpl or ss & 3 != expected_cpl or not rip or not rsp or not flags & 2:
        raise ValueError("invalid saved privilege, instruction, stack or reserved flags bit")
    expected_error = (2 if fault.startswith("guard-") else 3 if fault == "rodata-write" else 0x11) if fault in MAPPING_PROTECTIONS else {"de": 0, "ud": 0, "gp": 0 if mode == "user" else 0x38,
                      "pf": 6 if mode == "user" else 2, "nx-data": 0x15, "nx-stack": 0x15,
                      "wp": 3, "kernel-text": 3, "smep": 0x11, "smap": 1,
                      "alias-rx": 3, "alias-ro": 3, "direct-nx": 0x11,
                      "nx-heap": 0x15, "heap-unmapped": 6, "user-text-write": 7, "user-guard": 6, "failed-protect": 3,
                      "mf": 0, "xm": 0}[fault]
    if error != expected_error or (VECTORS[fault] != 14 and cr2 != 0):
        raise ValueError("wrong normalized error code or fault address policy")
    if VECTORS[fault] == 14 and cr2 == 0:
        raise ValueError("page fault did not retain its nonzero fault address")
    lines = log.splitlines()
    entry = "EXCEPTION_ENTRY_READY vectors=256 fatal_ist=dedicated"
    frame_line = FRAME.search(log).group(0)
    if lines.count(entry) != 1 or lines.index(entry) >= lines.index(frame_line):
        raise ValueError("normalized entry must be installed exactly once before the fault")
    if fault in PROTECTIONS:
        if (mode, fault) not in protection_cases(feature_profile):
            raise ValueError("protection probe requires a feature disabled in this profile")
        smep, smap = FEATURE_PROFILES[feature_profile]
        for marker in (f"CPU_PROTECTIONS_READY nx=1 wp=1 smep={smep} smap={smap}", "IDT_READONLY_READY"):
            if lines.count(marker) != 1 or lines.index(marker) >= lines.index(frame_line):
                raise ValueError("CPU protections must be enabled exactly once before the fault")
        for marker in (["CPU_ALIAS_DENIALS_READY wx=true foreign=true unchanged=true"] if fault in ALIAS_PROTECTIONS else
                       ["CPU_PROTECTION_CHANGE_DENIED unchanged=true"] if fault == "failed-protect" else []):
            if lines.count(marker) != 1 or lines.index(marker) >= lines.index(frame_line):
                raise ValueError("missing, duplicated or late failed protection proof")
        if fault in ALIAS_PROTECTIONS:
            marker = "PHYSICAL_ALIAS_POLICY_READY identity=only user_alias=sealed direct=nx"
            if lines.count(marker) != 1 or lines.index(marker) >= lines.index(frame_line):
                raise ValueError("physical alias policy must precede the fault")
        if mode == "user":
            expected_address = {"nx-data": 0x400000002000, "nx-stack": 0x40000000c000, "nx-heap": 0x400000010000, "heap-unmapped": 0x400000010000, "user-text-write": 0x400000001000, "user-guard": 0x40000000b000}[fault]
        else:
            targets = re.findall(r"^CPU_PROTECTION_PROBE_TARGET address=0x([0-9a-fA-F]+)$", log, re.MULTILINE)
            if len(targets) != 1:
                raise ValueError("missing or duplicate intended protection fault address")
            target_line = "CPU_PROTECTION_PROBE_TARGET address=0x" + targets[0]
            denial = ("CPU_ALIAS_DENIALS_READY wx=true foreign=true unchanged=true" if fault in ALIAS_PROTECTIONS else
                      "CPU_PROTECTION_CHANGE_DENIED unchanged=true" if fault == "failed-protect" else None)
            if denial and lines.index(denial) >= lines.index(target_line):
                raise ValueError("failed protection proof must precede the intended fault target")
            if lines.index(target_line) >= lines.index(frame_line):
                raise ValueError("intended fault target was announced after the fault")
            expected_address = int(targets[0], 16)
            if fault in {"smep", "smap"} and expected_address != 0x400000001000:
                raise ValueError("protection probe did not target its user mapping")
        if cr2 != expected_address:
            raise ValueError("protection fault came from a different address")
        if fault in MAPPING_PROTECTIONS:
            pattern = (r"^CPU_MAPPING_REGION family=([a-z-]+) start=0x([0-9a-f]+)"
                       r" end=0x([0-9a-f]+) page_bytes=0x([0-9a-f]+) flags=0x([0-9a-f]+)$")
            records = re.findall(pattern, log, re.MULTILINE)
            if len(records) != 1 or sum("CPU_MAPPING_REGION" in line for line in lines) != 1:
                raise ValueError("missing, malformed or duplicate mapping provenance")
            family, *values = records[0]
            start, end, page_bytes, flags = (int(value, 16) for value in values)
            guard = fault.startswith("guard-")
            if (family != fault or not 0 < start <= cr2 < end or end > 1 << 47
                    or page_bytes not in ({0} if guard else {4096, 1 << 21, 1 << 30})
                    or flags not in ({0} if guard else {1 << 63 | 1} if fault.startswith("rodata-") or fault == "idt-nx"
                                     else {1 << 63 | 1, 1 << 63 | 3} if fault in {"loader-nx", "acpi-nx", "reserved-nx", "apic-nx", "huge-nx", "bootinfo-nx", "initrd-nx"}
                                     else {1 << 63 | 3})
                    or (fault == "huge-nx" and (page_bytes == 4096 or start & (page_bytes - 1) or end != start + page_bytes))
                    or (fault == "apic-nx" and (start, end) != (0xfee00000, 0xfee01000))):
                raise ValueError("wrong mapping family, extent, topology or effective permissions")
            record = re.search(pattern, log, re.MULTILINE).group(0)
            seal = "PHYSICAL_ALIAS_POLICY_READY identity=only user_alias=sealed direct=nx"
            if (lines.count(seal) != 1 or not lines.index(seal) < lines.index(record) < lines.index(target_line)
                    or (guard and (start & 4095 or end != start + 4096))):
                raise ValueError("mapping provenance must follow sealing and precede access")
            validate_mapping_walk(log, cr2, page_bytes, flags, lines.index(seal), lines.index(record))
    if mode == "user":
        terminated = (f"USER_FAULT_TERMINATED pid=1 vector={vector} error=0x{error:x}"
                      f" rip=0x{rip:x} cr2=0x{cr2:x}")
        required = (frame_line, terminated, *USER_READY)
        if (any(lines.count(marker) != 1 for marker in required)
                or "EXCEPTION_FATAL_HALT" in lines
                or sum(line.startswith("USER_FAULT_TERMINATED ") for line in lines) != 1):
            raise ValueError("exact fault identity, isolation or reclamation proof missing or duplicated")
        if [lines.index(marker) for marker in required] != sorted(lines.index(marker) for marker in required):
            raise ValueError("fault termination and cleanup evidence is out of order")
    else:
        required = ("KERNEL_EXCEPTION_PROBE_ARMED", frame_line, "EXCEPTION_FATAL_HALT")
        if (any(lines.count(marker) != 1 for marker in required)
                or "KERNEL_EXCEPTION_PROBE_RETURNED" in lines or "GENOS_READY" in lines):
            raise ValueError("kernel exception returned, continued boot, or failed to halt explicitly")
        if [lines.index(marker) for marker in required] != sorted(lines.index(marker) for marker in required):
            raise ValueError("kernel fault occurred before arming or after claimed halt")


def validate_shared_log(log: str, mode: str, feature_profile: str) -> None:
    if mode != "kernel":
        raise ValueError("shared lifecycle requires kernel fixture")
    lines = log.splitlines()
    smep, smap = FEATURE_PROFILES[feature_profile]
    required = [f"CPU_PROTECTIONS_READY nx=1 wp=1 smep={smep} smap={smap}",
                "KERNEL_STACK_GUARDS_READY stacks=7 guards=14 bytes=4096",
                "EXCEPTION_ENTRY_READY vectors=256 fatal_ist=dedicated", "IDT_READONLY_READY",
                "PHYSICAL_ALIAS_POLICY_READY identity=only user_alias=sealed direct=nx",
                "KERNEL_EXCEPTION_PROBE_ARMED", SHARED_PROOF, "CPU_SHARED_ACCESS_COMPLETE"]
    if any(lines.count(marker) != 1 for marker in required):
        raise ValueError("missing, forged or duplicate shared lifecycle proof")
    positions = [lines.index(marker) for marker in required]
    if positions != sorted(positions) or lines[positions[-1] + 1:]:
        raise ValueError("shared cleanup proof out of order or fixture resumed")
    if any(token in line for token in ("EXCEPTION_FRAME", "EXCEPTION_TERMINAL", "EXCEPTION_FATAL_HALT",
                                       "KERNEL PANIC", "_FAILED", "GENOS_READY", "KERNEL_EXCEPTION_PROBE_RETURNED")
           for line in lines):
        raise ValueError("shared lifecycle faulted or continued boot")


def validate_mapping_walk(log: str, target: int, page_bytes: int, flags: int,
                          sealed_at: int, region_at: int) -> None:
    """Reconstruct effective permissions and identity from retained raw entries."""
    pattern = (r"^CPU_MAPPING_WALK level=0x([0-9a-f]+) table=0x([0-9a-f]+)"
               r" slot=0x([0-9a-f]+) entry=0x([0-9a-f]+)$")
    lines = log.splitlines()
    matches = list(re.finditer(pattern, log, re.MULTILINE))
    roots = re.findall(r"^PAGING_READY root=0x([0-9a-f]+) tables=([0-9]+)$", log, re.MULTILINE)
    if (len(roots) != 1 or not matches or len(matches) > 4
            or sum("CPU_MAPPING_WALK" in line for line in lines) != len(matches)):
        raise ValueError("missing, malformed or duplicate mapping walk/root")
    table = int(roots[0][0], 16)
    address_mask = 0x000ffffffffff000
    writable, user, nx = True, True, False
    positions = [lines.index(match.group(0)) for match in matches]
    if positions != sorted(set(positions)) or not sealed_at < positions[0] <= positions[-1] < region_at:
        raise ValueError("unordered mapping walk")
    for index, match in enumerate(matches):
        level, observed_table, slot, entry = (int(value, 16) for value in match.groups())
        if (level != 4 - index or not table or table & ~address_mask
                or observed_table != table or slot != (target >> (12 + 9 * (level - 1))) & 511
                or entry >= 1 << 64):
            raise ValueError("wrong mapping ancestry, slot or table")
        last = index == len(matches) - 1
        if entry & 1 == 0:
            if not last or (page_bytes, flags) != (0, 0):
                raise ValueError("nonpresent walk does not match guard")
            return
        writable &= bool(entry & 2)
        user &= bool(entry & 4)
        nx |= bool(entry & (1 << 63))
        if level == 1 or entry & 128:
            size = 1 << (12 + 9 * (level - 1))
            effective = 1 | (2 if writable else 0) | (4 if user else 0) | (1 << 63 if nx else 0)
            physical = (entry & address_mask & ~(size - 1)) | (target & (size - 1))
            if not last or level > 3 or (size, effective, physical) != (page_bytes, flags, target):
                raise ValueError("leaf identity, topology or effective permissions differ")
            return
        table = entry & address_mask
    raise ValueError("truncated mapping walk")


def firmware_path() -> Path:
    override = os.environ.get("GENOS_OVMF_CODE") or os.environ.get("OVMF_CODE")
    if override:
        path = Path(override)
        if not path.is_file():
            raise FileNotFoundError("explicit firmware override does not name a readable file")
        return path
    candidates = [
        Path("/usr/share/OVMF/OVMF_CODE.fd"), Path("/usr/share/OVMF/OVMF_CODE_4M.fd"),
        Path("/usr/share/edk2/ovmf/OVMF_CODE.fd"),
        Path("/opt/homebrew/share/qemu/edk2-x86_64-code.fd"),
        Path("/usr/local/share/qemu/edk2-x86_64-code.fd"),
    ]
    for path in candidates:
        if path.is_file():
            return path
    raise FileNotFoundError("install OVMF or set OVMF_CODE to its code firmware file")


def boot(root: Path, evidence: Path, mode: str, fault: str, timeout: int,
         backend: str = "tcg", feature_profile: str = "both") -> list[str]:
    log_path = evidence / "serial.log"
    profile = load_profile(root)
    # Evidence directories can exceed AF_UNIX's path limit on macOS.
    temporary_channel = tempfile.TemporaryDirectory(prefix="genos-qmp-", dir="/tmp")
    channel = Path(temporary_channel.name) / "qmp.sock"
    transcript = []
    args = qemu_args(root=root, backend=backend)
    if backend == "tcg":
        args[args.index("-cpu") + 1] = cpu_variant(feature_profile)
    elif feature_profile != "both":
        raise ValueError("mixed protection profiles require the TCG variant")
    args += [
            "-drive", f"if=pflash,format=raw,readonly=on,file={firmware_path()}",
            "-drive", profile["boot_drive"] + ",file=build/genos.img", "-net", "none",
            "-display", "none", "-monitor", "none", "-serial", f"file:{log_path}",
            "-qmp", f"unix:{channel},server=on,wait=off",
            "-no-reboot"]
    (evidence / "qemu-command.json").write_text(json.dumps(args, indent=2) + "\n")
    with (evidence / "qemu.log").open("w") as output:
        process = subprocess.Popen(args, cwd=root, stdout=output, stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + timeout
            accelerator_verified = False
            marker = SHARED_PROOF if fault == SHARED_ACCESS else "USERMODE_READY" if mode == "user" else "EXCEPTION_FATAL_HALT"
            while time.monotonic() < deadline:
                log = log_path.read_text(errors="replace") if log_path.exists() else ""
                if process.poll() is not None:
                    raise RuntimeError(f"QEMU exited unexpectedly: {process.returncode}")
                if not accelerator_verified and channel.exists():
                    try:
                        accelerator = cpu_backend.qmp_command(channel, {"execute": "query-kvm"}, transcript)
                    except (ConnectionRefusedError, FileNotFoundError):
                        # The Unix path can appear between bind and listen.
                        # Retry startup under the original boot deadline; guest
                        # exit, protocol errors and later QMP failures stay fatal.
                        pass
                    else:
                        cpu_backend.verify_accelerator(backend, accelerator)
                        accelerator_verified = True
                if marker in log and accelerator_verified:
                    # A double/triple fault must not count as a deliberate halt.
                    # -no-reboot makes a reset observable as process exit.
                    time.sleep(0.5)
                    if (process.poll() is not None
                            or not cpu_backend.qmp_command(channel, {"execute": "query-status"}, transcript)["running"]):
                        raise RuntimeError("QEMU reset/exited after the apparent success marker")
                    validate_log(log_path.read_text(errors="replace"), mode, fault, feature_profile)
                    return args
                time.sleep(0.05)
            raise TimeoutError(f"no {marker} within {timeout}s; see {log_path}")
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
            (evidence / "qmp.json").write_text(json.dumps(transcript, indent=2) + "\n")
            temporary_channel.cleanup()


def command_output(args: list[str], cwd: Path) -> str:
    result = subprocess.run(args, cwd=cwd, text=True, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, check=True, timeout=30)
    return result.stdout.strip()


def require_clean_source(source: Path) -> str:
    status = command_output(["git", "status", "--porcelain", "--untracked-files=normal"], source)
    if status:
        raise ValueError("CPU evidence requires committed source; commit tracked and untracked changes before running")
    return command_output(["git", "rev-parse", "HEAD"], source)


def run_profile_boots(root: Path, evidence: Path, manifest: dict, profiles: list[str],
                      environment_info: dict, timeout: int, backend: str) -> None:
    matrix = manifest["feature_profile"] == "all"
    failed = {}
    for profile in profiles:
        directory = evidence / profile if matrix else evidence
        directory.mkdir(exist_ok=True)
        case = {**deepcopy(manifest), **deepcopy(environment_info),
                "feature_profile": profile, "status": "incomplete"}
        if backend == "tcg":
            apply_cpu_variant(case, profile)
        case["cpu_variant"] = case["cpu_model"]
        try:
            boot(root, directory, manifest["mode"], manifest["fault"], timeout,
                 backend=backend, feature_profile=profile)
            case["status"] = "passed"
        except Exception as error:
            case.update(status="failed", failure=f"{type(error).__name__}: {error}")
            failed[profile] = case["failure"]
        finally:
            for name in ("serial.log", "qemu.log", "qmp.json", "qemu-command.json"):
                artifact = directory / name
                if artifact.is_file():
                    case[name + "_sha256"] = hashlib.sha256(artifact.read_bytes()).hexdigest()
            if matrix:
                case.pop("build_environment", None)
                case["build_evidence"] = ".."
                (directory / "manifest.json").write_text(json.dumps(case, indent=2) + "\n")
            else:
                manifest.update(case)
    if matrix:
        manifest["profiles"] = profiles
    if failed:
        manifest["profile_failures"] = failed
        raise RuntimeError("CPU access profiles failed: " + ",".join(failed))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=("user", "kernel"), required=True)
    parser.add_argument("--fault", choices=VECTORS, required=True)
    parser.add_argument("--timeout", type=int, default=120)
    parser.add_argument("--cpu-backend", choices=("tcg", "kvm"), default="tcg")
    parser.add_argument("--run-id", default=None)
    parser.add_argument("--feature-profile", choices=[*FEATURE_PROFILES, "all"], default="both")
    options = parser.parse_args()
    if options.run_id is not None and (not options.run_id.isascii() or not options.run_id.isdigit() or len(options.run_id) > 32):
        parser.error("run-id must be 1–32 ASCII digits")
    profiles = list(FEATURE_PROFILES) if options.feature_profile == "all" else [options.feature_profile]
    profiles = [profile for profile in profiles if options.fault not in PROTECTIONS
                or (options.mode, options.fault) in protection_cases(profile)]
    if not profiles:
        parser.error("this protection probe is not defined for the selected privilege level")
    if options.cpu_backend != "tcg" and profiles != ["both"]:
        parser.error("mixed protection profiles require the TCG variant")
    source = Path(__file__).resolve().parents[1]
    commit = require_clean_source(source)
    archive = subprocess.run(["git", "archive", "--format=tar", commit], cwd=source,
                             stdout=subprocess.PIPE, check=True, timeout=30).stdout
    evidence = source / "build" / "exception-evidence" / f"{options.mode}-{options.fault}" / (options.run_id or str(time.time_ns()))
    evidence.mkdir(parents=True, exist_ok=False)
    manifest = {"mode": options.mode, "fault": options.fault, "status": "incomplete",
                "cpu_backend": options.cpu_backend, "feature_profile": options.feature_profile}
    try:
        manifest["cpu_backend_preflight"] = cpu_backend.preflight(options.cpu_backend)
        environment_info = environment(firmware_path(), source, backend=options.cpu_backend)
        if options.feature_profile == "all":
            manifest["build_environment"] = environment_info
        else:
            manifest.update(environment_info)
        manifest.update({"commit": commit, "source_clean": True,
                         "rust": command_output(["rustc", "-Vv"], source),
                         "qemu": command_output(["qemu-system-x86_64", "--version"], source)})
        with tempfile.TemporaryDirectory(prefix="genos-exception-") as temporary:
            root = Path(temporary) / "source"
            root.mkdir()
            with tarfile.open(fileobj=io.BytesIO(archive), mode="r:") as source_archive:
                source_archive.extractall(root, filter="data")
            patch = patch_fixture(root, options.mode, options.fault)
            (evidence / "fixture.patch").write_text(patch)
            manifest["fixture_sha256"] = hashlib.sha256(patch.encode()).hexdigest()
            with (evidence / "build.log").open("w") as output:
                subprocess.run(["cargo", "xtask", "build-memory-test" if options.fault == SHARED_ACCESS else "build-test"], cwd=root, stdout=output,
                               stderr=subprocess.STDOUT, check=True, timeout=600)
            image = root / "build/genos.img"
            manifest["image_sha256"] = hashlib.sha256(image.read_bytes()).hexdigest()
            run_profile_boots(root, evidence, manifest, profiles, environment_info,
                              options.timeout, options.cpu_backend)
            manifest["status"] = "passed"
    except Exception as error:
        manifest.update(status="failed", failure=f"{type(error).__name__}: {error}")
        raise
    finally:
        for name in ("serial.log", "qemu.log", "build.log", "qmp.json", "qemu-command.json"):
            artifact = evidence / name
            if artifact.is_file():
                manifest[name + "_sha256"] = hashlib.sha256(artifact.read_bytes()).hexdigest()
        (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    print(f"EXCEPTION_PROBE_OK mode={options.mode} fault={options.fault}")


if __name__ == "__main__":
    main()
