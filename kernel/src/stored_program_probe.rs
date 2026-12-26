//! Real process-manager construction and terminal cleanup, in validation images.
use super::*;

const TASK: u32 = 0x1800;
const CHILD: u32 = TASK + 1;

fn check(condition: bool) {
    if !condition {
        fail("STORED_PROGRAM_PROBE_FAILED");
    }
}

fn launch(manager: &mut ProcessManager, executable: u64) -> ProcessLaunchRequest {
    let supervisor = manager.slots[0].as_ref().unwrap().process.lifecycle_handle;
    manager
        .queue_process_launch(
            0,
            supervisor,
            executable,
            USER_PROCESS_MODE_NORMAL,
            Some(FixedText::from_str("/README.TXT")),
        )
        .unwrap_or_else(|| fail("STORED_PROGRAM_ADMISSION_FAILED"))
}

fn reap(manager: &mut ProcessManager, handle: u64) {
    manager.complete_controlled_kill(0, handle);
    let target = manager.slots[0]
        .as_ref()
        .unwrap()
        .process_capability(handle)
        .unwrap()
        .target;
    let length = core::mem::size_of::<UserProcessStatus>() as u64;
    // A failed copy-out must preserve the terminal slot and process authority.
    manager.complete_controlled_reap(0, handle, paging::USER_STACK_GUARD, length);
    check(manager.slots[target.slot as usize].is_some());
    check(
        manager.slots[0]
            .as_ref()
            .unwrap()
            .process_capability(handle)
            .is_some(),
    );
    manager.complete_controlled_reap(0, handle, paging::USER_DATA + 0x200, length);
    check(manager.slots[target.slot as usize].is_none());
    check(
        manager.slots[0]
            .as_ref()
            .unwrap()
            .process_capability(handle)
            .is_none(),
    );
    manager.complete_controlled_kill(0, handle);
    check(
        manager.slots[0].as_ref().unwrap().process.context.rax
            == genos_abi::USER_ERROR_INVALID_ARGUMENT,
    );
}

fn failed_launch(manager: &ProcessManager, frames: u64) {
    let owner = manager.slots[0].as_ref().unwrap();
    check(owner.process.context.rax == genos_abi::USER_ERROR_UNAVAILABLE);
    check(owner.pending_process_launch.is_none() && owner.state == ManagedState::Ready);
    check(owner.blocked_on == BlockReason::None);
    check(owner.process_handles.is_empty() && owner.handles.len() == 3);
    check(manager.live_count() == 1 && memory::allocated_frames() == frames);
    check(manager.unified_handle_table_is_authoritative());
}

