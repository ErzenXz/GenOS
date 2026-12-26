#[cfg(feature = "validation-boot")]
#[path = "service_console_probe.rs"]
mod service_console_probe;

use kernel::{
    console_text::FixedText,
    input::{InputEvent, KeyEvent},
    scoped_cell::ScopedCell,
    session_volume::{self, SessionVolume},
    socket::SocketProtocol,
    tasks::{TaskRegistry, TaskSnapshotSet, TaskState},
    vfs::{NodeKind, RamVfs, VfsError},
    vfs_snapshot::VfsSnapshot,
};

use crate::{network, serial, storage, userspace};

const MAX_RUNTIME_EVENTS: usize = 4;
pub const SHELL_TASK_ID: u32 = 0x100;
static VFS_ROLLBACK: ScopedCell<VfsSnapshot> = ScopedCell::new(VfsSnapshot::new());

// The single BSP coordinator holds this scope from capture through mutation,
// storage commit and any restore/status publication. IRQ handlers never enter it.
pub(crate) fn extend_rollback(bytes: &'static mut [u8; kernel::vfs::LARGE_ARENA_BYTES]) {
    with_vfs_rollback(|saved| saved.extend(bytes));
}

fn with_vfs_rollback<R>(operation: impl for<'a> FnOnce(&'a mut VfsSnapshot) -> R) -> R {
    VFS_ROLLBACK.try_with(operation).unwrap_or_else(|_| {
        crate::arch::disable_interrupts();
        serial::println("VFS_TRANSACTION_REJECTED policy=halt");
        crate::arch::halt_loop();
    })
}

// Only the serialized VFS coordinator uses the boot-local pool. Keep it
// outside the kernel stack and the GFS2 rollback and recovery snapshots.
static SESSION: ScopedCell<SessionVolume> = ScopedCell::new(SessionVolume::new());

fn with_session<R>(operation: impl for<'a> FnOnce(&'a mut SessionVolume) -> R) -> R {
    SESSION.try_with(operation).expect("session volume reentry")
}

pub(crate) fn session_directory(path: &str) -> bool {
    with_session(|volume| volume.is_directory(path))
}

enum SocketTransportProgress {
    Pending,
    Complete {
        bytes: [u8; genos_abi::USER_SOCKET_BUFFER_CAPACITY as usize],
        len: usize,
    },
    Failed,
}

/// One in-flight passive handshake bound to the exact listener capability
/// that owned its destination port when the SYN was admitted.
#[derive(Clone, Copy)]
struct PassiveHandshakeState {
    tuple: network::PassiveTcpFailure,
    listener: userspace::UserTcpListener,
}

/// One accepted or pending passive stream, tracked per exact peer tuple so
/// several accepted clients can be served concurrently.
#[derive(Clone, Copy)]
struct PassiveStreamState {
    peer: kernel::socket::TcpServerPeer,
    listener: Option<userspace::UserTcpListener>,
    stream: Option<userspace::UserTcpStream>,
    send: Option<userspace::UserTcpStreamSend>,
    close_started: bool,
}

#[derive(Clone, Copy)]
pub struct TaskIds {
    pub desktop: u32,
    pub shell: u32,
    pub input: u32,
    pub vfs: u32,
    pub idle: u32,
}

// This fixed-capacity no-heap event remains Copy; indirection would change that contract.
#[allow(dead_code, clippy::large_enum_variant)]
#[derive(Clone, Copy)]
pub enum RuntimeEvent {
    Process(userspace::ProcessUpdate),
    Error(userspace::LaunchError),
}

pub struct RuntimeBatch {
    events: [Option<RuntimeEvent>; MAX_RUNTIME_EVENTS],
    len: usize,
    pub vfs_changed: bool,
}

impl RuntimeBatch {
    const fn new() -> Self {
        Self {
            events: [None; MAX_RUNTIME_EVENTS],
            len: 0,
            vfs_changed: false,
        }
    }

    fn push(&mut self, event: RuntimeEvent) {
        if self.len < self.events.len() {
            self.events[self.len] = Some(event);
            self.len += 1;
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = RuntimeEvent> + '_ {
        self.events[..self.len].iter().filter_map(|event| *event)
    }
}

pub struct RuntimeCoordinator {
    tasks: TaskRegistry,
    task_snapshot: TaskSnapshotSet,
    ids: TaskIds,
    services: kernel::supervision::Supervisor<userspace::ProcessManager>,
    #[cfg(feature = "validation-boot")]
    service_starts: usize,
    vfs: RamVfs,
    persistent_fs: storage::PersistentFs,
    pending_vfs_request: Option<userspace::UserVfsRequest>,
    pending_lifecycle_request: Option<userspace::UserLifecycleRequest>,
    pending_socket_request: Option<userspace::UserSocketRequest>,
    socket_transport_started: bool,
    tcp_handshakes: [Option<PassiveHandshakeState>; network::PASSIVE_TCP_HANDSHAKE_SLOTS],
    tcp_streams: [Option<PassiveStreamState>; network::PASSIVE_TCP_STREAM_SLOTS],
    shell_restart_budget: kernel::session::RestartBudget,
    power_request: Option<kernel::syscall::PowerAction>,
    power_stopping: bool,
    next_process_task_id: u32,
    completed_vfs_requests: u64,
    completed_lifecycle_launches: u64,
    last_completed_vfs_identity: Option<userspace::AsyncRequestIdentity>,
    last_completed_lifecycle_identity: Option<userspace::AsyncRequestIdentity>,
    last_completed_socket_identity: Option<userspace::AsyncRequestIdentity>,
}

impl RuntimeCoordinator {
    pub fn new(
        tasks: TaskRegistry,
        ids: TaskIds,
        processes: userspace::ProcessManager,
        vfs: RamVfs,
        persistent_fs: storage::PersistentFs,
    ) -> Self {
        let mut coordinator = Self {
            tasks,
            task_snapshot: TaskSnapshotSet::new(),
            ids,
            services: kernel::supervision::Supervisor::new(processes),
            #[cfg(feature = "validation-boot")]
            service_starts: 0,
            vfs,
            persistent_fs,
            pending_vfs_request: None,
            pending_lifecycle_request: None,
            pending_socket_request: None,
            socket_transport_started: false,
            tcp_handshakes: [None; network::PASSIVE_TCP_HANDSHAKE_SLOTS],
            tcp_streams: [None; network::PASSIVE_TCP_STREAM_SLOTS],
            shell_restart_budget: kernel::session::RestartBudget::new(),
            power_request: None,
            power_stopping: false,
            next_process_task_id: SHELL_TASK_ID + 1,
            completed_vfs_requests: 0,
            completed_lifecycle_launches: 0,
            last_completed_vfs_identity: None,
            last_completed_lifecycle_identity: None,
            last_completed_socket_identity: None,
        };
        #[cfg(feature = "validation-boot")]
        {
            let frames = crate::memory::allocated_frames();
            let before = file_tool_probe_hash(&coordinator.vfs);
            coordinator.pending_vfs_request = Some(
                coordinator
                    .services
                    .backend_mut()
                    .canceled_file_tool_probe(0x10df),
            );
            let mut batch = RuntimeBatch::new();
            // Exercise the actual publication entry, not just manager lookup.
            coordinator.complete_vfs_request(0, &mut batch);
            if file_tool_probe_hash(&coordinator.vfs) != before
                || coordinator.pending_vfs_request.is_some()
                || coordinator.completed_vfs_requests != 0
                || batch.len != 0
                || crate::memory::allocated_frames() != frames
            {
                serial::println("USER_FILE_TOOLS_CANCEL_FAILED");
                crate::arch::halt_loop();
            }
            serial::println("USER_FILE_TOOLS_CANCEL_OK coordinator=stale-drop");
        }
        // Validation's temporary cancellation owner is already reclaimed. The
        // normal recipe table is empty; reserve the console slot before service
        // admission, while preserving that existing construction regression.
        coordinator
            .services
            .backend_mut()
            .configure_services(&[])
            .expect("runtime requires its live console in slot zero");
        coordinator.refresh_task_snapshot();
        coordinator
    }

