//! Real Ring 3 x87/SSE isolation fixture, compiled only for validation images.

use core::arch::global_asm;

use kernel::xstate::State;

use super::{build_process, reclaim_process, run_slice, ProcessEvent, UserProcess};
use crate::{memory, paging};

global_asm!(
    include_str!("xstate_probe.S"),
    user_code = const paging::USER_CODE,
    user_data = const paging::USER_DATA,
    abi_version = const genos_abi::USER_SYSCALL_ABI_VERSION,
    abi_value = const genos_abi::USER_ABI_VERSION,
    ping = const genos_abi::USER_SYSCALL_PING,
    yield_call = const genos_abi::USER_SYSCALL_YIELD,
    exit_call = const genos_abi::USER_SYSCALL_EXIT,
);

unsafe extern "C" {
    static genos_xstate_probe_elf: u8;
    static genos_xstate_probe_elf_end: u8;
}

pub(super) fn run() -> bool {
    let begin = core::ptr::addr_of!(genos_xstate_probe_elf);
    let end = core::ptr::addr_of!(genos_xstate_probe_elf_end);
    // SAFETY: the linked assembly emits these ordered symbols around one
    // immutable ELF fixture; the whole interval is kernel-lifetime rodata.
    let image = unsafe { core::slice::from_raw_parts(begin, end as usize - begin as usize) };
    #[cfg(feature = "memory-test-faults")]
    if !allocation_rollback(image) {
        return false;
    }
    let baseline = memory::allocated_frames();
    let active = super::active_process_count();
    let mut preemptions = 0;
    // Rebuild the same three process identities in the same slots after their
    // exit/fault and reclamation. Fresh initial snapshots must still be zero.
    for round in 0..2 {
        let seeds = [2 + round * 8, 4 + round * 8, 7 + round * 8];
        let mut processes: [Option<UserProcess>; 3] = [None, None, None];
        let mut passed = true;
        for (slot, seed) in seeds.iter().enumerate() {
            match build_process(120 + slot as u8, *seed, image) {
                Ok(process) => {
                    let pattern = State::probe_pattern(*seed);
                    let mmx_pattern = State::probe_mmx_pattern(*seed);
                    let segments = kernel::segments::State::probe_pattern(*seed);
                    // SAFETY: this inactive process owns the mapped data page;
                    // offsets 96..104, 128..192 and 512..1024 fit its 4096 bytes.
                    // No Ring 3 execution or references to these bytes exist.
                    unsafe {
                        core::ptr::write_unaligned(
                            (process.data_frame + 96) as *mut kernel::segments::State,
                            segments,
                        );
                        core::ptr::copy_nonoverlapping(
                            pattern.bytes().as_ptr(),
                            (process.data_frame + 512) as *mut u8,
                            512,
                        );
                        for slot in 0..8 {
                            core::ptr::copy_nonoverlapping(
                                mmx_pattern.bytes().as_ptr().add(32 + slot * 16),
                                (process.data_frame + 128 + slot as u64 * 8) as *mut u8,
                                8,
                            );
                        }
                    }
                    processes[slot] = Some(process);
                }
                Err(_) => passed = false,
            }
        }
        if passed {
            for _ in 0..48 {
                if processes.iter().flatten().all(|process| process.completed) {
                    break;
                }
                for process in processes.iter_mut().flatten() {
                    if !process.completed {
                        run_slice(process);
                        if !matches!(
                            process.event,
                            ProcessEvent::Preempt
                                | ProcessEvent::Yield
                                | ProcessEvent::Exit
                                | ProcessEvent::Fault
                        ) {
                            passed = false;
                            break;
                        }
                    }
                }
                if !passed {
                    break;
                }
            }
            for (slot, process) in processes.iter().flatten().enumerate() {
                preemptions += process.preemptions;
                passed &= observed(process, seeds[slot]);
            }
        }
        // Cleanup is unconditional, including partially constructed fixtures.
        for process in processes.iter_mut().flatten() {
            passed &= reclaim_process(process).is_ok();
        }
        passed &= memory::allocated_frames() == baseline;
        passed &= super::active_process_count() == active;
        if !passed {
            return false;
        }
    }
    crate::serial::println(
        "USER_XSTATE_OK processes=6 rounds=2 components=x87,mmx,xmm0-15,mxcsr syscalls=direct,yield faults=4 fresh=6 reclaimed=true",
    );
    crate::serial::println("USER_XSTATE_PHASES_OK x87_min=2 mmx_min=2 pending_min=1 faults=ud,mf");
    crate::serial::print("USER_XSTATE_PREEMPTIONS count=");
    crate::serial::print_u64(preemptions);
    crate::serial::println("");
    crate::serial::println(
        "USER_CPU_CONTEXT_OK processes=6 selectors=ds,es,fs,gs bases=zero pending_mf=2 fresh=6 reclaimed=true",
    );
    true
}

