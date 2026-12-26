//! Process publication, completion, status and terminal ownership adapter.
//! This coordinator extension preserves exact request/incarnation checks and
//! copy-before-reap ordering; terminal cleanup revokes authority before frames.
use super::*;

impl ProcessManager {
    pub(super) fn complete_process_quota(
        &mut self,
        index: usize,
        supervisor: u64,
        operation: u64,
        limit: u64,
    ) {
        let owner = self.slots[index].as_mut().expect("selected process exists");
        let result = if !owner
            .handles
            .allows(supervisor, HandleKind::Lifecycle, HANDLE_RIGHT_USE)
        {
            genos_abi::USER_ERROR_INVALID_ARGUMENT
        } else if (operation == genos_abi::USER_PROCESS_QUOTA_GET && limit == 0)
            || (operation == genos_abi::USER_PROCESS_QUOTA_SET
                && usize::try_from(limit).is_ok_and(|limit| owner.process_handles.set_limit(limit)))
        {
            owner.process_handles.limit() as u64
        } else {
            genos_abi::USER_ERROR_INVALID_ARGUMENT
        };
        owner.process.context.rax = result;
        owner.state = ManagedState::Ready;
    }

    pub(super) fn block_process_launch(
        &mut self,
        index: usize,
        supervisor: u64,
        image: u64,
        mode: u64,
    ) -> Option<ProcessLaunchRequest> {
        self.queue_process_launch(index, supervisor, image, mode, None)
    }

    pub(super) fn queue_process_launch(
        &mut self,
        index: usize,
        supervisor: u64,
        image: u64,
        mode: u64,
        argument: Option<FixedText>,
    ) -> Option<ProcessLaunchRequest> {
        self.queue_process_launch_stdio(index, supervisor, image, mode, argument, None)
    }

    pub(super) fn queue_process_launch_stdio(
        &mut self,
        index: usize,
        supervisor: u64,
        image: u64,
        mode: u64,
        argument: Option<FixedText>,
        stdio: Option<[u64; 2]>,
    ) -> Option<ProcessLaunchRequest> {
        let managed = self.slots[index].as_mut().expect("selected process exists");
        let image_valid = if let Some(argument) = argument {
            !argument.is_empty()
                && argument.len() <= USER_PATH_MAX
                && mode == USER_PROCESS_MODE_NORMAL
                && managed.executables.get(image, &managed.handles).is_ok()
        } else {
            image == USER_PROCESS_IMAGE_INIT
                && matches!(mode, USER_PROCESS_MODE_NORMAL | USER_PROCESS_MODE_HOLD)
        };
        let streams_valid = stdio.is_none_or(|[reader, writer]| {
            self.streams
                .validate_move(
                    (stream_owner(managed.key), &managed.handles),
                    (0, &HandleTable::<2>::new()),
                    &[
                        (reader, HandleKind::StreamRead),
                        (writer, HandleKind::StreamWrite),
                    ],
                )
                .is_ok()
        });
        if !managed
            .handles
            .allows(supervisor, HandleKind::Lifecycle, HANDLE_RIGHT_USE)
            || !image_valid
            || !streams_valid
            || !managed.process_handles.has_capacity()
        {
            managed.process.context.rax =
                syscall::error_code(syscall::SyscallError::InvalidArgument);
            managed.state = ManagedState::Ready;
            crate::serial::trace::print("USER_PROCESS_LAUNCH_DENIED owner=");
            crate::serial::trace::print_u64(managed.process.pid as u64);
            crate::serial::trace::println("");
            return None;
        }
        let Some(request_id) = managed.allocate_request_id() else {
            managed.process.context.rax = syscall::error_code(syscall::SyscallError::Unavailable);
            managed.state = ManagedState::Ready;
            return None;
        };
        managed.state = ManagedState::Waiting;
        managed.blocked_on = BlockReason::ProcessLaunch;
        managed.pending_process_launch = Some(PendingProcessLaunch {
            request_id,
            image,
            mode,
            argument,
            explicit: None,
            stdio,
        });
        Some(ProcessLaunchRequest {
            request_id,
            owner_slot: managed.key.slot,
            owner_instance: managed.key.incarnation,
            owner_task_id: managed.task_id,
            owner_pid: managed.process.pid,
            image,
            mode,
            argument,
            explicit: false,
            stdio,
        })
    }