    /// Trusted boot policy only: no process gains management authority from a
    /// name or ProcessKey. Recipes use immutable admitted images, not user PIDs.
    #[allow(dead_code)] // Trusted boot recipe API; the reference recipe table is empty.
    pub fn configure_services(
        &mut self,
        recipes: &[userspace::ServiceRecipe],
        policy: kernel::restart::Policy,
    ) -> bool {
        // Validate policy before changing backend configuration.
        if !self.services.is_empty()
            || kernel::restart::Budget::new(policy).is_none()
            || self
                .services
                .backend_mut()
                .configure_services(recipes)
                .is_err()
        {
            return false;
        }
        for recipe in recipes {
            if self
                .services
                .register(
                    userspace::SERVICE_OWNER,
                    recipe.name,
                    recipe.members,
                    policy,
                )
                .is_err()
            {
                self.services.close_owner(userspace::SERVICE_OWNER);
                return false;
            }
        }
        true
    }

    /// Kernel-authenticated recipient only. Resolve the current discovery
    /// instance again before delegating a typed, revocable endpoint capability.
    #[allow(dead_code)] // Trusted service adapter; no ambient userspace name lookup.
    pub fn connect_service(
        &mut self,
        name: &[u8],
        recipient: kernel::process_handle::ProcessKey,
    ) -> Option<u64> {
        let instance = self.services.discover(userspace::SERVICE_OWNER, name)?;
        if !self.services.resolve(userspace::SERVICE_OWNER, instance) {
            return None;
        }
        self.services
            .backend_mut()
            .delegate_service_endpoint(instance, recipient)
    }

    /// Bounded cleanup before the irreversible allocator-free recovery handoff.
    pub fn stop_services(&mut self) {
        self.services.close_owner(userspace::SERVICE_OWNER);
        self.refresh_task_snapshot();
    }

    pub fn take_power_request(&mut self) -> Option<kernel::syscall::PowerAction> {
        self.power_request.take()
    }

    /// Irreversible, synchronous BSP stop. No process or supervisor is polled
    /// after admission; every collection below has a fixed compile-time bound.
    pub fn stop_for_power(&mut self) -> bool {
        self.power_stopping = true;
        self.stop_services();
        serial::println("POWER_SERVICES_STOPPED");
        let processes_stopped = self.services.backend_mut().stop_all_for_power();
        self.pending_vfs_request = None;
        self.pending_lifecycle_request = None;
        self.pending_socket_request = None;
        self.socket_transport_started = false;
        self.tcp_handshakes.fill(None);
        self.tcp_streams.fill(None);
        self.refresh_task_snapshot();
        serial::println(if processes_stopped {
            "POWER_PROCESSES_STOPPED"
        } else {
            "POWER_PROCESSES_FAILED policy=recovery"
        });
        let network_stopped = network::stop_for_power();
        serial::println(if network_stopped {
            "POWER_NETWORK_STOPPED"
        } else {
            "POWER_NETWORK_FAILED policy=recovery"
        });
        let drained = match self.persistent_fs.drain_for_power(&mut self.vfs) {
            storage::PowerDrainOutcome::Drained => {
                serial::println("POWER_STORAGE_DRAINED");
                true
            }
            storage::PowerDrainOutcome::Unavailable => {
                serial::println("POWER_STORAGE_UNAVAILABLE");
                true
            }
            storage::PowerDrainOutcome::Quarantined => {
                serial::println("POWER_STORAGE_QUARANTINED policy=recovery");
                false
            }
            storage::PowerDrainOutcome::Failed => {
                serial::println("POWER_STORAGE_FAILED policy=recovery");
                false
            }
        };
        processes_stopped && network_stopped && drained
    }

    #[allow(dead_code)]
    // Retained for the deferred graphical task surface until ROADMAP F4 removes or isolates it.
    pub fn task_snapshot(&self) -> &TaskSnapshotSet {
        &self.task_snapshot
    }

    pub fn process_snapshot_is_authoritative(&self) -> bool {
        self.services
            .backend()
            .task_snapshots_match(&self.task_snapshot)
    }

    pub fn unified_handle_table_is_authoritative(&self) -> bool {
        self.services
            .backend()
            .unified_handle_table_is_authoritative()
    }

    pub fn async_request_identity_is_authoritative(&self) -> bool {
        let Some(vfs) = self.last_completed_vfs_identity else {
            return false;
        };
        let Some(lifecycle) = self.last_completed_lifecycle_identity else {
            return false;
        };
        let socket_identity_is_valid =
            match (network::config(), self.last_completed_socket_identity) {
                (Some(_), Some(socket)) => {
                    socket.request_id != 0
                        && vfs.owner_slot == socket.owner_slot
                        && vfs.owner_instance == socket.owner_instance
                        && vfs.request_id != socket.request_id
                        && lifecycle.request_id != socket.request_id
                }
                (None, None) => true,
                _ => false,
            };
        vfs.request_id != 0
            && lifecycle.request_id != 0
            && vfs.owner_slot == lifecycle.owner_slot
            && vfs.owner_instance == lifecycle.owner_instance
            && vfs.request_id != lifecycle.request_id
            && socket_identity_is_valid
            && self.pending_vfs_request.is_none()
            && self.pending_lifecycle_request.is_none()
            && self.pending_socket_request.is_none()
            && !self.socket_transport_started
    }

    #[allow(dead_code)]
    // Retained for the deferred graphical file surface until ROADMAP F4 removes or isolates it.
    pub fn vfs(&self) -> &RamVfs {
        &self.vfs
    }

    pub fn console_process_active(&self) -> bool {
        self.services.backend().console_process_active()
    }

    pub fn console_input_ready(&self) -> bool {
        self.services.backend().console_input_ready()
    }

    pub fn console_waiter(&self) -> Option<kernel::process_handle::ProcessKey> {
        self.services.backend().console_waiter()
    }

