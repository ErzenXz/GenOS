//! Process-bound user-copy adapters. No reference to a user mapping escapes.
//!
//! `Memory` binds every validation and transfer to the same process authority.
//! The paging implementation resolves every page under IRQ exclusion before
//! transfer, rejects retired owners, and uses supervisor aliases, so completion
//! for an inactive process does not require changing the active root. Syscall
//! entry still validates the active root separately before calling these helpers.

use crate::{
    console_text::FixedText,
    native_image::{PAGE_SIZE, USER_CODE, USER_DATA, USER_STACK_TOP},
    path_policy::valid_name,
    sandbox::{Egress, Profile},
    syscall,
};
use genos_abi::{USER_FILE_WRITE_MAX, USER_PATH_MAX};

/// Implementation obligation: all methods use the same immutable address-space
/// identity, reject retired/wrong-owner mappings, and keep each whole transfer
/// stable against remapping/teardown. Failed transfers must not partially write.
/// Bounds validation alone is never permission to dereference a user pointer.
pub trait Memory {
    fn valid_range(&self, address: u64, length: usize, write: bool) -> bool;
    fn copy_from(&self, address: u64, output: &mut [u8]) -> bool;
    fn copy_to(&self, address: u64, input: &[u8]) -> bool;
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct FileWriteBuffer {
    bytes: [u8; USER_FILE_WRITE_MAX],
    len: usize,
}

impl FileWriteBuffer {
    pub const fn empty() -> Self {
        Self {
            bytes: [0; USER_FILE_WRITE_MAX],
            len: 0,
        }
    }

    /// Kernel-owned scratch bytes, never a user-memory borrow.
    pub fn buffer_mut(&mut self) -> &mut [u8; USER_FILE_WRITE_MAX] {
        &mut self.bytes
    }

