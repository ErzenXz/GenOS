#!/usr/bin/env python3
"""Pending PIT delivery at eight context publication/root/retirement windows.

Fixtures delay real IRQ0 while observing the PIC IRR, actual CR3 and the
production publication slot. They never enable IF inside a live transition.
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
import tarfile
import tempfile
import time
from reference_vm import environment
from test_cpu_paging import boot
from test_exception_entry import firmware_path, replace_once, require_clean_source

WINDOW = "IRQ_CONTEXT_WINDOW phases=2 cycles=64 windows=8 pending=pic-irr"
RESULT = "IRQ_CONTEXT_RESULT contexts=128 pending=observed roots=readback ownership=preserved frames=reclaimed if=preserved"
CYCLE = re.compile(r"^IRQ_CONTEXT_CYCLE enabled=([01]) cycle=(\d+) slices=(\d+) windows=(\d+) preemptions=(\d+) delivered=(\d+) reclaimed=1 unpublished=1 retired=1$")
PROBE = r'''
static IRQ_CONTEXT_ARMED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static IRQ_CONTEXT_STAGE: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static IRQ_CONTEXT_WINDOWS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static IRQ_CONTEXT_KERNEL: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

fn irq_context_window(stage: u64, hardware: u64, metadata: u64, published: bool) {
    assert!(!arch::interrupts_enabled());
    assert_eq!(IRQ_CONTEXT_STAGE.fetch_add(1, Ordering::Relaxed) % 8, stage);
    let before = crate::interrupts::hardware_ticks();
    arch::without_interrupts(|| arch::without_interrupts(|| {
        let mut pending = false;
        for _ in 0..10_000_000 {
            let irr: u8;
            // SAFETY: fixture owns the BSP with IF clear; reading PIC IRR
            // neither acknowledges IRQ0 nor mutates its mask. No Rust holder
            // or entry callback is interrupted by these fixed port operations.
            unsafe {
                core::arch::asm!("out dx, al", in("dx") 0x20u16, in("al") 0x0au8, options(nomem, nostack));
                core::arch::asm!("in al, dx", in("dx") 0x20u16, out("al") irr, options(nomem, nostack));
            }
            if irr & 1 != 0 { pending = true; break; }
            core::hint::spin_loop();
        }
        assert!(pending, "PIT did not become pending");
        assert_eq!(crate::interrupts::hardware_ticks(), before);
        let actual: u64;
        // SAFETY: CPL0 read only; source is an actual CR3 observation on the
        // admitted BSP, not a replacement for the production root validator.
        unsafe { core::arch::asm!("mov {}, cr3", out(reg) actual, options(nomem, nostack, preserves_flags)); }
        assert_eq!(actual, hardware);
        assert_eq!(paging::active_root(), metadata);
        assert_eq!(with_current_process(|_| ()).is_some(), published);
        assert!(!arch::interrupts_enabled());
    }));
    assert!(!arch::interrupts_enabled());
    IRQ_CONTEXT_WINDOWS.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn irq_context_root_window(target: u64, observed: u64) {
    if IRQ_CONTEXT_ARMED.load(Ordering::Relaxed) {
        let stage = IRQ_CONTEXT_STAGE.load(Ordering::Relaxed) % 8;
        assert!(stage == 2 || stage == 5);
        assert_eq!(observed, target);
        let previous = paging::active_root();
        assert_ne!(previous, target);
        irq_context_window(stage, target, previous, true);
    }
}

pub fn run_irq_context_probe(elf: &[u8]) {
    let baseline = memory::allocated_frames();
    let active = active_process_count();
    let root = paging::active_root();
    IRQ_CONTEXT_KERNEL.store(root, Ordering::Relaxed);
    crate::serial::println("IRQ_CONTEXT_WINDOW phases=2 cycles=64 windows=8 pending=pic-irr");
    for enabled in [true, false] {
        for cycle in 0..64 {
            if enabled { arch::enable_interrupts(); } else { arch::disable_interrupts(); }
            let mut process = require_process(build_process(2, TOKEN_A, elf));
            process.preemption_armed = true;
            let before = crate::interrupts::hardware_ticks();
            IRQ_CONTEXT_WINDOWS.store(0, Ordering::Relaxed);
            IRQ_CONTEXT_STAGE.store(0, Ordering::Relaxed);
            IRQ_CONTEXT_ARMED.store(true, Ordering::Relaxed);
            let mut slices = 0;
            for _ in 0..64 {
                run_slice(&mut process);
                slices += 1;
                if process.preemptions > 0 || process.completed { break; }
            }
            IRQ_CONTEXT_ARMED.store(false, Ordering::Relaxed);
            assert!(process.preemptions > 0);
            assert_eq!(arch::interrupts_enabled(), enabled);
            assert_eq!(paging::active_root(), root);
            let windows = IRQ_CONTEXT_WINDOWS.load(Ordering::Relaxed);
            assert_eq!(windows, slices * 8);
            assert_eq!(IRQ_CONTEXT_STAGE.load(Ordering::Relaxed), windows);
            arch::without_interrupts(|| {
                assert!(with_current_process(|_| ()).is_none());
                assert!(arch::entry_retired());
            });
            assert!(reclaim_process(&mut process).is_ok());
            assert_eq!(memory::allocated_frames(), baseline);
            assert_eq!(active_process_count(), active);
            arch::enable_interrupts();
            let after = crate::interrupts::hardware_ticks();
            let mut progress = false;
            for _ in 0..100_000_000 {
                if crate::interrupts::hardware_ticks() > after { progress = true; break; }
                core::hint::spin_loop();
            }
            assert!(progress);
            if !enabled { arch::disable_interrupts(); }
            assert_eq!(arch::interrupts_enabled(), enabled);
            let delivered = crate::interrupts::hardware_ticks().saturating_sub(before);
            crate::serial::print("IRQ_CONTEXT_CYCLE enabled=");
            crate::serial::print_u64(u64::from(enabled));
            for (label, value) in [(" cycle=", cycle), (" slices=", slices), (" windows=", windows),
                (" preemptions=", process.preemptions), (" delivered=", delivered)] {
                crate::serial::print(label); crate::serial::print_u64(value);
            }
            crate::serial::println(" reclaimed=1 unpublished=1 retired=1");
        }
    }
    crate::serial::println("IRQ_CONTEXT_RESULT contexts=128 pending=observed roots=readback ownership=preserved frames=reclaimed if=preserved");
    arch::halt_loop();
}
'''


def patch_fixture(root: Path) -> str:
    names = ["kernel/src/main.rs", "kernel/src/userspace.rs", "kernel/src/paging.rs"]
    before = {name: (root / name).read_text() for name in names}
    if any("IRQ_CONTEXT_" in text for text in before.values()):
        raise ValueError("context fixture already installed")
    after = before.copy()
    after[names[0]] = replace_once(after[names[0]],
        '    if cfg!(feature = "validation-boot") {\n        userspace::run_probe(init_program.data);',
        '    userspace::run_irq_context_probe(init_program.data);\n    if cfg!(feature = "validation-boot") {\n        userspace::run_probe(init_program.data);')
    hooks = [
        ('    let process_pointer = core::ptr::NonNull::from(&mut *process);',
         '    if IRQ_CONTEXT_ARMED.load(Ordering::Relaxed) { irq_context_window(0, paging::active_root(), paging::active_root(), false); }'),
        ('        CURRENT_PROCESS.run(process_pointer, || {',
         '            if IRQ_CONTEXT_ARMED.load(Ordering::Relaxed) { irq_context_window(1, paging::active_root(), paging::active_root(), true); }'),
        ('            paging::activate(space);',
         '            if IRQ_CONTEXT_ARMED.load(Ordering::Relaxed) { irq_context_window(3, space.root(), space.root(), true); }'),
        ('            paging::activate_kernel();',
         '            if IRQ_CONTEXT_ARMED.load(Ordering::Relaxed) { irq_context_window(6, IRQ_CONTEXT_KERNEL.load(Ordering::Relaxed), IRQ_CONTEXT_KERNEL.load(Ordering::Relaxed), true); }'),
        ('    .expect("nested process dispatch");',
         '    if IRQ_CONTEXT_ARMED.load(Ordering::Relaxed) { irq_context_window(7, paging::active_root(), paging::active_root(), false); }'),
    ]
    # Keep these injections confined to run_slice, preserving unrelated anchors.
    start = after[names[1]].index('fn run_slice(process: &mut UserProcess) {')
    end = after[names[1]].index('pub(crate) fn timer_preempt', start)
    body = after[names[1]][start:end]
    for anchor, hook in hooks:
        body = replace_once(body, anchor, anchor + '\n' + hook)
    anchor = '            paging::activate_kernel();'
    body = replace_once(body, anchor,
        '            if IRQ_CONTEXT_ARMED.load(Ordering::Relaxed) { irq_context_window(4, space.root(), space.root(), true); }\n' + anchor)
    after[names[1]] = after[names[1]][:start] + body + after[names[1]][end:] + PROBE
    after[names[2]] = replace_once(after[names[2]], '    let observed = read_cr3();',
        '    let observed = read_cr3();\n    crate::userspace::irq_context_root_window(target, observed);')
    patch = []
    for name in names:
        (root / name).write_text(after[name])
        patch.extend(difflib.unified_diff(before[name].splitlines(True), after[name].splitlines(True),
            fromfile='a/' + name, tofile='b/' + name))
    return ''.join(patch)


def validate_log(log: str) -> None:
    lines = log.replace('\r', '').splitlines()
    records = [line for line in lines if 'IRQ_CONTEXT_CYCLE' in line]
    expected = [(str(enabled), str(cycle)) for enabled in (1, 0) for cycle in range(64)]
    if len(records) != len(expected):
        raise ValueError('missing or duplicate context cycle')
    for line, identity in zip(records, expected):
        match = CYCLE.fullmatch(line)
        if match is None or match.groups()[:2] != identity:
            raise ValueError('malformed or reordered context cycle')
        slices, windows, preemptions, delivered = map(int, match.groups()[2:])
        if not 1 <= slices <= 64 or windows != slices * 8 or preemptions == 0 or delivered < 2:
            raise ValueError('incomplete windows or no real preemption/forward progress')
    proofs = ['BOOT_MODE validation', 'BOOT_MEMORY_MAP_VALIDATED', 'IRQ_HARDWARE_ON', WINDOW, *records, RESULT]
    if any(lines.count(proof) != 1 for proof in proofs):
        raise ValueError('missing, embedded or duplicate proof')
    if [lines.index(proof) for proof in proofs] != sorted(lines.index(proof) for proof in proofs):
        raise ValueError('unordered context proof')
    if lines[lines.index(RESULT) + 1:]:
        raise ValueError('continued after result')
    for line in lines:
        if 'EXCEPTION' in line and line not in {
                'EXCEPTION_NESTING_READY policy=halt terminal=double-fault ist_slots=5',
                'EXCEPTION_ENTRY_READY vectors=256 fatal_ist=dedicated'}:
            raise ValueError('unexpected exception record')
        if 'IRQ_CONTEXT_' in line and line not in proofs:
            raise ValueError('unexpected context record')
        if any(token in line for token in ('_FAILED', 'PANIC', 'USER_FAULT', 'EXCEPTION_FRAME',
                                          'EXCEPTION_TERMINAL', '_REJECTED', 'GENOS_READY', 'USERMODE_READY')):
            raise ValueError('fault, denial or continued boot')


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--timeout", type=int, default=180)
    options = parser.parse_args()
    if options.timeout <= 0:
        parser.error("positive timeout required")
    source = Path(__file__).resolve().parents[1]
    commit = require_clean_source(source)
    archive = subprocess.check_output(["git", "archive", "--format=tar", commit], cwd=source)
    evidence = source / "build/irq-context-evidence" / str(time.time_ns())
    evidence.mkdir(parents=True)
    manifest = {"status": "incomplete", "commit": commit, "source_clean": True,
                "archive_sha256": hashlib.sha256(archive).hexdigest(), "scope": __doc__}
    try:
        manifest.update(environment(firmware_path(), source))
        with tempfile.TemporaryDirectory(prefix="genos-irq-context-") as temporary:
            root = Path(temporary) / "source"
            root.mkdir()
            with tarfile.open(fileobj=io.BytesIO(archive), mode="r:") as tree:
                tree.extractall(root, filter="data")
            fixture = patch_fixture(root)
            (evidence / "fixture.patch").write_text(fixture)
            manifest["fixture_sha256"] = hashlib.sha256(fixture.encode()).hexdigest()
            with (evidence / "build.log").open("w") as output:
                subprocess.run(["cargo", "xtask", "build-test"], cwd=root, stdout=output,
                               stderr=subprocess.STDOUT, check=True, timeout=600)
            manifest["image_sha256"] = hashlib.sha256((root / "build/genos.img").read_bytes()).hexdigest()
            boot(root, evidence, options.timeout, halt_marker=RESULT, validate_serial=validate_log)
        manifest["status"] = "passed"
    except BaseException as error:
        manifest.update(status="failed", failure=f"{type(error).__name__}: {error}")
        raise
    finally:
        manifest["files_sha256"] = {str(path.relative_to(evidence)): hashlib.sha256(path.read_bytes()).hexdigest()
                                    for path in sorted(evidence.rglob("*")) if path.is_file()}
        (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    print(f"IRQ_CONTEXT_OK evidence={evidence}")


if __name__ == "__main__":
    main()
