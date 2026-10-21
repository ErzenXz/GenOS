//! Ownership of retained firmware pages before the exit transition.
//!
//! A failed loader construction drops every already-created owner. Once exit
//! starts, firmware frees are forbidden: callers must explicitly retain owners
//! before that transition, and the final memory map keeps those pages reserved.

/// Backend for the safe, noncloneable Pages ownership wrapper.
///
/// # Safety
/// Each successful allocation must establish a fresh live allocation identity
/// for the returned address and requested page count. That exact pair must
/// remain valid for one matching free until ownership is explicitly retained;
/// no other operation may release it behind Pages. An exact-address request
/// must either reserve that address or fail. Raw-pointer users must separately
/// establish mapping, initialization and access lifetimes before dereferencing.
///
/// ```compile_fail
/// use bootloader::pages::PageAllocator;
/// struct Unreviewed;
/// impl PageAllocator for Unreviewed {
///     type Error = ();
///     fn allocate(&self, _: Option<u64>, _: usize, _: bool) -> Result<u64, ()> { Err(()) }
///     unsafe fn free(&self, _: u64, _: usize) {}
/// }
/// ```
pub unsafe trait PageAllocator {
    type Error;

    fn allocate(&self, address: Option<u64>, pages: usize, code: bool) -> Result<u64, Self::Error>;
    /// Release exactly one allocation returned by this allocator.
    ///
    /// # Safety
    /// `address` and `pages` must describe a live allocation returned by this
    /// allocator. No reference or access may survive the release, and firmware
    /// allocators must still be in the boot-services phase.
    ///
    /// ```compile_fail
    /// use bootloader::pages::PageAllocator;
    /// fn release_without_ownership<A: PageAllocator>(allocator: &A) {
    ///     allocator.free(0x200000, 1);
    /// }
    /// ```
    unsafe fn free(&self, address: u64, pages: usize);
}

pub struct Pages<A: PageAllocator> {
    allocator: A,
    address: u64,
    pages: usize,
}

impl<A: PageAllocator> Pages<A> {
    pub fn allocate(
        allocator: A,
        address: Option<u64>,
        pages: usize,
        code: bool,
    ) -> Result<Self, A::Error> {
        let address = allocator.allocate(address, pages, code)?;
        Ok(Self {
            allocator,
            address,
            pages,
        })
    }

    pub fn address(&self) -> u64 {
        self.address
    }

    pub fn as_ptr(&self) -> *mut u8 {
        self.address as *mut u8
    }

    /// Transfer ownership to the handoff. Must precede the first exit attempt.
    pub fn retain(self) {
        core::mem::forget(self);
    }
}

impl<A: PageAllocator> Drop for Pages<A> {
    fn drop(&mut self) {
        // SAFETY: the unsafe backend contract establishes the live allocation;
        // construction stores its exact pair. Pages is not Clone and exposes
        // only raw pointers. Callers end all
        // accesses before drop and retain the owner before exiting firmware.
        unsafe { self.allocator.free(self.address, self.pages) };
    }
}

#[cfg(target_os = "uefi")]
pub struct UefiAllocator;

// Fixture campaigns replace this constant in an immutable source archive.
// Only explicit retained kernel/initrd/BootInfo allocations use this adapter;
// file-system pool allocation and final map storage have separate contracts.
#[cfg(target_os = "uefi")]
const FAIL_ALLOCATION: Option<usize> = None;

#[cfg(target_os = "uefi")]
static ALLOCATION_ATTEMPTS: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(0);

#[cfg(target_os = "uefi")]
static LIVE_ALLOCATIONS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// Explicit retained-page allocations still owned by this loader or handoff.
/// File/protocol pools and final-map storage are not included in this counter.
#[cfg(target_os = "uefi")]
pub fn live_allocations() -> usize {
    LIVE_ALLOCATIONS.load(core::sync::atomic::Ordering::Relaxed)
}

#[cfg(target_os = "uefi")]
// SAFETY: successful UEFI allocate_pages reserves the requested fresh extent
// until exact free_pages or handoff retention. Failure injection publishes no
// allocation. No adapter operation independently frees an outstanding owner.
unsafe impl PageAllocator for UefiAllocator {
    type Error = uefi::Status;

