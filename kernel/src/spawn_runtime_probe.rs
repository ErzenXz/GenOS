//! Memory-validation-only full syscall, runnable publication and cleanup proof.
use super::*;
use core::arch::global_asm;

global_asm!(include_str!("spawn_runtime_probe.S"),
    user_code = const paging::USER_CODE, user_data = const paging::USER_DATA);
unsafe extern "C" {
    static genos_spawn_storage: u8;
    static genos_spawn_storage_end: u8;
    static genos_spawn_elf: u8;
    static genos_spawn_elf_end: u8;
}
const TASK: u32 = 0x2100;

#[track_caller]
fn check(condition: bool) {
    if !condition {
        crate::serial::print("NATIVE_SPAWN_RUNTIME_FAILURE line=");
        crate::serial::print_u64(core::panic::Location::caller().line() as u64);
        crate::serial::println("");
        fail("NATIVE_SPAWN_RUNTIME_FAILED");
    }
}

fn images() -> (&'static [u8], &'static [u8]) {
    let storage = core::ptr::addr_of!(genos_spawn_storage);
    let storage_end = core::ptr::addr_of!(genos_spawn_storage_end);
    let image = core::ptr::addr_of!(genos_spawn_elf);
    let image_end = core::ptr::addr_of!(genos_spawn_elf_end);
    // SAFETY: linked ordered symbols delimit immutable kernel-lifetime fixture
    // bytes. Stored-envelope and production ELF admission validate them on use.
    unsafe {
        (
            core::slice::from_raw_parts(storage, storage_end as usize - storage as usize),
            core::slice::from_raw_parts(image, image_end as usize - image as usize),
        )
    }
}

fn fixture(mode: u8) -> (ProcessManager, genos_abi::UserSpawnRequest, [u64; 3]) {
    let (storage, image) = images();
    let mut manager = ProcessManager::new();
    for index in 0..2 {
        let key = manager.allocate_key(index).unwrap();
        let mut process =
            build_process(180 + index as u8, if index == 0 { 0 } else { 2 }, image).unwrap();
        if index == 0 {
            process.profile = kernel::sandbox::Profile::Console;
            process.lifecycle_handle = syscall::lifecycle_handle(0x2100);
        }
        manager.slots[index] = Some(ManagedProcess::new(key, TASK + index as u32, None, process));
    }
    let (parents, peers) = manager.slots.split_at_mut(1);
    let parent = parents[0].as_mut().unwrap();
    let peer = peers[0].as_mut().unwrap();
    let parent_id = stream_owner(parent.key);
    let peer_id = stream_owner(peer.key);
    let (stdin, input) = manager
        .streams
        .create(
            (parent_id, &mut parent.handles),
            (peer_id, &mut peer.handles),
        )
        .unwrap();
    let (output, stdout) = manager
        .streams
        .create(
            (peer_id, &mut peer.handles),
            (parent_id, &mut parent.handles),
        )
        .unwrap();
    let (error, stderr) = manager
        .streams
        .create(
            (peer_id, &mut peer.handles),
            (parent_id, &mut parent.handles),
        )
        .unwrap();
    check(manager.streams.write(&peer.handles, peer_id, input, b"in") == Ok(2));
    let executable = parent
        .executables
        .open(storage, "spawn", &mut parent.handles)
        .unwrap();
    let directory = parent
        .allocate_file_handle(
            FixedText::from_str("/USER"),
            FileOpenInfo {
                size: 0,
                kind: USER_FILE_KIND_DIRECTORY,
            },
            USER_FILE_RIGHT_READ,
            None,
        )
        .unwrap();
    let mut wire = genos_abi::UserSpawnRequest::empty();
    wire.executable = executable;
    wire.directory = directory;
    wire.stdio = [stdin, stdout, stderr];
    wire.mapped_pages = 6;
    wire.handles = 3;
    wire.startup_bytes = 512;
    check(wire.set_strings(&[&[mode], b"", b"two \xff"], Some(&[b"K=", b"K=\xfe"])));
    check(paging::copy_to_user(
        parent.process.space,
        paging::USER_DATA + 128,
        &wire.encode(),
    ));
    check(paging::copy_to_user(
        parent.process.space,
        paging::USER_DATA + 80,
        &parent.process.lifecycle_handle.to_le_bytes(),
    ));
    (manager, wire, [input, output, error])
}

