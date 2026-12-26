//! Live authority revalidation immediately before deferred VFS dispatch.
use super::*;

/// Linear, request-bound debit. A stale admission cannot replace newer
/// accounting, even if the slot has not been recycled.
pub struct Admission {
    id: AsyncRequestIdentity,
    before: kernel::sandbox::Storage,
    after: kernel::sandbox::Storage,
}

impl ProcessManager {
    /// The single coordinator checks this immediately before dispatch and
    /// installs the resulting debit only after a successful mutation.
    pub fn storage_admission(
        &self,
        request: UserVfsRequest,
        size: impl Fn(&str) -> Option<usize>,
    ) -> Option<Admission> {
        if !self.vfs_request_active(request) {
            return None;
        }
        let owner = self.slots[request.identity().owner_slot as usize].as_ref()?;
        let budget = owner.storage;
        let profile = owner.process.profile;
        let after = match request {
            UserVfsRequest::Open(r) if r.rights & USER_FILE_RIGHT_WRITE != 0 => {
                budget.admit(profile, 0, size(r.path.as_str()).is_none())
            }
            UserVfsRequest::CreateDirectory(_) => budget.admit(profile, 0, true),
            UserVfsRequest::Write(r) => budget.admit(profile, r.data.as_slice().len(), false),
            UserVfsRequest::FileTool(r) => budget.command(profile, r.command, r.scope, size),
            _ => Some(budget),
        }?;
        Some(Admission {
            id: request.identity(),
            before: budget,
            after,
        })
    }

    pub fn debit_storage(&mut self, id: AsyncRequestIdentity, debit: Admission) {
        assert_eq!(id, debit.id);
        let owner = self.slots[id.owner_slot as usize]
            .as_mut()
            .expect("serialized VFS owner");
        assert_eq!(owner.key.incarnation, id.owner_instance);
        assert_eq!(owner.storage, debit.before);
        owner.storage = debit.after;
    }

    /// Fail only the exact still-parked request whose live authority was lost.
    /// A modified service request cannot cancel the admitted original.
    pub fn reject_vfs_request(&mut self, request: UserVfsRequest) -> Option<ProcessUpdate> {
        if !self.vfs_request_current(request) || self.vfs_request_authorized(request) {
            return None;
        }
        let identity = request.identity();
        let owner = self.slots[identity.owner_slot as usize].as_mut()?;
        match request {
            UserVfsRequest::FileTool(_) => owner.pending_file_tool = None,
            UserVfsRequest::Open(_) => owner.pending_file_open = None,
            UserVfsRequest::Read(_) => owner.pending_file_read = None,
            UserVfsRequest::Write(_) => owner.pending_file_write = None,
            UserVfsRequest::Truncate(_) => owner.pending_file_truncate = None,
            UserVfsRequest::ReadDirectory(_) => owner.pending_directory_read = None,
            UserVfsRequest::CreateDirectory(_) | UserVfsRequest::RemovePath(_) => {
                owner.pending_namespace_mutation = None;
            }
        }
        owner.process.context.rax = genos_abi::USER_ERROR_INVALID_ARGUMENT;
        owner.blocked_on = BlockReason::None;
        owner.state = ManagedState::Ready;
        Some(process_update(owner))
    }