    pub fn complete_process_launch(
        &mut self,
        request: ProcessLaunchRequest,
        task_id: Option<u32>,
    ) -> Result<ProcessLaunchCompletion, LaunchError> {
        let startup_address = paging::USER_STACK_TOP - if request.explicit { 768 } else { 80 };
        self.complete_process_launch_at(request, task_id, startup_address)
    }

    // Keep the production copy/rollback path shared with validation's invalid
    // destination probe. No caller-provided syscall value selects this address.
    pub(super) fn complete_process_launch_at(
        &mut self,
        request: ProcessLaunchRequest,
        task_id: Option<u32>,
        argument_address: u64,
    ) -> Result<ProcessLaunchCompletion, LaunchError> {
        let owner_index = self
            .slots
            .iter()
            .position(|slot| {
                slot.as_ref().is_some_and(|managed| {
                    managed.key
                        == (ProcessKey {
                            slot: request.owner_slot,
                            incarnation: request.owner_instance,
                        })
                        && managed.task_id == request.owner_task_id
                        && managed.process.pid == request.owner_pid
                })
            })
            .ok_or(LaunchError::ImageUnavailable)?;
        let pending = self.slots[owner_index]
            .as_ref()
            .and_then(|managed| managed.pending_process_launch)
            .ok_or(LaunchError::InvalidResult)?;
        if self.slots[owner_index].as_ref().is_none_or(|managed| {
            managed.state != ManagedState::Waiting
                || managed.blocked_on != BlockReason::ProcessLaunch
                || managed.process.completed
        }) || pending.request_id != request.request_id
            || pending.image != request.image
            || pending.mode != request.mode
            || pending.argument != request.argument
            || pending.explicit.is_some() != request.explicit
            || pending.stdio != request.stdio
        {
            return Err(LaunchError::InvalidResult);
        }

        if let Some((explicit, grants)) = pending.explicit {
            return self.complete_explicit_spawn(
                owner_index,
                explicit,
                grants,
                task_id,
                argument_address,
            );
        }
        let child_slot = self
            .slots
            .iter()
            .enumerate()
            .find_map(|(slot, entry)| (slot != owner_index && entry.is_none()).then_some(slot));
        let launch = task_id.zip(child_slot).and_then(|(task_id, child_slot)| {
            // The fixed legacy output grant derives from the supervisor's
            // live console. A pipeline receives only its moved stream ends.
            let owner = self.slots[owner_index].as_ref()?;
            if !owner.handles.allows(
                owner.process.lifecycle_handle,
                HandleKind::Lifecycle,
                HANDLE_RIGHT_USE,
            ) || (request.stdio.is_none()
                && !owner.handles.allows(
                    owner.process.console_handle,
                    HandleKind::Console,
                    HANDLE_RIGHT_USE,
                ))
            {
                return None;
            }
            let pid = self.allocate_pid().ok()?;
            let key = self.allocate_key(child_slot).ok()?;
            let token = TOKEN_DYNAMIC_BASE
                | if request.mode == USER_PROCESS_MODE_HOLD {
                    TOKEN_HOLD_BIT
                } else {
                    0
                }
                | pid as u64;
            let bytes = if request.argument.is_some() {
                let owner = self.slots[owner_index].as_ref()?;
                owner.executables.get(request.image, &owner.handles).ok()?
            } else {
                user_elf().ok()?
            };
            if let Some([reader, writer]) = request.stdio {
                let owner = self.slots[owner_index].as_ref()?;
                self.streams
                    .validate_move(
                        (stream_owner(owner.key), &owner.handles),
                        (
                            stream_owner(key),
                            &HandleTable::<HANDLE_TABLE_CAPACITY>::new(),
                        ),
                        &[
                            (reader, HandleKind::StreamRead),
                            (writer, HandleKind::StreamWrite),
                        ],
                    )
                    .ok()?;
            }
            let plan = ImagePlan::parse(bytes).ok()?;
            let mut private = PrivateProcess::new();
            private.build(pid, token, &plan).ok()?;
            let process = private.process.as_mut()?;
            use kernel::sandbox::Profile;
            process.profile = match (request.stdio, request.argument) {
                (Some(_), _) => Profile::Pipeline,
                (None, Some(_)) => {
                    let owner = self.slots[owner_index].as_ref()?;
                    Profile::for_stored_image(
                        owner
                            .executables
                            .features(request.image, &owner.handles)
                            .ok()?,
                    )
                }
                (None, None) => Profile::Output,
            };
            if let Some(argument) = request.argument {
                let address = argument_address;
                if !paging::copy_to_user(process.space, address, argument.as_str().as_bytes()) {
                    return None;
                }
                // A C ABI entry sees RSP == 8 mod 16, as after a call. The
                // zeroed slot below the owned argument is a non-returning
                // entry's synthetic return address; Rust's stack grows below it.
                process.context.rsp = address - 8;
                process.context.rsi = address;
                process.context.rdx = argument.len() as u64;
            }
            if let Some([reader, writer]) = request.stdio {
                process.context.rcx = reader;
                process.context.r8 = writer;
            }
            let handle = {
                let owner = self.slots[owner_index].as_mut()?;
                owner.allocate_process_handle(key)
            };
            let handle = handle?;
            let owner_key = self.slots[owner_index].as_ref()?.key;
            let scope = self.slots[owner_index].as_ref()?.directory_scope;
            let mut child = ManagedProcess::new(key, task_id, Some(owner_key), private.publish());
            if let Some([reader, writer]) = request.stdio {
                let owner = self.slots[owner_index].as_mut().expect("admitted owner");
                self.streams
                    .move_ends(
                        (stream_owner(owner.key), &mut owner.handles),
                        (stream_owner(key), &mut child.handles),
                        &[
                            (reader, HandleKind::StreamRead),
                            (writer, HandleKind::StreamWrite),
                        ],
                    )
                    .expect("serialized stream launch preflight");
            }
            child.pipeline_member = request.stdio.is_some();
            child.directory_scope = scope;
            if request.stdio.is_none() {
                child.granted_path = request.argument;
            }
            self.slots[child_slot] = Some(child);
            DYNAMIC_PROCESSES.fetch_add(1, Ordering::AcqRel);
            Some((pid, handle))
        });

        let owner = self.slots[owner_index]
            .as_mut()
            .ok_or(LaunchError::ImageUnavailable)?;
        owner.pending_process_launch = None;
        owner.blocked_on = BlockReason::None;
        owner.state = ManagedState::Ready;
        owner.process.context.rax = launch
            .map(|(_, handle)| handle)
            .unwrap_or_else(|| syscall::error_code(syscall::SyscallError::Unavailable));
        if let Some((pid, handle)) = launch {
            crate::serial::trace::print(if request.argument.is_some() {
                "USER_STORED_PROGRAM_LAUNCHED owner="
            } else {
                "USER_PROCESS_LAUNCHED owner="
            });
            crate::serial::trace::print_u64(request.owner_pid as u64);
            crate::serial::trace::print(" pid=");
            crate::serial::trace::print_u64(pid as u64);
            crate::serial::trace::print(" handle=0x");
            crate::serial::trace::print_hex(handle);
            crate::serial::trace::print(" mode=");
            crate::serial::trace::println(if request.mode == USER_PROCESS_MODE_HOLD {
                "hold"
            } else {
                "normal"
            });
        }
        Ok(ProcessLaunchCompletion {
            owner: process_update(owner),
        })
    }

