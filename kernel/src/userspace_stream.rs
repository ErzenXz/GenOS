//! BSP-coordinator stream operations. No user address survives a readiness wait.
//! The process manager owns this fixed pool for the lifetime of its registries;
//! entry borrows and user CR3 have retired before any operation runs.
use super::*;
use kernel::stream::{Readiness, StreamError, WaitToken};

pub(super) type Pool = kernel::stream::StreamPool<
    { genos_abi::USER_STREAM_CAPACITY },
    { genos_abi::USER_STREAM_BUFFER_CAPACITY },
>;

#[derive(Clone, Copy)]
pub(super) struct PendingStreamWait {
    token: WaitToken,
    deadline: u64,
}

pub(super) fn stream_owner(key: ProcessKey) -> u64 {
    // allocate_key rejects overflow before this injective encoding can wrap.
    (key.incarnation << 8) | u64::from(key.slot)
}

fn error_code(error: StreamError) -> u64 {
    match error {
        StreamError::Exhausted => genos_abi::USER_ERROR_UNAVAILABLE,
        StreamError::WouldBlock | StreamError::Busy => genos_abi::USER_ERROR_WOULD_BLOCK,
        StreamError::BrokenPeer => genos_abi::USER_ERROR_BROKEN_PEER,
        StreamError::InvalidHandle
        | StreamError::InvalidOwner
        | StreamError::InvalidWait
        | StreamError::CopyFailed => genos_abi::USER_ERROR_INVALID_ARGUMENT,
    }
}

fn readiness_code(ready: Readiness) -> u64 {
    match ready {
        Readiness::Pending => genos_abi::USER_STREAM_PENDING,
        Readiness::Ready => genos_abi::USER_STREAM_READY,
        Readiness::Eof => genos_abi::USER_STREAM_EOF,
        Readiness::BrokenPeer => genos_abi::USER_STREAM_BROKEN_PEER,
        Readiness::Closed => genos_abi::USER_STREAM_CLOSED,
    }
}

fn finish(managed: &mut ManagedProcess, result: u64) {
    managed.process.context.rax = result;
    managed.state = ManagedState::Ready;
    managed.blocked_on = BlockReason::None;
}

fn valid_output(process: &UserProcess, address: u64, length: u64) -> bool {
    (heap_buffer(address, length)
        || syscall::validate_user_buffer(address, length, paging::USER_DATA, paging::PAGE_SIZE)
        || syscall::validate_user_buffer(
            address,
            length,
            paging::USER_STACK_BOTTOM,
            paging::USER_STACK_TOP - paging::USER_STACK_BOTTOM,
        ))
        && paging::valid_user_range(process.space, address, length as usize, true)
}

fn copy_output(process: &UserProcess, address: u64, bytes: &[u8]) -> bool {
    valid_output(process, address, bytes.len().max(1) as u64)
        && paging::copy_to_user(process.space, address, bytes)
}

impl ProcessManager {
    pub(super) fn complete_stream_action(
        &mut self,
        index: usize,
        action: SyscallAction,
        tick: u64,
    ) {
        match action {
            SyscallAction::StreamCreate { address, length } => {
                self.complete_stream_create(index, address, length);
            }
            SyscallAction::StreamRead {
                handle,
                address,
                capacity,
            } => {
                self.complete_stream_read(index, handle, address, capacity);
            }
            SyscallAction::StreamWrite {
                handle,
                address,
                length,
            } => {
                let managed = self.slots[index].as_ref().expect("selected process exists");
                // Authority precedes copy-in. Only fully owned request bytes
                // reach the pool; a hole/truncation publishes no prefix.
                if !managed
                    .handles
                    .allows(handle, HandleKind::StreamWrite, HANDLE_RIGHT_USE)
                    || self
                        .streams
                        .readiness(&managed.handles, stream_owner(managed.key), handle)
                        .is_err()
                {
                    finish(
                        self.slots[index].as_mut().unwrap(),
                        genos_abi::USER_ERROR_INVALID_ARGUMENT,
                    );
                    return;
                }
                let data = if length == 0 {
                    Some(FileWriteBuffer::empty())
                } else {
                    copy_user_bytes(&managed.process, address, length)
                };
                if let Some(data) = data {
                    self.complete_stream_write(index, handle, data);
                } else {
                    finish(
                        self.slots[index].as_mut().unwrap(),
                        genos_abi::USER_ERROR_INVALID_ARGUMENT,
                    );
                }
            }
            SyscallAction::StreamWait {
                handle,
                timeout_ticks,
            } => {
                self.complete_stream_wait(index, handle, timeout_ticks, tick);
            }
            SyscallAction::StreamCancel { process_handle } => {
                self.complete_stream_cancel(index, process_handle)
            }
            SyscallAction::StreamGrant {
                process_handle,
                handle,
            } => self.complete_stream_grant(index, process_handle, handle),
            _ => unreachable!("only stream actions reach this coordinator"),
        }
    }

