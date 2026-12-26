use genos_abi::{BootInfo, MemoryRegionKind};
pub use kernel::frame_grant::{BufferUse, Grant, Kind, Owner, SharedMapping};
use kernel::frame_grant::{Ledger, GRANT_CAPACITY};
use kernel::physmem::{scrub_page, FrameAllocator, KERNEL_BITMAP_WORDS, PAGE_SIZE};
use kernel::scoped_cell::ScopedCell;

// Permanent in-place storage avoids copying the bitmap/ledger onto a stack.
// The admitted BSP owns it; only with_state creates references to it.
struct MemoryState {
    allocator: FrameAllocator<KERNEL_BITMAP_WORDS>,
    grants: Ledger<GRANT_CAPACITY>,
    boot_started: bool,
    ready: bool,
    #[cfg(feature = "memory-test-faults")]
    fail_after: Option<usize>,
}

// Coordinator-owned; IRQ-masked scopes also serialize entry-time callers.
static STATE: ScopedCell<MemoryState> = ScopedCell::new(MemoryState {
    allocator: FrameAllocator::new(),
    grants: Ledger::new(),
    boot_started: false,
    ready: false,
    #[cfg(feature = "memory-test-faults")]
    fail_after: None,
});

fn reject(message: &str) -> ! {
    crate::arch::disable_interrupts();
    crate::serial::println(message);
    crate::arch::halt_loop();
}

// Private, non-escaping callbacks cannot enable interrupts, switch contexts or
// reenter memory. The owned cell borrow retires before prior IF is restored.
fn with_state<R>(operation: impl for<'a> FnOnce(&'a mut MemoryState) -> R) -> R {
    crate::arch::without_interrupts(|| {
        crate::arch::with_execution_scope(kernel::execution_state::Scope::Memory, || {
            STATE
                .try_with(operation)
                .unwrap_or_else(|_| reject("MEMORY_ACCESS_REJECTED policy=halt"))
        })
    })
}

fn with_ready_state<R>(operation: impl for<'a> FnOnce(&'a mut MemoryState) -> R) -> R {
    with_state(|state| {
        if !state.ready {
            reject("MEMORY_PHASE_REJECTED reason=uninitialized policy=halt");
        }
        operation(state)
    })
}

pub fn init(boot_info: &BootInfo) {
    if crate::arch::interrupts_enabled() {
        reject("MEMORY_CONTEXT_REJECTED reason=initialization-if policy=halt");
    }
    let (total, regions) = with_state(|state| {
        if state.boot_started {
            reject("MEMORY_PHASE_REJECTED reason=already-initialized policy=halt");
        }
        state.boot_started = true;
        let Ok(regions) = genos_abi::boot_memory::validate_map(&boot_info.memory_map) else {
            reject("FRAME_ALLOCATOR_MAP_REJECTED invalid_handoff=true");
        };
        for region in regions {
            if region.kind == MemoryRegionKind::Usable && !state.allocator.add_region(*region) {
                reject("FRAME_ALLOCATOR_MAP_REJECTED overlap_or_capacity=true");
            }
        }
        assert!(state.allocator.is_consistent());
        state.ready = true;
        // Return copies; serial output does not retain the allocator borrow.
        (
            state.allocator.usable_bytes(),
            state.allocator.region_count(),
        )
    });
    crate::serial::print("Usable memory bytes: ");
    crate::serial::print_u64(total);
    crate::serial::print(" regions=");
    crate::serial::print_u64(regions as u64);
    crate::serial::println("");
    crate::serial::println("FRAME_ALLOCATOR_BITMAP_READY capacity_gib=8");
}

/// All allocator/ledger access shares one IRQ-masked, reentry-checked scope.
/// Emergency paths cannot call it; local IRQ masking is not an SMP lock.
fn with_allocator<R>(
    operation: impl for<'a> FnOnce(&'a mut FrameAllocator<KERNEL_BITMAP_WORDS>) -> R,
) -> R {
    with_memory(|allocator, _| operation(allocator))
}

fn with_memory<R>(
    operation: impl for<'a> FnOnce(
        &'a mut FrameAllocator<KERNEL_BITMAP_WORDS>,
        &'a mut Ledger<GRANT_CAPACITY>,
    ) -> R,
) -> R {
    with_ready_state(|state| operation(&mut state.allocator, &mut state.grants))
}

#[allow(dead_code)]
pub fn usable_bytes() -> u64 {
    with_allocator(|allocator| allocator.usable_bytes())
}

