//! Dynamic buffer allocation pinned until an explicitly observed device reset.
//!
//! The allocation pin protects release for the entire queue lifetime. Queue
//! ownership separately governs byte access: CPU writes stop before publication
//! and resume only after exact, validated descriptor completion. Completion
//! never authorizes releasing the allocation. Dropping this wrapper retains it.

use crate::frame_grant::{BufferUse, Grant, Owner};

/// Allocation and pin admission used by the safe construction path.
///
/// # Safety
/// A successful allocation must be fresh, exclusively owned, and unpublished:
/// no references, user translations or device accesses from a previous use may
/// survive its return. An allocator-controlled raw physical mapping may remain;
/// it must not authorize concurrent accesses to the allocation.
/// A failed pin must publish no access authority or retain any use of the grant,
/// so the caller may immediately free that still-unpublished allocation. A
/// successful pin must retain that exact allocation until explicit retirement.
/// Retirement/free must validate exact identity and reject stale or pinned
/// authority before releasing storage. Returning false must retain storage.
///
/// ```compile_fail
/// use kernel::dma_buffer::BufferMemory;
/// use kernel::frame_grant::{BufferUse, Grant, Owner};
/// struct Unreviewed;
/// impl BufferMemory for Unreviewed {
///     fn allocate_buffer(&mut self) -> Option<Grant> { None }
///     fn pin_buffer(&mut self, _: Grant, _: Owner) -> Option<BufferUse> { None }
///     unsafe fn retire_pin(&mut self, _: BufferUse, _: Owner) -> bool { false }
///     unsafe fn free_buffer(&mut self, _: Grant) -> bool { false }
/// }
/// ```
pub unsafe trait BufferMemory {
    fn allocate_buffer(&mut self) -> Option<Grant>;
    fn pin_buffer(&mut self, grant: Grant, peer: Owner) -> Option<BufferUse>;

    /// # Safety
    /// Retire device access and translations, and every CPU access, first.
    unsafe fn retire_pin(&mut self, token: BufferUse, peer: Owner) -> bool;

    /// # Safety
    /// Retire all references, translations and device uses before scrubbing.
    unsafe fn free_buffer(&mut self, grant: Grant) -> bool;
}

/// Neither cloning nor dropping supplies retirement authority. The driver must
/// keep the only instance while a descriptor can still reference its address.
pub struct PinnedBuffer {
    pin: BufferUse,
}

impl PinnedBuffer {
    pub fn allocate(memory: &mut impl BufferMemory, peer: Owner) -> Option<Self> {
        let grant = memory.allocate_buffer()?;
        let Some(pin) = memory.pin_buffer(grant, peer) else {
            // SAFETY: this fresh allocation has never escaped or reached a
            // descriptor. Failed pin admission publishes no device authority.
            assert!(unsafe { memory.free_buffer(grant) });
            return None;
        };
        Some(Self { pin })
    }

    /// An address for descriptor construction, not allocation-release authority.
    pub fn address(&self) -> u64 {
        self.pin.address()
    }