    pub fn console_mode(&self) -> u64 {
        self.services.backend().console_mode()
    }

    pub fn console_interrupt_armed(&self) -> bool {
        self.services.backend().console_interrupt_armed()
    }

    /// Serial fallback only: normal dispatch never resumes after the handoff.
    /// The storage owner seals write authority even if remount fails.
    pub fn recovery_mount_read_only(&mut self) -> storage::ReadOnlyRemountOutcome {
        self.persistent_fs.remount_read_only(&mut self.vfs)
    }

    pub fn recovery_backup(&self, output: &mut [u8]) -> Option<usize> {
        self.persistent_fs.backup_into(&self.vfs, output)
    }

    pub fn recovery_restore(&mut self, snapshot: &[u8]) -> storage::RecoveryOutcome {
        self.persistent_fs.recovery_restore(&mut self.vfs, snapshot)
    }

    pub fn recovery_repair(&mut self) -> storage::RecoveryOutcome {
        self.persistent_fs.recovery_repair(&mut self.vfs)
    }

    pub fn run_headless_boot_probe(&mut self, max_steps: u16) -> bool {
        let initial_vfs = self.completed_vfs_requests;
        let initial_lifecycle = self.completed_lifecycle_launches;
        let started = crate::interrupts::ticks();
        // Socket peers run on real time. Counting coordinator iterations as
        // timer ticks can expire every parked socket before a host packet
        // arrives, making the readiness proof depend on host CPU speed.
        // Bound both work and elapsed time while using the actual timer.
        for _ in 0..u64::from(max_steps).saturating_mul(64) {
            let tick = crate::interrupts::poll_fallback_tick();
            if tick.saturating_sub(started) > u64::from(max_steps) {
                break;
            }
            let _ = self.advance(tick);
            self.finish_iteration(false, tick);
            if self.completed_vfs_requests > initial_vfs
                && self.completed_lifecycle_launches > initial_lifecycle
                // An independent network helper may launch while the shell is
                // still running startup proofs. Keep its timers on real ticks
                // until the console can accept the transcript commands.
                && self.console_input_ready()
            {
                serial::trace::print("HEADLESS_RUNTIME_OK vfs=");
                serial::trace::print_u64(self.completed_vfs_requests - initial_vfs);
                serial::trace::print(" lifecycle=");
                serial::trace::print_u64(self.completed_lifecycle_launches - initial_lifecycle);
                serial::trace::println("");
                return true;
            }
        }
        false
    }

    pub fn run_console_transcript_probe(&mut self) -> bool {
        for _ in 0..1024 {
            if self.console_input_ready() {
                break;
            }
            let _ = self.advance(0);
            self.finish_iteration(false, 0);
        }
        if !self.console_input_ready() {
            return false;
        }

        let mut saw_echo_prompt = false;
        let mut saw_echo_output = false;
        let mut saw_uname_prompt = false;
        let mut saw_uname_output = false;
        if !self.drive_console_command(
            b"echo qemu-console",
            &mut saw_echo_prompt,
            &mut saw_echo_output,
            b"/> echo qemu-console",
            b"qemu-console",
        ) || !self.drive_console_command(
            b"uname",
            &mut saw_uname_prompt,
            &mut saw_uname_output,
            b"/> uname",
            b"GenOS v0.56 ring3-shell x86_64 ABI 19",
        ) {
            return false;
        }
        if saw_echo_prompt && saw_echo_output && saw_uname_prompt && saw_uname_output {
            serial::trace::println("USER_CONSOLE_TRANSCRIPT_OK commands=2");
            serial::trace::println("USER_CONSOLE_HEADLESS_OK");
            true
        } else {
            false
        }
    }

    fn drive_console_command(
        &mut self,
        command: &[u8],
        saw_prompt: &mut bool,
        saw_output: &mut bool,
        expected_prompt: &[u8],
        expected_output: &[u8],
    ) -> bool {
        for event in command
            .iter()
            .copied()
            .map(|byte| InputEvent::Key(KeyEvent::Char(byte)))
            .chain(core::iter::once(InputEvent::Key(KeyEvent::Enter)))
        {
            if self.deliver_input(event).ok().flatten().is_none() {
                return false;
            }
            let mut rearmed = false;
            for _ in 0..512 {
                let batch = self.advance(0);
                for runtime_event in batch.iter() {
                    if let RuntimeEvent::Process(update) = runtime_event {
                        if let Some(userspace::ConsoleUpdate::Write { text, .. }) = update.console {
                            *saw_prompt |= text.as_str().as_bytes() == expected_prompt;
                            *saw_output |= text.as_str().as_bytes() == expected_output;
                        }
                    }
                }
                self.finish_iteration(false, 0);
                if self.console_input_ready() {
                    rearmed = true;
                    break;
                }
            }
            if !rearmed {
                return false;
            }
        }
        true
    }

    pub fn record_input_activity(&mut self, tick: u64) {
        self.tasks.mark_running(self.ids.input, tick);
    }

    #[allow(dead_code)]
    // Retained for the legacy graphical shell accounting until ROADMAP F4 removes or isolates it.
    pub fn record_shell_activity(&mut self, tick: u64) {
        self.tasks.mark_running(self.ids.shell, tick);
    }

    #[allow(dead_code)]
    // Retained for the legacy desktop accounting until ROADMAP F4 removes or isolates it.
    pub fn record_desktop_activity(&mut self, tick: u64) {
        self.tasks.mark_running(self.ids.desktop, tick);
    }

    pub fn deliver_input(
        &mut self,
        event: InputEvent,
    ) -> Result<Option<userspace::ProcessUpdate>, userspace::LaunchError> {
        self.services.backend_mut().deliver_input(event)
    }

    pub fn deliver_console_input(
        &mut self,
        event: InputEvent,
    ) -> Result<Option<userspace::ProcessUpdate>, userspace::LaunchError> {
        self.services.backend_mut().deliver_console_input(event)
    }