    pub(super) fn process_status_for_key(&self, key: ProcessKey) -> Option<UserProcessStatus> {
        let managed = self.slots.get(key.slot as usize)?.as_ref()?;
        (managed.key == key).then(|| UserProcessStatus {
            instance_id: key.incarnation,
            task_id: managed.task_id as u64,
            runtime_pid: managed.process.pid as u64,
            state: if managed.paused {
                genos_abi::USER_PROCESS_STATE_PAUSED
            } else {
                managed_state_abi(managed.state)
            },
            exit_code: if managed.process.completed {
                managed.process.exit_code as u64
            } else {
                0
            },
            fault_vector: managed.process.fault_vector as u64,
            preemptions: managed.process.preemptions,
            reserved: 0,
        })
    }

    pub(super) fn controlled_child(&self, owner_index: usize, handle: u64) -> Option<ProcessKey> {
        let owner = self.slots.get(owner_index)?.as_ref()?;
        let capability = owner.process_capability(handle)?;
        let child = self.slots.get(capability.target.slot as usize)?.as_ref()?;
        capability
            .matches_child(owner.key, child.key, child.parent_key)
            .then_some(child.key)
    }

    pub(super) fn complete_process_status(
        &mut self,
        index: usize,
        handle: u64,
        address: u64,
        length: u64,
    ) {
        let status = self
            .controlled_child(index, handle)
            .and_then(|key| self.process_status_for_key(key));
        let copied = status.is_some_and(|status| {
            let bytes = user_process_status_bytes(&status);
            length as usize == bytes.len()
                && self.slots[index]
                    .as_ref()
                    .is_some_and(|managed| copy_to_user_data(&managed.process, address, bytes))
        });
        let managed = self.slots[index].as_mut().expect("selected process exists");
        managed.process.context.rax = if copied {
            length
        } else {
            syscall::error_code(syscall::SyscallError::InvalidArgument)
        };
        managed.state = ManagedState::Ready;
        if copied {
            crate::serial::trace::print("USER_PROCESS_STATUS owner=");
            crate::serial::trace::print_u64(managed.process.pid as u64);
            crate::serial::trace::print(" target=");
            crate::serial::trace::print_u64(status.map(|status| status.runtime_pid).unwrap_or(0));
            crate::serial::trace::println("");
        }
    }

