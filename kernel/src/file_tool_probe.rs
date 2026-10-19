//! Real manager identity, path-handle revocation and canceled publication proof.
use super::*;
use kernel::file_tool_command::Command;

fn check(value: bool) {
    if !value {
        fail("USER_FILE_TOOLS_PROBE_FAILED");
    }
}

pub(super) fn run() {
    let frames = crate::memory::allocated_frames();
    let active = active_process_count();
    let mut manager = ProcessManager::new();
    const TASK: u32 = 0x10e0;
    manager.spawn_shell(TASK).unwrap();
    manager.spawn_shell(TASK + 1).unwrap();
    let mut vfs = RamVfs::new();
    vfs.init_root();
    vfs.mkdir("/USER").unwrap();
    vfs.write("/USER/A", b"source").unwrap();
    vfs.write("/USER/B", b"destination").unwrap();
    let command =
        Command::from_bytes(genos_abi::USER_FILE_TOOL_MOVE, b"/USER/A", b"/USER/B", 0).unwrap();
    let mut handles = [[0; 2]; 2];
    for (index, row) in handles.iter_mut().enumerate() {
        let owner = manager.slots[index].as_mut().unwrap();
        for (handle, path) in row.iter_mut().zip(["/USER/A", "/USER/B"]) {
            *handle = owner
                .allocate_file_handle(
                    FixedText::from_str(path),
                    FileOpenInfo {
                        size: 6,
                        kind: USER_FILE_KIND_REGULAR,
                    },
                    USER_FILE_RIGHT_READ | USER_FILE_RIGHT_WRITE,
                    None,
                )
                .unwrap();
        }
    }
    let request = manager.block_file_tool(0, command).unwrap();
    let mut variants = [request; 10];
    variants[0].request_id += 1;
    variants[1].owner_slot = 1;
    variants[2].owner_instance += 1;
    variants[3].task_id += 1;
    variants[4].pid += 1;
    variants[5].scope = DirectoryScope::new(FixedText::from_str("/USER")).unwrap();
    variants[6].command.source = FixedText::from_str("/USER/B");
    variants[7].command.argument = FixedText::from_str("/USER/A");
    variants[8].command.operation = genos_abi::USER_FILE_TOOL_COPY;
    variants[9].command.line = 1;
    for variant in variants {
        check(!manager.vfs_request_active(UserVfsRequest::FileTool(variant)));
        check(manager.complete_file_tool(variant, None).is_err());
        check(manager.vfs_request_active(UserVfsRequest::FileTool(request)));
    }
    manager.complete_file_tool(request, None).unwrap();
    check(!manager.vfs_request_active(UserVfsRequest::FileTool(request)));
    check(manager.complete_file_tool(request, None).is_err());
    for (index, row) in handles.iter().enumerate() {
        for handle in row {
            check(
                manager.slots[index]
                    .as_ref()
                    .unwrap()
                    .file_handle(*handle, USER_FILE_RIGHT_WRITE)
                    .is_some(),
            );
        }
    }
    let request = manager.block_file_tool(0, command).unwrap();
    let effect = command.apply(&mut vfs, request.scope).unwrap();
    manager.complete_file_tool(request, Some(effect)).unwrap();
    check(vfs.read("/USER/A").is_err() && vfs.read("/USER/B") == Ok(b"source"));
    for (index, row) in handles.iter().enumerate() {
        let owner = manager.slots[index].as_mut().unwrap();
        for handle in row {
            check(owner.file_handle(*handle, USER_FILE_RIGHT_READ).is_none());
            check(!owner.close_file_handle(*handle));
        }
        // Reuse every slot; old generations still have no authority.
        for _ in 0..FILE_HANDLE_CAPACITY {
            check(
                owner
                    .allocate_file_handle(
                        FixedText::from_str("/USER/B"),
                        FileOpenInfo {
                            size: 6,
                            kind: USER_FILE_KIND_REGULAR,
                        },
                        USER_FILE_RIGHT_READ,
                        None,
                    )
                    .is_some(),
            );
        }
        for handle in row {
            check(owner.file_handle(*handle, USER_FILE_RIGHT_READ).is_none());
        }
    }
    let copy =
        Command::from_bytes(genos_abi::USER_FILE_TOOL_COPY, b"/USER/B", b"/USER/C", 0).unwrap();
    // Full file-handle tables do not require an extra staging handle or node.
    let canceled = manager.block_file_tool(0, copy).unwrap();
    manager.kill(TASK).unwrap();
    check(!manager.vfs_request_active(UserVfsRequest::FileTool(canceled)));
    check(manager.complete_file_tool(canceled, None).is_err());
    check(vfs.read("/USER/C").is_err());
    manager.wait(TASK).unwrap();
    manager.spawn_shell(TASK + 2).unwrap();
    check(!manager.vfs_request_active(UserVfsRequest::FileTool(canceled)));
    let replacement = manager.block_file_tool(0, copy).unwrap();
    check(replacement.owner_instance != canceled.owner_instance);
    check(manager.complete_file_tool(canceled, None).is_err());
    manager.complete_file_tool(replacement, None).unwrap();
    manager.kill(TASK + 2).unwrap();
    manager.wait(TASK + 2).unwrap();
    manager.kill(TASK + 1).unwrap();
    manager.wait(TASK + 1).unwrap();
    check(manager.slots.iter().all(Option::is_none));
    check(crate::memory::allocated_frames() == frames && active_process_count() == active);
    crate::serial::println(
        "USER_FILE_TOOLS_OK identity=exact cancel=clean move=revoke frames=reclaimed",
    );
}

pub(super) fn canceled(manager: &mut ProcessManager, task: u32) -> UserVfsRequest {
    manager.spawn_shell(task).unwrap();
    let index = manager
        .slots
        .iter()
        .position(|slot| slot.as_ref().is_some_and(|owner| owner.task_id == task))
        .unwrap();
    let command = Command::from_bytes(
        genos_abi::USER_FILE_TOOL_COPY,
        b"/README.TXT",
        b"/USER/C2CANCEL",
        0,
    )
    .unwrap();
    let request = manager.block_file_tool(index, command).unwrap();
    manager.kill(task).unwrap();
    manager.wait(task).unwrap();
    UserVfsRequest::FileTool(request)
}