    pub fn advance(&mut self, tick: u64) -> RuntimeBatch {
        if self.power_stopping {
            return RuntimeBatch::new();
        }
        // Boot probes use synthetic scheduler ticks; IPv6 DAD/lifetimes must
        // always use elapsed hardware time, including during those probes.
        // The IPv6 pump itself can retransmit. Revoke canceled work before
        // entering it, even when close/exit coincides with a retry deadline.
        if self.socket_transport_started
            && self.pending_socket_request.is_some_and(|request| {
                request.protocol == SocketProtocol::Udp6
                    && !self.services.backend_mut().socket_request_active(request)
            })
        {
            network::cancel_socket_async();
        }
        network::advance_control(crate::interrupts::ticks());
        let mut batch = RuntimeBatch::new();
        self.complete_lifecycle_request(&mut batch);
        self.complete_vfs_request(tick, &mut batch);
        self.complete_socket_request(tick, &mut batch);
        self.complete_passive_tcp_stream(tick);
        self.complete_passive_tcp(tick);

        if let Some(update) = self.services.backend_mut().poll(tick) {
            if let Some(action) = update.power_request {
                // Authentication and parking occurred in the exact live
                // process. Freeze admission before another ready-burst poll,
                // deferred completion or optional-service restart can occur.
                self.power_stopping = true;
                self.power_request = Some(action);
                return batch;
            }
            if let Some(request) = update.vfs_request {
                self.pending_vfs_request = Some(request);
            }
            if let Some(request) = update.lifecycle_request {
                self.pending_lifecycle_request = Some(request);
            }
            if let Some(request) = update.socket_request {
                if self.pending_socket_request.is_none() {
                    self.pending_socket_request = Some(request);
                } else if let Ok(owner) = self
                    .services
                    .backend_mut()
                    .complete_socket_request(request, None)
                {
                    serial::trace::println("USER_SOCKET_TRANSPORT_QUEUE_FULL");
                    batch.push(RuntimeEvent::Process(owner));
                }
            }
            batch.push(RuntimeEvent::Process(update));
            if update.task_id == SHELL_TASK_ID
                && matches!(
                    update.state,
                    userspace::ManagedState::Exited
                        | userspace::ManagedState::Faulted
                        | userspace::ManagedState::Killed
                )
            {
                // The exact terminated incarnation has already lost authority;
                // stale queued requests are rejected by their existing identity checks.
                if !self.shell_restart_budget.reserve() {
                    serial::println("SHELL_SESSION_RESTART_EXHAUSTED limit=3");
                } else if self
                    .services
                    .backend_mut()
                    .restart_shell(SHELL_TASK_ID)
                    .is_err()
                {
                    serial::println("SHELL_SESSION_RESTART_FAILED policy=stop");
                    batch.push(RuntimeEvent::Error(
                        userspace::LaunchError::ProcessBuildFailed,
                    ));
                } else {
                    serial::println("SHELL_SESSION_RESTARTED");
                }
            }
        }

        // One bounded supervision action follows ordinary dispatch; a crash
        // cannot turn this iteration into an allocation or restart loop.
        // Hardware time stays monotonic even in synthetic-tick boot probes.
        if let Ok(Some(_event)) = self.services.step(crate::interrupts::ticks()) {
            #[cfg(feature = "validation-boot")]
            if _event.state == kernel::supervision::State::Running && _event.status.is_none() {
                self.service_starts += 1;
            }
        }

        self.tasks.scheduler_tick(tick);
        self.tasks.mark_running(self.ids.desktop, tick);
        self.tasks
            .set_state(self.ids.input, TaskState::Waiting, tick);
        batch
    }

    pub fn finish_iteration(&mut self, handled_event: bool, tick: u64) {
        if handled_event {
            self.tasks.set_state(self.ids.shell, TaskState::Ready, tick);
            self.tasks
                .set_state(self.ids.input, TaskState::Waiting, tick);
            self.tasks
                .set_state(self.ids.idle, TaskState::Sleeping, tick);
        } else {
            self.tasks
                .set_state(self.ids.idle, TaskState::Running, tick);
            self.tasks.tick_idle(tick);
        }
        self.refresh_task_snapshot();
    }

    fn complete_lifecycle_request(&mut self, batch: &mut RuntimeBatch) {
        let Some(pending) = self.pending_lifecycle_request.take() else {
            return;
        };
        if !self
            .services
            .backend_mut()
            .lifecycle_request_active(pending)
        {
            serial::trace::println("USER_LIFECYCLE_STALE_REQUEST_DROPPED");
            return;
        }
        let userspace::UserLifecycleRequest::Launch(request) = pending;
        let identity = pending.identity();

        let task_id = self.allocate_process_task_id();
        let live_before = self.services.backend_mut().live_count();
        match self
            .services
            .backend_mut()
            .complete_process_launch(request, Some(task_id))
        {
            Ok(completion) => {
                if self.services.backend_mut().live_count() > live_before {
                    self.completed_lifecycle_launches =
                        self.completed_lifecycle_launches.saturating_add(1);
                    self.last_completed_lifecycle_identity = Some(identity);
                }
                batch.push(RuntimeEvent::Process(completion.owner));
            }
            Err(error) => batch.push(RuntimeEvent::Error(error)),
        }
    }

    #[inline(never)]
    fn apply_file_command(
        &mut self,
        request: userspace::FileToolRequest,
    ) -> Option<kernel::file_tool_command::Effect> {
        let command = request.command;
        if matches!(
            command.operation,
            genos_abi::USER_FILE_TOOL_COPY | genos_abi::USER_FILE_TOOL_MOVE
        ) {
            let effect = command
                .resolve(request.scope, |path| {
                    self.vfs
                        .find(path)
                        .is_some_and(|node| node.kind() == NodeKind::Directory)
                        || (session_volume::owns(path) && session_directory(path))
                })
                .ok()?;
            let target = effect.target.as_str();
            if session_volume::owns(target) {
                with_session(|volume| volume.transfer(&self.vfs, effect)).ok()?;
                return Some(effect);
            }
            if session_volume::owns(effect.source.as_str()) {
                if effect.moved
                    || self.persistent_fs.read_only()
                    || !userspace::is_user_writable_path(target)
                {
                    return None;
                }
                self.mutate_vfs(|vfs| {
                    with_session(|volume| {
                        volume.copy_to_persistent(effect.source.as_str(), vfs, target)
                    })
                })?;
                return Some(effect);
            }
        }
        if self.persistent_fs.read_only() {
            return None;
        }
        self.mutate_vfs(|vfs| command.apply(vfs, request.scope))
    }

