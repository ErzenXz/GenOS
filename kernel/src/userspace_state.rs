//! Process-owned records and local authority cleanup. The parent coordinator
//! serializes mutations; sibling adapters receive access only within userspace.
//! Pending records contain values and exact identities, never user references.
use super::*;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum ProcessEvent {
    Power {
        supervisor: u64,
        action: syscall::PowerAction,
    },
    SpawnExplicit {
        supervisor: u64,
        grants: spawn::Grants,
    },
    None,
    FileTool(kernel::file_tool_command::Command),
    Stream(SyscallAction),
    Exchange {
        action: SyscallAction,
        hardware_ticks: u64,
    },
    Yield,
    Preempt,
    Sleep(u64),
    WaitChild(u8),
    ReadFile {
        path: FixedText,
        address: u64,
        capacity: u64,
    },
    SetWorkingDirectory(u64),
    WorkingDirectory {
        address: u64,
        capacity: u64,
    },
    ReadDirectory {
        handle: u64,
        cursor: u64,
        address: u64,
        length: u64,
    },
    OpenFile {
        path: FixedText,
        rights: u64,
    },
    ReadHandle {
        handle: u64,
        address: u64,
        capacity: u64,
    },
    StatHandle {
        handle: u64,
        address: u64,
        length: u64,
    },
    CloseHandle(u64),
    WriteHandle {
        handle: u64,
        data: FileWriteBuffer,
    },
    TruncateHandle {
        handle: u64,
    },
    CreateDirectory {
        parent: u64,
        name: FixedText,
    },
    RemovePath {
        parent: u64,
        name: FixedText,
    },
    ExecutableOpen(FixedText),
    NativeSpawn {
        supervisor: u64,
        executable: u64,
        argument: FixedText,
        stdio: Option<[u64; 2]>,
    },
    ProcessQuota {
        supervisor: u64,
        operation: u64,
        limit: u64,
    },
    ProcessLaunch {
        supervisor: u64,
        image: u64,
        mode: u64,
    },
    ProcessStatus {
        handle: u64,
        address: u64,
        length: u64,
    },
    ProcessPause {
        handle: u64,
        paused: bool,
    },
    ProcessKill {
        handle: u64,
    },
    ProcessReap {
        handle: u64,
        address: u64,
        length: u64,
    },
    WaitInput {
        address: u64,
        length: u64,
        mask: u64,
        timed: bool,
    },
    CreateEndpoint,
    ConnectEndpoint(u8),
    SendEndpoint {
        handle: u64,
        value: u64,
    },
    ReceiveEndpoint {
        handle: u64,
        address: u64,
        length: u64,
    },
    CloseEndpoint(u64),
    ConsoleWrite {
        handle: u64,
        text: FixedText,
        kind: LineKind,
    },
    ConsoleSetInput {
        handle: u64,
        text: FixedText,
    },
    ConsoleClear(u64),
    ConsoleMode {
        handle: u64,
        operation: u64,
        mode: u64,
    },
    ConsoleInterrupt {
        handle: u64,
        operation: u64,
    },
    SocketOpen {
        protocol: u64,
    },
    SocketConnect {
        handle: u64,
        target: u32,
        port: u16,
    },
    SocketConnect6 {
        handle: u64,
        target: [u8; 16],
        port: u16,
    },
    SocketBind {
        handle: u64,
        port: u16,
    },
    SocketListen {
        handle: u64,
        backlog: u64,
    },
    SocketAccept {
        handle: u64,
    },
    SocketSend {
        handle: u64,
        data: FileWriteBuffer,
    },
    SocketReceive {
        handle: u64,
        address: u64,
        capacity: u64,
    },
    SocketStatus {
        handle: u64,
        address: u64,
        length: u64,
    },
    SocketWait {
        handle: u64,
        readiness: u64,
        timeout_ticks: u64,
    },
    SocketShutdown {
        handle: u64,
        direction: u64,
    },
    SocketClose(u64),
    Exit,
    Fault,
}

