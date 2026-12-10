//! Bounded syscall admission and process-local typed-authority sequences.
//!
//! At most 64 complete 60-byte records execute. Bytes 0..4 are operation
//! (modulo four: register, revoke, clear, dispatch), owner (modulo two), kind
//! (modulo ten, in KINDS order), and syscall selector (modulo ten). Bytes 4..12
//! hold the little-endian handle; 12..20 the registration rights; 20..60 the
//! remaining five little-endian syscall arguments. Trailing bytes are ignored.
//!
//! This exercises production dispatch and HandleTable methods, not the CPU
//! entry, user-copy, or userspace action executor. In particular, admission of
//! a request does not establish live resource authority. Keys in this registry
//! are caller supplied; generation guarantees belong to resource allocators.

use kernel::capability::{HandleKind, HandleTable};
use kernel::syscall::{self, SyscallAction, SyscallError};
use std::collections::BTreeMap;

const KINDS: [HandleKind; 10] = [
    HandleKind::File,
    HandleKind::EndpointReceive,
    HandleKind::EndpointSend,
    HandleKind::Console,
    HandleKind::Lifecycle,
    HandleKind::Process,
    HandleKind::Socket,
    HandleKind::StreamRead,
    HandleKind::StreamWrite,
    HandleKind::Executable,
];
type Model = BTreeMap<u64, (HandleKind, u64)>;

/// Rejected requests are normal inputs, so the target always returns true.
pub fn exercise(bytes: &[u8]) -> bool {
    let mut tables = [HandleTable::<4>::new(), HandleTable::<4>::new()];
    let mut models = [Model::new(), Model::new()];
    let mut observed = vec![0, u64::MAX];
    for raw in bytes.chunks_exact(60).take(64) {
        let owner = usize::from(raw[1] & 1);
        let kind = KINDS[usize::from(raw[2]) % KINDS.len()];
        let handle = u64::from_le_bytes(raw[4..12].try_into().unwrap());
        let rights = u64::from_le_bytes(raw[12..20].try_into().unwrap());
        observed.push(handle);
        match raw[0] % 4 {
            0 => {
                let expected =
                    handle != 0 && !models[owner].contains_key(&handle) && models[owner].len() < 4;
                assert_eq!(tables[owner].register(handle, kind, rights), expected);
                if expected {
                    models[owner].insert(handle, (kind, rights));
                }
            }
            1 => {
                let expected = models[owner]
                    .get(&handle)
                    .is_some_and(|&(stored, _)| stored == kind);
                assert_eq!(tables[owner].unregister(handle, kind), expected);
                if expected {
                    models[owner].remove(&handle);
                }
            }
            2 => {
                tables[owner].clear();
                models[owner].clear();
            }
            _ => {
                let mut args = [0u64; 6];
                args[0] = handle;
                for (arg, chunk) in args[1..].iter_mut().zip(raw[20..].chunks_exact(8)) {
                    *arg = u64::from_le_bytes(chunk.try_into().unwrap());
                }
                // The rights field also supplies an unrestricted syscall
                // number. This exposes the complete dispatcher to mutations;
                // only the ten families below have independent admission and
                // family-specific typed-authority oracles.
                let raw_result = syscall::dispatch(rights, args);
                assert_eq!(syscall::dispatch(rights, args), raw_result);
                assert_eq!(
                    syscall::dispatch(u64::MAX, args),
                    Err(SyscallError::UnknownNumber)
                );
                let (number, required_kind, required_right, expected) = request(raw[3] % 10, args);
                let result = syscall::dispatch(number, args);
                assert_eq!(result, expected);
                assert_eq!(syscall::dispatch(number, args), result);
                if result.is_ok() {
                    let alternative_kind = match raw[3] % 10 {
                        5 => HandleKind::StreamWrite,
                        9 => HandleKind::EndpointSend,
                        _ => required_kind,
                    };
                    let expected_authority =
                        models[owner]
                            .get(&handle)
                            .is_some_and(|&(stored_kind, stored_rights)| {
                                (stored_kind == required_kind || stored_kind == alternative_kind)
                                    && stored_rights & required_right == required_right
                            });
                    assert_eq!(
                        tables[owner].allows(handle, required_kind, required_right)
                            || tables[owner].allows(handle, alternative_kind, required_right),
                        expected_authority
                    );
                }
                // Dispatch is admission only: even an admitted close/kill must
                // preserve the registry until its owning coordinator acts.
            }
        }
        for index in 0..2 {
            assert_registry(&tables[index], &models[index], &observed);
        }
    }
    for table in &mut tables {
        table.clear();
        assert_registry(table, &Model::new(), &observed);
        // Cleanup must reclaim all four entries for the next owner workload.
        for key in 1..=4 {
            assert!(table.register(key, HandleKind::File, 1));
        }
        assert!(!table.register(5, HandleKind::File, 1));
        table.clear();
        assert!(table.is_empty());
    }
    true
}