    fn complete_vfs_request(&mut self, tick: u64, batch: &mut RuntimeBatch) {
        let Some(request) = self.pending_vfs_request.take() else {
            return;
        };
        if !self.services.backend_mut().vfs_request_active(request) {
            if let Some(update) = self.services.backend_mut().reject_vfs_request(request) {
                batch.push(RuntimeEvent::Process(update));
            }
            serial::trace::println("USER_VFS_STALE_REQUEST_DROPPED");
            return;
        }
        let identity = request.identity();

        self.tasks.mark_running(self.ids.vfs, tick);
        let admission = self
            .services
            .backend_mut()
            .storage_admission(request, |path| {
                if session_volume::owns(path) {
                    with_session(|volume| volume.open(path, false).ok().map(|entry| entry.size))
                } else {
                    self.vfs.find(path).map(|node| node.len())
                }
            });
        let mut debit = false;
        let completion = match request {
            userspace::UserVfsRequest::FileTool(request) => {
                let effect = admission
                    .as_ref()
                    .and_then(|_| self.apply_file_command(request));
                debit = effect.is_some();
                batch.vfs_changed |= effect.is_some();
                self.services
                    .backend_mut()
                    .complete_file_tool(request, effect)
            }
            userspace::UserVfsRequest::Open(request) => {
                let writable = request.rights & genos_abi::USER_FILE_RIGHT_WRITE != 0;
                let manageable = request.rights & genos_abi::USER_FILE_RIGHT_MANAGE != 0;
                let path = request.path.as_str();
                let mutable_path = kernel::path_policy::mutable_directory(path);
                let mut allowed = admission.is_some()
                    && request.navigation.admits(&self.vfs, request.path)
                    && ((!writable && !manageable)
                        || (writable && kernel::path_policy::mutable_file(path))
                        || (manageable && !writable && mutable_path));
                if self.persistent_write_denied(request.path.as_str()) && (writable || manageable) {
                    allowed = false;
                    serial::trace::println("PERSISTENT_READ_ONLY_MUTATION_DENIED");
                }
                let session = session_volume::owns(path);
                if allowed
                    && !session
                    && writable
                    && !manageable
                    && self.vfs.find(request.path.as_str()).is_none()
                {
                    if self
                        .mutate_vfs(|vfs| vfs.touch(request.path.as_str()))
                        .is_some()
                    {
                        batch.vfs_changed = true;
                        debit = true;
                    } else {
                        allowed = false;
                    }
                }
                if allowed && session {
                    let info =
                        with_session(|volume| volume.open(path, writable).ok()).map(|entry| {
                            userspace::FileOpenInfo {
                                size: entry.size as u64,
                                kind: match entry.kind {
                                    NodeKind::Directory => genos_abi::USER_FILE_KIND_DIRECTORY,
                                    NodeKind::File => genos_abi::USER_FILE_KIND_REGULAR,
                                },
                            }
                        });
                    debit = writable && info.is_some();
                    self.services
                        .backend_mut()
                        .complete_file_open(request, info)
                } else if allowed && path.eq_ignore_ascii_case("/SPACE.STATUS") {
                    // One consistent quota sample per read-only handle.
                    let report = self.vfs.space_report();
                    self.services
                        .backend_mut()
                        .complete_file_open_snapshot(request, Some(report.as_str().as_bytes()))
                } else if allowed
                    && (request.path.as_str().eq_ignore_ascii_case("/MEMORY.STATUS")
                        || cfg!(feature = "performance-metrics")
                            && (path.eq_ignore_ascii_case("/PERF.STATUS")
                                || path.eq_ignore_ascii_case("/SPAN.STATUS")))
                {
                    // Capture once per read-only capability, after owner checks.
                    #[cfg(feature = "performance-metrics")]
                    let report = if request.path.as_str().eq_ignore_ascii_case("/PERF.STATUS") {
                        crate::performance::report().ok()
                    } else if path.eq_ignore_ascii_case("/SPAN.STATUS") {
                        crate::performance::spans().ok()
                    } else {
                        crate::memory::report().ok()
                    };
                    #[cfg(not(feature = "performance-metrics"))]
                    let report = crate::memory::report().ok();
                    self.services.backend_mut().complete_file_open_snapshot(
                        request,
                        report.as_ref().map(|report| report.as_bytes()),
                    )
                } else {
                    let info = allowed
                        .then(|| self.vfs.find(request.path.as_str()))
                        .flatten()
                        .and_then(|node| match node.kind() {
                            NodeKind::File if !manageable => Some(userspace::FileOpenInfo {
                                size: node.len() as u64,
                                kind: genos_abi::USER_FILE_KIND_REGULAR,
                            }),
                            NodeKind::File => None,
                            NodeKind::Directory => Some(userspace::FileOpenInfo {
                                size: 0,
                                kind: genos_abi::USER_FILE_KIND_DIRECTORY,
                            }),
                        });
                    self.services
                        .backend_mut()
                        .complete_file_open(request, info)
                }
            }
            userspace::UserVfsRequest::Read(request) => {
                if request
                    .navigation
                    .is_some_and(|navigation| !navigation.admits(&self.vfs, request.path))
                {
                    self.services
                        .backend_mut()
                        .complete_file_read(request, None)
                } else if session_volume::owns(request.path.as_str()) {
                    let mut buffer = [0; genos_abi::USER_FILE_READ_MAX];
                    let size = with_session(|volume| {
                        volume.read(request.path.as_str(), request.offset as usize, &mut buffer)
                    });
                    self.services
                        .backend_mut()
                        .complete_file_read(request, size.ok().map(|n| &buffer[..n]))
                } else if request.handle == 0
                    && request.path.as_str().eq_ignore_ascii_case("/MEMORY.STATUS")
                {
                    // The legacy path-read syscall has no open lifetime. Each
                    // such operation receives one fresh bounded sample.
                    let report = crate::memory::report().ok();
                    self.services.backend_mut().complete_file_read(
                        request,
                        report.as_ref().map(|report| report.as_bytes()),
                    )
                } else {
                    let bytes = self.vfs.read(request.path.as_str()).ok().map(|data| {
                        let start = (request.offset as usize).min(data.len());
                        &data[start..]
                    });
                    self.services
                        .backend_mut()
                        .complete_file_read(request, bytes)
                }
            }
            userspace::UserVfsRequest::Write(request) => {
                let written = if admission.is_none() {
                    None
                } else if session_volume::owns(request.path.as_str()) {
                    with_session(|volume| {
                        volume.write(
                            request.path.as_str(),
                            request.offset as usize,
                            request.data.as_slice(),
                        )
                    })
                    .ok()
                    .map(|n| n as u64)
                } else if self.persistent_write_denied(request.path.as_str()) {
                    serial::trace::println("PERSISTENT_READ_ONLY_MUTATION_DENIED");
                    None
                } else {
                    self.mutate_vfs(|vfs| {
                        vfs.write_at(
                            request.path.as_str(),
                            request.offset as usize,
                            request.data.as_slice(),
                        )
                    })
                    .map(|count| count as u64)
                };
                debit = written.is_some();
                batch.vfs_changed |= written.is_some();
                self.services
                    .backend_mut()
                    .complete_file_write(request, written)
            }
            userspace::UserVfsRequest::Truncate(request) => {
                let truncated = if session_volume::owns(request.path.as_str()) {
                    with_session(|volume| volume.truncate(request.path.as_str()).is_ok())
                } else if self.persistent_write_denied(request.path.as_str()) {
                    serial::trace::println("PERSISTENT_READ_ONLY_MUTATION_DENIED");
                    false
                } else {
                    self.mutate_vfs(|vfs| vfs.truncate(request.path.as_str()))
                        .is_some()
                };
                batch.vfs_changed |= truncated;
                self.services
                    .backend_mut()
                    .complete_file_truncate(request, truncated)
            }
            userspace::UserVfsRequest::ReadDirectory(request) => {
                let path = request.path.as_str();
                let cursor = request.cursor as usize;
                // The read-only seed stays in the recovery-visible RAM VFS at
                // index zero. Session entries follow it in the /TMP listing.
                let root = path.eq_ignore_ascii_case(session_volume::ROOT);
                let entry = if (root && cursor > 0) || session_volume::owns(path) {
                    with_session(|volume| volume.entry(path, cursor - usize::from(root)))
                } else {
                    self.vfs.read_dir_at(path, cursor).map(|node| {
                        node.map(|node| session_volume::Entry {
                            path: FixedText::from_str(node.path()),
                            kind: node.kind(),
                            size: node.len(),
                        })
                    })
                };
                let result = match entry {
                    Ok(Some(node)) => {
                        let name = node.path.as_str().rsplit('/').next().unwrap_or("");
                        let kind = match node.kind {
                            NodeKind::File => genos_abi::USER_FILE_KIND_REGULAR,
                            NodeKind::Directory => genos_abi::USER_FILE_KIND_DIRECTORY,
                        };
                        userspace::DirectoryReadResult::Entry(userspace::DirectoryEntryInfo {
                            name: FixedText::from_str(name),
                            kind,
                            size: node.size as u64,
                        })
                    }
                    Ok(None) => userspace::DirectoryReadResult::End,
                    Err(_) => userspace::DirectoryReadResult::Unavailable,
                };
                self.services
                    .backend_mut()
                    .complete_directory_read(request, result)
            }
            userspace::UserVfsRequest::CreateDirectory(request) => {
                let created = if admission.is_none() {
                    false
                } else if request
                    .parent
                    .as_str()
                    .eq_ignore_ascii_case(session_volume::ROOT)
                    || session_volume::owns(request.parent.as_str())
                {
                    with_session(|volume| volume.mkdir(request.target.as_str()).is_ok())
                } else if self.persistent_write_denied(request.target.as_str()) {
                    serial::trace::println("PERSISTENT_READ_ONLY_MUTATION_DENIED");
                    false
                } else {
                    self.mutate_vfs(|vfs| vfs.mkdir(request.target.as_str()))
                        .is_some()
                };
                debit = created;
                batch.vfs_changed |= created;
                self.services
                    .backend_mut()
                    .complete_directory_create(request, created)
            }
            userspace::UserVfsRequest::RemovePath(request) => {
                let removed = if request
                    .parent
                    .as_str()
                    .eq_ignore_ascii_case(session_volume::ROOT)
                    || session_volume::owns(request.parent.as_str())
                {
                    with_session(|volume| volume.remove(request.target.as_str()).is_ok())
                } else if self.persistent_write_denied(request.target.as_str()) {
                    serial::trace::println("PERSISTENT_READ_ONLY_MUTATION_DENIED");
                    false
                } else {
                    self.mutate_vfs(|vfs| vfs.remove(request.target.as_str()))
                        .is_some()
                };
                batch.vfs_changed |= removed;
                self.services
                    .backend_mut()
                    .complete_path_remove(request, removed)
            }
        };

        if debit {
            self.services.backend_mut().debit_storage(
                identity,
                admission.expect("mutation requires storage admission"),
            );
        }
        match completion {
            Ok(update) => {
                self.completed_vfs_requests = self.completed_vfs_requests.saturating_add(1);
                self.last_completed_vfs_identity = Some(identity);
                batch.push(RuntimeEvent::Process(update));
            }
            Err(error) => batch.push(RuntimeEvent::Error(error)),
        }
    }

