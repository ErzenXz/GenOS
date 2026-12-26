//! Complete-request adapter. The admitted BSP serializes private construction,
//! registry reservations, stream transfer and the final runnable-slot store.
use super::*;
use kernel::native_spawn as native;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Grants {
    pub file: u64,
    pub writable: bool,
}

const CEILING: native::Budget = native::Budget {
    mapped_pages: genos_abi::USER_EXECUTABLE_PAGE_CAPACITY as usize + 5,
    handles: HANDLE_TABLE_CAPACITY,
    startup_bytes: native::STARTUP_BYTES,
};

fn resolve_directory(owner: &ManagedProcess, handle: u64) -> Option<DirectoryScope> {
    let directory = owner.file_handle(handle, USER_FILE_RIGHT_READ)?;
    (directory.kind == USER_FILE_KIND_DIRECTORY).then(|| DirectoryScope::new(directory.path))?
}

fn error_code(error: native::Error<ProcessBuildError>) -> u64 {
    match error {
        native::Error::UnsupportedAbi => genos_abi::USER_ERROR_UNSUPPORTED_VERSION,
        native::Error::Construction(_) => genos_abi::USER_ERROR_UNAVAILABLE,
        native::Error::Stream(kernel::stream::StreamError::Exhausted) => {
            genos_abi::USER_ERROR_UNAVAILABLE
        }
        _ => genos_abi::USER_ERROR_INVALID_ARGUMENT,
    }
}

/// Keep the fixed startup buffers off the common syscall/network stack frame.
#[inline(never)]
pub(super) fn copy_request(
    process: &mut UserProcess,
    supervisor: u64,
    address: u64,
    grants: Grants,
) -> Result<(), u64> {
    let mut bytes = [0; genos_abi::native_spawn::SIZE];
    if !syscall::lifecycle_capability_valid(process.lifecycle_handle, supervisor)
        || !paging::copy_from_user(process.space, address, &mut bytes)
    {
        return Err(genos_abi::USER_ERROR_INVALID_ARGUMENT);
    }
    let request = genos_abi::UserSpawnRequest::decode(&bytes);
    if request.version != genos_abi::native_spawn::VERSION {
        return Err(genos_abi::USER_ERROR_UNSUPPORTED_VERSION);
    }
    request
        .strings()
        .ok_or(genos_abi::USER_ERROR_INVALID_ARGUMENT)?;
    process.spawn_request = Some(request);
    process.event = ProcessEvent::SpawnExplicit { supervisor, grants };
    Ok(())
}

impl ProcessManager {
    pub(super) fn queue_explicit_spawn(
        &mut self,
        index: usize,
        supervisor: u64,
        wire: genos_abi::UserSpawnRequest,
        grants: Grants,
    ) -> Option<ProcessLaunchRequest> {
        let owner = self.slots[index].as_mut().expect("selected process exists");
        if !owner
            .handles
            .allows(supervisor, HandleKind::Lifecycle, HANDLE_RIGHT_USE)
            || wire.strings().is_none()
        {
            owner.process.context.rax = genos_abi::USER_ERROR_INVALID_ARGUMENT;
            owner.state = ManagedState::Ready;
            return None;
        }
        let Some(request_id) = owner.allocate_request_id() else {
            owner.process.context.rax = genos_abi::USER_ERROR_UNAVAILABLE;
            owner.state = ManagedState::Ready;
            return None;
        };
        owner.pending_process_launch = Some(PendingProcessLaunch {
            request_id,
            image: wire.executable,
            mode: USER_PROCESS_MODE_NORMAL,
            argument: None,
            explicit: Some((wire, grants)),
            stdio: None,
        });
        owner.state = ManagedState::Waiting;
        owner.blocked_on = BlockReason::ProcessLaunch;
        Some(ProcessLaunchRequest {
            request_id,
            owner_slot: owner.key.slot,
            owner_instance: owner.key.incarnation,
            owner_task_id: owner.task_id,
            owner_pid: owner.process.pid,
            image: wire.executable,
            mode: USER_PROCESS_MODE_NORMAL,
            argument: None,
            explicit: true,
            stdio: None,
        })
    }

    pub(super) fn complete_explicit_spawn(
        &mut self,
        index: usize,
        wire: genos_abi::UserSpawnRequest,
        grants: Grants,
        task_id: Option<u32>,
        startup_address: u64,
    ) -> Result<ProcessLaunchCompletion, LaunchError> {
        // The shared completion dispatcher has already checked the exact owned
        // request and live parent incarnation. No user pointer survives here.
        let result = self.construct_explicit(index, wire, grants, task_id, startup_address);
        let owner = self.slots[index]
            .as_mut()
            .expect("serialized parent exists");
        owner.pending_process_launch = None;
        owner.blocked_on = BlockReason::None;
        owner.state = ManagedState::Ready;
        owner.process.context.rax = result.unwrap_or_else(|code| code);
        Ok(ProcessLaunchCompletion {
            owner: process_update(owner),
        })
    }