fn cleanup(manager: &mut ProcessManager) {
    for index in 0..MAX_ASYNC_PROCESSES {
        if let Some(owner) = manager.slots[index].as_ref() {
            let task = owner.task_id;
            if !owner.process.completed {
                check(manager.kill(task).is_ok());
            }
            check(manager.wait(task).is_ok());
        }
    }
    check(manager.streams.live_streams() == 0);
    check(manager.unified_handle_table_is_authoritative());
}

fn queued(manager: &mut ProcessManager, wire: genos_abi::UserSpawnRequest) -> ProcessLaunchRequest {
    let supervisor = manager.slots[0].as_ref().unwrap().process.lifecycle_handle;
    manager
        .queue_explicit_spawn(0, supervisor, wire, spawn::Grants::default())
        .unwrap()
}

fn denied(manager: &mut ProcessManager, wire: genos_abi::UserSpawnRequest, expected: u64) {
    let frames = memory::allocated_frames();
    let handles = manager.slots[0].as_ref().unwrap().handles.len();
    let processes = manager.slots[0].as_ref().unwrap().process_handles.len();
    let authoritative = manager.unified_handle_table_is_authoritative();
    let request = queued(manager, wire);
    check(
        manager
            .complete_process_launch(request, Some(TASK + 2))
            .is_ok(),
    );
    let owner = manager.slots[0].as_ref().unwrap();
    check(
        owner.process.context.rax == expected
            && owner.process_handles.len() == processes
            && owner.handles.len() == handles,
    );
    check(owner.pending_process_launch.is_none() && owner.state == ManagedState::Ready);
    check(manager.slots[2].is_none() && memory::allocated_frames() == frames);
    check(manager.unified_handle_table_is_authoritative() == authoritative);
}