pub(crate) struct UserProcess {
    pub(super) pid: u8,
    pub(super) space: paging::AddressSpace,
    pub(super) heap: kernel::user_heap::Heap,
    pub(super) pending_heap: Option<SyscallAction>,
    pub(super) pending_timer_fault: bool,
    pub(super) context: UserContext,
    pub(super) xstate: kernel::xstate::State,
    pub(super) segments: kernel::segments::State,
    pub(super) data_frame: u64,
    pub(super) token: u64,
    pub(super) event: ProcessEvent,
    pub(super) report: u64,
    pub(super) exit_code: u8,
    pub(super) yields: u8,
    pub(super) preemptions: u64,
    pub(super) fault_vector: u8,
    pub(super) fault_error: u64,
    pub(super) fault_address: u64,
    pub(super) completion_order: u64,
    pub(super) preemption_armed: bool,
    pub(super) elf_segments: u8,
    pub(super) elf_pages: u8,
    pub(super) executable_start: u64,
    pub(super) executable_end: u64,
    pub(super) output: FixedText,
    pub(super) output_pending: bool,
    pub(super) console_handle: u64,
    pub(super) lifecycle_handle: u64,
    pub(super) spawn_request: Option<genos_abi::UserSpawnRequest>,
    pub(super) explicit_spawn: bool,
    pub(super) dns_sequence: u16,
    pub(super) egress: kernel::sandbox::Egress,
    pub(super) profile: kernel::sandbox::Profile,
    pub(super) frames_released: bool,
    pub(super) killed: bool,
    pub(super) completed: bool,
}

pub(super) struct ManagedProcess {
    pub(super) key: ProcessKey,
    pub(super) task_id: u32,
    pub(super) parent_key: Option<ProcessKey>,
    pub(super) pipeline_member: bool,
    pub(super) console_process: bool,
    pub(super) supervisor: bool,
    pub(super) state: ManagedState,
    // Orthogonal to blocked_on: wakeups may complete while dispatch is paused.
    pub(super) paused: bool,
    pub(super) wake_at: u64,
    pub(super) blocked_on: BlockReason,
    pub(super) request_ids: RequestSequence,
    pub(super) handles: HandleTable<HANDLE_TABLE_CAPACITY>,
    pub(super) storage: kernel::sandbox::Storage,
    pub(super) granted_path: Option<FixedText>,
    pub(super) directory_scope: DirectoryScope,
    pub(super) file_handles: FileHandles,
    pub(super) endpoints: EndpointState,
    pub(super) sockets: SocketSet,
    pub(super) pending_file_open: Option<PendingFileOpen>,
    pub(super) pending_file_read: Option<PendingFileRead>,
    pub(super) pending_file_write: Option<PendingFileWrite>,
    pub(super) pending_file_truncate: Option<PendingFileTruncate>,
    pub(super) pending_directory_read: Option<PendingDirectoryRead>,
    pub(super) pending_namespace_mutation: Option<PendingNamespaceMutation>,
    pub(super) pending_file_tool: Option<FileToolRequest>,
    pub(super) pending_process_launch: Option<PendingProcessLaunch>,
    pub(super) process_handles: ProcessHandles,
    pub(super) executables: kernel::stored_program::Handles,
    pub(super) pending_input: Option<PendingInput>,
    pub(super) console_interrupt: kernel::console_interrupt::Interrupt,
    pub(super) pending_socket_wait: Option<PendingSocketWait>,
    pub(super) pending_stream_wait: Option<PendingStreamWait>,
    pub(super) process: UserProcess,
}