/// Return an exclusively granted, zero-filled identity-mapped physical frame.
pub fn alloc_frame(owner: Owner, kind: Kind) -> Option<Grant> {
    with_ready_state(|state| {
        #[cfg(feature = "memory-test-faults")]
        {
            if let Some(remaining) = state.fail_after {
                if remaining == 0 {
                    return None;
                }
                state.fail_after = Some(remaining - 1);
            }
        }
        let grant = state
            .grants
            .allocate(owner, kind, || state.allocator.alloc_frame())?;
        let frame = grant.address();
        // SAFETY: the bitmap just granted this usable, aligned page exclusively.
        // Firmware/retained supervisor identity mappings cover managed RAM.
        // It is zeroed before any caller can publish a user or table mapping.
        unsafe {
            core::ptr::write_bytes(frame as *mut u8, 0, PAGE_SIZE as usize);
        }
        Some(grant)
    })
}

#[cfg(feature = "memory-test-faults")]
pub fn fail_after(allocations: Option<usize>) {
    with_ready_state(|state| state.fail_after = allocations);
}

/// Validate allocation identity and mapping pins before touching the page.
///
/// # Safety
/// The grant holder must retire Rust references, hardware translations and any
/// device access before release. Possession of an address is not authority.
pub unsafe fn free_frame(grant: Grant) -> bool {
    with_memory(|allocator, grants| {
        grants.release(grant, |frame| {
            allocator.free_frame_with(frame, |frame| {
                // SAFETY: ledger identity and the live bitmap were validated before
                // entering this callback. Caller retired users; the BSP owns this
                // page with IRQs masked and a retained supervisor identity mapping.
                let page = unsafe { &mut *(frame as *mut [u8; PAGE_SIZE as usize]) };
                scrub_page(page);
                true
            })
        })
    })
}

pub fn new_owner() -> Option<Owner> {
    with_memory(|_, grants| grants.new_owner())
}
pub fn is_live(grant: Grant) -> bool {
    with_memory(|_, grants| grants.is_live(grant))
}
pub fn find_grant(owner: Owner, frame: u64, kind: Kind) -> Option<Grant> {
    with_memory(|_, grants| grants.find(owner, frame, kind))
}
pub fn can_map(grant: Grant, owner: Owner) -> bool {
    with_memory(|_, grants| grants.can_bind(grant, owner))
}
pub fn pin_mapping(grant: Grant, owner: Owner, address: u64) -> bool {
    with_memory(|_, grants| grants.bind(grant, owner, address))
}
pub fn mapping_matches(owner: Owner, frame: u64, address: u64) -> bool {
    with_memory(|_, grants| grants.mapping_matches(owner, frame, address))
}
// Imported user leaves have separate lifetime authority; they never acquire
// release authority over their source allocation. Paging checks RO/NX first.
pub fn begin_shared_mapping(grant: Grant, root: Grant, address: u64) -> Option<SharedMapping> {
    with_memory(|_, grants| grants.begin_shared_mapping(grant, root, address))
}
pub fn shared_mapping_at(owner: Owner, frame: u64, address: u64) -> Option<SharedMapping> {
    with_memory(|_, grants| grants.shared_mapping_at(owner, frame, address))
}
pub fn shared_mappings_from(
    owner: Owner,
) -> [Option<SharedMapping>; kernel::frame_grant::SHARED_MAPPING_CAPACITY] {
    with_memory(|_, grants| grants.shared_mappings_from(owner))
}
/// # Safety
/// Unlink the exact imported PTE from its inactive, translation-retired root
/// before retirement. Failed publication may cancel its unpublished token.
pub unsafe fn cancel_shared_mapping(token: SharedMapping) -> bool {
    with_memory(|_, grants| grants.cancel_shared_mapping(token))
}
/// # Safety
/// The exact PTE must be removed and translations retired before this call.
/// No DMA or other aliases may still reference this exclusively mapped frame.
pub unsafe fn retire_mapping(owner: Owner, frame: u64, address: u64) -> Option<Grant> {
    with_memory(|_, grants| grants.retire(owner, frame, address))
}
// CPU leases and the dynamic VirtIO TX allocation share this bounded use table.
#[allow(dead_code)]
pub fn share_buffer(grant: Grant, borrower: Owner) -> Option<BufferUse> {
    with_memory(|_, grants| grants.share_buffer(grant, borrower))
}
#[allow(dead_code)]
pub fn pin_queues(
    pages: [Grant; kernel::frame_grant::QUEUE_PAGES],
    peer: Owner,
) -> Option<kernel::frame_grant::QueuePin> {
    with_memory(|_, g| g.pin_queues(pages, peer))
}

/// # Safety
/// The device must have completed terminal reset and all descriptors and
/// CPU accesses must have retired before unpinning this exact queue set.
pub unsafe fn retire_queues(
    pin: &kernel::frame_grant::QueuePin,
) -> Option<[Grant; kernel::frame_grant::QUEUE_PAGES]> {
    with_memory(|_, g| g.retire_queues(pin, pin.peer()))
}

