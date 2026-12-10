//! Validation of authenticated interrupt delivery without a parked input call.
use super::*;

const TASK: u32 = 0x1a00;
const ARM: u64 = genos_abi::USER_CONSOLE_INTERRUPT_ARM;
const TAKE: u64 = genos_abi::USER_CONSOLE_INTERRUPT_TAKE;
const DISARM: u64 = genos_abi::USER_CONSOLE_INTERRUPT_DISARM;
const DENIED: u64 = genos_abi::USER_ERROR_INVALID_ARGUMENT;

fn check(condition: bool) {
    if !condition {
        fail("CONSOLE_INTERRUPT_PROBE_FAILED");
    }
}

fn control(manager: &mut ProcessManager, index: usize, handle: u64, operation: u64) -> u64 {
    manager.complete_console_interrupt(index, handle, operation);
    manager.slots[index].as_ref().unwrap().process.context.rax
}

fn cancel(manager: &mut ProcessManager) {
    check(
        manager
            .deliver_console_input(InputEvent::Key(KeyEvent::Cancel))
            .unwrap()
            .is_none(),
    );
}

fn reclaimed(manager: &ProcessManager, frames: u64, active: u8) {
    check(manager.live_count() == 0 && manager.streams.live_streams() == 0);
    check(manager.slots.iter().all(Option::is_none));
    check(manager.unified_handle_table_is_authoritative());
    check(memory::allocated_frames() == frames && active_process_count() == active);
    check(!manager.console_interrupt_armed());
}

pub(super) fn run() {
    arch::without_interrupts(|| {
        let baseline = memory::allocated_frames();
        let active = active_process_count();
        let mut manager = ProcessManager::new();
        check(manager.spawn_shell(TASK).is_ok());
        check(manager.spawn_shell(TASK + 1).is_ok());
        let handle = manager.slots[0].as_ref().unwrap().process.console_handle;
        let foreign = manager.slots[1].as_ref().unwrap().process.console_handle;
        let lifecycle = manager.slots[0].as_ref().unwrap().process.lifecycle_handle;
        let frames = memory::allocated_frames();
        for invalid in [0, handle ^ 1, foreign, lifecycle] {
            check(control(&mut manager, 0, invalid, ARM) == DENIED);
            check(!manager.console_interrupt_armed());
        }
        check(control(&mut manager, 0, handle, u64::MAX) == DENIED);
        check(control(&mut manager, 0, handle, TAKE) == DENIED);
        for (kind, rights) in [
            (HandleKind::File, HANDLE_RIGHT_USE),
            (HandleKind::Console, 0),
        ] {
            {
                let owner = manager.slots[0].as_mut().unwrap();
                check(owner.handles.unregister(handle, HandleKind::Console));
                check(owner.handles.register(handle, kind, rights));
            }
            check(control(&mut manager, 0, handle, ARM) == DENIED);
            check(!manager.console_interrupt_armed());
            {
                let owner = manager.slots[0].as_mut().unwrap();
                check(owner.handles.unregister(handle, kind));
                check(
                    owner
                        .handles
                        .register(handle, HandleKind::Console, HANDLE_RIGHT_USE),
                );
            }
        }
        check(manager.unified_handle_table_is_authoritative());
        check(control(&mut manager, 0, handle, ARM) == 0);
        // A second independently authenticated shell cannot steal the arm.
        check(control(&mut manager, 1, foreign, ARM) == DENIED);
        check(control(&mut manager, 1, foreign, TAKE) == DENIED);
        check(control(&mut manager, 1, foreign, DISARM) == 0);
        check(manager.console_interrupt_armed());
        for state in [ManagedState::Ready, ManagedState::Sleeping] {
            {
                let owner = manager.slots[0].as_mut().unwrap();
                owner.state = state;
                check(owner.pending_input.is_none() && owner.blocked_on == BlockReason::None);
            }
            check(
                manager
                    .deliver_console_input(InputEvent::Key(KeyEvent::Char(b'x')))
                    .unwrap()
                    .is_none(),
            );
            check(control(&mut manager, 0, handle, TAKE) == 0);
            for _ in 0..64 {
                cancel(&mut manager);
            }
            check(control(&mut manager, 0, handle, ARM) == DENIED);
            check(control(&mut manager, 0, foreign, DISARM) == DENIED);
            check(control(&mut manager, 0, handle, TAKE) == 1);
            check(control(&mut manager, 0, handle, TAKE) == 0);
            let owner = manager.slots[0].as_ref().unwrap();
            check(owner.state == state && owner.pending_input.is_none());
            check(owner.blocked_on == BlockReason::None);
        }
        cancel(&mut manager);
        check(control(&mut manager, 0, handle, DISARM) == 0);
        check(control(&mut manager, 0, handle, DISARM) == 0);
        check(control(&mut manager, 0, handle, TAKE) == DENIED);
        cancel(&mut manager);
        check(control(&mut manager, 0, handle, ARM) == 0);
        check(control(&mut manager, 0, handle, TAKE) == 0);
        check(memory::allocated_frames() == frames);
        check(manager.unified_handle_table_is_authoritative());
        cancel(&mut manager);
        check(manager.kill(TASK).is_ok());
        {
            let owner = manager.slots[0].as_ref().unwrap();
            check(owner.resources_are_revoked() && !owner.console_interrupt.armed());
        }
        check(control(&mut manager, 0, handle, TAKE) == DENIED);
        check(manager.wait(TASK).is_ok());
        check(manager.spawn_shell(TASK).is_ok());
        let replacement = manager.slots[0].as_ref().unwrap().process.console_handle;
        check(replacement != handle);
        check(control(&mut manager, 0, handle, ARM) == DENIED);
        check(control(&mut manager, 0, replacement, TAKE) == DENIED);
        check(control(&mut manager, 0, replacement, ARM) == 0);
        check(control(&mut manager, 0, replacement, TAKE) == 0);
        check(manager.kill(TASK).is_ok() && manager.wait(TASK).is_ok());
        check(manager.kill(TASK + 1).is_ok() && manager.wait(TASK + 1).is_ok());
        reclaimed(&manager, baseline, active);

        // Exercise the ordinary exit/fault convergence with an armed pending
        // latch. These are real address spaces and reclamation paths; this
        // fixture injects terminal state rather than executing a CPU fault.
        for state in [
            ManagedState::Exited,
            ManagedState::Faulted,
            ManagedState::Killed,
        ] {
            for _ in 0..4 {
                check(manager.spawn_shell(TASK).is_ok());
                let handle = manager.slots[0].as_ref().unwrap().process.console_handle;
                check(control(&mut manager, 0, handle, ARM) == 0);
                cancel(&mut manager);
                if state == ManagedState::Killed {
                    check(manager.kill(TASK).is_ok());
                } else {
                    let owner = manager.slots[0].as_mut().unwrap();
                    owner.process.completed = true;
                    owner.process.exit_code = if state == ManagedState::Faulted {
                        139
                    } else {
                        0
                    };
                    owner.process.event = if state == ManagedState::Faulted {
                        ProcessEvent::Fault
                    } else {
                        ProcessEvent::Exit
                    };
                    manager.complete_terminal(0, state);
                }
                let owner = manager.slots[0].as_ref().unwrap();
                check(owner.resources_are_revoked() && !owner.console_interrupt.armed());
                check(!manager.console_interrupt_armed());
                check(manager.wait(TASK).is_ok());
                reclaimed(&manager, baseline, active);
            }
        }
        crate::serial::println(
            "CONSOLE_INTERRUPT_READY authenticated=true coalesced=true lifecycle=true reclaimed=true",
        );
    });
}
