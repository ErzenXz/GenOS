//! Actual manager/address-space mode authority and cleanup checks.
//! Exit/fault terminal events below are injected, not executed CPU faults.
use super::*;

const TASK: u32 = 0x1b00;
const GET: u64 = genos_abi::USER_CONSOLE_MODE_GET;
const SET: u64 = genos_abi::USER_CONSOLE_MODE_SET;
const DENIED: u64 = genos_abi::USER_ERROR_INVALID_ARGUMENT;
const DEFAULT: u64 = genos_abi::USER_CONSOLE_MODE_ECHO;

fn check(condition: bool) {
    if !condition {
        fail("CONSOLE_MODE_PROBE_FAILED");
    }
}

fn control(manager: &mut ProcessManager, index: usize, handle: u64, op: u64, mode: u64) -> u64 {
    manager.complete_console_mode(index, handle, op, mode);
    manager.slots[index].as_ref().unwrap().process.context.rax
}

fn unchanged(manager: &ProcessManager, bits: u64, owner: Option<ProcessKey>) {
    check(manager.console_mode.bits() == bits && manager.console_mode.owner() == owner);
}

fn reclaimed(manager: &ProcessManager, frames: u64, active: u8) {
    check(manager.live_count() == 0 && manager.streams.live_streams() == 0);
    check(manager.slots.iter().all(Option::is_none));
    check(manager.unified_handle_table_is_authoritative());
    check(memory::allocated_frames() == frames && active_process_count() == active);
    unchanged(manager, DEFAULT, None);
    check(!manager.console_interrupt_armed());
}

fn input_wait(manager: &mut ProcessManager, index: usize) {
    manager.block_input(
        index,
        PendingInput {
            address: paging::USER_DATA + 0x300,
            length: core::mem::size_of::<UserInputEvent>() as u64,
            mask: genos_abi::USER_INPUT_MASK_KEYBOARD,
            deadline: None,
        },
    );
}