    /// # Safety
    /// The sole driver coordinator must have observed terminal reset completion
    /// from its trusted device, stopped queue publication and retired all CPU
    /// references and device translations. Timeout, FAILED, descriptor completion
    /// and a late status change after a failed reset do not satisfy this contract.
    /// No old descriptor/address may be accessed after this call. False is a
    /// terminal denial: the allocation remains retained, never implicitly freed.
    pub unsafe fn release_after_reset(self, memory: &mut impl BufferMemory) -> bool {
        // SAFETY: caller established terminal reset and retired every access.
        if !unsafe { memory.retire_pin(self.pin, self.pin.peer()) } {
            return false;
        }
        // SAFETY: the exact last device pin has now retired; no references escape.
        unsafe { memory.free_buffer(self.pin.allocation()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame_grant::{Kind, Ledger, BUFFER_USE_CAPACITY};

    struct Memory<const N: usize> {
        ledger: Ledger<N>,
        bytes: [[u8; 4096]; N],
        allocated: [bool; N],
        scrubs: usize,
        deny_retire: bool,
        deny_free: bool,
    }

    impl<const N: usize> Memory<N> {
        fn new() -> Self {
            Self {
                ledger: Ledger::new(),
                bytes: [[0; 4096]; N],
                allocated: [false; N],
                scrubs: 0,
                deny_retire: false,
                deny_free: false,
            }
        }

        fn peer(&mut self) -> Owner {
            self.ledger.new_owner().unwrap()
        }

        fn live(&self) -> usize {
            self.allocated.iter().filter(|live| **live).count()
        }
    }

    // SAFETY: allocation marks a fresh model page owned before returning its
    // exact grant; the ledger publishes no pin on refusal. No model page has
    // hardware/reference users, and release validates identity/pins before scrub.
    unsafe impl<const N: usize> BufferMemory for Memory<N> {
        fn allocate_buffer(&mut self) -> Option<Grant> {
            let index = self.allocated.iter().position(|live| !live)?;
            let grant = self.ledger.allocate(Owner::KERNEL, Kind::Buffer, || {
                Some((index as u64 + 1) * 4096)
            })?;
            self.allocated[index] = true;
            self.bytes[index].fill(0);
            Some(grant)
        }

        fn pin_buffer(&mut self, grant: Grant, peer: Owner) -> Option<BufferUse> {
            self.ledger.pin_device_buffer(grant, peer)
        }

        unsafe fn retire_pin(&mut self, token: BufferUse, peer: Owner) -> bool {
            !self.deny_retire && self.ledger.retire_buffer_use(token, peer)
        }

        unsafe fn free_buffer(&mut self, grant: Grant) -> bool {
            self.ledger.release(grant, |address| {
                if self.deny_free {
                    return false;
                }
                let index = address as usize / 4096 - 1;
                assert!(self.allocated[index]);
                self.bytes[index].fill(0);
                self.scrubs += 1;
                self.allocated[index] = false;
                true
            })
        }
    }

    #[test]
    fn allocation_and_pin_exhaustion_roll_back_only_unpublished_storage() {
        assert!(core::mem::size_of::<PinnedBuffer>() <= 64);
        let mut memory = Memory::<5>::new();
        let peer = memory.peer();
        let mut buffers = std::vec::Vec::new();
        for _ in 0..BUFFER_USE_CAPACITY {
            buffers.push(PinnedBuffer::allocate(&mut memory, peer).unwrap());
        }
        memory.bytes[0].fill(0x71);
        assert!(PinnedBuffer::allocate(&mut memory, peer).is_none());
        assert_eq!(memory.live(), BUFFER_USE_CAPACITY);
        assert_eq!(memory.scrubs, 1);
        assert_eq!(memory.bytes[0], [0x71; 4096]);
        for buffer in buffers {
            // SAFETY: fixtures have no hardware, translations or CPU references.
            assert!(unsafe { buffer.release_after_reset(&mut memory) });
        }
        assert_eq!(memory.live(), 0);
        assert_eq!(memory.scrubs, 5);

        let mut memory = Memory::<1>::new();
        let peer = memory.peer();
        let buffer = PinnedBuffer::allocate(&mut memory, peer).unwrap();
        assert!(PinnedBuffer::allocate(&mut memory, peer).is_none());
        assert_eq!(memory.scrubs, 0);
        // SAFETY: no hardware or escaping references in the fixture.
        assert!(unsafe { buffer.release_after_reset(&mut memory) });
        assert_eq!(memory.live(), 0);
    }

    #[test]
    fn drop_after_unknown_reset_retains_pin_identity_and_every_byte() {
        let mut memory = Memory::<1>::new();
        let peer = memory.peer();
        let (grant, pin) = {
            let buffer = PinnedBuffer::allocate(&mut memory, peer).unwrap();
            memory.bytes[0].fill(0xa5);
            (buffer.pin.allocation(), buffer.pin)
        };
        assert!(memory.ledger.buffer_use_is_live(pin, peer));
        assert!(!memory.ledger.release(grant, |_| panic!("pinned scrub")));
        assert!(PinnedBuffer::allocate(&mut memory, peer).is_none());
        assert_eq!(memory.live(), 1);
        assert_eq!(memory.scrubs, 0);
        assert_eq!(memory.bytes[0], [0xa5; 4096]);
        // Explicitly clean the test's retained allocation after simulated reset.
        assert!(memory.ledger.retire_buffer_use(pin, peer));
        // SAFETY: fixture device never ran and no references escape.
        assert!(unsafe { memory.free_buffer(grant) });
    }

    #[test]
    fn observed_reset_scrubs_once_and_stale_tokens_cannot_release_reuse() {
        let mut memory = Memory::<1>::new();
        let peer = memory.peer();
        let buffer = PinnedBuffer::allocate(&mut memory, peer).unwrap();
        let (grant, pin, address) = (buffer.pin.allocation(), buffer.pin, buffer.address());
        memory.bytes[0].fill(0xff);
        // SAFETY: simulate terminal reset, with no hardware or references.
        assert!(unsafe { buffer.release_after_reset(&mut memory) });
        assert_eq!(memory.bytes[0], [0; 4096]);
        assert_eq!(memory.scrubs, 1);
        let replacement = PinnedBuffer::allocate(&mut memory, peer).unwrap();
        assert_eq!(replacement.address(), address);
        memory.bytes[0].fill(0x3c);
        assert!(!memory.ledger.retire_buffer_use(pin, peer));
        assert!(!memory.ledger.release(grant, |_| panic!("stale scrub")));
        assert_eq!(memory.bytes[0], [0x3c; 4096]);
        assert_eq!(memory.scrubs, 1);
        // SAFETY: no device or references in fixture.
        assert!(unsafe { replacement.release_after_reset(&mut memory) });
        assert_eq!(memory.live(), 0);
        assert_eq!(memory.scrubs, 2);
    }

    #[test]
    fn denied_retirement_or_scrub_never_frees_or_erases_storage() {
        for deny_retire in [false, true] {
            let mut memory = Memory::<1>::new();
            let peer = memory.peer();
            let buffer = PinnedBuffer::allocate(&mut memory, peer).unwrap();
            let (grant, pin) = (buffer.pin.allocation(), buffer.pin);
            memory.bytes[0].fill(0x9d);
            memory.deny_retire = deny_retire;
            memory.deny_free = !deny_retire;
            // SAFETY: no device/references; inject an adapter denial after reset.
            assert!(!unsafe { buffer.release_after_reset(&mut memory) });
            assert_eq!(memory.live(), 1);
            assert_eq!(memory.scrubs, 0);
            assert_eq!(memory.bytes[0], [0x9d; 4096]);
            assert_eq!(memory.ledger.buffer_use_is_live(pin, peer), deny_retire);
            memory.deny_retire = false;
            memory.deny_free = false;
            if deny_retire {
                assert!(memory.ledger.retire_buffer_use(pin, peer));
            }
            // SAFETY: the retained test authority has no device or references.
            assert!(unsafe { memory.free_buffer(grant) });
            assert_eq!(memory.live(), 0);
        }
    }
}