    fn construct_explicit(
        &mut self,
        index: usize,
        wire: genos_abi::UserSpawnRequest,
        grants: Grants,
        task_id: Option<u32>,
        startup_address: u64,
    ) -> Result<u64, u64> {
        let invalid = genos_abi::USER_ERROR_INVALID_ARGUMENT;
        let unavailable = genos_abi::USER_ERROR_UNAVAILABLE;
        let (arguments, environment) = wire.strings().ok_or(invalid)?;
        let owner = self.slots[index].as_ref().unwrap();
        if !owner.handles.allows(
            owner.process.lifecycle_handle,
            HandleKind::Lifecycle,
            HANDLE_RIGHT_USE,
        ) {
            return Err(invalid);
        }
        // Metadata comes only from admitted immutable storage and a READ
        // directory object in this exact owner's authoritative registry.
        let bytes = owner
            .executables
            .get(wire.executable, &owner.handles)
            .map_err(stored_program_error)?;
        let directory = resolve_directory(owner, wire.directory).ok_or(invalid)?;
        if grants.writable
            && (!owner.file_rights_allowed(USER_FILE_RIGHT_WRITE)
                || owner
                    .file_handle(
                        wire.directory,
                        USER_FILE_RIGHT_READ | USER_FILE_RIGHT_MANAGE,
                    )
                    .is_none()
                || !mutable_directory(directory.current().as_str()))
        {
            return Err(invalid);
        }
        let file = if grants.file != 0 {
            Some(
                owner
                    .file_handles
                    .grant_read(grants.file, &owner.handles)
                    .ok_or(invalid)?,
            )
        } else {
            None
        };
        let owner_key = owner.key;
        let task_id = task_id.ok_or(unavailable)?;
        let slot = self
            .slots
            .iter()
            .position(Option::is_none)
            .ok_or(unavailable)?;
        let pid = self.allocate_pid().map_err(|_| unavailable)?;
        let key = self.allocate_key(slot).map_err(|_| unavailable)?;
        let request = native::Request {
            executable: wire.executable,
            directory: wire.directory,
            stdio: wire.stdio,
            arguments: &arguments[..wire.argument_count as usize],
            environment: (wire.environment_present != 0)
                .then_some(&environment[..wire.environment_count as usize]),
            budget: native::Budget {
                mapped_pages: usize::try_from(wire.mapped_pages).map_err(|_| invalid)?,
                handles: usize::try_from(wire.handles).map_err(|_| invalid)?,
                startup_bytes: usize::try_from(wire.startup_bytes).map_err(|_| invalid)?,
            },
        };
        // Reserve the only fallible publication handle before moving stdio.
        // It is invisible while the parent is parked, and revoked on all errors.
        let owner = self.slots[index].as_mut().unwrap();
        let handle = owner.allocate_process_handle(key).ok_or(unavailable)?;
        let context = native::Context {
            streams: &mut self.streams,
            parent: (stream_owner(owner_key), &mut owner.handles),
            child_owner: stream_owner(key),
            executable: native::Executable {
                handle: wire.executable,
                abi: genos_abi::USER_ABI_VERSION,
                layout: genos_abi::USER_IMAGE_LAYOUT_VERSION,
                bytes,
            },
            directory: native::WorkingDirectory {
                handle: wire.directory,
                scope: directory,
            },
            ceiling: CEILING,
        };
        let mut files = FileHandles::new(pid);
        let mut delegated = 0;
        let result = context
            .construct::<_, _, HANDLE_TABLE_CAPACITY>(
                &request,
                PrivateProcess::new(),
                |plan, private| {
                    private.build(pid, 0, &plan.image)?;
                    let process = private.process.as_mut().unwrap();
                    let initial_pages = usize::from(plan.image.page_count())
                        + kernel::native_image::USER_STACK_PAGES;
                    let heap_limit = (plan.budget.mapped_pages - initial_pages)
                        .min(kernel::user_heap::PAGE_CAPACITY);
                    assert!(process.heap.set_limit(heap_limit));
                    let mut startup = wire;
                    // Executable/directory handles remain with the parent. The
                    // child's directory authority is the explicit confined scope.
                    startup.executable = 0;
                    startup.directory = 0;
                    if !startup_address.is_multiple_of(16)
                        || !paging::copy_to_user(process.space, startup_address, &startup.encode())
                    {
                        return Err(ProcessBuildError::InvalidLayout);
                    }
                    process.explicit_spawn = true;
                    process.profile = if grants.writable {
                        kernel::sandbox::Profile::ScopedWriter
                    } else {
                        kernel::sandbox::Profile::ScopedReader
                    };
                    process.context.rdi = genos_abi::native_spawn::VERSION;
                    process.context.rsi = startup_address;
                    process.context.rdx = genos_abi::native_spawn::SIZE as u64;
                    process.context.rsp = startup_address - 8;
                    Ok(())
                },
            )
            .and_then(|mut pending| {
                if let Some(file) = file {
                    delegated = pending
                        .install_read(file, &mut files)
                        .ok_or(native::Error::Budget)?;
                }
                Ok(pending.publish())
            });
        let child = match result {
            Ok(child) => child,
            Err(error) => {
                assert!(self.slots[index]
                    .as_mut()
                    .unwrap()
                    .close_process_handle(handle));
                return Err(error_code(error));
            }
        };
        let (plan, registry, private) = child.into_parts();
        let mut child = ManagedProcess::new(key, task_id, Some(owner_key), private.publish());
        child.handles = registry;
        child.file_handles = files;
        child.process.context.rcx = delegated;
        child.directory_scope = plan.directory;
        // All allocations, startup copying and registry admission are complete.
        // No recoverable operation occurs between the stdio move and this store.
        self.slots[slot] = Some(child);
        DYNAMIC_PROCESSES.fetch_add(1, Ordering::AcqRel);
        Ok(handle)
    }
}