pub fn run() {
    arch::without_interrupts(|| {
        console_interrupt_probe::run();
        console_mode_probe::run();
        pipeline_stdio();
        let baseline = memory::allocated_frames();
        let active = active_process_count();
        let storage = PROGRAM_STORAGE.get().unwrap();
        let mut manager = ProcessManager::new();
        check(manager.spawn_shell(TASK).is_ok());
        let owner_frames = memory::allocated_frames();
        {
            let owner = manager.slots[0].as_ref().unwrap();
            let address = paging::USER_DATA + 0x300;
            check(paging::copy_to_user(owner.process.space, address, b"wc\0"));
            check(copy_program_text(&owner.process, address, 2) == Some(FixedText::from_str("wc")));
            check(copy_program_text(&owner.process, address, 3).is_none());
            check(copy_program_text(&owner.process, address, 0).is_none());
            check(copy_program_text(&owner.process, address, 65).is_none());
            check(copy_program_text(&owner.process, paging::USER_STACK_GUARD, 1).is_none());
        }
        for (name, expected) in [
            ("badelf", kernel::stored_program::Error::Invalid),
            ("badabi", kernel::stored_program::Error::Unsupported),
            ("missing", kernel::stored_program::Error::Unavailable),
        ] {
            let owner = manager.slots[0].as_mut().unwrap();
            check(owner.executables.open(storage, name, &mut owner.handles) == Err(expected));
            check(owner.executables.is_empty() && owner.handles.len() == 2);
            check(memory::allocated_frames() == owner_frames);
        }
        // Both the executable metadata pool and unified registry have hard limits.
        let mut opened = [0; 4];
        for handle in &mut opened {
            let owner = manager.slots[0].as_mut().unwrap();
            *handle = owner
                .executables
                .open(storage, "wc", &mut owner.handles)
                .unwrap();
        }
        {
            let owner = manager.slots[0].as_mut().unwrap();
            check(
                owner.executables.open(storage, "wc", &mut owner.handles)
                    == Err(kernel::stored_program::Error::Unavailable),
            );
            for handle in opened {
                check(owner.executables.close(handle, &mut owner.handles));
            }
        }
        let mut stale = 0;
        for name in ["head", "wc", "hex"] {
            let executable = {
                let owner = manager.slots[0].as_mut().unwrap();
                owner
                    .executables
                    .open(storage, name, &mut owner.handles)
                    .unwrap()
            };
            let supervisor = manager.slots[0].as_ref().unwrap().process.lifecycle_handle;
            check(manager.spawn_shell(TASK + 10).is_ok());
            let foreign_supervisor = manager.slots[1].as_ref().unwrap().process.lifecycle_handle;
            check(
                manager
                    .queue_process_launch(
                        1,
                        foreign_supervisor,
                        executable,
                        USER_PROCESS_MODE_NORMAL,
                        Some(FixedText::from_str("/README.TXT")),
                    )
                    .is_none(),
            );
            check(manager.kill(TASK + 10).is_ok() && manager.wait(TASK + 10).is_ok());
            check(memory::allocated_frames() == owner_frames);
            let argument = Some(FixedText::from_str("/README.TXT"));
            for (supervisor, image) in [
                (supervisor ^ 1, executable),
                (executable, executable),
                (supervisor, supervisor),
                (supervisor, executable ^ 1),
                (supervisor, stale),
            ] {
                check(
                    manager
                        .queue_process_launch(
                            0,
                            supervisor,
                            image,
                            USER_PROCESS_MODE_NORMAL,
                            argument,
                        )
                        .is_none(),
                );
            }
            // The matching identifier without EXECUTE right cannot launch.
            {
                let owner = manager.slots[0].as_mut().unwrap();
                check(owner.handles.unregister(executable, HandleKind::Executable));
                check(
                    owner
                        .handles
                        .register(executable, HandleKind::Executable, 0),
                );
            }
            check(
                manager
                    .queue_process_launch(
                        0,
                        supervisor,
                        executable,
                        USER_PROCESS_MODE_NORMAL,
                        argument,
                    )
                    .is_none(),
            );
            {
                let owner = manager.slots[0].as_mut().unwrap();
                check(owner.handles.unregister(executable, HandleKind::Executable));
                check(
                    owner
                        .handles
                        .register(executable, HandleKind::Executable, 1),
                );
            }
            // Lifecycle authority needs its USE right independently of the
            // executable's EXECUTE right.
            {
                let owner = manager.slots[0].as_mut().unwrap();
                check(owner.handles.unregister(supervisor, HandleKind::Lifecycle));
                check(owner.handles.register(supervisor, HandleKind::Lifecycle, 0));
            }
            check(
                manager
                    .queue_process_launch(
                        0,
                        supervisor,
                        executable,
                        USER_PROCESS_MODE_NORMAL,
                        argument,
                    )
                    .is_none(),
            );
            {
                let owner = manager.slots[0].as_mut().unwrap();
                check(owner.handles.unregister(supervisor, HandleKind::Lifecycle));
                check(
                    owner
                        .handles
                        .register(supervisor, HandleKind::Lifecycle, HANDLE_RIGHT_USE),
                );
            }
            // A revoked console cannot delegate even the bounded output grant.
            let revoked = launch(&mut manager, executable);
            let owner = manager.slots[0].as_mut().unwrap();
            let console = owner.process.console_handle;
            check(owner.handles.unregister(console, HandleKind::Console));
            check(
                manager
                    .complete_process_launch(revoked, Some(CHILD))
                    .is_ok(),
            );
            check(manager.slots[0].as_mut().unwrap().handles.register(
                console,
                HandleKind::Console,
                HANDLE_RIGHT_USE,
            ));
            failed_launch(&manager, owner_frames);
            // A forged completion cannot consume or change the real pending
            // request. Complete the original once, then deny replay.
            let request = launch(&mut manager, executable);
            let mut forged = [request; 4];
            forged[0].request_id ^= 1;
            forged[1].image ^= 1;
            forged[2].mode = USER_PROCESS_MODE_HOLD;
            forged[3].argument = Some(FixedText::from_str("/OTHER.TXT"));
            for request in forged {
                check(
                    manager
                        .complete_process_launch(request, Some(CHILD))
                        .is_err(),
                );
                let owner = manager.slots[0].as_ref().unwrap();
                check(
                    owner.state == ManagedState::Waiting && owner.pending_process_launch.is_some(),
                );
                check(manager.live_count() == 1 && memory::allocated_frames() == owner_frames);
                check(owner.process_handles.is_empty() && owner.handles.len() == 3);
            }
            check(manager.complete_process_launch(request, None).is_ok());
            failed_launch(&manager, owner_frames);
            check(
                manager
                    .complete_process_launch(request, Some(CHILD))
                    .is_err(),
            );
            failed_launch(&manager, owner_frames);

            // No task grant means no construction or child authority.
            let request = launch(&mut manager, executable);
            check(manager.complete_process_launch(request, None).is_ok());
            check(memory::allocated_frames() == owner_frames && manager.live_count() == 1);
            // Fail the real startup copy after the complete private address
            // space exists; no child slot or authority may be published.
            let request = launch(&mut manager, executable);
            check(
                manager
                    .complete_process_launch_at(request, Some(CHILD), paging::USER_STACK_GUARD)
                    .is_ok(),
            );
            failed_launch(&manager, owner_frames);

            // Exhaust the selected slot's non-wrapping incarnation sequence.
            // Restore only the injected value: no identity was issued here.
            let incarnation = manager.slot_incarnations[1];
            manager.slot_incarnations[1] = u64::MAX >> 8;
            let request = launch(&mut manager, executable);
            check(
                manager
                    .complete_process_launch(request, Some(CHILD))
                    .is_ok(),
            );
            check(manager.slot_incarnations[1] == u64::MAX >> 8);
            manager.slot_incarnations[1] = incarnation;
            failed_launch(&manager, owner_frames);

            // A queued request has no reserved child slot. Fill the process
            // table independently, with the owner's handle pool still empty.
            let request = launch(&mut manager, executable);
            for index in 1..MAX_ASYNC_PROCESSES {
                check(manager.spawn_shell(TASK + 10 + index as u32).is_ok());
            }
            let full_frames = memory::allocated_frames();
            check(
                manager
                    .complete_process_launch(request, Some(CHILD))
                    .is_ok(),
            );
            check(memory::allocated_frames() == full_frames);
            check(manager.live_count() == MAX_ASYNC_PROCESSES);
            for index in 1..MAX_ASYNC_PROCESSES {
                let task = TASK + 10 + index as u32;
                check(manager.kill(task).is_ok() && manager.wait(task).is_ok());
            }
            failed_launch(&manager, owner_frames);
            crate::serial::trace::print("STORED_PROGRAM_FAILURES name=");
            crate::serial::trace::print(name);
            crate::serial::trace::println(
                " startup=denied slots=denied incarnation=denied frames_unchanged=true",
            );

            // Fill the shared registry after admission. Child-handle publication
            // failure must reclaim a fully built, still private address space.
            let request = launch(&mut manager, executable);
            let mut dummy = 0;
            while manager.slots[0].as_ref().unwrap().handles.has_capacity() {
                check(manager.slots[0].as_mut().unwrap().handles.register(
                    0x8000 + dummy,
                    HandleKind::File,
                    1,
                ));
                dummy += 1;
            }
            check(
                manager
                    .complete_process_launch(request, Some(CHILD))
                    .is_ok(),
            );
            check(memory::allocated_frames() == owner_frames && manager.live_count() == 1);
            for id in 0..dummy {
                check(
                    manager.slots[0]
                        .as_mut()
                        .unwrap()
                        .handles
                        .unregister(0x8000 + id, HandleKind::File),
                );
            }

            #[cfg(feature = "memory-test-faults")]
            {
                let mut success = false;
                for cutoff in 0..64 {
                    let request = launch(&mut manager, executable);
                    memory::fail_after(Some(cutoff));
                    let result = manager.complete_process_launch(request, Some(CHILD));
                    memory::fail_after(None);
                    check(result.is_ok());
                    let owner = manager.slots[0].as_ref().unwrap();
                    check(
                        owner.pending_process_launch.is_none()
                            && owner.state == ManagedState::Ready,
                    );
                    let handle = owner.process.context.rax;
                    if handle < genos_abi::USER_ERROR_UNAVAILABLE {
                        let slot = owner.process_capability(handle).unwrap().target.slot as usize;
                        let child = manager.slots[slot].as_ref().unwrap();
                        check(child.process.profile == kernel::sandbox::Profile::ArgumentReader);
                        check(
                            manager
                                .block_file_open(
                                    slot,
                                    FixedText::from_str("/OTHER.TXT"),
                                    USER_FILE_RIGHT_READ,
                                )
                                .is_none(),
                        );
                        check(
                            manager
                                .block_file_open(
                                    slot,
                                    FixedText::from_str("/README.TXT"),
                                    USER_FILE_RIGHT_WRITE,
                                )
                                .is_none(),
                        );
                        let read = manager
                            .block_file_open(
                                slot,
                                FixedText::from_str("/README.TXT"),
                                USER_FILE_RIGHT_READ,
                            )
                            .unwrap();
                        check(manager.vfs_request_active(UserVfsRequest::Open(read)));
                        reap(&mut manager, handle);
                        check(!manager.vfs_request_active(UserVfsRequest::Open(read)));
                        success = true;
                        check(cutoff >= 10);
                        crate::serial::trace::print("STORED_PROGRAM_ROLLBACK name=");
                        crate::serial::trace::print(name);
                        crate::serial::trace::print(" allocation_points=");
                        crate::serial::trace::print_u64(cutoff as u64);
                        crate::serial::trace::println(" frames_unchanged=true");
                    } else {
                        check(handle == genos_abi::USER_ERROR_UNAVAILABLE);
                    }
                    check(manager.live_count() == 1 && memory::allocated_frames() == owner_frames);
                    check(active_process_count() == active + 1);
                    let owner = manager.slots[0].as_ref().unwrap();
                    check(owner.process_handles.is_empty() && owner.handles.len() == 3);
                    check(owner.executables.len() == 1);
                    check(manager.unified_handle_table_is_authoritative());
                    if success {
                        break;
                    }
                }
                check(success);
            }
            // Full child slots/process handles: exact cleanup for every child.
            let mut children = [0; PROCESS_HANDLE_CAPACITY];
            for handle in &mut children {
                let request = launch(&mut manager, executable);
                check(
                    manager
                        .complete_process_launch(request, Some(CHILD))
                        .is_ok(),
                );
                *handle = manager.slots[0].as_ref().unwrap().process.context.rax;
                check(*handle < genos_abi::USER_ERROR_UNAVAILABLE);
            }
            check(
                manager
                    .queue_process_launch(
                        0,
                        supervisor,
                        executable,
                        USER_PROCESS_MODE_NORMAL,
                        argument,
                    )
                    .is_none(),
            );
            for handle in children {
                reap(&mut manager, handle);
            }
            check(memory::allocated_frames() == owner_frames && manager.live_count() == 1);
            let owner = manager.slots[0].as_mut().unwrap();
            check(owner.executables.close(executable, &mut owner.handles));
            check(owner.executables.get(executable, &owner.handles).is_err());
            stale = executable;
        }
        // Revalidation at completion denies a closed executable, then owner
        // cancellation/reuse denies the saved request's exact incarnation.
        let executable = {
            let owner = manager.slots[0].as_mut().unwrap();
            owner
                .executables
                .open(storage, "wc", &mut owner.handles)
                .unwrap()
        };
        let request = launch(&mut manager, executable);
        {
            let owner = manager.slots[0].as_mut().unwrap();
            check(owner.executables.close(executable, &mut owner.handles));
        }
        check(
            manager
                .complete_process_launch(request, Some(CHILD))
                .is_ok(),
        );
        check(memory::allocated_frames() == owner_frames && manager.live_count() == 1);
        let executable = {
            let owner = manager.slots[0].as_mut().unwrap();
            owner
                .executables
                .open(storage, "wc", &mut owner.handles)
                .unwrap()
        };
        let request = launch(&mut manager, executable);
        check(manager.kill(TASK).is_ok() && manager.wait(TASK).is_ok());
        check(!manager.lifecycle_request_active(UserLifecycleRequest::Launch(request)));
        check(
            manager
                .complete_process_launch(request, Some(CHILD))
                .is_err(),
        );
        check(manager.spawn_shell(TASK).is_ok());
        check(
            manager
                .complete_process_launch(request, Some(CHILD))
                .is_err(),
        );
        check(manager.kill(TASK).is_ok() && manager.wait(TASK).is_ok());
        check(manager.slots.iter().all(Option::is_none));
        check(memory::allocated_frames() == baseline && active_process_count() == active);
        crate::serial::trace::println("STORED_PROGRAM_CLEANUP_READY images=3 invalid=denied stale=denied rights=denied full=denied canceled=denied frames_unchanged=true");
    });
}