    fn complete_socket_request(&mut self, tick: u64, batch: &mut RuntimeBatch) {
        let Some(request) = self.pending_socket_request else {
            return;
        };
        if !self.services.backend_mut().socket_request_active(request) {
            network::cancel_socket_async();
            self.pending_socket_request = None;
            self.socket_transport_started = false;
            serial::trace::println(match request.protocol {
                SocketProtocol::Udp6 => "USER_SOCKET_STALE_REQUEST_DROPPED protocol=udp6",
                SocketProtocol::Udp => "USER_SOCKET_STALE_REQUEST_DROPPED protocol=udp",
                SocketProtocol::IcmpEcho => "USER_SOCKET_STALE_REQUEST_DROPPED protocol=icmp",
                SocketProtocol::TcpStream => "USER_SOCKET_STALE_REQUEST_DROPPED protocol=tcp",
            });
            return;
        }
        if !self.socket_transport_started {
            let started = match request.protocol {
                SocketProtocol::Udp6 => network::start_udp6_async(
                    request.target6,
                    request.port,
                    request.data.as_slice(),
                ),
                SocketProtocol::Udp => network::start_udp_async(
                    request.target,
                    request.port,
                    request.data.as_slice(),
                    tick,
                ),
                SocketProtocol::IcmpEcho => {
                    network::start_icmp_async(request.target, request.data.as_slice(), tick)
                }
                SocketProtocol::TcpStream => network::start_tcp_async(
                    request.target,
                    request.port,
                    request.data.as_slice(),
                    tick,
                ),
            };
            if !started {
                let completion = self
                    .services
                    .backend_mut()
                    .complete_socket_request(request, None);
                self.pending_socket_request = None;
                self.socket_transport_started = false;
                if let Ok(update) = completion {
                    batch.push(RuntimeEvent::Process(update));
                }
                return;
            }
            self.socket_transport_started = true;
            serial::trace::println(match request.protocol {
                SocketProtocol::Udp6 => "USER_SOCKET_TRANSPORT_STARTED protocol=udp6",
                SocketProtocol::Udp => "USER_SOCKET_TRANSPORT_STARTED protocol=udp",
                SocketProtocol::IcmpEcho => "USER_SOCKET_TRANSPORT_STARTED protocol=icmp",
                SocketProtocol::TcpStream => "USER_SOCKET_TRANSPORT_STARTED protocol=tcp",
            });
        }
        let progress = match request.protocol {
            SocketProtocol::Udp6 | SocketProtocol::Udp => {
                match if request.protocol == SocketProtocol::Udp6 {
                    network::poll_udp6_async()
                } else {
                    network::poll_udp_async(tick)
                } {
                    network::AsyncUdpProgress::Idle | network::AsyncUdpProgress::Failed => {
                        SocketTransportProgress::Failed
                    }
                    network::AsyncUdpProgress::Pending => SocketTransportProgress::Pending,
                    network::AsyncUdpProgress::Complete { bytes, len } => {
                        SocketTransportProgress::Complete { bytes, len }
                    }
                }
            }
            SocketProtocol::IcmpEcho => match network::poll_icmp_async(tick) {
                network::AsyncUdpProgress::Idle | network::AsyncUdpProgress::Failed => {
                    SocketTransportProgress::Failed
                }
                network::AsyncUdpProgress::Pending => SocketTransportProgress::Pending,
                network::AsyncUdpProgress::Complete { bytes, len } => {
                    SocketTransportProgress::Complete { bytes, len }
                }
            },
            SocketProtocol::TcpStream => match network::poll_tcp_async(tick) {
                network::AsyncTcpProgress::Idle | network::AsyncTcpProgress::Failed => {
                    SocketTransportProgress::Failed
                }
                network::AsyncTcpProgress::Pending => SocketTransportProgress::Pending,
                network::AsyncTcpProgress::Complete { bytes, len } => {
                    SocketTransportProgress::Complete { bytes, len }
                }
            },
        };
        match progress {
            SocketTransportProgress::Pending => {}
            SocketTransportProgress::Complete { bytes, len } => {
                let identity = request.identity();
                let completion = self
                    .services
                    .backend_mut()
                    .complete_socket_request(request, Some(&bytes[..len]));
                self.pending_socket_request = None;
                self.socket_transport_started = false;
                if let Ok(update) = completion {
                    self.last_completed_socket_identity = Some(identity);
                    serial::trace::println(match request.protocol {
                        SocketProtocol::Udp6 => "USER_SOCKET_TRANSPORT_COMPLETE protocol=udp6",
                        SocketProtocol::Udp => "USER_SOCKET_TRANSPORT_COMPLETE protocol=udp",
                        SocketProtocol::IcmpEcho => "USER_SOCKET_TRANSPORT_COMPLETE protocol=icmp",
                        SocketProtocol::TcpStream => "USER_SOCKET_TRANSPORT_COMPLETE protocol=tcp",
                    });
                    batch.push(RuntimeEvent::Process(update));
                }
            }
            SocketTransportProgress::Failed => {
                let completion = self
                    .services
                    .backend_mut()
                    .complete_socket_request(request, None);
                self.pending_socket_request = None;
                self.socket_transport_started = false;
                if let Ok(update) = completion {
                    batch.push(RuntimeEvent::Process(update));
                }
            }
        }
    }