    pub(super) fn complete_process_pause(&mut self, owner_index: usize, handle: u64, paused: bool) {
        let child = self
            .controlled_child(owner_index, handle)
            .and_then(|key| self.slots[key.slot as usize].as_mut());
        let result = match child {
            None => genos_abi::USER_ERROR_INVALID_ARGUMENT,
            Some(child) if child.process.completed => genos_abi::USER_ERROR_UNAVAILABLE,
            Some(child) => {
                child.paused = paused;
                0
            }
        };
        let owner = self.slots[owner_index].as_mut().expect("selected owner");
        owner.process.context.rax = result;
        owner.state = ManagedState::Ready;
    }

    pub(super) fn complete_controlled_kill(&mut self, owner_index: usize, handle: u64) {
        let target_index = self
            .controlled_child(owner_index, handle)
            .map(|key| key.slot as usize);
        let live_target = target_index.filter(|&i| {
            self.slots[i]
                .as_ref()
                .is_some_and(|managed| !managed.process.completed)
        });
        let Some(target_index) = live_target else {
            let managed = self.slots[owner_index]
                .as_mut()
                .expect("selected process exists");
            managed.process.context.rax = if target_index.is_some() {
                syscall::error_code(syscall::SyscallError::Unavailable)
            } else {
                syscall::error_code(syscall::SyscallError::InvalidArgument)
            };
            managed.state = ManagedState::Ready;
            return;
        };
        let target_pid = self
            .terminate_process_at(target_index, ManagedState::Killed, Some(137))
            .unwrap_or_else(|_| fail("USER_RECLAIM_FAILED"))
            .pid;
        let owner = self.slots[owner_index]
            .as_mut()
            .expect("selected process exists");
        owner.process.context.rax = 0;
        owner.state = ManagedState::Ready;
        crate::serial::trace::print("USER_PROCESS_KILLED owner=");
        crate::serial::trace::print_u64(owner.process.pid as u64);
        crate::serial::trace::print(" pid=");
        crate::serial::trace::print_u64(target_pid as u64);
        crate::serial::trace::println(" code=137");
    }

    pub(super) fn complete_controlled_reap(
        &mut self,
        owner_index: usize,
        handle: u64,
        address: u64,
        length: u64,
    ) {
        let target = self.controlled_child(owner_index, handle);
        let target_index = target.map(|key| key.slot as usize);
        let status = target.and_then(|key| self.process_status_for_key(key));
        let terminal = target_index.is_some_and(|target_index| {
            self.slots[target_index]
                .as_ref()
                .is_some_and(|managed| managed.process.completed)
        });
        if !terminal {
            let owner = self.slots[owner_index]
                .as_mut()
                .expect("selected process exists");
            owner.process.context.rax = if target_index.is_some() {
                syscall::error_code(syscall::SyscallError::Unavailable)
            } else {
                syscall::error_code(syscall::SyscallError::InvalidArgument)
            };
            owner.state = ManagedState::Ready;
            return;
        }
        let copied = status.is_some_and(|status| {
            let bytes = user_process_status_bytes(&status);
            length as usize == bytes.len()
                && self.slots[owner_index]
                    .as_ref()
                    .is_some_and(|owner| copy_to_user_data(&owner.process, address, bytes))
        });
        if !copied {
            let owner = self.slots[owner_index]
                .as_mut()
                .expect("selected process exists");
            owner.process.context.rax = syscall::error_code(syscall::SyscallError::InvalidArgument);
            owner.state = ManagedState::Ready;
            return;
        }
        let target_index = target_index.expect("terminal target exists");
        self.release_endpoints(target_index);
        self.slots[target_index] = None;
        let owner = self.slots[owner_index]
            .as_mut()
            .expect("selected process exists");
        if !owner.close_process_handle(handle) {
            fail("USER_PROCESS_HANDLE_RELEASE_FAILED");
        }
        owner.process.context.rax = length;
        owner.state = ManagedState::Ready;
        crate::serial::trace::print("USER_PROCESS_REAPED owner=");
        crate::serial::trace::print_u64(owner.process.pid as u64);
        crate::serial::trace::print(" pid=");
        crate::serial::trace::print_u64(status.map(|status| status.runtime_pid).unwrap_or(0));
        crate::serial::trace::println("");
    }