    pub(super) fn vfs_request_authorized(&self, request: UserVfsRequest) -> bool {
        let identity = request.identity();
        let Some(owner) = self.slots.iter().flatten().find(|owner| {
            owner.key.slot == identity.owner_slot
                && owner.key.incarnation == identity.owner_instance
                && !owner.process.completed
        }) else {
            return false;
        };
        let scoped = |scope: DirectoryScope, input: FixedText, path: FixedText| {
            scope == owner.directory_scope && scope.resolve(input.as_str(), |_| true) == Some(path)
        };
        // Recheck policy at deferred dispatch, including compatibility reads
        // that carry no file handle. Trusted adapters cannot amplify a service.
        if !owner
            .process
            .profile
            .allows_file_rights(USER_FILE_RIGHT_READ)
        {
            return false;
        }
        match request {
            UserVfsRequest::FileTool(request) => {
                owner
                    .process
                    .profile
                    .allows_syscall(genos_abi::USER_SYSCALL_FILE_TOOL)
                    && request.scope == owner.directory_scope
            }
            UserVfsRequest::Open(request) => {
                owner.process.profile.allows_path(
                    request.navigation.input.as_str(),
                    owner.granted_path.as_ref().map(FixedText::as_str),
                ) && owner.file_rights_allowed(request.rights)
                    && scoped(
                        request.navigation.scope,
                        request.navigation.input,
                        request.path,
                    )
            }
            UserVfsRequest::Read(request) if request.handle == 0 => {
                owner
                    .process
                    .profile
                    .allows_syscall(genos_abi::USER_SYSCALL_READ_FILE)
                    && request.offset == 0
                    && request.navigation.is_some_and(|navigation| {
                        scoped(navigation.scope, navigation.input, request.path)
                    })
            }
            UserVfsRequest::Read(request) => {
                request.navigation.is_none()
                    && owner
                        .file_handle(request.handle, USER_FILE_RIGHT_READ)
                        .is_some_and(|capability| {
                            capability.kind == USER_FILE_KIND_REGULAR
                                && capability.path == request.path
                                && capability.offset == request.offset
                        })
            }
            UserVfsRequest::Write(request) => owner
                .file_handle(request.handle, USER_FILE_RIGHT_WRITE)
                .is_some_and(|capability| {
                    capability.kind == USER_FILE_KIND_REGULAR
                        && capability.path == request.path
                        && capability.offset == request.offset
                        && mutable_file(capability.path.as_str())
                }),
            UserVfsRequest::Truncate(request) => owner
                .file_handle(request.handle, USER_FILE_RIGHT_WRITE)
                .is_some_and(|capability| {
                    capability.kind == USER_FILE_KIND_REGULAR
                        && capability.path == request.path
                        && mutable_file(capability.path.as_str())
                }),
            UserVfsRequest::ReadDirectory(request) => owner
                .file_handle(request.handle, USER_FILE_RIGHT_READ)
                .is_some_and(|capability| {
                    capability.kind == USER_FILE_KIND_DIRECTORY && capability.path == request.path
                }),
            UserVfsRequest::CreateDirectory(request) | UserVfsRequest::RemovePath(request) => owner
                .file_handle(request.handle, USER_FILE_RIGHT_MANAGE)
                .is_some_and(|capability| {
                    capability.kind == USER_FILE_KIND_DIRECTORY
                        && capability.path == request.parent
                        && mutable_directory(capability.path.as_str())
                }),
        }
    }
}