    fn handshake_index(&self, tuple: network::PassiveTcpFailure) -> Option<usize> {
        self.tcp_handshakes
            .iter()
            .position(|entry| entry.is_some_and(|handshake| handshake.tuple == tuple))
    }

    fn stream_index(&self, peer: kernel::socket::TcpServerPeer) -> Option<usize> {
        self.tcp_streams
            .iter()
            .position(|entry| entry.is_some_and(|state| state.peer == peer))
    }

    fn complete_passive_tcp(&mut self, tick: u64) {
        for index in 0..self.tcp_handshakes.len() {
            let Some(handshake) = self.tcp_handshakes[index] else {
                continue;
            };
            if !self
                .services
                .backend_mut()
                .tcp_listener_active(handshake.listener)
            {
                network::cancel_tcp_passive(handshake.tuple);
                self.tcp_handshakes[index] = None;
                serial::trace::println("TCP_PASSIVE_STALE_LISTENER_DROPPED");
            }
        }
        match network::poll_tcp_passive(tick) {
            network::PassiveTcpProgress::Idle | network::PassiveTcpProgress::Pending => {}
            network::PassiveTcpProgress::Syn(syn) => {
                let Some(listener) = self.services.backend_mut().tcp_listener(syn.local_port)
                else {
                    network::reject_tcp_syn(syn);
                    return;
                };
                // Charge admission/refusal work to the validated listener owner,
                // including rejected SYNs when that owner's slots are full.
                if !network::admit_tcp_owner_ingress(
                    kernel::socket::SocketOwner {
                        slot: listener.owner_slot,
                        incarnation: listener.owner_instance,
                    },
                    tick,
                ) {
                    return;
                }
                let Some(free) = self.tcp_handshakes.iter().position(Option::is_none) else {
                    network::reject_tcp_syn(syn);
                    return;
                };
                if network::start_tcp_passive(
                    syn,
                    kernel::socket::SocketOwner {
                        slot: listener.owner_slot,
                        incarnation: listener.owner_instance,
                    },
                    tick,
                ) {
                    self.tcp_handshakes[free] = Some(PassiveHandshakeState {
                        tuple: network::PassiveTcpFailure {
                            target: syn.target,
                            remote_port: syn.remote_port,
                            local_port: syn.local_port,
                        },
                        listener,
                    });
                    serial::trace::println("TCP_PASSIVE_SYN_ACCEPTED");
                } else {
                    network::reject_tcp_syn(syn);
                }
            }
            network::PassiveTcpProgress::Established(peer, early) => {
                let tuple = network::PassiveTcpFailure {
                    target: peer.target,
                    remote_port: peer.remote_port,
                    local_port: peer.local_port,
                };
                let listener = self
                    .handshake_index(tuple)
                    .and_then(|index| self.tcp_handshakes[index].take())
                    .map(|handshake| handshake.listener);
                if listener.is_some_and(|listener| {
                    if !network::start_tcp_passive_stream(
                        peer,
                        early,
                        kernel::socket::SocketOwner {
                            slot: listener.owner_slot,
                            incarnation: listener.owner_instance,
                        },
                        tick,
                    ) {
                        return false;
                    }
                    let Some(free) = self.tcp_streams.iter().position(Option::is_none) else {
                        network::cancel_tcp_passive_stream(peer);
                        return false;
                    };
                    if self
                        .services
                        .backend_mut()
                        .queue_tcp_peer(listener, peer)
                        .is_ok()
                    {
                        self.tcp_streams[free] = Some(PassiveStreamState {
                            peer,
                            listener: Some(listener),
                            stream: None,
                            send: None,
                            close_started: false,
                        });
                        true
                    } else {
                        network::cancel_tcp_passive_stream(peer);
                        false
                    }
                }) {
                    serial::trace::println("TCP_PASSIVE_HANDSHAKE_OK");
                } else {
                    network::reject_tcp_peer(peer);
                    serial::trace::println("TCP_PASSIVE_BACKLOG_REFUSED");
                }
            }
            network::PassiveTcpProgress::Failed(failure) => {
                if let Some(index) = self.handshake_index(failure) {
                    self.tcp_handshakes[index] = None;
                }
                serial::trace::println("TCP_PASSIVE_TIMEOUT");
            }
        }
    }