    pub(super) fn complete_child_wait(&mut self, parent_index: usize, child_pid: u8) {
        let (parent_pid, parent_key) = self.slots[parent_index]
            .as_ref()
            .map(|managed| (managed.process.pid, managed.key))
            .expect("selected process exists");
        let child = self.slots.iter().flatten().find(|managed| {
            managed.process.pid == child_pid && managed.parent_key == Some(parent_key)
        });
        let result = child.map(|managed| {
            if managed.process.completed {
                (managed.key, Some(managed.process.exit_code as u64))
            } else {
                (managed.key, None)
            }
        });
        let parent = self.slots[parent_index]
            .as_mut()
            .expect("selected process exists");
        match result {
            Some((_, Some(status))) => {
                parent.process.context.rax = status;
                parent.state = ManagedState::Ready;
            }
            Some((child_key, None)) => {
                parent.state = ManagedState::Waiting;
                parent.blocked_on = BlockReason::Child(child_key);
                crate::serial::trace::print("USER_CHILD_WAIT parent=");
                crate::serial::trace::print_u64(parent_pid as u64);
                crate::serial::trace::print(" child=");
                crate::serial::trace::print_u64(child_pid as u64);
                crate::serial::trace::println("");
            }
            None => {
                parent.process.context.rax =
                    syscall::error_code(syscall::SyscallError::InvalidArgument);
                parent.state = ManagedState::Ready;
            }
        }
    }

    pub(super) fn complete_terminal(&mut self, index: usize, state: ManagedState) {
        if self.terminate_process_at(index, state, None).is_err() {
            fail("USER_RECLAIM_FAILED");
        }
    }

    pub(super) fn terminate_process_at(
        &mut self,
        index: usize,
        state: ManagedState,
        forced_exit_code: Option<u8>,
    ) -> Result<TerminalRecord, LaunchError> {
        let candidate = self
            .slots
            .get(index)
            .and_then(Option::as_ref)
            .ok_or(LaunchError::ImageUnavailable)?;
        if forced_exit_code.is_none() && !candidate.process.completed {
            return Err(LaunchError::InvalidResult);
        }
        // Revoke pending interactive authority before restoring the exact
        // mode snapshot, then reclaim through the common terminal path.
        let key = candidate.key;
        self.slots[index].as_mut().unwrap().pending_input = None;
        self.foreground.retire(key);
        self.console_mode.release(key);
        self.release_endpoints(index);
        let (record, supervisor) = {
            let managed = self.slots[index]
                .as_mut()
                .ok_or(LaunchError::ImageUnavailable)?;
            if let Some(exit_code) = forced_exit_code {
                managed.process.completed = true;
                managed.process.killed = state == ManagedState::Killed;
                managed.process.event = ProcessEvent::Exit;
                managed.process.exit_code = exit_code;
                managed.process.completion_order =
                    COMPLETION_SEQUENCE.fetch_add(1, Ordering::AcqRel) + 1;
            }
            managed.state = state;
            managed.revoke_resources(&mut self.streams);
            reclaim_process(&mut managed.process).expect("terminal process reclaim failed");
            (
                TerminalRecord {
                    key: managed.key,
                    task_id: managed.task_id,
                    pid: managed.process.pid,
                    exit_code: managed.process.exit_code,
                    preemptions: managed.process.preemptions,
                    console_process: managed.console_process,
                },
                managed.supervisor,
            )
        };
        if supervisor {
            let cleaned = self.cleanup_supervised_children(record.key)?;
            crate::serial::trace::print("USER_SUPERVISOR_CHILDREN_CLEANED owner=");
            crate::serial::trace::print_u64(record.pid as u64);
            crate::serial::trace::print(" children=");
            crate::serial::trace::print_u64(cleaned as u64);
            crate::serial::trace::println("");
        }
        self.wake_waiting_parent(record.key, record.pid, record.exit_code);
        Ok(record)
    }

