#!/usr/bin/env python3
"""Real PIT schedules across context retirement and socket request cancellation.

No actual DMA completion or exact pending PIT edge/latency is claimed. Production
socket authority, cancellation and stale completion validation are unchanged.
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

WINDOW = "IRQ_CANCEL_WINDOW phases=2 protocols=4 cleanup=shutdown,close,kill"
UDP6 = "USER_SOCKET_UDP6_AUTHORITY_OK address=exact cleanup=shutdown,close,kill"
AUTHORITY = "USER_SOCKET_REQUEST_AUTHORITY_OK protocols=3 forged=10 cleanup=shutdown,close,kill reuse=denied frames=reclaimed"
CONTEXT = re.compile(r"^IRQ_CANCEL_CONTEXT enabled=([01]) pid=2 preemptions=(\d+) kernel_root=0x([0-9a-f]+) reclaimed=1 unpublished=1$")
PHASE = re.compile(r"^IRQ_CANCEL_PHASE enabled=([01]) contexts=1 schedules=24 masked_irqs=0 delivered=(\d+) root_retired=1 unpublished=1 reclaimed=1$")
RESULT = "IRQ_CANCEL_RESULT phases=2 contexts=2 schedules=48 stale=denied frames=reclaimed if=preserved"
# Complete contract of retained campaigns that predate UDP6 authority.
LEGACY_WINDOW = WINDOW.replace("protocols=4", "protocols=3")
LEGACY_PHASE = re.compile(PHASE.pattern.replace("schedules=24", "schedules=18"))
LEGACY_RESULT = RESULT.replace("schedules=48", "schedules=36")
HELPER = r'''
fn irq_cancel_delay() {
    let enabled = arch::interrupts_enabled();
    check(enabled == IRQ_CANCEL_ENABLED.load(Ordering::Relaxed));
    let before = arch::without_interrupts(|| {
        let before = crate::interrupts::hardware_ticks();
        arch::without_interrupts(|| {
            for _ in 0..1_000_000 { core::hint::spin_loop(); }
            check(!arch::interrupts_enabled());
            check(crate::interrupts::hardware_ticks() == before);
            check(with_current_process(|_| ()).is_none());
            check(paging::active_root() == IRQ_CANCEL_ROOT.load(Ordering::Relaxed));
        });
        check(!arch::interrupts_enabled());
        before
    });
    check(arch::interrupts_enabled() == enabled);
    arch::enable_interrupts();
    let mut progress = false;
    for _ in 0..100_000_000 {
        if crate::interrupts::hardware_ticks() > before { progress = true; break; }
        core::hint::spin_loop();
    }
    check(progress);
    if !enabled { arch::disable_interrupts(); }
    check(arch::interrupts_enabled() == enabled);
    IRQ_CANCEL_SCHEDULES.fetch_add(1, Ordering::Relaxed);
}
'''
PROBE = r'''
static IRQ_CANCEL_ENABLED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static IRQ_CANCEL_ROOT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static IRQ_CANCEL_SCHEDULES: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
pub fn run_irq_cancellation_probe(elf: &[u8]) {
    let baseline = memory::allocated_frames();
    let active = active_process_count();
    let root = paging::active_root();
    IRQ_CANCEL_ROOT.store(root, Ordering::Relaxed);
    crate::serial::println("IRQ_CANCEL_WINDOW phases=2 protocols=4 cleanup=shutdown,close,kill");
    for enabled in [true, false] {
        IRQ_CANCEL_ENABLED.store(enabled, Ordering::Relaxed);
        if enabled { arch::enable_interrupts(); } else { arch::disable_interrupts(); }
        let before = crate::interrupts::hardware_ticks();
        IRQ_CANCEL_SCHEDULES.store(0, Ordering::Relaxed);
        let mut process = require_process(build_process(2, TOKEN_A, elf));
        process.preemption_armed = true;
        for _ in 0..64 {
            run_slice(&mut process);
            if process.preemptions > 0 || process.completed { break; }
        }
        assert!(process.preemptions > 0);
        assert_eq!(arch::interrupts_enabled(), enabled);
        assert_eq!(paging::active_root(), root);
        arch::without_interrupts(|| assert!(with_current_process(|_| ()).is_none()));
        assert!(reclaim_process(&mut process).is_ok());
        assert_eq!(memory::allocated_frames(), baseline);
        crate::serial::print("IRQ_CANCEL_CONTEXT enabled=");
        crate::serial::print_u64(u64::from(enabled));
        crate::serial::print(" pid=2 preemptions=");
        crate::serial::print_u64(process.preemptions);
        crate::serial::print(" kernel_root=0x");
        crate::serial::print_hex(root);
        crate::serial::println(" reclaimed=1 unpublished=1");
        socket_request_probe::run();
        assert_eq!(IRQ_CANCEL_SCHEDULES.load(Ordering::Relaxed), 24);
        assert_eq!(arch::interrupts_enabled(), enabled);
        assert_eq!(memory::allocated_frames(), baseline);
        assert_eq!(active_process_count(), active);
        assert_eq!(paging::active_root(), root);
        let delivered = crate::interrupts::hardware_ticks().saturating_sub(before);
        assert!(delivered >= 24);
        crate::serial::print("IRQ_CANCEL_PHASE enabled=");
        crate::serial::print_u64(u64::from(enabled));
        crate::serial::print(" contexts=1 schedules=24 masked_irqs=0 delivered=");
        crate::serial::print_u64(delivered);
        crate::serial::println(" root_retired=1 unpublished=1 reclaimed=1");
    }
    crate::serial::println("IRQ_CANCEL_RESULT phases=2 contexts=2 schedules=48 stale=denied frames=reclaimed if=preserved");
    arch::halt_loop();
}
'''


def patch_fixture(root: Path) -> str:
    patches = []
    replacements = [
        ("kernel/src/main.rs", '    if cfg!(feature = "validation-boot") {\n        userspace::run_probe(init_program.data);',
         '    userspace::run_irq_cancellation_probe(init_program.data);\n    if cfg!(feature = "validation-boot") {\n        userspace::run_probe(init_program.data);'),
        ("kernel/src/socket_request_probe.rs", "            match cleanup {", "            irq_cancel_delay();\n            match cleanup {"),
        ("kernel/src/socket_request_probe.rs", "            check(!manager.socket_request_active(request));", "            irq_cancel_delay();\n            check(!manager.socket_request_active(request));"),
    ]
    names = {name for name, _, _ in replacements} | {"kernel/src/userspace.rs"}
    before = {name: (root / name).read_text() for name in names}
    if any("IRQ_CANCEL_" in text for text in before.values()):
        raise ValueError("cancellation fixture already installed")
    after = before.copy()
    for name, anchor, replacement in replacements:
        after[name] = replace_once(after[name], anchor, replacement)
    after["kernel/src/socket_request_probe.rs"] += HELPER
    after["kernel/src/userspace.rs"] += PROBE
    for name in sorted(names):
        (root / name).write_text(after[name])
        patches.extend(difflib.unified_diff(before[name].splitlines(True), after[name].splitlines(True),
                                          fromfile="a/" + name, tofile="b/" + name))
    return "".join(patches)


def validate_log(log: str, *, allow_legacy: bool = False) -> None:
    lines = log.replace("\r", "").splitlines()
    # Replay historical campaigns under their own complete contract, without
    # relabeling them as evidence for UDP6. The live runner never allows this.
    legacy = allow_legacy and LEGACY_WINDOW in lines
    window, phase, result, schedules, udp6 = (
        (LEGACY_WINDOW, LEGACY_PHASE, LEGACY_RESULT, 18, 0) if legacy
        else (WINDOW, PHASE, RESULT, 24, 1))
    phases = [(index, phase.fullmatch(line)) for index, line in enumerate(lines) if "IRQ_CANCEL_PHASE" in line]
    if len(phases) != 2 or any(match is None for _, match in phases):
        raise ValueError("missing or malformed phases")
    if [match.group(1) for _, match in phases] != ["1", "0"] or any(int(match.group(2)) < schedules for _, match in phases):
        raise ValueError("wrong IF order or insufficient PIT progress")
    contexts = [(index, CONTEXT.fullmatch(line)) for index, line in enumerate(lines) if "IRQ_CANCEL_CONTEXT" in line]
    if len(contexts) != 2 or any(match is None for _, match in contexts):
        raise ValueError("missing or malformed context proof")
    if ([match.group(1) for _, match in contexts] != ["1", "0"]
            or any(int(match.group(2)) == 0 for _, match in contexts)
            or any(not int(match.group(3), 16) or int(match.group(3), 16) & 4095 for _, match in contexts)
            or contexts[0][1].group(3) != contexts[1][1].group(3)):
        raise ValueError("context did not preempt and retire to the same aligned kernel root")
    proofs = ["BOOT_MODE validation", "BOOT_MEMORY_MAP_VALIDATED", "IRQ_HARDWARE_ON", window,
              lines[contexts[0][0]], lines[phases[0][0]], lines[contexts[1][0]], lines[phases[1][0]], result]
    if any(lines.count(proof) != 1 for proof in proofs):
        raise ValueError("missing, embedded or duplicate proof")
    if [lines.index(proof) for proof in proofs] != sorted(lines.index(proof) for proof in proofs):
        raise ValueError("reordered proof")
    if lines.count(AUTHORITY) != 2 or not (contexts[0][0] < lines.index(AUTHORITY) < phases[0][0]
            < contexts[1][0] < max(i for i, line in enumerate(lines) if line == AUTHORITY) < phases[1][0]):
        raise ValueError("missing authority/cancellation validation")
    if lines.count(UDP6) != 2 * udp6 or any(
            lines[left + 1:right].count(UDP6) != udp6
            for (left, _), (right, _) in zip(contexts, phases)):
        raise ValueError("missing UDP6 authority/cancellation validation")
    if lines[lines.index(result) + 1:]:
        raise ValueError("continued after result")
    for line in lines:
        if "EXCEPTION" in line and line not in {
                "EXCEPTION_NESTING_READY policy=halt terminal=double-fault ist_slots=5",
                "EXCEPTION_ENTRY_READY vectors=256 fatal_ist=dedicated"}:
            raise ValueError("unexpected exception record")
        if "IRQ_CANCEL_" in line and line not in proofs:
            raise ValueError("extra cancellation record")
        if any(token in line for token in ("_FAILED", "PANIC", "USER_FAULT", "EXCEPTION_FRAME", "EXCEPTION_TERMINAL", "_REJECTED", "GENOS_READY", "USERMODE_READY")):
            raise ValueError("fault, denial or continued boot")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--timeout", type=int, default=90)
    options = parser.parse_args()
    if options.timeout <= 0:
        parser.error("positive timeout required")
    source = Path(__file__).resolve().parents[1]
    commit = require_clean_source(source)
    archive = subprocess.check_output(["git", "archive", "--format=tar", commit], cwd=source)
    evidence = source / "build/irq-cancellation-evidence" / str(time.time_ns())
    evidence.mkdir(parents=True)
    manifest = {"status": "incomplete", "commit": commit, "source_clean": True,
                "archive_sha256": hashlib.sha256(archive).hexdigest(), "scope": __doc__}
    try:
        manifest.update(environment(firmware_path(), source))
        with tempfile.TemporaryDirectory(prefix="genos-irq-cancellation-") as temporary:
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
    print(f"IRQ_CANCELLATION_OK evidence={evidence}")


if __name__ == "__main__":
    main()