    fn allocate(&self, address: Option<u64>, pages: usize, code: bool) -> Result<u64, Self::Error> {
        use uefi::boot::{self, AllocateType, MemoryType};
        let attempt = ALLOCATION_ATTEMPTS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        if FAIL_ALLOCATION == Some(attempt) {
            return Err(uefi::Status::OUT_OF_RESOURCES);
        }
        boot::allocate_pages(
            address.map_or(AllocateType::AnyPages, AllocateType::Address),
            if code {
                MemoryType::LOADER_CODE
            } else {
                MemoryType::LOADER_DATA
            },
            pages,
        )
        .map(|pointer| {
            LIVE_ALLOCATIONS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            pointer.as_ptr() as u64
        })
        .map_err(|error| error.status())
    }

    unsafe fn free(&self, address: u64, pages: usize) {
        // SAFETY: Pages owns this exact firmware allocation and is not Clone.
        // All references/copies have ceased before its pre-exit drop. Callers
        // transfer ownership with retain before boot-service use is forbidden.
        let result = unsafe {
            uefi::boot::free_pages(core::ptr::NonNull::new(address as *mut u8).unwrap(), pages)
        };
        assert!(result.is_ok(), "firmware page cleanup failed");
        LIVE_ALLOCATIONS.fetch_sub(1, core::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use std::{cell::RefCell, rc::Rc, vec::Vec};

    #[derive(Default)]
    struct State {
        attempts: usize,
        fail_at: Option<usize>,
        live: Vec<(u64, usize)>,
        freed: Vec<(u64, usize)>,
    }

    #[derive(Clone, Default)]
    struct Firmware(Rc<RefCell<State>>);

    // SAFETY: this model retains each returned address/count in its live list
    // until one exact free; duplicate identities assert before publication.
    // It exposes synthetic addresses only, with no dereferenced host storage.
    unsafe impl PageAllocator for Firmware {
        type Error = ();

        fn allocate(&self, address: Option<u64>, pages: usize, _code: bool) -> Result<u64, ()> {
            let mut state = self.0.borrow_mut();
            let attempt = state.attempts;
            state.attempts += 1;
            if state.fail_at == Some(attempt) {
                return Err(());
            }
            let address = address.unwrap_or(0x100000 + attempt as u64 * 0x10000);
            assert!(!state.live.iter().any(|&(base, _)| base == address));
            state.live.push((address, pages));
            Ok(address)
        }

        unsafe fn free(&self, address: u64, pages: usize) {
            let mut state = self.0.borrow_mut();
            let index = state
                .live
                .iter()
                .position(|&entry| entry == (address, pages))
                .unwrap();
            state.live.remove(index);
            state.freed.push((address, pages));
        }
    }

    fn construct(firmware: &Firmware, retain: bool) -> Result<(), ()> {
        let kernel = Pages::allocate(firmware.clone(), Some(0x200000), 7, true)?;
        let initrd = Pages::allocate(firmware.clone(), None, 2, false)?;
        let info = Pages::allocate(firmware.clone(), None, 3, false)?;
        if retain {
            kernel.retain();
            initrd.retain();
            info.retain();
        }
        Ok(())
    }

    #[test]
    fn each_retained_allocation_failure_reclaims_exact_predecessors() {
        for cutoff in 0..3 {
            let firmware = Firmware::default();
            firmware.0.borrow_mut().fail_at = Some(cutoff);
            assert_eq!(construct(&firmware, false), Err(()));
            let state = firmware.0.borrow();
            assert_eq!(state.attempts, cutoff + 1);
            assert!(state.live.is_empty());
            assert_eq!(state.freed.len(), cutoff);
            drop(state);
            // The same firmware can construct again after rollback, including
            // reuse of the fixed-address kernel allocation.
            firmware.0.borrow_mut().fail_at = None;
            assert_eq!(construct(&firmware, false), Ok(()));
            assert!(firmware.0.borrow().live.is_empty());
        }
    }

    #[test]
    fn explicit_handoff_retains_all_pages_without_firmware_frees() {
        let firmware = Firmware::default();
        assert_eq!(construct(&firmware, true), Ok(()));
        let state = firmware.0.borrow();
        assert_eq!(state.live.len(), 3);
        assert!(state.freed.is_empty());
    }

    #[test]
    fn rejected_destination_releases_actual_returned_allocation() {
        let firmware = Firmware::default();
        let pages = Pages::allocate(firmware.clone(), None, 7, true).unwrap();
        let actual = pages.address();
        assert_ne!(actual, 0x200000);
        assert_eq!(pages.as_ptr() as u64, actual);
        drop(pages);
        let state = firmware.0.borrow();
        assert!(state.live.is_empty());
        assert_eq!(state.freed.as_slice(), &[(actual, 7)]);
    }
}