    pub(super) fn cleanup_supervised_children(
        &mut self,
        owner_key: ProcessKey,
    ) -> Result<usize, LaunchError> {
        let mut cleaned = 0usize;
        let mut index = 0usize;
        while index < self.slots.len() {
            if self.slots[index]
                .as_ref()
                .is_some_and(|managed| managed.parent_key == Some(owner_key))
            {
                let key = self.slots[index].as_ref().unwrap().key;
                self.slots[index].as_mut().unwrap().pending_input = None;
                self.foreground.retire(key);
                self.console_mode.release(key);
                self.release_endpoints(index);
                let managed = self.slots[index].as_mut().expect("supervised child exists");
                if !managed.process.completed {
                    managed.process.completed = true;
                    managed.process.killed = true;
                    managed.process.exit_code = 137;
                    managed.state = ManagedState::Killed;
                }
                managed.revoke_resources(&mut self.streams);
                reclaim_process(&mut managed.process).expect("supervised child reclaim failed");
                self.slots[index] = None;
                cleaned += 1;
            }
            index += 1;
        }
        Ok(cleaned)
    }

    pub(super) fn wake_waiting_parent(
        &mut self,
        child_key: ProcessKey,
        child_pid: u8,
        exit_code: u8,
    ) {
        for managed in self.slots.iter_mut().flatten() {
            if managed.state == ManagedState::Waiting
                && managed.blocked_on == BlockReason::Child(child_key)
            {
                managed.process.context.rax = exit_code as u64;
                managed.state = ManagedState::Ready;
                managed.blocked_on = BlockReason::None;
                crate::serial::trace::print("USER_CHILD_WAKE parent=");
                crate::serial::trace::print_u64(managed.process.pid as u64);
                crate::serial::trace::print(" child=");
                crate::serial::trace::print_u64(child_pid as u64);
                crate::serial::trace::println("");
            }
        }
    }

    pub fn kill(&mut self, task_id: u32) -> Result<ProcessUpdate, LaunchError> {
        let index = self
            .slots
            .iter()
            .position(|slot| {
                slot.as_ref()
                    .is_some_and(|managed| managed.task_id == task_id)
            })
            .ok_or(LaunchError::ImageUnavailable)?;
        if self.slots[index]
            .as_ref()
            .is_some_and(|managed| managed.process.completed)
        {
            return Err(LaunchError::InvalidResult);
        }
        let record = self.terminate_process_at(index, ManagedState::Killed, Some(137))?;
        crate::serial::trace::print("USER_KILLED pid=");
        crate::serial::trace::print_u64(record.pid as u64);
        crate::serial::trace::print(" task=");
        crate::serial::trace::print_u64(task_id as u64);
        crate::serial::trace::println("");
        let update = ProcessUpdate {
            task_id: record.task_id,
            pid: record.pid,
            state: ManagedState::Killed,
            exit_code: record.exit_code,
            preemptions: record.preemptions,
            output: FixedText::empty(),
            console_process: record.console_process,
            console: None,
            vfs_request: None,
            lifecycle_request: None,
            socket_request: None,
            power_request: None,
        };
        Ok(update)
    }

    pub fn wait(&mut self, task_id: u32) -> Result<WaitResult, LaunchError> {
        let index = self
            .slots
            .iter()
            .position(|slot| {
                slot.as_ref()
                    .is_some_and(|managed| managed.task_id == task_id)
            })
            .ok_or(LaunchError::ImageUnavailable)?;
        if !self.slots[index]
            .as_ref()
            .ok_or(LaunchError::ImageUnavailable)?
            .process
            .completed
        {
            return Err(LaunchError::InvalidResult);
        }
        self.release_endpoints(index);
        let managed = self.slots[index]
            .as_ref()
            .ok_or(LaunchError::ImageUnavailable)?;
        let result = WaitResult {
            pid: managed.process.pid,
            state: if managed.process.killed {
                ManagedState::Killed
            } else if managed.process.event == ProcessEvent::Fault {
                ManagedState::Faulted
            } else {
                ManagedState::Exited
            },
            exit_code: managed.process.exit_code,
        };
        self.slots[index] = None;
        crate::serial::trace::print("USER_WAIT_REAPED pid=");
        crate::serial::trace::print_u64(result.pid as u64);
        crate::serial::trace::println("");
        Ok(result)
    }
}