fn utilities() {
    let prefix = b"123456789012345678901234567890";
    for (name, from_file, expected) in [
        ("head", false, b"in\n".as_slice()),
        ("wc", false, b"lines=0 words=1 bytes=2\n".as_slice()),
        ("hex", false, b"00000000: 69 6e\n".as_slice()),
        ("head", true, b"in\n".as_slice()),
        ("wc", true, b"lines=0 words=1 bytes=2\n".as_slice()),
        ("hex", true, b"00000000: 69 6e\n".as_slice()),
    ] {
        let baseline = memory::allocated_frames();
        let active = active_process_count();
        let (mut manager, mut wire, peers) = fixture(b'x');
        let parent = manager.slots[0].as_mut().unwrap();
        check(
            parent
                .executables
                .close(wire.executable, &mut parent.handles),
        );
        wire.executable = parent
            .executables
            .open(PROGRAM_STORAGE.get().unwrap(), name, &mut parent.handles)
            .unwrap();
        let path = [b"DATA.TXT".as_slice()];
        check(wire.set_strings(if from_file { &path } else { &[] }, None));
        // A scoped open consumes one continuing registry slot beyond stdio.
        wire.handles = if from_file { 4 } else { 3 };
        let mut vfs = RamVfs::new();
        vfs.init_root();
        check(vfs.mkdir("/USER").is_ok());
        check(vfs.write("/USER/DATA.TXT", b"in").is_ok());
        let parent_id = stream_owner(parent.key);
        check(
            manager
                .streams
                .write(&parent.handles, parent_id, wire.stdio[1], prefix)
                == Ok(prefix.len()),
        );
        let peer = manager.slots[1].as_mut().unwrap();
        check(
            manager
                .streams
                .close(&mut peer.handles, stream_owner(peer.key), peers[0])
                .is_ok(),
        );
        let request = queued(&mut manager, wire);
        check(
            manager
                .complete_process_launch(request, Some(TASK + 2))
                .is_ok(),
        );
        check(manager.slots[2].is_some());
        // This fixture drives the native child directly; its synthetic parent
        // is parked rather than running the separate assembly syscall scenario.
        manager.slots[0].as_mut().unwrap().state = ManagedState::Waiting;
        let mut output = [0; 128];
        let mut length = 0;
        let mut saw_wait = false;
        for tick in 0..192 {
            if let Some(update) = manager.poll(tick) {
                if let Some(request) = update.vfs_request {
                    match request {
                        UserVfsRequest::Open(request) => {
                            check(from_file && request.navigation.admits(&vfs, request.path));
                            let node = vfs.find(request.path.as_str()).unwrap();
                            check(
                                manager
                                    .complete_file_open(
                                        request,
                                        Some(FileOpenInfo {
                                            size: node.len() as u64,
                                            kind: USER_FILE_KIND_REGULAR,
                                        }),
                                    )
                                    .is_ok(),
                            );
                        }
                        UserVfsRequest::Read(request) => {
                            let data = vfs.read(request.path.as_str()).unwrap();
                            let start = (request.offset as usize).min(data.len());
                            check(
                                manager
                                    .complete_file_read(request, Some(&data[start..]))
                                    .is_ok(),
                            );
                        }
                        _ => check(false),
                    }
                }
            }
            saw_wait |= manager.slots[2]
                .as_ref()
                .unwrap()
                .pending_stream_wait
                .is_some();
            if saw_wait {
                let peer = manager.slots[1].as_ref().unwrap();
                let mut bytes = [0; 8];
                if let Ok(count) = manager.streams.read(
                    &peer.handles,
                    stream_owner(peer.key),
                    peers[1],
                    &mut bytes,
                ) {
                    check(length + count <= output.len());
                    output[length..length + count].copy_from_slice(&bytes[..count]);
                    length += count;
                }
            }
            if manager.slots[2].as_ref().unwrap().process.completed
                && length == prefix.len() + expected.len()
            {
                break;
            }
        }
        let child = manager.slots[2].as_ref().unwrap();
        check(saw_wait && child.state == ManagedState::Exited && child.process.exit_code == 0);
        check(&output[..prefix.len()] == prefix && &output[prefix.len()..length] == expected);
        let peer = manager.slots[1].as_ref().unwrap();
        let mut bytes = [0; 8];
        check(
            manager
                .streams
                .read(&peer.handles, stream_owner(peer.key), peers[2], &mut bytes)
                == Ok(0),
        );
        cleanup(&mut manager);
        check(memory::allocated_frames() == baseline && active_process_count() == active);
    }
    crate::serial::println(
        "NATIVE_SPAWN_UTILITIES_READY images=3 stdin=true paths=scoped stdout=partial waits=true reclaimed=true",
    );
}

