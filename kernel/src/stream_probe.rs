//! Validation-only stream syscall, scheduler and physical reclamation fixture.

use core::arch::global_asm;

use super::{build_process, ManagedProcess, ManagedState, ProcessManager};
use crate::{memory, paging};

global_asm!(
    include_str!("stream_probe.S"),
    user_code = const paging::USER_CODE,
    user_data = const paging::USER_DATA,
);

unsafe extern "C" {
    static genos_stream_probe_elf: u8;
    static genos_stream_probe_elf_end: u8;
}

pub(super) fn run() -> bool {
    let begin = core::ptr::addr_of!(genos_stream_probe_elf);
    let end = core::ptr::addr_of!(genos_stream_probe_elf_end);
    // SAFETY: linked ordered symbols enclose immutable kernel-lifetime ELF bytes.
    // The production loader validates them before any user execution.
    let image = unsafe { core::slice::from_raw_parts(begin, end as usize - begin as usize) };
    let baseline = memory::allocated_frames();
    let active = super::active_process_count();
    let mut manager = ProcessManager::new();
    let mut passed = file_empty_io(&mut manager, image);
    passed &= cleanup(&mut manager);
    passed &= memory::allocated_frames() == baseline && super::active_process_count() == active;
    if passed {
        crate::serial::println("USER_FILE_EMPTY_IO_OK authority=true requests=0 reclaimed=true");
        passed = install(&mut manager, image, 0, 0);
    }
    if passed {
        passed = finish(&mut manager, 0);
    }
    passed &= cleanup(&mut manager);
    passed &= memory::allocated_frames() == baseline && super::active_process_count() == active;
    if passed {
        passed = pool_exhaustion(&mut manager, image);
    }
    passed &= cleanup(&mut manager);
    passed &= memory::allocated_frames() == baseline && super::active_process_count() == active;
    if passed {
        passed = supervisor_cleanup(&mut manager, image);
    }
    passed &= cleanup(&mut manager);
    passed &= memory::allocated_frames() == baseline && super::active_process_count() == active;
    // Real blocked read/write waits, each terminal cause, and exact completion.
    for scenario in 0..11 {
        if passed {
            passed = lifecycle(&mut manager, image, scenario);
            if !passed {
                crate::serial::print("USER_STREAMS_SCENARIO_FAILED scenario=");
                crate::serial::print_u64(scenario);
                crate::serial::println("");
            }
        }
        passed &= cleanup(&mut manager);
        passed &= manager.streams.live_streams() == 0;
        passed &= memory::allocated_frames() == baseline && super::active_process_count() == active;
    }
    if passed {
        crate::serial::println("USER_STREAMS_READY partial=true copy_atomic=true waits=true canceled=true peers=true exhausted=true reclaimed=true");
    } else {
        crate::serial::println("USER_STREAMS_FAILED");
    }
    passed
}

fn file_empty_io(manager: &mut ProcessManager, image: &[u8]) -> bool {
    use genos_abi::{
        USER_ERROR_INVALID_ARGUMENT as INVALID, USER_FILE_KIND_DIRECTORY, USER_FILE_KIND_REGULAR,
        USER_FILE_RIGHT_READ as READ, USER_FILE_RIGHT_WRITE as WRITE,
    };
    if !install(manager, image, 0, 7) {
        return false;
    }
    let mut cases = [(0, INVALID, INVALID); 8];
    let owner = manager.slots[0].as_mut().unwrap();
    // Close/reuse the first slot so the last matrix row contains a real stale
    // token while all four file slots are occupied again.
    let info = super::FileOpenInfo {
        size: kernel::vfs::MAX_FILE_BYTES as u64,
        kind: USER_FILE_KIND_REGULAR,
    };
    let path = kernel::console_text::FixedText::from_str("/USER/Q");
    let stale = owner.allocate_file_handle(path, info, READ, None).unwrap();
    assert!(owner.close_file_handle(stale));
    for (index, rights, kind, read, write) in [
        (0, READ | WRITE, USER_FILE_KIND_REGULAR, 0, 0),
        (1, READ, USER_FILE_KIND_REGULAR, 0, INVALID),
        (2, WRITE, USER_FILE_KIND_REGULAR, INVALID, 0),
        (3, READ, USER_FILE_KIND_DIRECTORY, INVALID, INVALID),
    ] {
        let handle = owner
            .allocate_file_handle(path, super::FileOpenInfo { kind, ..info }, rights, None)
            .unwrap();
        assert!(owner
            .file_handles
            .advance(handle, rights, info.size, &owner.handles));
        cases[index] = (handle, read, write);
    }
    // A real non-file registry entry, a foreign PID token, zero and stale.
    assert!(owner.handles.register(
        0x55,
        kernel::capability::HandleKind::Console,
        super::HANDLE_RIGHT_USE
    ));
    cases[4].0 = 0x55;
    cases[5].0 = cases[0].0 ^ (1 << 56);
    cases[7].0 = stale;
    let before = owner.allocate_request_id().unwrap();
    for (index, (handle, read, write)) in cases.into_iter().enumerate() {
        put(manager, 0, 128 + index as u64 * 24, handle);
        put(manager, 0, 136 + index as u64 * 24, read);
        put(manager, 0, 144 + index as u64 * 24, write);
    }
    let passed = finish(manager, 0);
    let owner = manager.slots[0].as_mut().unwrap();
    passed
        && owner.allocate_request_id() == Some(before + 1)
        && owner.pending_file_read.is_none()
        && owner.pending_file_write.is_none()
        && owner.file_handles.is_empty()
        && owner.handles.is_empty()
}