// Exercise the production pipeline launch transaction without scheduling the
// utility: startup registers and stream ownership must commit together.
fn pipeline_stdio() {
    let baseline = memory::allocated_frames();
    let active = active_process_count();
    let fixture = || {
        let mut manager = ProcessManager::new();
        check(manager.spawn_shell(TASK).is_ok());
        let owner = manager.slots[0].as_mut().unwrap();
        let supervisor = owner.process.lifecycle_handle;
        let executable = owner
            .executables
            .open(PROGRAM_STORAGE.get().unwrap(), "wc", &mut owner.handles)
            .unwrap();
        let owner_key = stream_owner(owner.key);
        let (reader, input) = manager
            .streams
            .create_local(owner_key, &mut owner.handles)
            .unwrap();
        let (output, writer) = manager
            .streams
            .create_local(owner_key, &mut owner.handles)
            .unwrap();
        check(
            manager
                .streams
                .write(&owner.handles, owner_key, input, b"queued")
                == Ok(6),
        );
        let frames = memory::allocated_frames();
        (
            manager, supervisor, executable, owner_key, reader, input, output, writer, frames,
        )
    };
    let (mut manager, supervisor, executable, owner_key, reader, input, output, writer, frames) =
        fixture();
    let argument = Some(FixedText::from_str("cat"));
    for stdio in [
        [reader, reader],
        [writer, reader],
        [0, writer],
        [reader, writer ^ 1],
    ] {
        check(
            manager
                .queue_process_launch_stdio(
                    0,
                    supervisor,
                    executable,
                    USER_PROCESS_MODE_NORMAL,
                    argument,
                    Some(stdio),
                )
                .is_none(),
        );
        check(manager.streams.owner_end_count(owner_key) == 4);
        check(memory::allocated_frames() == frames && manager.live_count() == 1);
    }
    let owner = manager.slots[0].as_ref().unwrap();
    let token = manager
        .streams
        .wait(&owner.handles, owner_key, reader)
        .unwrap();
    check(
        manager
            .queue_process_launch_stdio(
                0,
                supervisor,
                executable,
                USER_PROCESS_MODE_NORMAL,
                argument,
                Some([reader, writer]),
            )
            .is_none(),
    );
    check(
        manager
            .streams
            .cancel(&manager.slots[0].as_ref().unwrap().handles, token),
    );

    // Late invalid copyout, unavailable task, and every physical allocation
    // cutoff preserve both grants and all queued bytes in the donor.
    for failure in 0..2 {
        let request = manager
            .queue_process_launch_stdio(
                0,
                supervisor,
                executable,
                USER_PROCESS_MODE_NORMAL,
                argument,
                Some([reader, writer]),
            )
            .unwrap();
        let mut forged = request;
        forged.stdio = Some([reader, input]);
        check(!manager.lifecycle_request_active(UserLifecycleRequest::Launch(forged)));
        check(
            manager
                .complete_process_launch(forged, Some(CHILD))
                .is_err(),
        );
        check(manager.lifecycle_request_active(UserLifecycleRequest::Launch(request)));
        if failure == 0 {
            check(manager.complete_process_launch(request, None).is_ok());
        } else {
            check(
                manager
                    .complete_process_launch_at(request, Some(CHILD), paging::USER_STACK_GUARD)
                    .is_ok(),
            );
        }
        check(
            manager.slots[0].as_ref().unwrap().process.context.rax
                == genos_abi::USER_ERROR_UNAVAILABLE,
        );
        check(manager.streams.owner_end_count(owner_key) == 4);
        check(memory::allocated_frames() == frames && manager.live_count() == 1);
    }
    let request = manager
        .queue_process_launch_stdio(
            0,
            supervisor,
            executable,
            USER_PROCESS_MODE_NORMAL,
            argument,
            Some([reader, writer]),
        )
        .unwrap();
    let mut dummy = 0;
    while manager.slots[0].as_ref().unwrap().handles.has_capacity() {
        check(manager.slots[0].as_mut().unwrap().handles.register(
            0x9000 + dummy,
            HandleKind::File,
            1,
        ));
        dummy += 1;
    }
    check(
        manager
            .complete_process_launch(request, Some(CHILD))
            .is_ok(),
    );
    check(
        manager.slots[0].as_ref().unwrap().process.context.rax == genos_abi::USER_ERROR_UNAVAILABLE,
    );
    check(manager.streams.owner_end_count(owner_key) == 4);
    check(memory::allocated_frames() == frames && manager.live_count() == 1);
    for id in 0..dummy {
        check(
            manager.slots[0]
                .as_mut()
                .unwrap()
                .handles
                .unregister(0x9000 + id, HandleKind::File),
        );
    }
    #[cfg(feature = "memory-test-faults")]
    {
        let mut succeeded = false;
        for cutoff in 0..64 {
            let request = manager
                .queue_process_launch_stdio(
                    0,
                    supervisor,
                    executable,
                    USER_PROCESS_MODE_NORMAL,
                    argument,
                    Some([reader, writer]),
                )
                .unwrap();
            memory::fail_after(Some(cutoff));
            let result = manager.complete_process_launch(request, Some(CHILD));
            memory::fail_after(None);
            check(result.is_ok());
            let handle = manager.slots[0].as_ref().unwrap().process.context.rax;
            if handle < genos_abi::USER_ERROR_UNAVAILABLE {
                reap(&mut manager, handle);
                succeeded = true;
                check(cutoff >= 10);
                break;
            }
            check(manager.streams.owner_end_count(owner_key) == 4);
            check(memory::allocated_frames() == frames && manager.live_count() == 1);
        }
        check(succeeded);
        // The successful terminal path closes its moved endpoints. Recreate
        // the pairs for the exact positive byte-preservation proof below.
        check(manager.kill(TASK).is_ok() && manager.wait(TASK).is_ok());
        check(memory::allocated_frames() == baseline && active_process_count() == active);
        check(manager.streams.live_streams() == 0 && manager.live_count() == 0);
        check(manager.unified_handle_table_is_authoritative());
        crate::serial::println("PIPELINE_SPAWN_ROLLBACK allocation_cutoffs=true reclaimed=true");
        let _ = (input, output);
    }
    // Allocation cutoffs consumed the successful child's grants and retired
    // the donor. A fresh donor must still run the positive proof in this image.
    #[cfg(feature = "memory-test-faults")]
    let (mut manager, supervisor, executable, owner_key, reader, input, output, writer, frames) =
        fixture();
    {
        let request = manager
            .queue_process_launch_stdio(
                0,
                supervisor,
                executable,
                USER_PROCESS_MODE_NORMAL,
                argument,
                Some([reader, writer]),
            )
            .unwrap();
        check(
            manager
                .complete_process_launch(request, Some(CHILD))
                .is_ok(),
        );
        let handle = manager.slots[0].as_ref().unwrap().process.context.rax;
        let key = manager.slots[0]
            .as_ref()
            .unwrap()
            .process_capability(handle)
            .unwrap()
            .target;
        let child = manager.slots[key.slot as usize].as_ref().unwrap();
        check(child.state == ManagedState::Ready);
        check(child.process.context.rcx == reader && child.process.context.r8 == writer);
        check(manager.streams.owner_end_count(owner_key) == 2);
        check(manager.streams.owner_end_count(stream_owner(key)) == 2);
        let mut bytes = [0; 6];
        check(
            manager
                .streams
                .read(&child.handles, stream_owner(key), reader, &mut bytes)
                == Ok(6),
        );
        check(bytes == *b"queued");
        check(
            manager
                .streams
                .write(&child.handles, stream_owner(key), writer, b"result")
                == Ok(6),
        );
        check(manager.unified_handle_table_is_authoritative());
        console_mode_probe::delegate(&mut manager, key, handle);
        reap(&mut manager, handle);
        check(manager.console_mode() == genos_abi::USER_CONSOLE_MODE_ECHO);
        check(!manager.foreground.contains(key));
        check(manager.delegate_console(0, handle).is_none());
        let owner = manager.slots[0].as_ref().unwrap();
        check(
            manager
                .streams
                .read(&owner.handles, owner_key, output, &mut bytes)
                == Ok(6),
        );
        check(bytes == *b"result");
        check(
            manager
                .streams
                .read(&owner.handles, owner_key, output, &mut bytes)
                == Ok(0),
        );
        check(
            manager
                .streams
                .write(&owner.handles, owner_key, input, b"x")
                == Err(kernel::stream::StreamError::BrokenPeer),
        );
        check(memory::allocated_frames() == frames && manager.live_count() == 1);
        check(manager.kill(TASK).is_ok() && manager.wait(TASK).is_ok());
        check(manager.streams.live_streams() == 0);
        check(memory::allocated_frames() == baseline && active_process_count() == active);
        crate::serial::println(
            "PIPELINE_SPAWN_READY atomic=true denied=true startup=true reclaimed=true",
        );
    }
}