/// Queue real manager requests, independently revoke their live registries,
/// and prove that neither parked identity nor replacement handles restore access.
#[cfg(feature = "memory-test-faults")]
pub(super) fn run() {
    let frames = crate::memory::allocated_frames();
    let active = active_process_count();
    let task = 0x21a0;
    let mut manager = ProcessManager::new();
    manager.spawn_shell(task).unwrap();
    let index = manager.slots.iter().position(Option::is_some).unwrap();
    for operation in 0..6 {
        let directory = operation >= 3;
        let path = FixedText::from_str(if directory { "/USER" } else { "/USER/REVOKE" });
        let rights = if directory {
            USER_FILE_RIGHT_READ | USER_FILE_RIGHT_MANAGE
        } else {
            USER_FILE_RIGHT_READ | USER_FILE_RIGHT_WRITE
        };
        let info = FileOpenInfo {
            kind: if directory {
                USER_FILE_KIND_DIRECTORY
            } else {
                USER_FILE_KIND_REGULAR
            },
            size: 8,
        };
        let handle = manager.slots[index]
            .as_mut()
            .unwrap()
            .allocate_file_handle(path, info, rights, None)
            .unwrap();
        let request = match operation {
            0 => UserVfsRequest::Read(
                manager
                    .block_file_handle_read(index, handle, paging::USER_DATA, 1)
                    .unwrap(),
            ),
            1 => {
                let mut data = FileWriteBuffer::empty();
                data.buffer_mut()[0] = b'x';
                assert!(data.set_len(1));
                UserVfsRequest::Write(
                    manager
                        .block_file_handle_write(index, handle, data)
                        .unwrap(),
                )
            }
            2 => {
                UserVfsRequest::Truncate(manager.block_file_handle_truncate(index, handle).unwrap())
            }
            3 => UserVfsRequest::ReadDirectory(
                manager
                    .block_directory_read(
                        index,
                        handle,
                        0,
                        paging::USER_DATA,
                        core::mem::size_of::<genos_abi::UserDirectoryEntry>() as u64,
                    )
                    .unwrap(),
            ),
            4 => UserVfsRequest::CreateDirectory(
                manager
                    .block_namespace_mutation(
                        index,
                        handle,
                        FixedText::from_str("CHILD"),
                        BlockReason::DirectoryCreate,
                    )
                    .unwrap(),
            ),
            _ => UserVfsRequest::RemovePath(
                manager
                    .block_namespace_mutation(
                        index,
                        handle,
                        FixedText::from_str("CHILD"),
                        BlockReason::PathRemove,
                    )
                    .unwrap(),
            ),
        };
        assert!(
            manager.vfs_request_active(request),
            "live VFS authority denied"
        );
        assert!(
            manager.reject_vfs_request(request).is_none(),
            "live request canceled"
        );
        let mut forged = request;
        match &mut forged {
            UserVfsRequest::Read(request) => request.offset += 1,
            UserVfsRequest::Write(request) => request.offset += 1,
            UserVfsRequest::Truncate(request) => request.path = FixedText::from_str("/USER/OTHER"),
            UserVfsRequest::ReadDirectory(request) => request.cursor += 1,
            UserVfsRequest::CreateDirectory(request) | UserVfsRequest::RemovePath(request) => {
                request.target = FixedText::from_str("/USER/OTHER")
            }
            _ => unreachable!(),
        }
        assert!(
            manager.reject_vfs_request(forged).is_none(),
            "forgery canceled live request"
        );
        assert!(manager.vfs_request_active(request));
        assert!(manager.slots[index]
            .as_mut()
            .unwrap()
            .close_file_handle(handle));
        assert!(
            !manager.vfs_request_active(request),
            "revoked VFS authority accepted"
        );
        let replacement = manager.slots[index]
            .as_mut()
            .unwrap()
            .allocate_file_handle(path, info, rights, None)
            .unwrap();
        assert_ne!(replacement, handle);
        assert!(
            !manager.vfs_request_active(request),
            "reused VFS authority accepted"
        );
        assert!(
            manager.reject_vfs_request(forged).is_none(),
            "forgery canceled revoked request"
        );
        let update = manager
            .reject_vfs_request(request)
            .expect("revoked request not completed");
        assert_eq!(update.state, ManagedState::Ready);
        let owner = manager.slots[index].as_ref().unwrap();
        assert!(owner.blocked_on == BlockReason::None);
        assert_eq!(
            owner.process.context.rax,
            genos_abi::USER_ERROR_INVALID_ARGUMENT
        );
        assert!(
            manager.reject_vfs_request(request).is_none(),
            "revocation completion replayed"
        );
        assert!(manager.slots[index]
            .as_mut()
            .unwrap()
            .close_file_handle(replacement));
    }
    manager.kill(task).unwrap();
    manager.wait(task).unwrap();
    assert!(manager.slots.iter().all(Option::is_none));
    assert_eq!(active_process_count(), active);
    assert_eq!(crate::memory::allocated_frames(), frames);
    crate::serial::println(
        "SECURITY_VFS_REVALIDATION_READY operations=6 revoked=denied reused=denied wake=true replay=denied reclaimed=true",
    );
}