fn install(manager: &mut ProcessManager, image: &[u8], index: usize, mode: u64) -> bool {
    let Ok(key) = manager.allocate_key(index) else {
        return false;
    };
    let Ok(mut process) = build_process(140 + index as u8, mode, image) else {
        return false;
    };
    process.profile = kernel::sandbox::Profile::Console;
    manager.slots[index] = Some(ManagedProcess::new(key, 500 + index as u32, None, process));
    true
}

fn put(manager: &ProcessManager, index: usize, offset: u64, value: u64) {
    let process = &manager.slots[index].as_ref().unwrap().process;
    assert!(offset <= 4096 - 8);
    // SAFETY: inactive fixture owns its private live data frame. The checked
    // eight-byte interval is within the page, with no concurrent user access.
    unsafe { core::ptr::write_unaligned((process.data_frame + offset) as *mut u64, value) };
}

fn finish(manager: &mut ProcessManager, index: usize) -> bool {
    for tick in 0..128 {
        manager.poll(tick);
        if manager.slots[index].as_ref().unwrap().process.completed {
            let managed = manager.slots[index].as_ref().unwrap();
            let passed = managed.state == ManagedState::Exited && managed.process.exit_code == 0;
            if !passed {
                crate::serial::print("USER_STREAMS_PROCESS_FAILED slot=");
                crate::serial::print_u64(index as u64);
                crate::serial::print(" vector=");
                crate::serial::print_u64(u64::from(managed.process.fault_vector));
                crate::serial::print(" step=");
                crate::serial::print_u64(managed.process.context.rbp);
                crate::serial::print(" result=");
                crate::serial::print_hex(managed.process.context.rax);
                crate::serial::print(" rip=");
                crate::serial::print_hex(managed.process.context.rip);
                crate::serial::println("");
            }
            return passed;
        }
    }
    false
}

fn cleanup(manager: &mut ProcessManager) -> bool {
    let mut passed = true;
    for index in 0..manager.slots.len() {
        let Some(managed) = manager.slots[index].as_ref() else {
            continue;
        };
        let task = managed.task_id;
        if !managed.process.completed {
            passed &= manager.kill(task).is_ok();
        }
        passed &= manager.wait(task).is_ok();
    }
    passed && manager.unified_handle_table_is_authoritative()
}