    pub(super) fn complete_stream_create(&mut self, index: usize, address: u64, length: u64) {
        let managed = self.slots[index].as_mut().expect("selected process exists");
        let owner = stream_owner(managed.key);
        let result = if length != 16 || !valid_output(&managed.process, address, length) {
            Err(StreamError::CopyFailed)
        } else if self.streams.owner_end_count(owner) + 2
            > genos_abi::USER_STREAM_HANDLE_CAPACITY as usize
        {
            Err(StreamError::Exhausted)
        } else {
            self.streams
                .create_local(owner, &mut managed.handles)
                .and_then(|(reader, writer)| {
                    let mut bytes = [0; 16];
                    bytes[..8].copy_from_slice(&reader.to_le_bytes());
                    bytes[8..].copy_from_slice(&writer.to_le_bytes());
                    if copy_output(&managed.process, address, &bytes) {
                        Ok(0)
                    } else {
                        self.streams
                            .close(&mut managed.handles, owner, reader)
                            .expect("private reader rollback");
                        self.streams
                            .close(&mut managed.handles, owner, writer)
                            .expect("private writer rollback");
                        Err(StreamError::CopyFailed)
                    }
                })
        };
        finish(managed, result.unwrap_or_else(error_code));
    }

    pub(super) fn complete_stream_read(
        &mut self,
        index: usize,
        handle: u64,
        address: u64,
        capacity: u64,
    ) {
        let managed = self.slots[index].as_mut().expect("selected process exists");
        let result = if capacity > genos_abi::USER_STREAM_IO_MAX as u64
            || (capacity != 0 && !valid_output(&managed.process, address, capacity))
        {
            Err(StreamError::CopyFailed)
        } else {
            self.streams.read_copy(
                &managed.handles,
                stream_owner(managed.key),
                handle,
                capacity as usize,
                |bytes| capacity == 0 || copy_output(&managed.process, address, bytes),
            )
        };
        finish(
            managed,
            result.map_or_else(error_code, |count| count as u64),
        );
    }

    pub(super) fn complete_stream_write(
        &mut self,
        index: usize,
        handle: u64,
        data: FileWriteBuffer,
    ) {
        let managed = self.slots[index].as_mut().expect("selected process exists");
        let result = self.streams.write(
            &managed.handles,
            stream_owner(managed.key),
            handle,
            data.as_slice(),
        );
        finish(
            managed,
            result.map_or_else(error_code, |count| count as u64),
        );
    }

    pub(super) fn complete_stream_close(&mut self, index: usize, handle: u64) {
        let managed = self.slots[index].as_mut().expect("selected process exists");
        let result = self
            .streams
            .close(&mut managed.handles, stream_owner(managed.key), handle);
        // A trusted coordinator can close an end while its owner is parked.
        // poll observes Closed once; the local close must not lose its token.
        if managed.pending_stream_wait.is_none() {
            finish(managed, result.map_or_else(error_code, |()| 0));
        }
    }

    pub(super) fn complete_stream_wait(
        &mut self,
        index: usize,
        handle: u64,
        timeout_ticks: u64,
        tick: u64,
    ) {
        let managed = self.slots[index].as_mut().expect("selected process exists");
        let owner = stream_owner(managed.key);
        let ready = self.streams.readiness(&managed.handles, owner, handle);
        match ready {
            Ok(Readiness::Pending) if timeout_ticks != 0 => {
                match self.streams.wait(&managed.handles, owner, handle) {
                    Ok(token) => {
                        managed.pending_stream_wait = Some(PendingStreamWait {
                            token,
                            deadline: tick.saturating_add(timeout_ticks),
                        });
                        managed.blocked_on = BlockReason::Stream;
                        managed.state = ManagedState::Waiting;
                    }
                    Err(error) => finish(managed, error_code(error)),
                }
            }
            Ok(ready) => finish(managed, readiness_code(ready)),
            Err(error) => finish(managed, error_code(error)),
        }
    }