fn sandbox() {
    for heap_pages in 0..=1 {
        let baseline = memory::allocated_frames();
        let active = active_process_count();
        let (mut manager, mut wire, _) = fixture(b'x');
        wire.mapped_pages += heap_pages;
        let request = queued(&mut manager, wire);
        check(
            manager
                .complete_process_launch(request, Some(TASK + 2))
                .is_ok(),
        );
        let frames = memory::allocated_frames();
        let path = FixedText::from_str("FILE.TXT");
        for rights in [
            USER_FILE_RIGHT_WRITE,
            USER_FILE_RIGHT_READ | USER_FILE_RIGHT_MANAGE,
        ] {
            check(manager.block_file_open(2, path, rights).is_none());
            check(
                manager.slots[2].as_ref().unwrap().process.context.rax
                    == genos_abi::USER_ERROR_INVALID_ARGUMENT,
            );
        }
        let command = kernel::file_tool_command::Command::from_bytes(
            genos_abi::USER_FILE_TOOL_APPEND,
            b"FILE.TXT",
            b"changed",
            0,
        )
        .unwrap();
        check(manager.block_file_tool(2, command).is_none());
        check(
            manager
                .block_file_open(2, path, USER_FILE_RIGHT_READ)
                .is_none(),
        );
        check(
            manager.slots[2].as_ref().unwrap().process.context.rax
                == genos_abi::USER_ERROR_UNAVAILABLE,
        );
        check(memory::allocated_frames() == frames);
        let child = manager.slots[2].as_mut().unwrap();
        let mut backend = paging::UserHeapBackend(child.process.space);
        if heap_pages == 0 {
            check(
                child.process.heap.map(1, &mut backend)
                    == Err(kernel::user_heap::Error::Unavailable),
            );
        } else {
            let address = child.process.heap.map(1, &mut backend).unwrap();
            check(memory::allocated_frames() == frames + 1);
            check(
                child.process.heap.map(1, &mut backend)
                    == Err(kernel::user_heap::Error::Unavailable),
            );
            check(child.process.heap.unmap(address, 1, &mut backend).is_ok());
            check(child.process.heap.map(1, &mut backend) == Ok(address));
            check(child.process.heap.unmap(address, 1, &mut backend).is_ok());
        }
        check(memory::allocated_frames() == frames);
        // Releasing one grant permits one scoped read handle, never a fourth.
        check(
            manager
                .streams
                .close(&mut child.handles, stream_owner(child.key), wire.stdio[0])
                .is_ok(),
        );
        let request = manager
            .block_file_open(2, path, USER_FILE_RIGHT_READ)
            .unwrap();
        check(manager.vfs_request_active(UserVfsRequest::Open(request)));
        check(
            manager
                .complete_file_open(
                    request,
                    Some(FileOpenInfo {
                        size: 8,
                        kind: USER_FILE_KIND_REGULAR,
                    }),
                )
                .is_ok(),
        );
        let child = manager.slots[2].as_mut().unwrap();
        let handle = child.process.context.rax;
        check(child.file_handle(handle, USER_FILE_RIGHT_READ).is_some());
        check(child.file_handle(handle, USER_FILE_RIGHT_WRITE).is_none());
        check(child.close_file_handle(handle));
        // Two new ends need two available registry slots, atomically.
        manager.complete_stream_create(2, paging::USER_DATA + 256, 16);
        check(
            manager.slots[2].as_ref().unwrap().process.context.rax
                == genos_abi::USER_ERROR_UNAVAILABLE,
        );
        let child = manager.slots[2].as_mut().unwrap();
        check(
            manager
                .streams
                .close(&mut child.handles, stream_owner(child.key), wire.stdio[1])
                .is_ok(),
        );
        manager.complete_stream_create(2, paging::USER_DATA + 256, 16);
        check(manager.slots[2].as_ref().unwrap().process.context.rax == 0);
        check(manager.slots[2].as_ref().unwrap().handles.len() == 3);
        cleanup(&mut manager);
        check(memory::allocated_frames() == baseline && active_process_count() == active);
    }
    crate::serial::println("SECURITY_SANDBOX_READY readonly=true handles=bounded heap=bounded reuse=true reclaimed=true");
}