#[cfg(feature = "memory-test-faults")]
fn allocation_rollback(image: &[u8]) -> bool {
    crate::arch::without_interrupts(|| {
        let baseline = memory::allocated_frames();
        let active = super::active_process_count();
        let mut partial = 0u8;
        // Each process needs ten frames on the reference layout. Keep a
        // bounded ceiling and fail if the cohort cannot be built within it.
        for cutoff in 0..64 {
            let mut processes: [Option<UserProcess>; 3] = [None, None, None];
            let mut built = 0;
            let mut passed = true;
            memory::fail_after(Some(cutoff));
            for (slot, destination) in processes.iter_mut().enumerate() {
                match build_process(120 + slot as u8, 2, image) {
                    Ok(process) => {
                        passed &= State::initial().matches_saved(process.xstate.bytes());
                        *destination = Some(process);
                        built += 1;
                    }
                    Err(error) => {
                        passed &= matches!(error, super::ProcessBuildError::Paging);
                        break;
                    }
                }
            }
            memory::fail_after(None);
            // Retire every successfully built peer even when a later peer
            // exhausts its budget or an initial-state comparison fails.
            for process in processes.iter_mut().flatten() {
                passed &= reclaim_process(process).is_ok();
            }
            if !passed
                || memory::allocated_frames() != baseline
                || super::active_process_count() != active
            {
                return false;
            }
            if built == 3 {
                if partial != 0b111 {
                    return false;
                }
                crate::serial::println("USER_XSTATE_ROLLBACK_OK partial=0,1,2 reclaimed=true");
                return true;
            }
            partial |= 1 << built;
        }
        false
    })
}

fn observed(process: &UserProcess, seed: u64) -> bool {
    let pattern = State::probe_pattern(seed);
    let mmx_pattern = State::probe_mmx_pattern(seed);
    // SAFETY: run_slice returned to kernel mappings with this process inactive;
    // its data page is live and private until the unconditional reclamation.
    // The fixture uses only these bounded offsets inside that page.
    let data = unsafe { core::slice::from_raw_parts(process.data_frame as *const u8, 4096) };
    let completion = if seed & 1 == 1 {
        process.event == ProcessEvent::Fault
            && process.fault_vector == 16
            && process.fault_error == 0
            && process.fault_address == 0
    } else if seed & 2 != 0 {
        process.event == ProcessEvent::Fault
            && process.fault_vector == 6
            && process.fault_error == 0
            && process.fault_address == 0
    } else {
        process.event == ProcessEvent::Exit && process.exit_code == 0
    };
    let initial = State::initial().matches_saved(&data[1024..1536]);
    let x87 = pattern.matches_saved(&data[1536..2048]);
    let mmx = mmx_pattern.matches_saved_mmx(&data[2048..2560]);
    let pending = seed & 1 == 1;
    let progress = |offset: usize, minimum| {
        let start = u64::from_le_bytes(data[offset..offset + 8].try_into().unwrap());
        let end = u64::from_le_bytes(data[offset + 8..offset + 16].try_into().unwrap());
        end.checked_sub(start).is_some_and(|count| count >= minimum)
    };
    let phases = progress(192, 2) && progress(208, 2) && (!pending || progress(224, 1));
    let captured = if pending {
        let saved = process.xstate.bytes();
        let status = u16::from_le_bytes([saved[2], saved[3]]);
        saved[..2] == 0x037eu16.to_le_bytes()
            && status & 0x81 == 0x81 // invalid-operation and exception-summary bits
            && saved[24..28] == mmx_pattern.bytes()[24..28]
            && saved[160..416] == mmx_pattern.bytes()[160..416]
            && process.xstate.matches_saved(&data[2576..3088])
            && process.xstate.matches_saved(&data[3088..3600])
    } else {
        mmx_pattern.matches_saved_mmx(process.xstate.bytes())
    };
    let segment_pattern = kernel::segments::State::probe_pattern(seed);
    let segments = kernel::segments::State::initial().matches_saved(&data[64..72])
        && segment_pattern.matches_saved(&data[72..80])
        && segment_pattern.matches_saved(&data[80..88])
        && (!pending || segment_pattern.matches_saved(&data[88..96]))
        && process.segments == segment_pattern;
    let passed = process.completed
        && completion
        && process.preemptions >= if pending { 5 } else { 4 }
        && process.yields == if pending { 3 } else { 2 }
        && data[2560..2568] == 1u64.to_le_bytes()
        && initial
        && x87
        && mmx
        && captured
        && phases
        && segments;
    if !passed {
        // One bounded diagnostic per failed process, before unconditional
        // cleanup. Do not dump register payloads or turn a mismatch into success.
        crate::serial::print("USER_XSTATE_MISMATCH pid=");
        crate::serial::print_u64(u64::from(process.pid));
        for (label, value) in [
            (" completed=", u64::from(process.completed && completion)),
            (" preemptions=", process.preemptions),
            (" yields=", u64::from(process.yields)),
            (" initial=", u64::from(initial)),
            (" x87=", u64::from(x87)),
            (" mmx=", u64::from(mmx)),
            (" captured=", u64::from(captured)),
            (" phases=", u64::from(phases)),
            (" segments=", u64::from(segments)),
        ] {
            crate::serial::print(label);
            crate::serial::print_u64(value);
        }
        crate::serial::println("");
    }
    passed
}