fn lifecycle(manager: &mut ProcessManager, image: &[u8], scenario: u64) -> bool {
    // 0..5: empty readers/full writers observing exit, fault, kill.
    // 6: cancel; 7: timeout; 8: local close/reuse; 9: data wake; 10: space wake.
    let writer = (3..6).contains(&scenario) || scenario == 10;
    if !install(manager, image, 0, 1) || !install(manager, image, 1, 2) {
        return false;
    }
    manager.complete_stream_create(0, paging::USER_DATA + 128, 16);
    if manager.slots[0].as_ref().unwrap().process.context.rax != 0 {
        return false;
    }
    let process = &manager.slots[0].as_ref().unwrap().process;
    // SAFETY: create succeeded and wrote exactly these sixteen private data
    // bytes while Ring 3 was inactive; the process owns the frame until cleanup.
    let (read, write) = unsafe {
        (
            core::ptr::read_unaligned((process.data_frame + 128) as *const u64),
            core::ptr::read_unaligned((process.data_frame + 136) as *const u64),
        )
    };
    if writer {
        let mut data = super::FileWriteBuffer::empty();
        data.buffer_mut()[..32].fill(0x5a);
        assert!(data.set_len(32));
        manager.complete_stream_write(0, write, data);
        if manager.slots[0].as_ref().unwrap().process.context.rax != 32 {
            return false;
        }
    }
    let peer_key = manager.slots[1].as_ref().unwrap().key;
    let Some(control) = manager.slots[0]
        .as_mut()
        .unwrap()
        .allocate_process_handle(peer_key)
    else {
        return false;
    };
    if scenario == 0 && !denied_authority(manager, control, write) {
        return false;
    }
    put(manager, 0, 96, control);
    put(manager, 0, 104, if writer { read } else { write });
    let handle = if writer { write } else { read };
    put(manager, 0, 64, handle);
    let expected = match scenario {
        0..=2 => 2,
        3..=5 => 3,
        6 => genos_abi::USER_ERROR_CANCELED,
        7 => genos_abi::USER_ERROR_TIMED_OUT,
        8 => 4,
        _ => 1,
    };
    put(manager, 0, 80, expected);
    // Keep the peer dormant until the Ring 3 waiter really parks.
    manager.slots[1].as_mut().unwrap().state = ManagedState::Waiting;
    for _ in 0..16 {
        manager.poll(0);
        if manager.slots[0].as_ref().unwrap().state == ManagedState::Waiting {
            break;
        }
    }
    if manager.slots[0].as_ref().unwrap().state != ManagedState::Waiting {
        return false;
    }
    match scenario {
        0 | 1 | 3 | 4 => {
            let peer = manager.slots[1].as_mut().unwrap();
            peer.process.context.rdi = if scenario == 1 || scenario == 4 { 3 } else { 4 };
            peer.state = ManagedState::Ready;
            for _ in 0..16 {
                manager.poll(0);
                if manager.slots[1].as_ref().unwrap().process.completed {
                    break;
                }
            }
            let peer = manager.slots[1].as_ref().unwrap();
            if !peer.process.completed
                || peer.state
                    != if scenario == 1 || scenario == 4 {
                        ManagedState::Faulted
                    } else {
                        ManagedState::Exited
                    }
            {
                return false;
            }
        }
        2 | 5 => {
            if manager.kill(501).is_err() {
                return false;
            }
        }
        6 => {
            let target = manager.slots[0].as_ref().unwrap().key;
            let Some(handle) = manager.slots[1]
                .as_mut()
                .unwrap()
                .allocate_process_handle(target)
            else {
                return false;
            };
            put(manager, 1, 64, handle);
            let peer = manager.slots[1].as_mut().unwrap();
            peer.process.context.rdi = 6;
            peer.state = ManagedState::Ready;
            for _ in 0..16 {
                manager.poll(0);
                if manager.slots[0]
                    .as_ref()
                    .unwrap()
                    .pending_stream_wait
                    .is_none()
                {
                    break;
                }
            }
            if manager.slots[0]
                .as_ref()
                .unwrap()
                .pending_stream_wait
                .is_some()
                || manager.slots[1].as_ref().unwrap().process.context.rax != 0
            {
                return false;
            }
            // Replay cannot consume a later wait or produce another success.
            manager.complete_stream_cancel(1, handle);
            if manager.slots[1].as_ref().unwrap().process.context.rax
                != genos_abi::USER_ERROR_WOULD_BLOCK
            {
                return false;
            }
            manager.slots[1].as_mut().unwrap().process.context.rax = 0;
            if !finish(manager, 1) {
                return false;
            }
        }
        7 => manager.wake_stream_waiters(100),
        8 => {
            manager.complete_stream_close(0, handle);
            manager.wake_stream_waiters(0);
            manager.complete_stream_create(1, paging::USER_DATA + 128, 16);
            if manager.slots[1].as_ref().unwrap().process.context.rax != 0 {
                return false;
            }
            manager.slots[1].as_mut().unwrap().state = ManagedState::Waiting;
        }
        10 => {
            manager.complete_stream_read(1, read, paging::USER_DATA + 256, 1);
            if manager.slots[1].as_ref().unwrap().process.context.rax != 1 {
                return false;
            }
            manager.slots[1].as_mut().unwrap().state = ManagedState::Waiting;
        }
        _ => {
            let mut data = super::FileWriteBuffer::empty();
            data.buffer_mut()[0] = 0x42;
            assert!(data.set_len(1));
            manager.complete_stream_write(1, write, data);
            if manager.slots[1].as_ref().unwrap().process.context.rax != 1 {
                return false;
            }
            manager.slots[1].as_mut().unwrap().state = ManagedState::Waiting;
        }
    }
    manager.wake_stream_waiters(0);
    // Closing local authority may set the current context result; the pending
    // wait must still deliver Closed once, after the actual registry mutation.
    let passed = finish(manager, 0);
    if passed && scenario < 6 {
        // The capability still names the exact departed incarnation: it cannot
        // grant stream authority to a dead process after waiter completion.
        manager.complete_stream_grant(0, control, handle);
        return manager.slots[0].as_ref().unwrap().process.context.rax
            == genos_abi::USER_ERROR_INVALID_ARGUMENT;
    }
    passed
}