    pub(super) fn wake_stream_waiters(&mut self, tick: u64) {
        // A bounded manager table, one exact token per process. Rechecking before
        // every dispatch includes peer I/O/close/death between park and wake.
        for managed in self.slots.iter_mut().flatten() {
            if managed.state != ManagedState::Waiting || managed.blocked_on != BlockReason::Stream {
                continue;
            }
            let Some(wait) = managed.pending_stream_wait else {
                continue;
            };
            let result = match self.streams.poll(&managed.handles, wait.token) {
                Ok(Readiness::Pending) if tick < wait.deadline => continue,
                Ok(Readiness::Pending) => {
                    assert!(self.streams.cancel(&managed.handles, wait.token));
                    genos_abi::USER_ERROR_TIMED_OUT
                }
                Ok(ready) => readiness_code(ready),
                Err(error) => error_code(error),
            };
            managed.pending_stream_wait = None;
            finish(managed, result);
        }
    }

    fn stream_target(&self, index: usize, process_handle: u64) -> Option<usize> {
        let caller = self.slots[index].as_ref()?;
        let key = caller
            .process_handles
            .get(process_handle, &caller.handles)?
            .target;
        self.slots
            .get(key.slot as usize)?
            .as_ref()
            .filter(|target| target.key == key && !target.process.completed)
            .map(|_| key.slot as usize)
    }

    pub(super) fn complete_stream_cancel(&mut self, index: usize, process_handle: u64) {
        let result = if let Some(target) = self.stream_target(index, process_handle) {
            let managed = self.slots[target].as_mut().unwrap();
            if let Some(wait) = managed.pending_stream_wait.take() {
                assert!(self.streams.cancel(&managed.handles, wait.token));
                finish(managed, genos_abi::USER_ERROR_CANCELED);
                0
            } else {
                genos_abi::USER_ERROR_WOULD_BLOCK
            }
        } else {
            genos_abi::USER_ERROR_INVALID_ARGUMENT
        };
        finish(self.slots[index].as_mut().unwrap(), result);
    }

    pub(super) fn complete_stream_grant(&mut self, index: usize, process_handle: u64, handle: u64) {
        let Some(target) = self
            .stream_target(index, process_handle)
            .filter(|target| *target != index)
        else {
            finish(
                self.slots[index].as_mut().unwrap(),
                genos_abi::USER_ERROR_INVALID_ARGUMENT,
            );
            return;
        };
        let (source, destination) = if index < target {
            let (left, right) = self.slots.split_at_mut(target);
            (left[index].as_mut().unwrap(), right[0].as_mut().unwrap())
        } else {
            let (left, right) = self.slots.split_at_mut(index);
            (right[0].as_mut().unwrap(), left[target].as_mut().unwrap())
        };
        let kind = if source
            .handles
            .allows(handle, HandleKind::StreamRead, HANDLE_RIGHT_USE)
        {
            HandleKind::StreamRead
        } else {
            HandleKind::StreamWrite
        };
        let owner = stream_owner(destination.key);
        let required = match kind {
            HandleKind::StreamRead => genos_abi::USER_SYSCALL_STREAM_READ,
            _ => genos_abi::USER_SYSCALL_STREAM_WRITE,
        };
        let result = if !destination.process.profile.allows_syscall(required) {
            Err(StreamError::InvalidHandle)
        } else if self.streams.owner_end_count(owner)
            >= genos_abi::USER_STREAM_HANDLE_CAPACITY as usize
        {
            Err(StreamError::Exhausted)
        } else {
            self.streams.move_ends(
                (stream_owner(source.key), &mut source.handles),
                (owner, &mut destination.handles),
                &[(handle, kind)],
            )
        };
        finish(source, result.map_or_else(error_code, |()| 0));
    }
}