pub(super) fn socket_owner(managed: &ManagedProcess) -> SocketOwner {
    SocketOwner {
        slot: managed.key.slot,
        incarnation: managed.key.incarnation,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct PendingProcessLaunch {
    pub(super) request_id: u64,
    pub(super) image: u64,
    pub(super) mode: u64,
    pub(super) argument: Option<FixedText>,
    pub(super) explicit: Option<(genos_abi::UserSpawnRequest, spawn::Grants)>,
    pub(super) stdio: Option<[u64; 2]>,
}

#[derive(Clone, Copy)]
pub(super) struct PendingFileRead {
    pub(super) navigation: Option<Navigation>,
    pub(super) request_id: u64,
    pub(super) handle: u64,
    pub(super) path: FixedText,
    pub(super) offset: u64,
    pub(super) address: u64,
    pub(super) capacity: u64,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct PendingFileOpen {
    pub(super) navigation: Navigation,
    pub(super) request_id: u64,
    pub(super) path: FixedText,
    pub(super) rights: u64,
}

#[derive(Clone, Copy)]
pub(super) struct PendingFileWrite {
    pub(super) request_id: u64,
    pub(super) handle: u64,
    pub(super) path: FixedText,
    pub(super) offset: u64,
    pub(super) data: FileWriteBuffer,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct PendingFileTruncate {
    pub(super) request_id: u64,
    pub(super) handle: u64,
    pub(super) path: FixedText,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct PendingDirectoryRead {
    pub(super) request_id: u64,
    pub(super) path: FixedText,
    pub(super) handle: u64,
    pub(super) cursor: u64,
    pub(super) address: u64,
    pub(super) length: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct PendingNamespaceMutation {
    pub(super) request_id: u64,
    pub(super) parent: FixedText,
    pub(super) target: FixedText,
    pub(super) handle: u64,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct PendingInput {
    pub(super) deadline: Option<u64>,
    pub(super) address: u64,
    pub(super) length: u64,
    pub(super) mask: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct PendingSocketWait {
    pub(super) handle: u64,
    pub(super) readiness: u64,
    pub(super) deadline: u64,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum BlockReason {
    Power,
    None,
    FileTool,
    Stream,
    Endpoint,
    Child(ProcessKey),
    FileOpen,
    FileRead,
    FileWrite,
    FileTruncate,
    ProcessLaunch,
    DirectoryRead,
    DirectoryCreate,
    PathRemove,
    Input,
    Socket,
}

impl ManagedProcess {
    pub(super) fn new(
        key: ProcessKey,
        task_id: u32,
        parent_key: Option<ProcessKey>,
        process: UserProcess,
    ) -> Self {
        let endpoints = EndpointState::new(process.pid);
        let console_process = process.console_handle != 0;
        let supervisor = process.lifecycle_handle != 0;
        let mut handles = HandleTable::new();
        if process.console_handle != 0 {
            assert!(handles.register(
                process.console_handle,
                HandleKind::Console,
                HANDLE_RIGHT_USE,
            ));
        }
        if process.lifecycle_handle != 0 {
            assert!(handles.register(
                process.lifecycle_handle,
                HandleKind::Lifecycle,
                HANDLE_RIGHT_USE,
            ));
        }
        Self {
            key,
            task_id,
            parent_key,
            pipeline_member: false,
            console_process,
            supervisor,
            state: ManagedState::Ready,
            paused: false,
            wake_at: 0,
            blocked_on: BlockReason::None,
            request_ids: RequestSequence::new(),
            handles,
            storage: Default::default(),
            granted_path: None,
            directory_scope: DirectoryScope::new(FixedText::from_str("/")).expect("valid root"),
            file_handles: FileHandles::new(process.pid),
            endpoints,
            sockets: SocketSet::new(),
            pending_file_open: None,
            pending_file_read: None,
            pending_file_write: None,
            pending_file_truncate: None,
            pending_directory_read: None,
            pending_namespace_mutation: None,
            pending_file_tool: None,
            pending_process_launch: None,
            process_handles: ProcessHandles::new(),
            executables: kernel::stored_program::Handles::new(),
            pending_input: None,
            console_interrupt: kernel::console_interrupt::Interrupt::new(),
            pending_socket_wait: None,
            pending_stream_wait: None,
            process,
        }
    }

    pub(super) fn allocate_file_handle(
        &mut self,
        path: FixedText,
        info: FileOpenInfo,
        rights: u64,
        snapshot: Option<&[u8]>,
    ) -> Option<u64> {
        if !self.file_rights_allowed(rights) {
            return None;
        }
        self.file_handles
            .allocate(path, info, rights, snapshot, &mut self.handles)
    }

    pub(super) fn allocate_request_id(&mut self) -> Option<u64> {
        self.request_ids.allocate()
    }

    pub(super) fn file_handle(&self, handle: u64, required_rights: u64) -> Option<&FileCapability> {
        if required_rights != 0 && !self.file_rights_allowed(required_rights) {
            return None;
        }
        self.file_handles
            .get(handle, required_rights, &self.handles)
    }

    pub(super) fn file_rights_allowed(&self, rights: u64) -> bool {
        self.process.profile.allows_file_rights(rights)
    }

    pub(super) fn close_file_handle(&mut self, handle: u64) -> bool {
        self.file_handles.close(handle, &mut self.handles)
    }

    pub(super) fn allocate_process_handle(&mut self, target: ProcessKey) -> Option<u64> {
        self.process_handles
            .allocate(target, &PROCESS_HANDLE_GENERATIONS, &mut self.handles)
    }

    pub(super) fn process_capability(&self, handle: u64) -> Option<ProcessCapability> {
        self.process_handles.get(handle, &self.handles)
    }

    pub(super) fn close_process_handle(&mut self, handle: u64) -> bool {
        self.process_handles.close(handle, &mut self.handles)
    }

    pub(super) fn revoke_resources(&mut self, streams: &mut StreamPool) {
        self.paused = false;
        streams.close_owner(&mut self.handles, stream_owner(self.key));
        self.pending_stream_wait = None;
        self.sockets.close_owner(SocketOwner {
            slot: self.key.slot,
            incarnation: self.key.incarnation,
        });
        self.granted_path = None;
        self.handles.clear();
        self.file_handles.clear();
        self.endpoints.clear_payload();
        self.pending_file_open = None;
        self.pending_file_read = None;
        self.pending_file_write = None;
        self.pending_file_truncate = None;
        self.pending_directory_read = None;
        self.pending_namespace_mutation = None;
        self.pending_file_tool = None;
        self.pending_process_launch = None;
        self.process_handles.clear();
        self.executables.clear();
        self.pending_input = None;
        self.blocked_on = BlockReason::None;
        self.console_interrupt.disarm();
        self.pending_socket_wait = None;
        self.process.console_handle = 0;
        self.process.lifecycle_handle = 0;
    }

    pub(super) fn handle_table_is_consistent(&self, streams: &StreamPool) -> bool {
        let expected = self.executables.len()
            + streams.owner_end_count(stream_owner(self.key))
            + self.file_handles.len()
            + self.endpoints.len()
            + self.process_handles.len()
            + self.sockets.len_owner(SocketOwner {
                slot: self.key.slot,
                incarnation: self.key.incarnation,
            })
            + usize::from(self.process.console_handle != 0)
            + usize::from(self.process.lifecycle_handle != 0);
        if self.handles.len() != expected
            || !self.executables.is_consistent(&self.handles)
            || !streams.owner_registry_is_consistent(&self.handles, stream_owner(self.key))
        {
            return false;
        }
        if self.process.console_handle != 0
            && (!self.handles.allows(
                self.process.console_handle,
                HandleKind::Console,
                HANDLE_RIGHT_USE,
            ) || self.handles.allows(
                self.process.console_handle,
                HandleKind::Lifecycle,
                HANDLE_RIGHT_USE,
            ))
        {
            return false;
        }
        if self.process.lifecycle_handle != 0
            && (!self.handles.allows(
                self.process.lifecycle_handle,
                HandleKind::Lifecycle,
                HANDLE_RIGHT_USE,
            ) || self.handles.allows(
                self.process.lifecycle_handle,
                HandleKind::Console,
                HANDLE_RIGHT_USE,
            ))
        {
            return false;
        }
        if !self.file_handles.registry_is_consistent(&self.handles) {
            return false;
        }
        if !self.endpoints.registry_is_consistent(&self.handles) {
            return false;
        }
        let owner = socket_owner(self);
        if self.sockets.handles(owner).any(|handle| {
            !self
                .handles
                .allows(handle, HandleKind::Socket, HANDLE_RIGHT_USE)
                || self.handles.allows(handle, HandleKind::File, 0)
        }) {
            return false;
        }
        self.process_handles.registry_is_consistent(&self.handles)
    }

    pub(super) fn resources_are_revoked(&self) -> bool {
        self.handles.is_empty()
            && self.granted_path.is_none()
            && self.file_handles.is_empty()
            && self.endpoints.resources_are_revoked()
            && self.sockets.len_owner(SocketOwner {
                slot: self.key.slot,
                incarnation: self.key.incarnation,
            }) == 0
            && self.process_handles.is_empty()
            && self.executables.is_empty()
            && self.pending_file_open.is_none()
            && self.pending_file_read.is_none()
            && self.pending_file_write.is_none()
            && self.pending_file_truncate.is_none()
            && self.pending_directory_read.is_none()
            && self.pending_namespace_mutation.is_none()
            && self.pending_file_tool.is_none()
            && self.pending_process_launch.is_none()
            && self.pending_input.is_none()
            && self.blocked_on == BlockReason::None
            && !self.console_interrupt.armed()
            && self.pending_socket_wait.is_none()
            && self.pending_stream_wait.is_none()
            && self.process.console_handle == 0
            && self.process.lifecycle_handle == 0
    }
}

// Every adapter operation uses the exact process address-space authority. Paging
// validates live ownership and permissions and copies physical aliases while IRQs
// are excluded; background completion intentionally permits an inactive root.
impl kernel::userspace_copy::Memory for UserProcess {
    fn valid_range(&self, address: u64, length: usize, write: bool) -> bool {
        paging::valid_user_range(self.space, address, length, write)
    }
    fn copy_from(&self, address: u64, output: &mut [u8]) -> bool {
        paging::copy_from_user(self.space, address, output)
    }
    fn copy_to(&self, address: u64, input: &[u8]) -> bool {
        paging::copy_to_user(self.space, address, input)
    }
}

/// Exercise the record owner directly, without scheduler/syscall coordination.
/// Real address-space allocation/reclamation stays production paging code.
#[cfg(feature = "validation-boot")]
pub(super) fn run_owner_probe(bytes: &[u8]) -> bool {
    let baseline = memory::allocated_frames();
    let active = active_process_count();
    let Ok(mut process) = build_process(127, TOKEN_DYNAMIC_BASE | 127, bytes) else {
        return false;
    };
    process.profile = kernel::sandbox::Profile::ScopedReader;
    let mut owner = ManagedProcess::new(
        ProcessKey {
            slot: 0,
            incarnation: 1,
        },
        0x1f40,
        None,
        process,
    );
    let mut streams = StreamPool::new();
    let path = FixedText::from_str("/USER/OWNER.TXT");
    let info = FileOpenInfo {
        size: 5,
        kind: USER_FILE_KIND_REGULAR,
    };
    let mut handles = [0; FILE_HANDLE_CAPACITY];
    for handle in &mut handles {
        let Some(allocated) =
            owner.allocate_file_handle(path, info, USER_FILE_RIGHT_READ, Some(b"owned"))
        else {
            fail("PROCESS_OWNER_CAPACITY_FAILED");
        };
        *handle = allocated;
    }
    let mut passed = owner.handle_table_is_consistent(&streams)
        && owner
            .allocate_file_handle(path, info, USER_FILE_RIGHT_READ, Some(b"owned"))
            .is_none()
        && owner
            .file_handle(handles[0], USER_FILE_RIGHT_WRITE)
            .is_none()
        && owner
            .file_handle(handles[0] ^ (1 << 55), USER_FILE_RIGHT_READ)
            .is_none()
        && owner.allocate_request_id() == Some(1);
    owner.pending_file_read = Some(PendingFileRead {
        navigation: None,
        request_id: 1,
        handle: handles[0],
        path,
        offset: 0,
        address: paging::USER_DATA,
        capacity: 5,
    });
    owner.state = ManagedState::Waiting;
    owner.blocked_on = BlockReason::FileRead;
    passed &= !owner.resources_are_revoked();
    owner.revoke_resources(&mut streams);
    passed &= owner.resources_are_revoked()
        && owner.handle_table_is_consistent(&streams)
        && handles
            .iter()
            .all(|handle| owner.file_handle(*handle, USER_FILE_RIGHT_READ).is_none())
        && owner.allocate_request_id() == Some(2);
    // Cleanup preserves spent generations and request IDs within this owner.
    let replacement = owner.allocate_file_handle(path, info, USER_FILE_RIGHT_READ, Some(b"owned"));
    passed &= replacement.is_some_and(|handle| !handles.contains(&handle));
    owner.revoke_resources(&mut streams);
    owner.revoke_resources(&mut streams);
    passed &= owner.resources_are_revoked()
        && reclaim_process(&mut owner.process).is_ok_and(|released| released > 0)
        && reclaim_process(&mut owner.process) == Ok(0)
        && !copy_to_user_data(&owner.process, paging::USER_DATA, b"stale")
        && memory::allocated_frames() == baseline
        && active_process_count() == active;
    passed
}