pub fn run() {
    let baseline = memory::allocated_frames();
    let active = active_process_count();
    for scenario in 0..4 {
        let (mut manager, wire, peers) = fixture(if scenario == 0 {
            b'x'
        } else if scenario == 1 {
            b'f'
        } else {
            b'h'
        });
        let owner_frames = memory::allocated_frames();
        let mut requests = 0;
        for tick in 0..96 {
            if let Some(update) = manager.poll(tick) {
                if let Some(UserLifecycleRequest::Launch(request)) = update.lifecycle_request {
                    requests += 1;
                    check(manager.lifecycle_request_active(UserLifecycleRequest::Launch(request)));
                    let mut forged = request;
                    forged.explicit = false;
                    check(
                        manager
                            .complete_process_launch(forged, Some(TASK + 2))
                            .is_err(),
                    );
                    check(manager.lifecycle_request_active(UserLifecycleRequest::Launch(request)));
                    if requests == 2 {
                        let owner = manager.slots[0].as_ref().unwrap();
                        check(paging::copy_to_user(
                            owner.process.space,
                            paging::USER_DATA + 128,
                            &[0; 752],
                        ));
                    }
                    check(
                        manager
                            .complete_process_launch(request, Some(TASK + 2))
                            .is_ok(),
                    );
                    check(!manager.lifecycle_request_active(UserLifecycleRequest::Launch(request)));
                    check(
                        manager
                            .complete_process_launch(request, Some(TASK + 3))
                            .is_err(),
                    );
                    if requests == 2 {
                        let owner = manager.slots[0].as_ref().unwrap();
                        let child = manager.slots[2].as_ref().unwrap();
                        check(
                            child.handles.len() == 3 && !child.console_process && !child.supervisor,
                        );
                        check(child.directory_scope.current().as_str() == "/USER");
                        check(
                            child
                                .directory_scope
                                .resolve("/README.TXT", |_| true)
                                .is_none(),
                        );
                        check(child.directory_scope.resolve("..", |_| true).is_none());
                        for handle in wire.stdio {
                            check(!owner.handles.allows(handle, HandleKind::StreamRead, 1));
                            check(!owner.handles.allows(handle, HandleKind::StreamWrite, 1));
                        }
                    }
                }
            }
        }
        check(requests == 2);
        let mut result = [0; 8];
        let parent = manager.slots[0].as_ref().unwrap();
        check(paging::copy_from_user(
            parent.process.space,
            paging::USER_DATA + 72,
            &mut result,
        ));
        check(u64::from_le_bytes(result) == 1 && !parent.process.completed);
        if scenario >= 2 {
            check(
                manager
                    .kill(if scenario == 3 { TASK } else { TASK + 2 })
                    .is_ok(),
            );
        }
        if scenario != 3 {
            let child = manager.slots[2].as_ref().unwrap();
            check(child.process.completed && child.resources_are_revoked());
            check(match scenario {
                0 => child.state == ManagedState::Exited && child.process.exit_code == 0,
                1 => child.state == ManagedState::Faulted && child.process.fault_vector == 6,
                _ => child.state == ManagedState::Killed,
            });
            check(memory::allocated_frames() == owner_frames);
        }
        let peer = manager.slots[1].as_ref().unwrap();
        let peer_id = stream_owner(peer.key);
        for (handle, expected) in [(peers[1], b"out"), (peers[2], b"err")] {
            let mut bytes = [0; 3];
            check(
                manager
                    .streams
                    .read(&peer.handles, peer_id, handle, &mut bytes)
                    == Ok(3),
            );
            check(&bytes == expected);
            check(
                manager
                    .streams
                    .read(&peer.handles, peer_id, handle, &mut bytes)
                    == Ok(0),
            );
        }
        check(
            manager
                .streams
                .write(&peer.handles, peer_id, peers[0], b"x")
                == Err(kernel::stream::StreamError::BrokenPeer),
        );
        cleanup(&mut manager);
        check(memory::allocated_frames() == baseline && active_process_count() == active);
    }
    crate::serial::println("NATIVE_SPAWN_RUNTIME_READY ring3=true startup=owned stdio=exclusive terminal=exit,fault,kill,parent reclaimed=true");

    let (mut manager, wire, peers) = fixture(b'x');
    let frames = memory::allocated_frames();
    // Trusted object resolution, late admission and budgets: no builder effects.
    for case in 0..9 {
        let mut bad = wire;
        match case {
            0 => bad.executable ^= 1,
            1 => bad.directory = bad.executable,
            2 => bad.stdio[2] = bad.stdio[1],
            3 => bad.mapped_pages = 5,
            4 => bad.handles = 2,
            5 => bad.startup_bytes = 15,
            6 => bad.payload[12] = b'0', // invalid last environment key
            7 => bad.directory ^= 1,
            _ => bad.stdio[2] ^= 1,
        }
        memory::fail_after(Some(0));
        denied(&mut manager, bad, genos_abi::USER_ERROR_INVALID_ARGUMENT);
        memory::fail_after(None);
    }
    // A readable regular file is not working-directory authority.
    manager.slots[0]
        .as_mut()
        .unwrap()
        .file_handles
        .probe_set_kind(wire.directory, USER_FILE_KIND_REGULAR);
    denied(&mut manager, wire, genos_abi::USER_ERROR_INVALID_ARGUMENT);
    manager.slots[0]
        .as_mut()
        .unwrap()
        .file_handles
        .probe_set_kind(wire.directory, USER_FILE_KIND_DIRECTORY);
    for (handle, kind) in [
        (wire.executable, HandleKind::Executable),
        (wire.directory, HandleKind::File),
    ] {
        let owner = manager.slots[0].as_mut().unwrap();
        check(owner.handles.unregister(handle, kind));
        check(owner.handles.register(handle, kind, 0));
        denied(&mut manager, wire, genos_abi::USER_ERROR_INVALID_ARGUMENT);
        let owner = manager.slots[0].as_mut().unwrap();
        check(owner.handles.unregister(handle, kind));
        check(owner.handles.register(handle, kind, 1));
    }
    // Revocation after copy-in is rechecked during trusted object resolution.
    let owner = manager.slots[0].as_mut().unwrap();
    let extra = owner
        .executables
        .open(images().0, "spawn", &mut owner.handles)
        .unwrap();
    let mut revoked = wire;
    revoked.executable = extra;
    let request = queued(&mut manager, revoked);
    let owner = manager.slots[0].as_mut().unwrap();
    check(owner.executables.close(extra, &mut owner.handles));
    check(
        manager
            .complete_process_launch(request, Some(TASK + 2))
            .is_ok(),
    );
    check(
        manager.slots[0].as_ref().unwrap().process.context.rax
            == genos_abi::USER_ERROR_INVALID_ARGUMENT,
    );
    check(memory::allocated_frames() == frames);
    let incarnation = manager.slot_incarnations[2];
    manager.slot_incarnations[2] = u64::MAX;
    denied(&mut manager, wire, genos_abi::USER_ERROR_UNAVAILABLE);
    manager.slot_incarnations[2] = incarnation;
    // Every real physical construction failure preserves parent stdio and input.
    for cutoff in 0..10 {
        memory::fail_after(Some(cutoff));
        denied(&mut manager, wire, genos_abi::USER_ERROR_UNAVAILABLE);
        memory::fail_after(None);
    }
    // Late startup failure, after a complete physical build, rolls back handle.
    let request = queued(&mut manager, wire);
    check(
        manager
            .complete_process_launch_at(request, Some(TASK + 2), paging::USER_STACK_GUARD)
            .is_ok(),
    );
    check(
        manager.slots[0].as_ref().unwrap().process.context.rax == genos_abi::USER_ERROR_UNAVAILABLE,
    );
    check(memory::allocated_frames() == frames);
    // No task grant, process-handle exhaustion, full registry and full slots.
    let request = queued(&mut manager, wire);
    check(manager.complete_process_launch(request, None).is_ok());
    check(memory::allocated_frames() == frames);
    let owner = manager.slots[0].as_mut().unwrap();
    let mut fillers = [0; PROCESS_HANDLE_CAPACITY];
    for handle in &mut fillers {
        *handle = owner
            .allocate_process_handle(ProcessKey {
                slot: 3,
                incarnation: 100,
            })
            .unwrap();
    }
    denied(&mut manager, wire, genos_abi::USER_ERROR_UNAVAILABLE);
    for handle in fillers {
        check(
            manager.slots[0]
                .as_mut()
                .unwrap()
                .close_process_handle(handle),
        );
    }
    let owner = manager.slots[0].as_mut().unwrap();
    let mut filler = 1;
    while owner.handles.len() < HANDLE_TABLE_CAPACITY {
        check(owner.handles.register(filler, HandleKind::File, 1));
        filler += 1;
    }
    // Registry fillers are private test reservations, not file metadata.
    let request = queued(&mut manager, wire);
    check(
        manager
            .complete_process_launch(request, Some(TASK + 2))
            .is_ok(),
    );
    check(
        manager.slots[0].as_ref().unwrap().process.context.rax == genos_abi::USER_ERROR_UNAVAILABLE,
    );
    for handle in 1..filler {
        check(
            manager.slots[0]
                .as_mut()
                .unwrap()
                .handles
                .unregister(handle, HandleKind::File),
        );
    }
    let (_, image) = images();
    for slot in 2..MAX_ASYNC_PROCESSES {
        let key = manager.allocate_key(slot).unwrap();
        manager.slots[slot] = Some(ManagedProcess::new(
            key,
            TASK + slot as u32,
            None,
            build_process(180 + slot as u8, 2, image).unwrap(),
        ));
    }
    let request = queued(&mut manager, wire);
    check(
        manager
            .complete_process_launch(request, Some(TASK + MAX_ASYNC_PROCESSES as u32))
            .is_ok(),
    );
    check(
        manager.slots[0].as_ref().unwrap().process.context.rax == genos_abi::USER_ERROR_UNAVAILABLE,
    );
    for slot in 2..MAX_ASYNC_PROCESSES {
        check(manager.kill(TASK + slot as u32).is_ok());
        check(manager.wait(TASK + slot as u32).is_ok());
    }
    check(memory::allocated_frames() == frames);
    let parent = manager.slots[0].as_ref().unwrap();
    let mut bytes = [0; 2];
    check(
        manager.streams.read(
            &parent.handles,
            stream_owner(parent.key),
            wire.stdio[0],
            &mut bytes,
        ) == Ok(2),
    );
    check(&bytes == b"in");
    let peer = manager.slots[1].as_ref().unwrap();
    check(
        manager
            .streams
            .write(&peer.handles, stream_owner(peer.key), peers[0], b"in")
            == Ok(2),
    );
    // Cancellation destroys the exact pending request before a reused slot can
    // receive a completion. No partial stream grant survives parent death.
    let request = queued(&mut manager, wire);
    check(manager.kill(TASK).is_ok());
    check(!manager.lifecycle_request_active(UserLifecycleRequest::Launch(request)));
    check(
        manager
            .complete_process_launch(request, Some(TASK + 2))
            .is_err(),
    );
    cleanup(&mut manager);
    check(memory::allocated_frames() == baseline && active_process_count() == active);
    crate::serial::println("NATIVE_SPAWN_RUNTIME_ROLLBACK allocation_points=10 startup=denied slots=denied handles=denied canceled=denied frames_unchanged=true");
    granted_entry();
    granted_spawn();
    crate::serial::println("SECURITY_GRANTED_SPAWN_READY call=71 ring3=true file=read writer=scoped replay=denied exhausted=denied reclaimed=true");
    sandbox();
    super::authority::run();
    utilities();
}

