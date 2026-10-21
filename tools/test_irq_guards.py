#!/usr/bin/env python3
"""Exercise production IRQ scope denials and scoped masked-work observations.

The cycle sample starts after CLI and excludes timestamp/recorder tails, raw
CLI spans and IRQ entry/return. It is not a complete IRQ latency measurement.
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

HALTS = {
    "irq-network": "NETWORK_ACCESS_REJECTED policy=halt",
    "irq-storage": "STORAGE_ACCESS_REJECTED policy=halt",
    "irq-memory": "MEMORY_ACCESS_REJECTED policy=halt",
    "rank-inversion": "NETWORK_ACCESS_REJECTED policy=halt",
    "process-rank-inversion": "CPU_LOCAL_ACCESS_REJECTED policy=halt",
}
CASES = (*HALTS, "workload", "preempt-copy-failure", "preempt-invalid-frame", "heap-coordinator", "delayed-allocation")
RESULT = re.compile(r"^IRQ_GUARD_RESULT samples=(\d+) max_cycles=(\d+) irqs=(\d+)"
                    r" if_enabled=1 if_disabled=1 reclaimed=1 nested=1$", re.MULTILINE)
DELAYED_RESULT = re.compile(r"^IRQ_GUARD_DELAYED_RESULT phases=2 allocations=64 masked_spins=2000000"
                            r" masked_irqs=0 irqs=(\d+) if_enabled=1 if_disabled=1"
                            r" reclaimed=1 nested=1 ownership=1 consistent=1$", re.MULTILINE)
COPY_RESULT = "IRQ_GUARD_COPY_RESULT denied=1 faulted=1 reclaimed=1 if_restored=1"
COPY_FAULT = re.compile(r"^USER_FAULT_TERMINATED pid=2 vector=13 error=0x0 rip=0x[0-9a-f]+ cr2=0x0$")
INVALID_RESULT = re.compile(r"^IRQ_GUARD_INVALID_RESULT phases=2 faults=2 reclaimed=1"
                            r" if_enabled=1 if_disabled=1 pending_cleared=1 kernel_root=1"
                            r" irq_uart=0 samples=(\d+) max_cycles=(\d+)$", re.MULTILINE)
RETURN_REJECTED = "USER_RETURN_REJECTED origin=user policy=terminate"
HEAP_RESULT = ("IRQ_GUARD_HEAP_RESULT phases=2 operations=8 if_enabled=1 if_disabled=1"
               " operation_if=1 exited=1 reclaimed=1")
ANCHOR = "    #[cfg(not(feature = \"memory-test-faults\"))]\n    network::init();"
WORKLOAD = '''    let baseline = memory::allocated_frames();
    arch::disable_interrupts();
    arch::masked_latency(true);
    arch::enable_interrupts();
    let mut preserved = true;
    let mut nested = true;
    for _ in 0..128 {
        let Some(grant) = memory::alloc_frame(memory::Owner::KERNEL, memory::Kind::Buffer) else {
            serial::println("IRQ_GUARD_FAILED allocation"); arch::halt_loop();
        };
        // SAFETY: this fixture owns the unpublished grant, without aliases or DMA.
        if !unsafe { memory::free_frame(grant) } {
            serial::println("IRQ_GUARD_FAILED release"); arch::halt_loop();
        }
        preserved &= arch::interrupts_enabled();
        arch::without_interrupts(|| {
            nested &= !arch::interrupts_enabled();
            input_hw::poll();
            let _ = interrupts::ticks();
            arch::without_interrupts(|| { nested &= !arch::interrupts_enabled(); });
            nested &= !arch::interrupts_enabled();
        });
        preserved &= arch::interrupts_enabled();
    }
    arch::disable_interrupts();
    let (samples, maximum) = arch::masked_latency(false);
    let _ = interrupts::ticks();
    let disabled = !arch::interrupts_enabled()
        && arch::masked_latency(false) == (samples, maximum);
    let first_irq = interrupts::hardware_ticks();
    arch::enable_interrupts();
    for _ in 0..100_000_000 {
        if interrupts::hardware_ticks().saturating_sub(first_irq) >= 3 { break; }
        core::hint::spin_loop();
    }
    arch::disable_interrupts();
    let irqs = interrupts::hardware_ticks().saturating_sub(first_irq);
    let reclaimed = memory::allocated_frames() == baseline;
    serial::print("IRQ_GUARD_RESULT");
    for (label, value) in [(" samples=", samples), (" max_cycles=", maximum),
        (" irqs=", irqs), (" if_enabled=", u64::from(preserved)),
        (" if_disabled=", u64::from(disabled)), (" reclaimed=", u64::from(reclaimed)),
        (" nested=", u64::from(nested))] { serial::print(label); serial::print_u64(value); }
    serial::println(""); arch::halt_loop();
'''
# Deliberately delay ordinary PIT delivery inside nested production IRQ scopes.
# Fixed iteration budgets are not an elapsed-time or interrupt-latency claim.
DELAYED_ALLOCATION = '''    let baseline = memory::allocated_frames();
    let owner_baseline = memory::owner_frames(memory::Owner::KERNEL);
    let mut preserved = [true; 2];
    let mut nested = true;
    let mut ownership = true;
    let mut masked_irqs = 0;
    let mut allocations = 0;
    for (phase, caller_enabled) in [true, false].into_iter().enumerate() {
        if caller_enabled { arch::enable_interrupts(); } else { arch::disable_interrupts(); }
        arch::without_interrupts(|| {
            nested &= !arch::interrupts_enabled();
            let before = interrupts::hardware_ticks();
            arch::without_interrupts(|| {
                for _ in 0..32 {
                    let Some(grant) = memory::alloc_frame(memory::Owner::KERNEL, memory::Kind::Buffer) else {
                        serial::println("IRQ_GUARD_FAILED allocation"); arch::halt_loop();
                    };
                    allocations += 1;
                    // Address lookup cannot recreate buffer authority, even
                    // while this exact sealed allocation token remains live.
                    ownership &= memory::is_live(grant)
                        && memory::find_grant(memory::Owner::KERNEL, grant.address(), memory::Kind::Buffer).is_none()
                        && memory::owner_frames(memory::Owner::KERNEL) == owner_baseline + 1
                        && memory::allocated_frames() == baseline + 1;
                    nested &= !arch::interrupts_enabled();
                    // SAFETY: this BSP fixture owns the unpublished grant; there
                    // are no references, user mappings or DMA users to retire.
                    if !unsafe { memory::free_frame(grant) } {
                        serial::println("IRQ_GUARD_FAILED release"); arch::halt_loop();
                    }
                    ownership &= !memory::is_live(grant)
                        && memory::find_grant(memory::Owner::KERNEL, grant.address(), memory::Kind::Buffer).is_none()
                        && memory::owner_frames(memory::Owner::KERNEL) == owner_baseline
                        && memory::allocated_frames() == baseline;
                    nested &= !arch::interrupts_enabled();
                }
                for _ in 0..1_000_000 { core::hint::spin_loop(); }
                nested &= !arch::interrupts_enabled();
            });
            nested &= !arch::interrupts_enabled();
            masked_irqs += interrupts::hardware_ticks().saturating_sub(before);
        });
        preserved[phase] &= arch::interrupts_enabled() == caller_enabled;
    }
    let first_irq = interrupts::hardware_ticks();
    arch::enable_interrupts();
    for _ in 0..100_000_000 {
        if interrupts::hardware_ticks().saturating_sub(first_irq) >= 3 { break; }
        core::hint::spin_loop();
    }
    arch::disable_interrupts();
    let irqs = interrupts::hardware_ticks().saturating_sub(first_irq);
    let reclaimed = memory::allocated_frames() == baseline
        && memory::owner_frames(memory::Owner::KERNEL) == owner_baseline;
    let consistent = memory::report().is_ok_and(|report|
        report.as_bytes().windows(b"consistent=yes\\n".len()).any(|part| part == b"consistent=yes\\n"));
    serial::print("IRQ_GUARD_DELAYED_RESULT phases=2");
    for (label, value) in [(" allocations=", allocations), (" masked_spins=", 2_000_000),
        (" masked_irqs=", masked_irqs), (" irqs=", irqs),
        (" if_enabled=", u64::from(preserved[0])), (" if_disabled=", u64::from(preserved[1])),
        (" reclaimed=", u64::from(reclaimed)), (" nested=", u64::from(nested)),
        (" ownership=", u64::from(ownership)), (" consistent=", u64::from(consistent))] {
        serial::print(label); serial::print_u64(value);
    }
    serial::println(""); arch::halt_loop();
'''
COPY_PROBE = '''
pub fn run_preempt_copy_probe(elf_bytes: &[u8]) {
    let enabled = arch::interrupts_enabled();
    let baseline = memory::allocated_frames();
    let mut process = require_process(build_process(2, TOKEN_A, elf_bytes));
    process.preemption_armed = true;
    for _ in 0..64 {
        if process.completed { break; }
        run_slice(&mut process);
    }
    let faulted = process.event == ProcessEvent::Fault && process.fault_vector == 13
        && process.preemptions > 0;
    let reclaimed = reclaim_process(&mut process).is_ok()
        && memory::allocated_frames() == baseline;
    let restored = arch::interrupts_enabled() == enabled;
    arch::disable_interrupts();
    crate::serial::print("IRQ_GUARD_COPY_RESULT denied=");
    crate::serial::print_u64(u64::from(faulted));
    for (label, value) in [(" faulted=", faulted), (" reclaimed=", reclaimed),
                            (" if_restored=", restored)] {
        crate::serial::print(label); crate::serial::print_u64(u64::from(value));
    }
    crate::serial::println(""); arch::halt_loop();
}
'''

INVALID_PROBE = '''
pub fn run_invalid_timer_probe(elf_bytes: &[u8]) {
    arch::disable_interrupts();
    arch::irq_latency(true);
    let baseline = memory::allocated_frames();
    let mut faults = 0;
    let root = paging::active_root();
    let mut preserved = [true; 2];
    let mut pending_cleared = true;
    let mut kernel_root = true;
    for (phase, enabled) in [true, false].into_iter().enumerate() {
        let mut process = require_process(build_process(2 + phase as u8, TOKEN_A, elf_bytes));
        process.preemption_armed = true;
        if enabled { arch::enable_interrupts(); } else { arch::disable_interrupts(); }
        for _ in 0..64 {
            if process.completed { break; }
            run_slice(&mut process);
        }
        preserved[phase] &= arch::interrupts_enabled() == enabled;
        pending_cleared &= !process.pending_timer_fault;
        kernel_root &= paging::active_root() == root;
        faults += u64::from(process.completed && process.event == ProcessEvent::Fault
            && process.fault_vector == 13 && process.preemptions == 0);
        reclaim_process(&mut process).expect("invalid timer reclaim");
    }
    arch::disable_interrupts();
    let (samples, maximum) = arch::irq_latency(false);
    let reclaimed = memory::allocated_frames() == baseline;
    crate::serial::print("IRQ_GUARD_INVALID_RESULT phases=2");
    for (label, value) in [(" faults=", faults), (" reclaimed=", u64::from(reclaimed)),
        (" if_enabled=", u64::from(preserved[0])), (" if_disabled=", u64::from(preserved[1])),
        (" pending_cleared=", u64::from(pending_cleared)), (" kernel_root=", u64::from(kernel_root)),
        (" irq_uart=", crate::serial::IRQ_GUARD_UART.load(Ordering::Relaxed)),
        (" samples=", samples), (" max_cycles=", maximum)] {
        crate::serial::print(label); crate::serial::print_u64(value);
    }
    crate::serial::println(""); arch::halt_loop();
}
'''

HEAP_PROBE = '''
static IRQ_GUARD_HEAP_ENABLED: AtomicBool = AtomicBool::new(false);
static IRQ_GUARD_HEAP_IF: AtomicBool = AtomicBool::new(true);
static IRQ_GUARD_HEAP_OPERATIONS: AtomicU64 = AtomicU64::new(0);
pub fn run_heap_coordinator_probe(elf_bytes: &[u8]) {
    let baseline = memory::allocated_frames();
    let mut preserved = [true; 2];
    let mut exited = true;
    for (phase, enabled) in [true, false].into_iter().enumerate() {
        let mut process = require_process(build_process(2 + phase as u8, TOKEN_A, elf_bytes));
        IRQ_GUARD_HEAP_ENABLED.store(enabled, Ordering::Relaxed);
        if enabled { arch::enable_interrupts(); } else { arch::disable_interrupts(); }
        for _ in 0..64 {
            if process.completed { break; }
            run_slice(&mut process);
        }
        preserved[phase] &= arch::interrupts_enabled() == enabled;
        exited &= process.completed && process.event == ProcessEvent::Exit
            && process.exit_code == 0 && process.heap.mapped_pages() == 0;
        reclaim_process(&mut process).expect("heap coordinator reclaim");
    }
    arch::disable_interrupts();
    crate::serial::print("IRQ_GUARD_HEAP_RESULT phases=2");
    for (label, value) in [(" operations=", IRQ_GUARD_HEAP_OPERATIONS.load(Ordering::Relaxed)),
        (" if_enabled=", u64::from(preserved[0])), (" if_disabled=", u64::from(preserved[1])),
        (" operation_if=", u64::from(IRQ_GUARD_HEAP_IF.load(Ordering::Relaxed))),
        (" exited=", u64::from(exited)), (" reclaimed=", u64::from(memory::allocated_frames() == baseline))] {
        crate::serial::print(label); crate::serial::print_u64(value);
    }
    crate::serial::println(""); arch::halt_loop();
}
'''


def patch_fixture(root: Path, case: str) -> str:
    if case not in CASES:
        raise ValueError("unknown IRQ guard case")
    names = ["kernel/src/main.rs"]
    if case.startswith("irq-") or case in {"rank-inversion", "process-rank-inversion"}:
        names.append("kernel/src/interrupts.rs")
    if case == "irq-storage":
        names.append("kernel/src/storage.rs")
    if case in {"preempt-copy-failure", "preempt-invalid-frame", "process-rank-inversion", "heap-coordinator"}:
        names.append("kernel/src/userspace.rs")
    if case == "preempt-invalid-frame":
        names.append("kernel/src/serial.rs")
    if case == "heap-coordinator":
        names.append("userspace/init/src/main.rs")
    before = {name: (root / name).read_text() for name in names}
    if any("IRQ_GUARD_" in text for text in before.values()):
        raise ValueError("IRQ guard fixture already installed")
    after = before.copy()
    main = names[0]
    window = f'    serial::println("IRQ_GUARD_WINDOW case={case}");\n'
    returned = '    serial::println("IRQ_GUARD_FAILED returned"); arch::halt_loop();\n'
    if case == "workload":
        after[main] = replace_once(after[main], ANCHOR, window + WORKLOAD + ANCHOR)
    elif case == "delayed-allocation":
        after[main] = replace_once(after[main], ANCHOR, window + DELAYED_ALLOCATION + ANCHOR)
    elif case == "preempt-copy-failure":
        anchor = '    if cfg!(feature = "validation-boot") {\n        userspace::run_probe(init_program.data);'
        after[main] = replace_once(after[main], anchor,
            window + '    userspace::run_preempt_copy_probe(init_program.data);\n' + returned + anchor)
        name = "kernel/src/userspace.rs"
        copy_anchor = ("    if process.event == ProcessEvent::Preempt {\n"
                       "        if !paging::copy_to_user(\n            process.space,\n"
                       "            paging::USER_DATA + core::mem::offset_of!(UserProcessHeader, preemptions) as u64,")
        after[name] = replace_once(after[name], copy_anchor,
            copy_anchor.replace("paging::USER_DATA + core::mem::offset_of!(UserProcessHeader, preemptions) as u64,",
                                "u64::MAX, // Fixture: production copy planner must deny this address.")) + COPY_PROBE
    elif case == "preempt-invalid-frame":
        anchor = '    if cfg!(feature = "validation-boot") {\n        userspace::run_probe(init_program.data);'
        after[main] = replace_once(after[main], anchor,
            window + '    userspace::run_invalid_timer_probe(init_program.data);\n' + returned + anchor)
        name = "kernel/src/userspace.rs"
        anchor = '        if !valid_user_frame(frame, process) {\n            process.context = *frame;'
        after[name] = replace_once(after[name], anchor,
            '        frame.rflags |= 1 << 14; // Fixture: corrupt the real saved timer frame NT bit.\n' + anchor) + INVALID_PROBE
        name = "kernel/src/serial.rs"
        after[name] = replace_once(after[name], 'fn write_byte(byte: u8) -> bool {',
            '''pub static IRQ_GUARD_UART: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
fn write_byte(byte: u8) -> bool {
    if crate::arch::in_irq_context() {
        IRQ_GUARD_UART.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    }''')
    elif case == "heap-coordinator":
        anchor = '    if cfg!(feature = "validation-boot") {\n        userspace::run_probe(init_program.data);'
        after[main] = replace_once(after[main], anchor,
            window + '    userspace::run_heap_coordinator_probe(init_program.data);\n' + returned + anchor)
        name = "kernel/src/userspace.rs"
        anchor = '    if let Some(operation) = process.pending_heap.take() {'
        after[name] = replace_once(after[name], anchor, anchor + '''
        IRQ_GUARD_HEAP_OPERATIONS.fetch_add(1, Ordering::Relaxed);
        IRQ_GUARD_HEAP_IF.fetch_and(arch::interrupts_enabled()
            == IRQ_GUARD_HEAP_ENABLED.load(Ordering::Relaxed), Ordering::Relaxed);''') + HEAP_PROBE
        name = "userspace/init/src/main.rs"
        after[name] = replace_once(after[name], 'fn run(token: u64) -> u8 {',
            'fn run(token: u64) -> u8 {\n    if token != 0 { return irq_guard_heap_program(); }') + '''
fn irq_guard_heap_program() -> u8 {
    let address = runtime::heap_map(32);
    if address != 0x400000010000 { return 1; }
    if runtime::heap_map(1) != runtime::ERROR_UNAVAILABLE { return 2; }
    // SAFETY: this fixture has created no references or accesses to the range.
    // The first malformed request must be denied without altering ownership.
    if unsafe { runtime::heap_unmap(address + 1, 32) } != runtime::ERROR_INVALID_ARGUMENT { return 3; }
    if unsafe { runtime::heap_unmap(address, 32) } != 0 { return 4; }
    0
}
'''
    elif case in {"rank-inversion", "process-rank-inversion"}:
        after[main] = replace_once(after[main], ANCHOR,
            window + '    interrupts::run_irq_rank_probe();\n' + returned + ANCHOR)
        call = ("let _ = crate::network::config();" if case == "rank-inversion" else
                "crate::userspace::run_process_scope_probe();")
        after[names[1]] += '''
pub fn run_irq_rank_probe() {
    with_clock(|_| { CALL });
}
'''.replace("CALL", call)
        if case == "process-rank-inversion":
            after["kernel/src/userspace.rs"] += '''
pub fn run_process_scope_probe() { let _ = with_current_process(|_| ()); }
'''
    else:
        after[main] = replace_once(after[main], ANCHOR, window + '''    interrupts::arm_irq_guard_probe();
    for _ in 0..100_000_000 { core::hint::spin_loop(); }
''' + returned + ANCHOR)
        call = {"irq-network": "let _ = crate::network::config();",
                "irq-storage": "crate::storage::run_irq_guard_probe();",
                "irq-memory": "let _ = crate::memory::allocated_frames();"}[case]
        name = "kernel/src/interrupts.rs"
        after[name] = replace_once(after[name], "        TICKS.fetch_add(1, Ordering::Relaxed);",
            "        TICKS.fetch_add(1, Ordering::Relaxed);\n"
            "        if IRQ_GUARD_ARMED.swap(false, Ordering::AcqRel) { " + call + " }" )
        after[name] += '''
static IRQ_GUARD_ARMED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
pub fn arm_irq_guard_probe() { IRQ_GUARD_ARMED.store(true, Ordering::Release); }
'''
        if case == "irq-storage":
            after["kernel/src/storage.rs"] += '''
pub fn run_irq_guard_probe() { with_storage(|_| ()); }
'''
    patch = []
    for name in names:
        (root / name).write_text(after[name])
        patch.extend(difflib.unified_diff(before[name].splitlines(True), after[name].splitlines(True),
                     fromfile="a/" + name, tofile="b/" + name))
    return "".join(patch)


def validate_log(log: str, case: str) -> None:
    if case not in CASES:
        raise ValueError("unknown IRQ guard case")
    lines = log.replace("\r", "").splitlines()
    normalized = "\n".join(lines)
    window = f"IRQ_GUARD_WINDOW case={case}"
    if sum("IRQ_GUARD_WINDOW" in line for line in lines) != 1:
        raise ValueError("missing, malformed or repeated window")
    if case == "workload":
        matches = RESULT.findall(normalized)
        if len(matches) != 1 or sum("IRQ_GUARD_RESULT" in line for line in lines) != 1:
            raise ValueError("missing, malformed or repeated workload result")
        samples, maximum, irqs = map(int, matches[0])
        if samples != 384 or maximum == 0 or irqs < 3:
            raise ValueError("incorrect workload accounting or no real IRQ progress")
        final = RESULT.search(normalized).group(0)
    elif case == "delayed-allocation":
        matches = DELAYED_RESULT.findall(normalized)
        if len(matches) != 1 or sum("IRQ_GUARD_DELAYED_RESULT" in line for line in lines) != 1:
            raise ValueError("missing, malformed or repeated delayed-allocation result")
        if int(matches[0]) < 3:
            raise ValueError("no real IRQ progress after delayed allocation")
        final = DELAYED_RESULT.search(normalized).group(0)
    elif case == "preempt-copy-failure":
        final = COPY_RESULT
        if sum("IRQ_GUARD_COPY_RESULT" in line for line in lines) != 1:
            raise ValueError("missing, malformed or repeated copy result")
        # The fixture must actually reach production software fault containment.
        faults = [line for line in lines if "USER_FAULT" in line]
        if len(faults) != 1 or not COPY_FAULT.fullmatch(faults[0]):
            raise ValueError("missing exact process containment")
    elif case == "preempt-invalid-frame":
        matches = INVALID_RESULT.findall(normalized)
        if (len(matches) != 1 or sum("IRQ_GUARD_INVALID_RESULT" in line for line in lines) != 1
                or int(matches[0][0]) < 2 or int(matches[0][1]) == 0):
            raise ValueError("missing invalid-frame cleanup or real IRQ measurements")
        final = INVALID_RESULT.search(normalized).group(0)
        records = [line for line in lines if any(marker in line for marker in
                   ("USER_RETURN_REJECTED", "USER_FAULT", "USER_ELF_LOADED", "USER_FRAMES_RECLAIMED"))]
        if len(records) != 8:
            raise ValueError("missing or extra invalid-frame lifecycle evidence")
        for phase, pid in enumerate((2, 3)):
            patterns = [rf"USER_ELF_LOADED pid={pid} root=0x[0-9a-f]+", re.escape(RETURN_REJECTED),
                        rf"USER_FAULT_TERMINATED pid={pid} vector=13 error=0x0 rip=0x[0-9a-f]+ cr2=0x0",
                        rf"USER_FRAMES_RECLAIMED pid={pid} frames=[1-9][0-9]*"]
            if any(not re.fullmatch(pattern, line)
                   for pattern, line in zip(patterns, records[phase * 4:phase * 4 + 4])):
                raise ValueError("incorrect invalid-frame lifecycle order or identity")
    elif case == "heap-coordinator":
        final = HEAP_RESULT
        if sum("IRQ_GUARD_HEAP_RESULT" in line for line in lines) != 1:
            raise ValueError("missing, malformed or repeated heap result")
    else:
        final = HALTS[case]
        if sum("ACCESS_REJECTED" in line for line in lines) != 1:
            raise ValueError("missing or extra scope refusal")
    proofs = ["BOOT_MODE validation", "BOOT_MEMORY_MAP_VALIDATED",
              "EXCEPTION_NESTING_READY policy=halt terminal=double-fault ist_slots=5",
              "EXCEPTION_ENTRY_READY vectors=256 fatal_ist=dedicated", "IRQ_READY",
              "PHYSICAL_ALIAS_POLICY_READY identity=only user_alias=sealed direct=nx",
              "IRQ_HARDWARE_ON", window, final]
    if any(lines.count(proof) != 1 for proof in proofs):
        raise ValueError("missing, embedded or repeated proof")
    positions = [lines.index(proof) for proof in proofs]
    if positions != sorted(positions) or lines[positions[-1]:] != [final]:
        raise ValueError("unordered proof or continued execution")
    if case not in {"preempt-copy-failure", "preempt-invalid-frame", "heap-coordinator"} and lines[positions[-2] + 1:] != [final]:
        raise ValueError("unexpected work between fixture window and result")
    if case == "preempt-copy-failure" and not positions[-2] < lines.index(faults[0]) < positions[-1]:
        raise ValueError("process containment outside fixture window")
    if case == "preempt-invalid-frame" and not positions[-2] < lines.index(records[0]) < lines.index(records[-1]) < positions[-1]:
        raise ValueError("invalid-frame lifecycle outside fixture window")
    if any("REJECTED" in line and not (case in HALTS and line == final
           or case == "preempt-invalid-frame" and line == RETURN_REJECTED) for line in lines):
        raise ValueError("unexpected rejection")
    if any("EXCEPTION" in line and line not in {
               "EXCEPTION_NESTING_READY policy=halt terminal=double-fault ist_slots=5",
               "EXCEPTION_ENTRY_READY vectors=256 fatal_ist=dedicated"}
           for line in lines):
        raise ValueError("unexpected exception record")
    for token in ("_FAILED",
                  "KERNEL PANIC", "BOOTLOADER_PANIC", "GENOS_READY", "USERMODE_READY"):
        if token in log:
            raise ValueError("fault or continuation: " + token)
    if case not in {"preempt-copy-failure", "preempt-invalid-frame"} and "USER_FAULT" in log:
        raise ValueError("unexpected process fault")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--case", choices=CASES, action="append")
    parser.add_argument("--timeout", type=int, default=60)
    options = parser.parse_args()
    if options.timeout <= 0:
        parser.error("positive timeout required")
    source = Path(__file__).resolve().parents[1]
    commit = require_clean_source(source)
    archive = subprocess.check_output(["git", "archive", "--format=tar", commit], cwd=source)
    campaign = source / "build/irq-guards-evidence" / str(time.time_ns())
    campaign.mkdir(parents=True, exist_ok=False)
    for case in options.case or CASES:
        evidence = campaign / case
        evidence.mkdir()
        manifest = {"status": "incomplete", "commit": commit, "case": case, "source_clean": True,
                    "archive_sha256": hashlib.sha256(archive).hexdigest(),
                    "scope": __doc__}
        try:
            manifest.update(environment(firmware_path(), source))
            with tempfile.TemporaryDirectory(prefix="genos-irq-guards-") as temporary:
                root = Path(temporary) / "source"
                root.mkdir()
                with tarfile.open(fileobj=io.BytesIO(archive), mode="r:") as tree:
                    tree.extractall(root, filter="data")
                fixture = patch_fixture(root, case)
                (evidence / "fixture.patch").write_text(fixture)
                manifest["fixture_sha256"] = hashlib.sha256(fixture.encode()).hexdigest()
                with (evidence / "build.log").open("w") as output:
                    subprocess.run(["cargo", "xtask", "build-test"], cwd=root, stdout=output,
                                   stderr=subprocess.STDOUT, check=True, timeout=600)
                manifest["image_sha256"] = hashlib.sha256((root / "build/genos.img").read_bytes()).hexdigest()
                marker = ("IRQ_GUARD_RESULT" if case == "workload" else
                          "IRQ_GUARD_COPY_RESULT" if case == "preempt-copy-failure" else
                          "IRQ_GUARD_INVALID_RESULT" if case == "preempt-invalid-frame" else
                          "IRQ_GUARD_HEAP_RESULT" if case == "heap-coordinator" else
                          "IRQ_GUARD_DELAYED_RESULT" if case == "delayed-allocation" else HALTS[case])
                boot(root, evidence, options.timeout, halt_marker=marker,
                     validate_serial=lambda log: validate_log(log, case))
                manifest["status"] = "passed"
        except BaseException as error:
            manifest.update(status="failed", failure=f"{type(error).__name__}: {error}")
            raise
        finally:
            manifest["files_sha256"] = {str(path.relative_to(evidence)): hashlib.sha256(path.read_bytes()).hexdigest()
                                        for path in sorted(evidence.rglob("*")) if path.is_file()}
            (evidence / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        print(f"IRQ_GUARD_PROBE_OK case={case} evidence={evidence}")


if __name__ == "__main__":
    main()