// Exhaust the global pool using every admitted per-process budget, then prove
// rejected create leaves all existing registries authoritative and cleanup exact.
fn pool_exhaustion(manager: &mut ProcessManager, image: &[u8]) -> bool {
    let mut readers = [0; 2];
    for index in 0..4 {
        if !install(manager, image, index, 2) {
            return false;
        }
        for reader in &mut readers {
            manager.complete_stream_create(index, paging::USER_DATA + 128, 16);
            if manager.slots[index].as_ref().unwrap().process.context.rax != 0 {
                return false;
            }
            if index == 0 {
                let frame = manager.slots[0].as_ref().unwrap().process.data_frame;
                // SAFETY: successful creation wrote this private inactive page;
                // the eight-byte read stays within its live owned frame.
                *reader = unsafe { core::ptr::read_unaligned((frame + 128) as *const u64) };
            }
        }
    }
    if manager.streams.live_streams() != 8 || !manager.unified_handle_table_is_authoritative() {
        return false;
    }
    // Retain both pipes through their writers, but free owner0's admission
    // budget. The next rejection must therefore come from the global pool.
    let owner = super::stream_owner(manager.slots[0].as_ref().unwrap().key);
    for handle in readers {
        manager.complete_stream_close(0, handle);
    }
    if manager.streams.owner_end_count(owner) != 2 {
        return false;
    }
    manager.complete_stream_create(0, paging::USER_DATA + 128, 16);
    manager.slots[0].as_ref().unwrap().process.context.rax == genos_abi::USER_ERROR_UNAVAILABLE
        && manager.streams.live_streams() == 8
        && manager.unified_handle_table_is_authoritative()
}

fn denied_authority(manager: &mut ProcessManager, control: u64, stream: u64) -> bool {
    let denied = genos_abi::USER_ERROR_INVALID_ARGUMENT;
    manager.slots[1].as_mut().unwrap().process.profile = kernel::sandbox::Profile::ArgumentReader;
    manager.complete_stream_grant(0, control, stream);
    manager.slots[1].as_mut().unwrap().process.profile = kernel::sandbox::Profile::Console;
    if manager.slots[0].as_ref().unwrap().process.context.rax != denied
        || !manager.slots[0].as_ref().unwrap().handles.contains(stream)
    {
        return false;
    }
    manager.complete_stream_grant(0, 1, stream);
    if manager.slots[0].as_ref().unwrap().process.context.rax != denied {
        return false;
    }
    manager.complete_stream_cancel(0, 1);
    if manager.slots[0].as_ref().unwrap().process.context.rax != denied {
        return false;
    }
    // A valid process handle copied into another caller's numeric argument
    // conveys no authority because that caller's registry lacks it.
    manager.complete_stream_cancel(1, control);
    if manager.slots[1].as_ref().unwrap().process.context.rax != denied {
        return false;
    }
    manager.complete_stream_grant(1, control, stream);
    if manager.slots[1].as_ref().unwrap().process.context.rax != denied {
        return false;
    }
    let managed = manager.slots[0].as_mut().unwrap();
    let kind = kernel::capability::HandleKind::Process;
    if !managed.handles.unregister(control, kind) || !managed.handles.register(control, kind, 0) {
        return false;
    }
    manager.complete_stream_grant(0, control, stream);
    let mut passed = manager.slots[0].as_ref().unwrap().process.context.rax == denied;
    manager.complete_stream_cancel(0, control);
    passed &= manager.slots[0].as_ref().unwrap().process.context.rax == denied;
    let managed = manager.slots[0].as_mut().unwrap();
    passed &= managed.handles.unregister(control, kind);
    passed &= managed.handles.register(control, kind, 1);
    passed && manager.unified_handle_table_is_authoritative()
}

fn supervisor_cleanup(manager: &mut ProcessManager, image: &[u8]) -> bool {
    for index in 0..3 {
        if !install(manager, image, index, 2) {
            return false;
        }
        manager.complete_stream_create(index, paging::USER_DATA + 128, 16);
        if manager.slots[index].as_ref().unwrap().process.context.rax != 0 {
            return false;
        }
    }
    let parent = manager.slots[0].as_ref().unwrap().key;
    manager.slots[0].as_mut().unwrap().supervisor = true;
    manager.slots[1].as_mut().unwrap().parent_key = Some(parent);
    if manager.kill(500).is_err() {
        return false;
    }
    // The child is removed by supervisor teardown. The unrelated incarnation
    // retains its own pair and exact registry until its independent cleanup.
    manager.slots[1].is_none()
        && manager.slots[2]
            .as_ref()
            .is_some_and(|managed| !managed.process.completed)
        && manager.streams.live_streams() == 1
        && manager.unified_handle_table_is_authoritative()
}