fn granted_spawn() {
    let baseline = memory::allocated_frames();
    let active = active_process_count();
    let (mut manager, mut wire, _) = fixture(b'x');
    let parent = manager.slots[0].as_mut().unwrap();
    let supervisor = parent.process.lifecycle_handle;
    let file = parent
        .allocate_file_handle(
            FixedText::from_str("/README.TXT"),
            FileOpenInfo {
                size: 1,
                kind: USER_FILE_KIND_REGULAR,
            },
            USER_FILE_RIGHT_READ,
            None,
        )
        .unwrap();
    let grants = spawn::Grants {
        file,
        writable: true,
    };
    for attempt in 0..3 {
        if attempt == 1 {
            wire.directory = manager.slots[0]
                .as_mut()
                .unwrap()
                .allocate_file_handle(
                    FixedText::from_str("/USER"),
                    FileOpenInfo {
                        size: 0,
                        kind: USER_FILE_KIND_DIRECTORY,
                    },
                    USER_FILE_RIGHT_READ | USER_FILE_RIGHT_MANAGE,
                    None,
                )
                .unwrap();
        }
        if attempt == 2 {
            wire.handles = 5;
        }
        let request = manager
            .queue_explicit_spawn(0, supervisor, wire, grants)
            .unwrap();
        check(
            manager
                .complete_process_launch(request, Some(TASK + 2))
                .is_ok(),
        );
        check(
            manager
                .complete_process_launch(request, Some(TASK + 2))
                .is_err(),
        );
        if attempt < 2 {
            check(manager.slots[2].is_none());
            check(
                manager.slots[0].as_ref().unwrap().process.context.rax
                    == genos_abi::USER_ERROR_INVALID_ARGUMENT,
            );
        }
    }
    let child = manager.slots[2].as_ref().unwrap();
    let handle = child.process.context.rcx;
    check(child.file_handle(handle, USER_FILE_RIGHT_READ).is_some());
    check(child.file_handle(handle, USER_FILE_RIGHT_WRITE).is_none());
    check(
        manager
            .block_file_open(2, FixedText::from_str("/TMP/X"), USER_FILE_RIGHT_WRITE)
            .is_none(),
    );
    let open = manager
        .block_file_open(2, FixedText::from_str("X"), USER_FILE_RIGHT_WRITE)
        .unwrap();
    let request = UserVfsRequest::Open(open);
    check(manager.vfs_request_active(request));
    check(manager.storage_admission(request, |_| None).is_some());
    let child = manager.slots[2].as_mut().unwrap();
    for _ in 0..8 {
        child.storage = child.storage.admit(child.process.profile, 0, true).unwrap();
    }
    check(manager.storage_admission(request, |_| None).is_none());
    check(manager.storage_admission(request, |_| Some(0)).is_some());
    cleanup(&mut manager);
    check(manager.storage_admission(request, |_| None).is_none());
    check(memory::allocated_frames() == baseline && active_process_count() == active);
}