    fn complete_passive_tcp_stream(&mut self, tick: u64) {
        let peers = network::tcp_passive_stream_peers();
        for entry in &mut self.tcp_streams {
            if entry.is_some_and(|state| !peers.contains(&Some(state.peer))) {
                *entry = None;
            }
        }

        for index in 0..self.tcp_streams.len() {
            let Some(mut state) = self.tcp_streams[index] else {
                continue;
            };
            if state
                .stream
                .is_some_and(|stream| !self.services.backend_mut().tcp_stream_active(stream))
            {
                network::cancel_tcp_passive_stream(state.peer);
                self.tcp_streams[index] = None;
                serial::trace::println("TCP_PASSIVE_STREAM_STALE_CAPABILITY");
                continue;
            }
            if state.stream.is_none() {
                state.stream = self.services.backend_mut().tcp_stream(state.peer);
                if state.stream.is_some() {
                    state.listener = None;
                } else if state.listener.is_none_or(|listener| {
                    !self.services.backend_mut().tcp_listener_active(listener)
                }) {
                    network::cancel_tcp_passive_stream(state.peer);
                    self.tcp_streams[index] = None;
                    serial::trace::println("TCP_PASSIVE_STREAM_UNCLAIMED");
                    continue;
                }
            }
            if state
                .send
                .is_some_and(|request| !self.services.backend_mut().tcp_stream_send_active(request))
            {
                if let Some(stream) = state.stream {
                    let _ = self.services.backend_mut().fail_tcp_stream(stream);
                }
                network::cancel_tcp_passive_stream(state.peer);
                self.tcp_streams[index] = None;
                serial::trace::println("TCP_PASSIVE_STREAM_STALE_SEND");
                continue;
            }
            self.tcp_streams[index] = Some(state);
        }

        match network::poll_tcp_passive_stream(tick) {
            network::PassiveTcpStreamProgress::Idle
            | network::PassiveTcpStreamProgress::Pending => {}
            network::PassiveTcpStreamProgress::Received { peer, bytes, len } => {
                let stream = self
                    .stream_index(peer)
                    .and_then(|index| self.tcp_streams[index])
                    .and_then(|state| state.stream);
                if stream.is_some_and(|stream| {
                    self.services
                        .backend_mut()
                        .queue_tcp_stream_receive(stream, &bytes[..len])
                        .is_ok()
                }) && network::consume_tcp_passive_stream_receive(peer)
                {
                    serial::trace::println("TCP_PASSIVE_STREAM_RX_OK");
                }
            }
            network::PassiveTcpStreamProgress::SendComplete(peer) => {
                if let Some(index) = self.stream_index(peer) {
                    let send = self.tcp_streams[index].and_then(|state| state.send);
                    if send.is_some_and(|request| {
                        self.services
                            .backend_mut()
                            .complete_tcp_stream_send(request)
                            .is_ok()
                    }) && network::consume_tcp_passive_stream_send(peer)
                    {
                        if let Some(state) = self.tcp_streams[index].as_mut() {
                            state.send = None;
                        }
                        serial::trace::println("TCP_PASSIVE_STREAM_TX_OK");
                    }
                }
            }
            network::PassiveTcpStreamProgress::PeerClosed(peer) => {
                let stream = self
                    .stream_index(peer)
                    .and_then(|index| self.tcp_streams[index])
                    .and_then(|state| state.stream);
                if stream.is_some_and(|stream| {
                    self.services
                        .backend_mut()
                        .mark_tcp_stream_read_closed(stream)
                        .is_ok()
                }) && network::consume_tcp_passive_peer_close(peer)
                {
                    serial::trace::println("TCP_PASSIVE_STREAM_PEER_FIN_OK");
                }
            }
            network::PassiveTcpStreamProgress::Closed(peer) => {
                let index = self.stream_index(peer);
                let stream = index
                    .and_then(|index| self.tcp_streams[index])
                    .and_then(|state| state.stream);
                if stream.is_some_and(|stream| {
                    self.services
                        .backend_mut()
                        .mark_tcp_stream_closed(stream)
                        .is_ok()
                }) && network::finish_tcp_passive_stream(peer)
                {
                    serial::trace::println("TCP_PASSIVE_STREAM_FIN_OK");
                }
                if let Some(index) = index {
                    self.tcp_streams[index] = None;
                }
            }
            network::PassiveTcpStreamProgress::Reset(peer)
            | network::PassiveTcpStreamProgress::Failed(peer) => {
                if let Some(index) = self.stream_index(peer) {
                    if let Some(state) = self.tcp_streams[index] {
                        if let Some(stream) = state.stream {
                            let _ = self.services.backend_mut().fail_tcp_stream(stream);
                        } else if let Some(listener) = state.listener {
                            let _ = self.services.backend_mut().drop_tcp_peer(listener, peer);
                        }
                    }
                    self.tcp_streams[index] = None;
                }
                let _ = network::finish_tcp_passive_stream(peer);
                serial::trace::println("TCP_PASSIVE_STREAM_FAILED");
            }
        }

        for index in 0..self.tcp_streams.len() {
            let Some(mut state) = self.tcp_streams[index] else {
                continue;
            };
            let Some(stream) = state.stream else {
                continue;
            };
            if state.send.is_none() {
                if let Some(request) = self.services.backend_mut().begin_tcp_stream_send(stream) {
                    if network::start_tcp_passive_stream_send(
                        state.peer,
                        request.data.as_slice(),
                        tick,
                    ) {
                        state.send = Some(request);
                    } else {
                        let _ = self.services.backend_mut().fail_tcp_stream(stream);
                        network::cancel_tcp_passive_stream(state.peer);
                        self.tcp_streams[index] = None;
                        serial::trace::println("TCP_PASSIVE_STREAM_FAILED");
                        continue;
                    }
                }
            }
            if state.send.is_none()
                && !state.close_started
                && self.services.backend_mut().tcp_stream_write_closed(stream)
            {
                if network::start_tcp_passive_stream_close(state.peer, tick) {
                    state.close_started = true;
                    serial::trace::println("TCP_PASSIVE_STREAM_FIN_SENT");
                } else {
                    let _ = self.services.backend_mut().fail_tcp_stream(stream);
                    network::cancel_tcp_passive_stream(state.peer);
                    self.tcp_streams[index] = None;
                    serial::trace::println("TCP_PASSIVE_STREAM_FAILED");
                    continue;
                }
            }
            self.tcp_streams[index] = Some(state);
        }
    }

    fn mutate_vfs<R>(
        &mut self,
        operation: impl for<'a> FnOnce(&'a mut RamVfs) -> Result<R, VfsError>,
    ) -> Option<R> {
        with_vfs_rollback(|rollback| {
            rollback.with_snapshot(&mut self.vfs, |vfs, saved| {
                let value = match operation(vfs) {
                    Ok(value) => value,
                    Err(_) => {
                        vfs.copy_from(saved);
                        return None;
                    }
                };
                // PersistentFs restores the prior view before publishing its
                // quarantine status. Do not restore again after sync returns.
                match self.persistent_fs.sync(vfs, |vfs| vfs.copy_from(saved)) {
                    storage::CommitOutcome::Committed => Some(value),
                    storage::CommitOutcome::Rejected | storage::CommitOutcome::Failed(_) => {
                        serial::trace::println("PERSISTENT_WRITE_FAILED");
                        None
                    }
                }
            })
        })
    }

    fn persistent_write_denied(&self, path: &str) -> bool {
        self.persistent_fs.read_only()
            && (path.eq_ignore_ascii_case("/USER") || userspace::is_user_writable_path(path))
    }

    fn allocate_process_task_id(&mut self) -> u32 {
        let task_id = self.next_process_task_id;
        self.next_process_task_id = self
            .next_process_task_id
            .wrapping_add(1)
            .max(SHELL_TASK_ID + 1);
        task_id
    }

    fn refresh_task_snapshot(&mut self) {
        let mut snapshot = self.tasks.snapshot();
        self.services
            .backend_mut()
            .append_task_snapshots(&mut snapshot);
        self.task_snapshot = snapshot;
    }
}

#[cfg(feature = "validation-boot")]
fn file_tool_probe_hash(vfs: &RamVfs) -> u64 {
    // A comparison of all names/kinds/payloads, never a trust/integrity digest.
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for node in vfs.list_root() {
        for byte in node
            .path()
            .bytes()
            .chain([0, node.kind() as u8])
            .chain(node.data().iter().copied())
        {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
        }
    }
    hash
}