pub(super) fn run() {
    arch::without_interrupts(|| {
        let baseline = memory::allocated_frames();
        let active = active_process_count();
        let mut manager = ProcessManager::new();
        check(manager.spawn_shell(TASK).is_ok());
        check(manager.spawn_shell(TASK + 1).is_ok());
        check(manager.spawn_init(TASK + 2, true).is_ok());
        let handle = manager.slots[0].as_ref().unwrap().process.console_handle;
        let foreign = manager.slots[1].as_ref().unwrap().process.console_handle;
        let lifecycle = manager.slots[0].as_ref().unwrap().process.lifecycle_handle;
        let key = manager.slots[0].as_ref().unwrap().key;
        let frames = memory::allocated_frames();
        check(control(&mut manager, 0, handle, GET, 0) == DEFAULT);
        unchanged(&manager, DEFAULT, None);
        for invalid in [0, handle ^ 1, foreign, lifecycle] {
            for op in [GET, SET] {
                check(control(&mut manager, 0, invalid, op, 0) == DENIED);
                unchanged(&manager, DEFAULT, None);
            }
        }
        for (op, bits) in [(u64::MAX, 0), (GET, 1), (SET, 4), (SET, u64::MAX)] {
            check(control(&mut manager, 0, handle, op, bits) == DENIED);
            unchanged(&manager, DEFAULT, None);
        }
        for (kind, rights) in [
            (HandleKind::File, HANDLE_RIGHT_USE),
            (HandleKind::Console, 0),
        ] {
            {
                let owner = manager.slots[0].as_mut().unwrap();
                check(owner.handles.unregister(handle, HandleKind::Console));
                check(owner.handles.register(handle, kind, rights));
            }
            for op in [GET, SET] {
                check(control(&mut manager, 0, handle, op, 0) == DENIED);
                unchanged(&manager, DEFAULT, None);
            }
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
        // A nonconsole process cannot use another process's genuine handle.
        check(!manager.slots[2].as_ref().unwrap().console_process);
        // A non-pipeline child must not occupy the single input destination
        // between a prompt wakeup and the shell's next wait.
        input_wait(&mut manager, 2);
        check(manager.slots[2].as_ref().unwrap().pending_input.is_none());
        check(control(&mut manager, 2, handle, SET, 0) == DENIED);
        unchanged(&manager, DEFAULT, None);

        // A pending keyboard wait and a separately armed latch each prevent
        // acquisition before any mode state is changed.
        input_wait(&mut manager, 1);
        check(control(&mut manager, 0, handle, SET, 0) == DENIED);
        unchanged(&manager, DEFAULT, None);
        {
            let other = manager.slots[1].as_mut().unwrap();
            other.pending_input = None;
            other.blocked_on = BlockReason::None;
            other.state = ManagedState::Ready;
        }
        manager.complete_console_interrupt(1, foreign, genos_abi::USER_CONSOLE_INTERRUPT_ARM);
        check(manager.slots[1].as_ref().unwrap().process.context.rax == 0);
        check(control(&mut manager, 0, handle, SET, 0) == DENIED);
        unchanged(&manager, DEFAULT, None);
        manager.complete_console_interrupt(1, foreign, genos_abi::USER_CONSOLE_INTERRUPT_DISARM);

        for bits in 0..=3 {
            check(control(&mut manager, 0, handle, SET, bits) == 0);
            check(control(&mut manager, 0, handle, GET, 0) == bits);
            check(control(&mut manager, 1, foreign, SET, bits) == DENIED);
            unchanged(&manager, bits, Some(key));
            manager.complete_console_interrupt(1, foreign, genos_abi::USER_CONSOLE_INTERRUPT_ARM);
            check(manager.slots[1].as_ref().unwrap().process.context.rax == DENIED);
            input_wait(&mut manager, 1);
            let other = manager.slots[1].as_ref().unwrap();
            check(other.state == ManagedState::Ready && other.pending_input.is_none());
        }
        // Inject an already parked foreign waiter to exercise routing itself,
        // independently of the admission guard checked above.
        {
            let other = manager.slots[1].as_mut().unwrap();
            other.state = ManagedState::Waiting;
            other.blocked_on = BlockReason::Input;
            other.pending_input = Some(PendingInput {
                deadline: None,
                address: paging::USER_DATA + 0x300,
                length: core::mem::size_of::<UserInputEvent>() as u64,
                mask: genos_abi::USER_INPUT_MASK_KEYBOARD,
            });
        }
        check(
            manager
                .deliver_console_input(InputEvent::Key(KeyEvent::Char(b'X')))
                .unwrap()
                .is_none(),
        );
        {
            let other = manager.slots[1].as_mut().unwrap();
            check(other.pending_input.is_some() && other.state == ManagedState::Waiting);
            other.pending_input = None;
            other.blocked_on = BlockReason::None;
            other.state = ManagedState::Ready;
        }
        let timed = PendingInput {
            address: paging::USER_DATA + 0x300,
            length: core::mem::size_of::<UserInputEvent>() as u64,
            mask: genos_abi::USER_INPUT_MASK_KEYBOARD,
            deadline: Some(10),
        };
        manager.block_input(0, timed);
        manager.wake_sleepers(9);
        check(manager.console_input_ready());
        manager.wake_sleepers(10);
        let owner = manager.slots[0].as_ref().unwrap();
        check(owner.state == ManagedState::Ready && owner.pending_input.is_none());
        check(owner.blocked_on == BlockReason::None && owner.process.context.rax == 0);
        manager.block_input(
            0,
            PendingInput {
                deadline: Some(11),
                ..timed
            },
        );
        let delivered = manager
            .deliver_console_input(InputEvent::Key(KeyEvent::Char(b'Z')))
            .unwrap();
        check(delivered.is_some_and(|update| update.task_id == TASK));
        manager.wake_sleepers(11);
        check(manager.slots[0].as_ref().unwrap().process.context.rax == timed.length);
        check(manager.slots[0].as_ref().unwrap().pending_input.is_none());
        check(memory::allocated_frames() == frames);
        check(manager.unified_handle_table_is_authoritative());
        input_wait(&mut manager, 0);
        check(manager.kill(TASK).is_ok());
        let retired = manager.slots[0].as_ref().unwrap();
        check(retired.resources_are_revoked() && retired.blocked_on == BlockReason::None);
        unchanged(&manager, DEFAULT, None);
        check(control(&mut manager, 0, handle, SET, 0) == DENIED);
        check(manager.wait(TASK).is_ok());
        check(manager.spawn_shell(TASK).is_ok());
        let replacement = manager.slots[0].as_ref().unwrap().process.console_handle;
        check(replacement != handle);
        check(control(&mut manager, 0, handle, SET, 0) == DENIED);
        check(control(&mut manager, 0, replacement, GET, 0) == DEFAULT);
        check(control(&mut manager, 0, replacement, SET, 0) == 0);
        check(manager.kill(TASK).is_ok() && manager.wait(TASK).is_ok());
        for task in [TASK + 1, TASK + 2] {
            check(manager.kill(task).is_ok() && manager.wait(task).is_ok());
        }
        reclaimed(&manager, baseline, active);

        // These fixtures exercise real reclamation of real address spaces.
        // Only kill executes an actual control operation: normal-exit and
        // fault states are injected and do not claim CPU-fault execution.
        for state in [
            ManagedState::Exited,
            ManagedState::Faulted,
            ManagedState::Killed,
        ] {
            for bits in 0..=3 {
                check(manager.spawn_shell(TASK).is_ok());
                let handle = manager.slots[0].as_ref().unwrap().process.console_handle;
                check(control(&mut manager, 0, handle, SET, bits) == 0);
                input_wait(&mut manager, 0);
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
                check(owner.resources_are_revoked() && owner.blocked_on == BlockReason::None);
                unchanged(&manager, DEFAULT, None);
                check(control(&mut manager, 0, handle, SET, 0) == DENIED);
                check(manager.wait(TASK).is_ok());
                reclaimed(&manager, baseline, active);
            }
        }
        crate::serial::println(
            "CONSOLE_MODE_READY authenticated=true exclusive=true lifecycle=true reclaimed=true",
        );
    });
}

/// Run against an actual pipeline launch before its first dispatch. Leave
/// literal mode active for the caller's controlled kill and stale-handle test.
pub(super) fn delegate(manager: &mut ProcessManager, key: ProcessKey, child: u64) {
    use genos_abi::{
        USER_CONSOLE_INTERRUPT_ARM as ARM, USER_CONSOLE_INTERRUPT_DISARM as DISARM,
        USER_CONSOLE_MODE_DELEGATE as JOIN,
    };
    let index = key.slot as usize;
    let token = manager.slots[index].as_ref().unwrap().process.token;
    let console = manager.slots[0].as_ref().unwrap().process.console_handle;
    input_wait(manager, index);
    check(
        manager.slots[index]
            .as_ref()
            .unwrap()
            .pending_input
            .is_none(),
    );
    check(control(manager, index, token, SET, 0) == DENIED);
    check(control(manager, 0, console, JOIN, child) == DENIED);
    for round in 0..2 {
        manager.complete_console_interrupt(0, console, ARM);
        check(control(manager, 0, console ^ 1, JOIN, child) == DENIED);
        check(control(manager, 0, console, JOIN, child ^ 1) == DENIED);
        check(control(manager, 0, console, JOIN, child) == 0);
        check(control(manager, 0, console, JOIN, child) == DENIED);
        check(control(manager, index, token ^ 1, SET, 0) == DENIED);
        check(control(manager, index, token, SET, 2) == 0);
        check(manager.console_mode() == 2);
        input_wait(manager, index);
        check(manager.console_input_ready());
        if round == 0 {
            manager.complete_console_interrupt(0, console, DISARM);
            check(!manager.console_input_ready() && manager.console_mode() == DEFAULT);
            check(
                manager.slots[index]
                    .as_ref()
                    .unwrap()
                    .pending_input
                    .is_none(),
            );
            check(control(manager, index, token, GET, 0) == DENIED);
        } else {
            check(
                manager
                    .deliver_console_input(InputEvent::Key(KeyEvent::Cancel))
                    .unwrap()
                    .is_none(),
            );
            check(manager.console_input_ready());
            check(
                manager
                    .deliver_console_input(InputEvent::Key(KeyEvent::Char(b'Z')))
                    .unwrap()
                    .is_some(),
            );
        }
    }
}