fn granted_entry() {
    let baseline = memory::allocated_frames();
    let active = active_process_count();
    let (mut manager, mut wire, _) = fixture(b'g');
    let parent = manager.slots[0].as_mut().unwrap();
    let file = parent
        .allocate_file_handle(
            FixedText::from_str("/USER/X"),
            FileOpenInfo {
                size: 0,
                kind: USER_FILE_KIND_REGULAR,
            },
            USER_FILE_RIGHT_READ | USER_FILE_RIGHT_WRITE,
            None,
        )
        .unwrap();
    wire.handles = 4;
    check(paging::copy_to_user(
        parent.process.space,
        paging::USER_DATA + 88,
        &file.to_le_bytes(),
    ));
    check(paging::copy_to_user(
        parent.process.space,
        paging::USER_DATA + 128,
        &wire.encode(),
    ));
    for tick in 0..96 {
        if let Some(UserLifecycleRequest::Launch(request)) = manager
            .poll(tick)
            .and_then(|update| update.lifecycle_request)
        {
            check(
                manager
                    .complete_process_launch(request, Some(TASK + 2))
                    .is_ok(),
            );
        }
    }
    let child = manager.slots[2].as_ref().unwrap();
    check(
        child.state == ManagedState::Exited
            && child.process.exit_code == 0
            && child.resources_are_revoked(),
    );
    check(
        manager.slots[0]
            .as_ref()
            .unwrap()
            .file_handle(file, USER_FILE_RIGHT_WRITE)
            .is_some(),
    );
    cleanup(&mut manager);
    check(memory::allocated_frames() == baseline && active_process_count() == active);
}