fn assert_registry(table: &HandleTable<4>, model: &Model, observed: &[u64]) {
    assert_eq!(table.len(), model.len());
    assert_eq!(table.has_capacity(), model.len() < 4);
    for &handle in observed {
        assert_eq!(table.contains(handle), model.contains_key(&handle));
        for kind in KINDS {
            for right in [0, 1, 2, 4, 1 << 63, u64::MAX] {
                let expected = model.get(&handle).is_some_and(|&(stored_kind, rights)| {
                    kind == stored_kind && rights & right == right
                });
                assert_eq!(table.allows(handle, kind, right), expected);
            }
        }
    }
}

// Independent admission oracle for ten request families. File buffers do not
// promise address-plus-length overflow admission checks; stream buffers do.
fn request(
    selector: u8,
    a: [u64; 6],
) -> (u64, HandleKind, u64, Result<SyscallAction, SyscallError>) {
    use syscall::*;
    let (number, kind, right, valid, action) = match selector {
        0 => (
            SYSCALL_READ_HANDLE,
            HandleKind::File,
            1,
            a[0] != 0 && (a[2] == 0 || a[1] != 0) && a[2] <= 128 && a[3..] == [0; 3],
            SyscallAction::ReadHandle {
                handle: a[0],
                output_address: a[1],
                output_capacity: a[2],
            },
        ),
        1 => (
            SYSCALL_WRITE_HANDLE,
            HandleKind::File,
            2,
            a[0] != 0 && (a[2] == 0 || a[1] != 0) && a[2] <= 128 && a[3..] == [0; 3],
            SyscallAction::WriteHandle {
                handle: a[0],
                input_address: a[1],
                input_length: a[2],
            },
        ),
        2 => (
            SYSCALL_CLOSE_HANDLE,
            HandleKind::File,
            0,
            a[0] != 0 && a[1..] == [0; 5],
            SyscallAction::CloseHandle { handle: a[0] },
        ),
        3 => (
            SYSCALL_STREAM_READ,
            HandleKind::StreamRead,
            1,
            a[0] != 0
                && (a[2] == 0 || a[1] != 0)
                && a[2] <= genos_abi::USER_STREAM_IO_MAX as u64
                && a[1].checked_add(a[2]).is_some()
                && a[3..] == [0; 3],
            SyscallAction::StreamRead {
                handle: a[0],
                address: a[1],
                capacity: a[2],
            },
        ),
        4 => (
            SYSCALL_STREAM_WRITE,
            HandleKind::StreamWrite,
            1,
            a[0] != 0
                && (a[2] == 0 || a[1] != 0)
                && a[2] <= genos_abi::USER_STREAM_IO_MAX as u64
                && a[1].checked_add(a[2]).is_some()
                && a[3..] == [0; 3],
            SyscallAction::StreamWrite {
                handle: a[0],
                address: a[1],
                length: a[2],
            },
        ),
        5 => (
            SYSCALL_STREAM_WAIT,
            HandleKind::StreamRead,
            1,
            a[0] != 0 && a[1] <= 10_000 && a[2..] == [0; 4],
            SyscallAction::StreamWait {
                handle: a[0],
                timeout_ticks: a[1],
            },
        ),
        6 => (
            SYSCALL_PROCESS_KILL,
            HandleKind::Process,
            1,
            a[0] != 0 && a[1..] == [0; 5],
            SyscallAction::ProcessKill { handle: a[0] },
        ),
        7 => (
            SYSCALL_SEND_ENDPOINT,
            HandleKind::EndpointSend,
            1,
            a[0] != 0 && a[2..] == [0; 4],
            SyscallAction::SendEndpoint {
                handle: a[0],
                value: a[1],
            },
        ),
        8 => (
            SYSCALL_RECEIVE_ENDPOINT,
            HandleKind::EndpointReceive,
            1,
            a[0] != 0 && a[1] != 0 && a[2] == 16 && a[3..] == [0; 3],
            SyscallAction::ReceiveEndpoint {
                handle: a[0],
                output_address: a[1],
                output_length: a[2],
            },
        ),
        _ => (
            SYSCALL_CLOSE_ENDPOINT,
            HandleKind::EndpointReceive,
            1,
            a[0] != 0 && a[1..] == [0; 5],
            SyscallAction::CloseEndpoint { handle: a[0] },
        ),
    };
    (
        number,
        kind,
        right,
        if valid {
            Ok(action)
        } else {
            Err(SyscallError::InvalidArgument)
        },
    )
}