pub fn pin_device_buffer(grant: Grant, device: Owner) -> Option<BufferUse> {
    with_memory(|_, grants| grants.pin_device_buffer(grant, device))
}
#[allow(dead_code)]
pub fn buffer_use_is_live(token: BufferUse, peer: Owner) -> bool {
    with_memory(|_, grants| grants.buffer_use_is_live(token, peer))
}
/// # Safety
/// Retire every CPU reference, alias and access for this lease first. For a
/// device pin, establish device quiescence and retire translations before calling;
/// a timeout/completion alone does not prove that DMA has stopped. No CPU/device
/// access under the retired token may follow. The BSP masks IRQs during mutation.
#[allow(dead_code)]
pub unsafe fn retire_buffer_use(token: BufferUse, peer: Owner) -> bool {
    with_memory(|_, grants| grants.retire_buffer_use(token, peer))
}
pub fn borrowed_buffers(owner: Owner) -> usize {
    with_memory(|_, g| g.borrowed_buffers(owner))
}
pub fn owner_imports(owner: Owner) -> usize {
    with_memory(|_, g| g.owner_imports(owner))
}
pub fn owner_frames(owner: Owner) -> usize {
    with_memory(|_, grants| grants.owner_frames(owner))
}

pub fn table_transaction<T, E>(edit: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
    assert!(!crate::arch::interrupts_enabled());
    let (checkpoint, live, exhausted) =
        with_memory(|a, g| (a.table_checkpoint(), g.live(), g.exhausted));
    let result = edit();
    if result.is_err() {
        with_memory(|a, g| {
            assert_eq!(g.live(), live);
            a.discard_table_accounting(checkpoint);
            g.exhausted = exhausted;
        });
    }
    result
}

pub fn allocated_frames() -> u64 {
    with_allocator(|allocator| allocator.allocated_frames())
}

#[allow(dead_code)]
pub fn recycled_frames() -> usize {
    with_allocator(|allocator| allocator.recycled_frames())
}

#[cfg(feature = "memory-test-faults")]
pub fn snapshot() -> (kernel::physmem::AllocatorStats, bool) {
    with_memory(|allocator, grants| {
        (
            allocator.stats(),
            allocator.is_consistent()
                && grants.is_consistent(allocator.allocated_frames(), |frame| {
                    allocator.contains_live(frame)
                }),
        )
    })
}

pub use kernel::memory_report::Report;

pub fn report() -> Result<Report, core::fmt::Error> {
    let (stats, consistent, live, kernel, denied, exhausted, quota_denials) =
        with_memory(|allocator, grants| {
            (
                allocator.stats(),
                allocator.is_consistent()
                    && grants.is_consistent(allocator.allocated_frames(), |frame| {
                        allocator.contains_live(frame)
                    }),
                grants.live(),
                grants.owner_frames(Owner::KERNEL),
                grants.denied,
                grants.exhausted,
                grants.quota_denials,
            )
        });
    Report::new(
        stats,
        consistent,
        kernel::memory_report::Grants {
            live,
            kernel,
            denied,
            exhausted,
            quota_denials,
        },
    )
}

#[cfg(feature = "memory-test-faults")]
pub fn run_hygiene_probe() -> bool {
    crate::arch::without_interrupts(|| {
        let baseline = allocated_frames();
        let Some(grant) = alloc_frame(Owner::KERNEL, Kind::User) else {
            return false;
        };
        let frame = grant.address();
        // SAFETY: validation owns the exact grant and its physical identity map.
        // IRQs stay masked throughout poisoning, release, inspection and reuse.
        // The post-release reads deliberately inspect the free page before any
        // allocator caller can acquire it, proving release-time scrubbing.
        let (initial_zero, poison_intact, erased) = unsafe {
            let initial_zero = (0..PAGE_SIZE)
                .all(|offset| core::ptr::read_volatile((frame + offset) as *const u8) == 0);
            for offset in 0..PAGE_SIZE {
                core::ptr::write_volatile((frame + offset) as *mut u8, 0xa5);
            }
            let denied = find_grant(Owner::KERNEL, frame + 1, Kind::User).is_none()
                && find_grant(Owner::KERNEL, 0, Kind::User).is_none();
            let poison_intact = denied
                && (0..PAGE_SIZE)
                    .all(|offset| core::ptr::read_volatile((frame + offset) as *const u8) == 0xa5);
            let erased = free_frame(grant)
                && (0..PAGE_SIZE)
                    .all(|offset| core::ptr::read_volatile((frame + offset) as *const u8) == 0);
            (initial_zero, poison_intact, erased)
        };
        // SAFETY: this probe owns the original identity; a retired grant is
        // deliberately retried to check rejection before any physical access.
        let double_denied = unsafe { !free_frame(grant) };
        let Some(fresh) = alloc_frame(Owner::KERNEL, Kind::User) else {
            return false;
        };
        let reused = fresh.address();
        // SAFETY: this fresh identity owns the complete page. Check zeroing,
        // then poison it so stale release would observably damage its new owner.
        let (reuse_zero, stale_denied) = unsafe {
            let zero = (0..PAGE_SIZE)
                .all(|offset| core::ptr::read_volatile((reused + offset) as *const u8) == 0);
            core::ptr::write_bytes(reused as *mut u8, 0x5a, PAGE_SIZE as usize);
            let denied = !free_frame(grant)
                && (0..PAGE_SIZE)
                    .all(|offset| core::ptr::read_volatile((reused + offset) as *const u8) == 0x5a);
            (zero, denied)
        };
        // SAFETY: the new grant is owned only by this probe and is not mapped to a user.
        let returned = unsafe { free_frame(fresh) };
        initial_zero
            && poison_intact
            && erased
            && double_denied
            && stale_denied
            && reused == frame
            && reuse_zero
            && returned
            && allocated_frames() == baseline
            && snapshot().1
    })
}