    /// Publish only an initialized, bounded prefix; refusal leaves length intact.
    pub fn set_len(&mut self, length: usize) -> bool {
        if length > self.bytes.len() {
            return false;
        }
        self.len = length;
        true
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

pub fn copy_user_u64(process: &impl Memory, address: u64, length: u64) -> Option<u64> {
    if length != 8 || !valid_user_data_buffer(process, address, length) {
        return None;
    }
    let mut bytes = [0; 8];
    process
        .copy_from(address, &mut bytes)
        .then(|| u64::from_le_bytes(bytes))
}

pub fn copy_user_text(process: &impl Memory, address: u64, length: u64) -> Option<FixedText> {
    if length == 0
        || length > 80
        || !(heap_buffer(address, length)
            || syscall::validate_user_buffer(
                address,
                length,
                USER_CODE,
                USER_STACK_TOP - USER_CODE,
            ))
    {
        return None;
    }
    let length = length as usize;
    let mut bytes = [0u8; 80];
    if !process.copy_from(address, &mut bytes[..length]) {
        return None;
    }
    for byte in &mut bytes[..length] {
        *byte = crate::console_text::terminal_data_byte(*byte);
    }
    let text = core::str::from_utf8(&bytes[..length]).ok()?;
    Some(FixedText::from_str(text))
}

pub fn copy_user_bytes(
    process: &impl Memory,
    address: u64,
    length: u64,
) -> Option<FileWriteBuffer> {
    if length == 0
        || length > USER_FILE_WRITE_MAX as u64
        || !(heap_buffer(address, length)
            || syscall::validate_user_buffer(
                address,
                length,
                USER_CODE,
                USER_STACK_TOP - USER_CODE,
            ))
    {
        return None;
    }
    let mut data = FileWriteBuffer::empty();
    data.len = length as usize;
    if !process.copy_from(address, &mut data.bytes[..data.len]) {
        return None;
    }
    Some(data)
}

pub fn copy_user_path(process: &impl Memory, address: u64, length: u64) -> Option<FixedText> {
    let path = copy_user_text(process, address, length)?;
    (!path.is_empty() && path.len() <= USER_PATH_MAX).then_some(path)
}

pub fn copy_user_name(process: &impl Memory, address: u64, length: u64) -> Option<FixedText> {
    let name = copy_user_text(process, address, length)?;
    if !valid_name(name.as_str()) {
        return None;
    }
    Some(name)
}

pub fn valid_user_data_buffer(process: &impl Memory, address: u64, length: u64) -> bool {
    if !(heap_buffer(address, length)
        || syscall::validate_user_buffer(address, length, USER_DATA, PAGE_SIZE))
    {
        return false;
    }
    process.valid_range(address, length as usize, true)
}

pub fn heap_buffer(address: u64, length: u64) -> bool {
    syscall::validate_user_buffer(
        address,
        length,
        crate::user_heap::BASE,
        genos_abi::USER_HEAP_PAGE_CAPACITY * PAGE_SIZE,
    )
}

pub fn copy_to_user_data(process: &impl Memory, address: u64, bytes: &[u8]) -> bool {
    // EOF is a successful zero-byte transfer. Still validate one byte at the
    // supplied address, including the exact owner/mapping, before copying.
    valid_user_data_buffer(process, address, bytes.len().max(1) as u64)
        && process.copy_to(address, bytes)
}

pub fn copy_program_text(process: &impl Memory, address: u64, length: u64) -> Option<FixedText> {
    if length == 0 || length > USER_PATH_MAX as u64 {
        return None;
    }
    let bytes = copy_user_bytes(process, address, length)?;
    if !bytes
        .as_slice()
        .iter()
        .all(|byte| (0x20..=0x7e).contains(byte))
    {
        return None;
    }
    Some(FixedText::from_str(
        core::str::from_utf8(bytes.as_slice()).ok()?,
    ))
}

/// Coordinator completion for an already decoded compatibility syscall.
/// The process is suspended and unpublished for the entire operation.
/// The transport sees only kernel scratch buffers, including for aliased I/O.
pub fn complete_exchange(
    process: &impl Memory,
    action: syscall::SyscallAction,
    profile: Profile,
    egress: &mut Egress,
    transport: impl FnOnce(bool, u32, u16, &[u8], &mut [u8]) -> Option<usize>,
) -> u64 {
    use syscall::SyscallAction::{TcpExchange, UdpExchange};
    let invalid = syscall::error_code(syscall::SyscallError::InvalidArgument);
    let unavailable = syscall::error_code(syscall::SyscallError::Unavailable);
    let (UdpExchange {
        target,
        port,
        input_address,
        input_length,
        output_address,
        output_capacity,
    }
    | TcpExchange {
        target,
        port,
        input_address,
        input_length,
        output_address,
        output_capacity,
    }) = action
    else {
        return invalid;
    };
    let Some(input) = copy_user_bytes(process, input_address, input_length) else {
        return invalid;
    };
    let mut output = [0u8; genos_abi::USER_FILE_READ_MAX];
    if output_capacity > output.len() as u64
        || !valid_user_data_buffer(process, output_address, output_capacity)
    {
        return invalid;
    }
    // Charge before the first packet. A refused owner never reaches the wire,
    // and a failed exchange stays charged because it may have transmitted.
    let Some(next) = egress.admit(profile, input.as_slice().len()) else {
        return unavailable;
    };
    *egress = next;
    let output = &mut output[..output_capacity as usize];
    transport(
        matches!(action, TcpExchange { .. }),
        target,
        port,
        input.as_slice(),
        output,
    )
    .filter(|&length| {
        length <= output.len() && copy_to_user_data(process, output_address, &output[..length])
    })
    .map(|length| length as u64)
    .unwrap_or(unavailable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::{Cell, RefCell};

    struct OwnedMemory {
        bytes: RefCell<[u8; USER_FILE_WRITE_MAX]>,
        live: Cell<bool>,
        writable: Cell<bool>,
        fail_copy: Cell<bool>,
        reads: Cell<usize>,
        writes: Cell<usize>,
    }

    impl OwnedMemory {
        fn new() -> Self {
            Self {
                bytes: RefCell::new([0x5a; USER_FILE_WRITE_MAX]),
                live: Cell::new(true),
                writable: Cell::new(true),
                fail_copy: Cell::new(false),
                reads: Cell::new(0),
                writes: Cell::new(0),
            }
        }
    }

    // Models only the adapter's backend contract. Real page permissions,
    // physical ownership and IRQ exclusion remain paging/VM test obligations.
    impl Memory for OwnedMemory {
        fn valid_range(&self, address: u64, length: usize, write: bool) -> bool {
            self.live.get()
                && (!write || self.writable.get())
                && syscall::validate_user_buffer(
                    address,
                    length as u64,
                    USER_DATA,
                    USER_FILE_WRITE_MAX as u64,
                )
        }

        fn copy_from(&self, address: u64, output: &mut [u8]) -> bool {
            self.reads.set(self.reads.get() + 1);
            if self.fail_copy.get() || !self.valid_range(address, output.len(), false) {
                return false;
            }
            let offset = (address - USER_DATA) as usize;
            output.copy_from_slice(&self.bytes.borrow()[offset..offset + output.len()]);
            true
        }

        fn copy_to(&self, address: u64, input: &[u8]) -> bool {
            self.writes.set(self.writes.get() + 1);
            if self.fail_copy.get() || !self.valid_range(address, input.len().max(1), true) {
                return false;
            }
            let offset = (address - USER_DATA) as usize;
            self.bytes.borrow_mut()[offset..offset + input.len()].copy_from_slice(input);
            true
        }
    }

    #[test]
    fn exchange_checks_owner_capacity_and_reuses_aliased_buffers_after_failure() {
        for number in [syscall::SYSCALL_UDP_EXCHANGE, syscall::SYSCALL_TCP_EXCHANGE] {
            let memory = OwnedMemory::new();
            let mut egress = Egress::default();
            let action = syscall::dispatch(number, [12, 34, USER_DATA, 4, USER_DATA, 4]).unwrap();
            let invalid = syscall::error_code(syscall::SyscallError::InvalidArgument);
            let unavailable = syscall::error_code(syscall::SyscallError::Unavailable);
            memory.writable.set(false);
            assert_eq!(
                complete_exchange(
                    &memory,
                    action,
                    Profile::Console,
                    &mut egress,
                    |_, _, _, _, _| panic!()
                ),
                invalid
            );
            memory.writable.set(true);
            for result in [None, Some(5), Some(usize::MAX)] {
                assert_eq!(
                    complete_exchange(
                        &memory,
                        action,
                        Profile::Console,
                        &mut egress,
                        |_, _, _, _, _| result
                    ),
                    unavailable
                );
            }
            assert_eq!(
                complete_exchange(
                    &memory,
                    action,
                    Profile::Console,
                    &mut egress,
                    |_, _, _, _, _| {
                        memory.live.set(false);
                        Some(4)
                    }
                ),
                unavailable
            );
            assert_eq!(memory.writes.get(), 0);
            assert_eq!(
                complete_exchange(
                    &memory,
                    action,
                    Profile::Console,
                    &mut egress,
                    |_, _, _, _, _| panic!()
                ),
                invalid
            );
            memory.live.set(true);
            assert_eq!(
                complete_exchange(
                    &memory,
                    action,
                    Profile::Console,
                    &mut egress,
                    |tcp, target, port, input, output| {
                        assert_eq!(tcp, number == syscall::SYSCALL_TCP_EXCHANGE);
                        assert_eq!((target, port), (12, 34));
                        assert_eq!(input, &[0x5a; 4]);
                        output.copy_from_slice(b"done");
                        Some(4)
                    }
                ),
                4
            );
            assert_eq!(&memory.bytes.borrow()[..4], b"done");
            assert_eq!(memory.writes.get(), 1);
            // Three failed, one retired-mapping and one successful exchange.
            let mut charged = Egress::default();
            for _ in 0..5 {
                charged = charged.admit(Profile::Console, 4).unwrap();
            }
            assert_eq!(egress, charged);
            for (profile, mut used) in [
                (Profile::ArgumentReader, Egress::default()),
                (
                    Profile::Console,
                    Egress::default().admit(Profile::Console, 16 << 20).unwrap(),
                ),
            ] {
                let before = used;
                assert_eq!(
                    complete_exchange(&memory, action, profile, &mut used, |_, _, _, _, _| {
                        panic!("denied exchange reached the transport")
                    }),
                    unavailable
                );
                assert_eq!(used, before);
            }
        }
    }

    #[test]
    fn bounds_reject_before_transfer_and_capacity_is_exact() {
        let memory = OwnedMemory::new();
        for (address, length) in [
            (0, 1),
            (u64::MAX, 2),
            (USER_CODE - 1, 1),
            (USER_DATA, 0),
            (USER_DATA, USER_FILE_WRITE_MAX as u64 + 1),
        ] {
            assert!(copy_user_bytes(&memory, address, length).is_none());
        }
        assert_eq!(memory.reads.get(), 0);
        assert_eq!(
            copy_user_bytes(&memory, USER_DATA, USER_FILE_WRITE_MAX as u64)
                .unwrap()
                .len(),
            USER_FILE_WRITE_MAX
        );
        assert!(copy_user_u64(&memory, USER_DATA, 7).is_none());
        assert_eq!(
            copy_user_u64(&memory, USER_DATA, 8),
            Some(u64::from_le_bytes([0x5a; 8]))
        );
        assert!(!valid_user_data_buffer(&memory, USER_CODE, 1));
        assert!(!valid_user_data_buffer(
            &memory,
            USER_DATA + PAGE_SIZE - 1,
            2
        ));
        assert!(copy_user_bytes(&memory, crate::user_heap::BASE, 1).is_none());
    }

    #[test]
    fn text_display_substitution_does_not_change_launch_names() {
        let memory = OwnedMemory::new();
        memory.bytes.borrow_mut()[..5].copy_from_slice(b"a\x1b\xff/b");
        assert_eq!(
            copy_user_text(&memory, USER_DATA, 5).unwrap().as_str(),
            "a??/b"
        );
        assert!(copy_program_text(&memory, USER_DATA, 5).is_none());
        assert!(copy_user_name(&memory, USER_DATA, 5).is_none());
        memory.bytes.borrow_mut()[..4].copy_from_slice(b"name");
        assert_eq!(
            copy_user_name(&memory, USER_DATA, 4).unwrap().as_str(),
            "name"
        );
        assert_eq!(
            copy_program_text(&memory, USER_DATA, 4).unwrap().as_str(),
            "name"
        );
        assert_eq!(
            copy_user_path(&memory, USER_DATA, 4).unwrap().as_str(),
            "name"
        );
        assert!(copy_user_text(&memory, USER_DATA, 81).is_none());
        assert!(copy_program_text(&memory, USER_DATA, USER_PATH_MAX as u64 + 1).is_none());
    }

    #[test]
    fn copy_failure_returns_no_payload_and_preserves_destination() {
        let memory = OwnedMemory::new();
        memory.fail_copy.set(true);
        assert!(copy_user_bytes(&memory, USER_DATA, 8).is_none());
        assert!(copy_user_u64(&memory, USER_DATA, 8).is_none());
        assert!(copy_user_text(&memory, USER_DATA, 8).is_none());
        assert!(!copy_to_user_data(&memory, USER_DATA, b"changed"));
        assert_eq!(*memory.bytes.borrow(), [0x5a; USER_FILE_WRITE_MAX]);
        memory.fail_copy.set(false);
        assert!(copy_to_user_data(&memory, USER_DATA, b"changed"));
        assert_eq!(&memory.bytes.borrow()[..7], b"changed");
    }

    #[test]
    fn eof_still_checks_permission_and_cleanup_revokes_old_owner() {
        let memory = OwnedMemory::new();
        assert!(copy_to_user_data(&memory, USER_DATA, &[]));
        assert!(!copy_to_user_data(&memory, 0, &[]));
        memory.writable.set(false);
        assert!(!copy_to_user_data(&memory, USER_DATA, &[]));
        assert!(copy_user_bytes(&memory, USER_DATA, 1).is_some());
        memory.live.set(false);
        assert!(!copy_to_user_data(&memory, USER_DATA, &[]));
        assert!(copy_user_bytes(&memory, USER_DATA, 1).is_none());
        let replacement = OwnedMemory::new();
        assert!(copy_to_user_data(&replacement, USER_DATA, b"new"));
        assert!(copy_user_u64(&memory, USER_DATA, 8).is_none());
        assert_eq!(*memory.bytes.borrow(), [0x5a; USER_FILE_WRITE_MAX]);
    }

    #[test]
    fn kernel_buffer_refuses_exhaustion_without_losing_previous_prefix() {
        let mut buffer = FileWriteBuffer::empty();
        assert!(buffer.is_empty());
        buffer.buffer_mut().fill(0x21);
        assert!(buffer.set_len(USER_FILE_WRITE_MAX));
        assert!(!buffer.set_len(USER_FILE_WRITE_MAX + 1));
        assert_eq!(buffer.as_slice(), &[0x21; USER_FILE_WRITE_MAX]);
        assert!(buffer.set_len(0));
        assert!(buffer.is_empty());
    }
}