#[cfg(feature = "memory-test-faults")]
pub fn run_buffer_use_probe() -> bool {
    crate::arch::without_interrupts(|| {
        let baseline = allocated_frames();
        let Some(grant) = alloc_frame(Owner::KERNEL, Kind::Buffer) else {
            return false;
        };
        let mut peers = [Owner::KERNEL; kernel::frame_grant::BUFFER_USE_CAPACITY];
        let mut leases = [None; kernel::frame_grant::BUFFER_USE_CAPACITY];
        for peer in &mut peers {
            let Some(owner) = new_owner() else {
                return false;
            };
            *peer = owner;
        }
        let Some(extra) = new_owner() else {
            return false;
        };
        let frame = grant.address();
        // SAFETY: this BSP validation fixture owns the sole kernel buffer grant
        // with IRQs masked. It publishes no actual references, PTEs or DMA, so
        // lease/pin retirement is quiescent. Raw reads check the entire poisoned
        // page before release and the free page before another allocation.
        unsafe {
            core::ptr::write_bytes(frame as *mut u8, 0xa5, PAGE_SIZE as usize);
            for (lease, peer) in leases.iter_mut().zip(peers) {
                *lease = share_buffer(grant, peer);
                if lease.is_none() {
                    return false;
                }
            }
            let intact = || {
                (0..PAGE_SIZE)
                    .all(|offset| core::ptr::read_volatile((frame + offset) as *const u8) == 0xa5)
            };
            let old = leases[0].unwrap();
            if share_buffer(grant, extra).is_some()
                || free_frame(grant)
                || pin_device_buffer(grant, extra).is_some()
                || retire_buffer_use(old, extra)
                || !buffer_use_is_live(old, peers[0])
                || allocated_frames() != baseline + 1
                || !intact()
                || !retire_buffer_use(old, peers[0])
            {
                return false;
            }
            leases[0] = share_buffer(grant, peers[0]);
            if leases[0].is_none()
                || retire_buffer_use(old, peers[0])
                || free_frame(grant)
                || !intact()
            {
                return false;
            }
            for (lease, peer) in leases.into_iter().zip(peers) {
                if !retire_buffer_use(lease.unwrap(), peer) {
                    return false;
                }
            }
            let Some(pin) = pin_device_buffer(grant, extra) else {
                return false;
            };
            if share_buffer(grant, peers[0]).is_some()
                || pin_device_buffer(grant, peers[0]).is_some()
                || retire_buffer_use(pin, peers[0])
                || free_frame(grant)
                || !intact()
                || !retire_buffer_use(pin, extra)
            {
                return false;
            }
            let Some(repin) = pin_device_buffer(grant, extra) else {
                return false;
            };
            if retire_buffer_use(pin, extra)
                || free_frame(grant)
                || !intact()
                || !retire_buffer_use(repin, extra)
                || !free_frame(grant)
                || !(0..PAGE_SIZE)
                    .all(|offset| core::ptr::read_volatile((frame + offset) as *const u8) == 0)
            {
                return false;
            }
            let Some(fresh) = alloc_frame(Owner::KERNEL, Kind::Buffer) else {
                return false;
            };
            core::ptr::write_bytes(fresh.address() as *mut u8, 0x5a, PAGE_SIZE as usize);
            let stale_denied = !free_frame(grant)
                && !retire_buffer_use(repin, extra)
                && (0..PAGE_SIZE).all(|offset| {
                    core::ptr::read_volatile((fresh.address() + offset) as *const u8) == 0x5a
                });
            stale_denied
                && fresh.address() == frame
                && free_frame(fresh)
                && allocated_frames() == baseline
                && snapshot().1
        }
    })
}
